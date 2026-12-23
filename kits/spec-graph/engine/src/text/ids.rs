//! The traceability markup: `**ID**` definitions, references to ids and
//! algorithm steps in documents, and `@cpt-…` markers in code.
//!
//! The patterns follow Constructor Studio's own parser (`cfs`, Apache-2.0), so
//! what is found here is what `cfs list-ids` lists.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use fancy_regex::{Captures, Regex};

use super::document::front_matter;
use super::{all, captures, first_chars, group, lines, regex};

/// Ids as the markup writes them, when a project says nothing else.
pub const CPT_ID: &str = "cpt-[a-z0-9][a-z0-9-]+";
/// What a comment line opens with, when a project says nothing else.
const COMMENTS: [&str; 3] = ["//", "/*", "*"];

static HEADING: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(#{1,6})\s+(.+?)\s*$"));
static STEP: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^\s*(?:\d+\.\s+|-\s+)\[\s*(?P<check>[xX ])\s*\]\s*-\s*",
        r"`(?:p|ph-)(?P<phase>\d+)`\s*-\s*(?P<text>.+?)\s*-\s*",
        r"`inst-(?P<inst>[a-z0-9-]+)`\s*$"
    ))
});
static LIKE_A_MARKER: LazyLock<Regex> = LazyLock::new(|| regex(r"@cpt-[a-z][a-z0-9-]*:\S"));

pub(super) fn is_fence(line: &str) -> bool {
    line.trim_start().starts_with("```")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub id: String,
    pub line: usize,
    /// The line itself.
    pub quote: String,
    /// It has a checkbox.
    pub task: bool,
    pub done: bool,
    pub priority: Option<String>,
    /// The heading it stands under, and that heading's level (0: none).
    pub heading: Option<String>,
    pub level: usize,
    /// The lines that belong to it: up to the next definition, or a heading
    /// at or above its own.
    pub block: Vec<String>,
    pub last_line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub id: String,
    pub line: usize,
    /// The id it is said of: the first in its table row, else the definition
    /// whose block holds it.
    pub owner: Option<String>,
    pub task: bool,
    pub done: bool,
    pub in_table: bool,
    pub text: String,
}

/// A step of an algorithm: `1. [x] - `p1` - Do it - `inst-do-it``.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub parent: Option<String>,
    pub inst: String,
    pub line: usize,
    pub done: bool,
    pub phase: u32,
    pub text: String,
    pub quote: String,
}

#[derive(Debug, Clone, Default)]
pub struct DocumentIds {
    pub title: Option<String>,
    pub definitions: Vec<Definition>,
    pub references: Vec<Reference>,
    pub steps: Vec<Step>,
    /// Definitions written as links, which `cfs` reports: the id and its line.
    pub linked_definitions: Vec<(String, usize)>,
}

impl DocumentIds {
    /// The definition whose block holds a line.
    #[must_use]
    pub fn owner_of(&self, line: usize) -> Option<&Definition> {
        self.definitions
            .iter()
            .find(|d| (d.line..=d.last_line).contains(&line))
    }
}

/// `@cpt-<kind>:<id>:p<phase>`, or a `begin`/`end` pair around a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub id: String,
    /// `block` for a pair.
    pub kind: String,
    pub phase: u32,
    /// The step, for a pair.
    pub inst: Option<String>,
    pub first_line: usize,
    pub last_line: usize,
    /// False for a `begin` or an `end` without the other.
    pub balanced: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CodeIds {
    pub markers: Vec<Marker>,
    /// Ids named in comments, and the lines.
    pub mentions: BTreeMap<String, Vec<usize>>,
    /// Lines that look like a marker and cannot be read as one.
    pub malformed: Vec<(usize, String)>,
}

/// How a project writes its ids.
#[derive(Debug)]
pub struct IdGrammar {
    definition: Regex,
    linked_definition: Regex,
    reference: Regex,
    mention: Regex,
    scope: Regex,
    begin: Regex,
    end: Regex,
}

impl Default for IdGrammar {
    fn default() -> Self {
        Self::new(CPT_ID).unwrap_or_else(|e| panic!("`{CPT_ID}`: {e}"))
    }
}

impl IdGrammar {
    /// `id`: the regular expression of an id, with no named groups.
    ///
    /// # Errors
    /// It is not a regular expression.
    pub fn new(id: &str) -> Result<Self, Box<fancy_regex::Error>> {
        let compile = |pattern: String| Regex::new(&pattern).map_err(Box::new);
        let step = format!(r"(?P<id>{id}):(?:p|ph-)(?P<phase>\d+):inst-(?P<inst>[a-z0-9-]+)");
        Ok(Self {
            definition: compile(format!(
                r"^(?:[-*]\s+(?P<task>\[\s*[xX]?\s*\])\s*)?(?:`(?P<priority>p\d+)`\s*-\s*)?\*\*ID\*\*:\s*`(?P<id>{id})`\s*$"
            ))?,
            linked_definition: compile(format!(
                r"^(?:[-*]\s+\[\s*[xX]?\s*\]\s*)?(?:`p\d+`\s*-\s*)?\*\*ID\*\*:\s*\[`(?P<id>{id})`\]"
            ))?,
            reference: compile(format!(
                r"^(?:(?P<task>\[\s*[xX]?\s*\])\s*(?:`p\d+`\s*-\s*|\-\s*)|`p\d+`\s*-\s*)?(?:`(?P<id>{id})`|\[`(?P<linked>{id})`\]\([^()]+\))\s*$"
            ))?,
            mention: compile(format!(r"`(?P<id>{id})`"))?,
            scope: compile(format!(
                r"@cpt-(?!begin:)(?!end:)(?P<kind>[a-z][a-z0-9-]*):(?P<id>{id}):(?:p|ph-)(?P<phase>\d+)"
            ))?,
            begin: compile(format!("@cpt-begin:{step}"))?,
            end: compile(format!("@cpt-end:{step}"))?,
        })
    }

    pub(super) fn mentions<'t>(&self, line: &'t str) -> Vec<&'t str> {
        all(&self.mention, line)
            .filter_map(|m| group(&m, "id"))
            .collect()
    }

    #[must_use]
    pub fn read_document(&self, text: &str) -> DocumentIds {
        let lines: Vec<&str> = lines(text).collect();
        let mut out = DocumentIds::default();
        let (mut heading, mut level) = (None, 0);
        // the definition whose block is open, by its place
        let mut open: Option<usize> = None;
        let mut fenced = false;
        for (i, raw) in lines.iter().enumerate().skip(front_matter(&lines).1) {
            let n = i + 1;
            if is_fence(raw) {
                fenced = !fenced;
                continue;
            }
            let line = raw.trim();
            if fenced || line.is_empty() {
                continue;
            }
            if let Some(m) = captures(&HEADING, raw) {
                level = m[1].len();
                heading = Some(m[2].to_owned());
                if out.title.is_none() && level == 1 {
                    out.title.clone_from(&heading);
                }
                if let Some(d) = open.map(|k| &mut out.definitions[k]) {
                    if level <= d.level {
                        d.last_line = n - 1;
                        open = None;
                    } else {
                        d.block.push(line.to_owned());
                    }
                }
                continue;
            }
            if let Some(m) = captures(&self.definition, line) {
                if let Some(k) = open {
                    out.definitions[k].last_line = n - 1;
                }
                open = Some(out.definitions.len());
                let (task, done) = checkbox(&m);
                out.definitions.push(Definition {
                    id: m["id"].to_owned(),
                    line: n,
                    quote: line.to_owned(),
                    task,
                    done,
                    priority: group(&m, "priority").map(str::to_owned),
                    heading: heading.clone(),
                    level,
                    block: Vec::new(),
                    last_line: lines.len(),
                });
                continue;
            }
            if let Some(m) = captures(&self.linked_definition, line) {
                out.linked_definitions.push((m["id"].to_owned(), n));
                continue;
            }
            let owner = open.map(|k| {
                out.definitions[k].block.push(line.to_owned());
                out.definitions[k].id.clone()
            });
            if let Some(m) = captures(&STEP, raw) {
                out.steps.push(Step {
                    parent: owner,
                    inst: m["inst"].to_owned(),
                    line: n,
                    done: m["check"].eq_ignore_ascii_case("x"),
                    phase: number(&m["phase"]),
                    text: m["text"].trim().to_owned(),
                    quote: line.to_owned(),
                });
                continue;
            }
            self.references(line, n, owner, &mut out.references);
        }
        out
    }

    fn references(&self, line: &str, n: usize, owner: Option<String>, out: &mut Vec<Reference>) {
        let in_table = line.starts_with('|');
        let reference = |id: &str, owner: Option<String>, (task, done)| Reference {
            id: id.to_owned(),
            line: n,
            owner,
            task,
            done,
            in_table,
            text: line.to_owned(),
        };
        let item = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line);
        if let Some(m) = captures(&self.reference, item.trim())
            && let Some(id) = group(&m, "id").or_else(|| group(&m, "linked"))
        {
            out.push(reference(id, owner, checkbox(&m)));
            return;
        }
        // In a table row that names several ids the first owns the rest: a
        // decision and what it shapes, a requirement and what answers it.
        let ids = self.mentions(line);
        let several = ids.iter().collect::<BTreeSet<_>>().len() > 1;
        let row = ids.first().filter(|_| in_table && several).copied();
        for (i, id) in ids.iter().enumerate() {
            let owner = row
                .filter(|_| i > 0)
                .map(str::to_owned)
                .or_else(|| owner.clone());
            out.push(reference(id, owner, (false, false)));
        }
    }

    /// `comments`: what a comment line opens with; empty for `//`, `/*` and `*`.
    #[must_use]
    pub fn read_code(&self, text: &str, comments: &[&str]) -> CodeIds {
        let comments = if comments.is_empty() {
            &COMMENTS[..]
        } else {
            comments
        };
        let mut out = CodeIds::default();
        // pairs begun and not ended, in the order they began
        let mut open: Vec<Marker> = Vec::new();
        for (i, raw) in lines(text).enumerate() {
            let n = i + 1;
            if !raw.contains("@cpt-") {
                if comments.iter().any(|c| raw.trim_start().starts_with(c)) {
                    for id in self.mentions(raw) {
                        out.mentions.entry(id.to_owned()).or_default().push(n);
                    }
                }
                continue;
            }
            let before = out.markers.len() + open.len();
            let marker = |m: &Captures<'_, str>, balanced| Marker {
                id: m["id"].to_owned(),
                kind: group(m, "kind").unwrap_or("block").to_owned(),
                phase: number(&m["phase"]),
                inst: group(m, "inst").map(str::to_owned),
                first_line: n,
                last_line: n,
                balanced,
            };
            let same =
                |a: &Marker, b: &Marker| (&a.id, a.phase, &a.inst) == (&b.id, b.phase, &b.inst);
            out.markers
                .extend(all(&self.scope, raw).map(|m| marker(&m, true)));
            for m in all(&self.begin, raw) {
                let begun = marker(&m, false);
                match open.iter_mut().find(|o| same(o, &begun)) {
                    // begun twice: the first is never ended
                    Some(o) => out.markers.push(std::mem::replace(o, begun)),
                    None => open.push(begun),
                }
            }
            let mut read = out.markers.len() + open.len() > before;
            for m in all(&self.end, raw) {
                read = true;
                let ended = marker(&m, false);
                out.markers
                    .push(match open.iter().position(|o| same(o, &ended)) {
                        Some(k) => Marker {
                            last_line: n,
                            balanced: true,
                            ..open.remove(k)
                        },
                        None => ended,
                    });
            }
            if !read && captures(&LIKE_A_MARKER, raw).is_some() {
                out.malformed
                    .push((n, first_chars(raw.trim(), 300).to_owned()));
            }
        }
        out.markers.extend(open);
        out
    }
}

/// Whether there is a checkbox, and whether it is ticked.
fn checkbox(m: &Captures<'_, str>) -> (bool, bool) {
    group(m, "task").map_or((false, false), |t| (true, t.contains(['x', 'X'])))
}

fn number(digits: &str) -> u32 {
    digits.parse().unwrap_or(u32::MAX)
}
