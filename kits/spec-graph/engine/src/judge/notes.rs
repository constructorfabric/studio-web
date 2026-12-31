//! What a reader of a whole document knows of a passage and one of the lines
//! around it does not: its record was replaced, its section is not built, a
//! later decision is cited beside it.

use std::collections::HashMap;
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::Texts;
use super::facts::Fact;
use super::pairs::Pair;
use crate::project::ProjectError;
use crate::project::records::{Grammar, Supersession};
use crate::text::{all, captures, first_chars, front_matter, lines, regex};

const LONGEST: usize = 700;
const MOST: usize = 6;
/// Lines from the top in which a note speaks for the document.
const TOP: usize = 60;

static NOTE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)^[>*_\s]*(?:status\b|superseded\b|addendum\b|update\b|amend|deprecated\b|retired\b|historical\b|history\b|draft\b|proposed\b|not built\b|specified, not built)",
    )
});
/// Statuses that take nothing out of force. Designs are built on proposed
/// records too.
static ROUTINE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)^front matter: status: (accepted|active|implemented|approved|stable|done|proposed|draft)\b",
    )
});
/// A name with hyphens right before a record's makes it another component's.
static CITED: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:\b([a-z][a-z0-9]*(?:-[a-z0-9]+)+)\s+)?\bADR[- ]?0*(\d{1,4})\b"));

fn level(line: &str) -> usize {
    let marks = line.chars().take_while(|c| *c == '#').count();
    let heading = line[marks..].starts_with(char::is_whitespace);
    if heading && marks <= 6 { marks } else { 0 }
}

/// The note that opens at a line; a quoted one runs over its lines.
fn note(lines: &[&str], at: usize) -> String {
    let quoted = |l: &&str| l.trim_start().starts_with('>');
    let mut said = lines[at].trim().to_owned();
    if quoted(&lines[at]) {
        for line in lines[at + 1..].iter().copied().take_while(quoted) {
            if said.chars().count() >= LONGEST {
                break;
            }
            said.push(' ');
            said.push_str(line.trim().trim_start_matches(['>', ' ']));
        }
    }
    first_chars(&super::words(&said), LONGEST).to_owned()
}

/// The status notes a line stands under: the document's own, and those of its
/// section and of each one above. With their lines; 0 for the front matter.
fn over(text: &str, line: usize) -> Vec<(usize, String)> {
    let lines: Vec<&str> = lines(text).collect();
    let (front, body) = front_matter(&lines);
    let mut out: Vec<(usize, String)> = Vec::new();
    if let Some(status) = front.get("status").filter(|s| !s.is_empty()) {
        let date = front.get("date").map(|d| format!(", date: {d}"));
        out.push((
            0,
            format!("front matter: status: {status}{}", date.unwrap_or_default()),
        ));
    }
    let is_note = |i: usize| captures(&NOTE, lines[i]).is_some();
    let sections = (body..lines.len()).find(|i| level(lines[*i]) == 2);
    let top = sections.unwrap_or(lines.len()).min(body + TOP);
    out.extend(
        (body..top)
            .filter(|i| is_note(*i))
            .map(|i| (i + 1, note(&lines, i))),
    );

    let mut above = 7;
    let mut own = true;
    for start in (0..line.min(lines.len())).rev() {
        let depth = level(lines[start]);
        if depth == 0 || depth >= above {
            continue;
        }
        above = depth;
        // the line's own section whole; of one above, what comes before its first part
        let ends = |i: &usize| {
            let l = level(lines[*i]);
            l > 0 && (!own || l <= depth)
        };
        let end = (start + 1..lines.len()).find(ends).unwrap_or(lines.len());
        for i in start + 1..end {
            let inside = lines[i - 1].trim_start().starts_with('>');
            let long = lines[i].trim().chars().count() > 12;
            if i + 1 != line && !inside && long && is_note(i) {
                out.push((i + 1, note(&lines, i)));
            }
        }
        own = false;
        if depth <= 2 {
            break;
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|(_, said)| seen.insert(said.clone()));
    out.truncate(MOST);
    out
}

/// What the decision records of a place say of one another.
pub(super) struct Records {
    pub grammar: Grammar,
    replaced: HashMap<String, Vec<Supersession>>,
}

impl Records {
    pub fn read(
        grammar: Grammar,
        texts: &Texts<'_>,
        documents: &[String],
    ) -> Result<Self, ProjectError> {
        let records = documents.iter().filter(|p| grammar.number(p).is_some());
        let mut read = Vec::new();
        for path in records {
            read.push((path.as_str(), texts.read(path)?));
        }
        let read: Vec<(&str, &str)> = read.iter().map(|(p, t)| (*p, &**t)).collect();
        let mut replaced: HashMap<String, Vec<Supersession>> = HashMap::new();
        for s in grammar.read(&read) {
            replaced.entry(s.old.clone()).or_default().push(s);
        }
        Ok(Self { grammar, replaced })
    }

    /// The notes a passage stands under and the later records that replace its
    /// own; none when they only say it is in force.
    pub fn notes(&self, texts: &Texts<'_>, side: &Fact) -> Result<Vec<String>, ProjectError> {
        let own = over(&side.text(texts)?, side.first_line);
        let mut out: Vec<String> = own
            .into_iter()
            .map(|(line, said)| match line {
                0 => said,
                line => format!("line {line}: {said}"),
            })
            .collect();
        for s in self.replaced.get(&side.path).into_iter().flatten() {
            let what = if s.scope == "partial" {
                "replaces part of"
            } else {
                "replaces"
            };
            out.push(format!(
                "{}:{} ({what} this record): {}",
                s.path, s.line, s.quote
            ));
        }
        if out.iter().all(|n| captures(&ROUTINE, n).is_some()) {
            out.clear();
        }
        Ok(out)
    }

    /// What a document is, as the model is told: a record with its number,
    /// status and date, or a document.
    pub fn about(&self, path: &str, text: &str) -> String {
        let lines: Vec<&str> = lines(text).take(30).collect();
        let (front, _) = front_matter(&lines);
        let mut out = match self.grammar.number(path) {
            Some(n) => format!("ADR-{n:04}, decision record (ADR)"),
            None => "document".to_owned(),
        };
        for key in ["status", "date"] {
            if let Some(value) = front.get(key).filter(|v| !v.is_empty()) {
                out += &format!(", {key} {value}");
            }
        }
        out
    }

    /// Which passage reflects a later decision than the other, when the text
    /// says so: one is a record, and the other is a later one or cites it in
    /// the passage's own paragraph. Told to the model as a fact.
    pub fn order(&self, texts: &Texts<'_>, pair: &Pair) -> Result<Option<String>, ProjectError> {
        let of = |s: &Fact| self.grammar.number(&s.path);
        let numbers = pair.sides.each_ref().map(of);
        for (here, there) in [(0, 1), (1, 0)] {
            let Some(earlier) = numbers[here] else {
                continue;
            };
            let (this, other) = (["A", "B"][here], ["A", "B"][there]);
            if let Some(later) = numbers[there].filter(|n| *n > earlier) {
                return Ok(Some(format!(
                    "Passage {other} is ADR-{later:04}, a later decision record than passage \
                     {this} (ADR-{earlier:04})."
                )));
            }
            let own = pair.sides[here].path.to_lowercase();
            let side = &pair.sides[there];
            let said = paragraph(&side.text(texts)?, side.first_line, side.last_line);
            let mut cited: Vec<u32> = all(&CITED, &said)
                .filter(|m| {
                    m.get(1)
                        .is_none_or(|c| own.contains(&format!("/{}/", c.as_str())))
                })
                .filter_map(|m| m[2].parse().ok())
                .filter(|n| *n > earlier)
                .collect();
            cited.sort_unstable();
            cited.dedup();
            if !cited.is_empty() {
                let cited: Vec<String> = cited.iter().map(|n| format!("ADR-{n:04}")).collect();
                return Ok(Some(format!(
                    "Passage {other}'s lines cite {}, later than passage {this}'s ADR-{earlier:04}.",
                    cited.join(", ")
                )));
            }
        }
        Ok(None)
    }
}

/// The lines around a statement up to a blank one or a heading.
fn paragraph(text: &str, first: usize, last: usize) -> String {
    let lines: Vec<&str> = lines(text).collect();
    let goes_on = |i: usize| {
        let line = lines[i].trim_start();
        !line.is_empty() && !line.starts_with('#')
    };
    let (mut from, mut to) = (first.clamp(1, lines.len()) - 1, last.min(lines.len()));
    while from > 0 && goes_on(from - 1) {
        from -= 1;
    }
    while to < lines.len() && goes_on(to) {
        to += 1;
    }
    lines[from.min(to)..to].join("\n")
}

/// The first lines of a decision record and its section on the decision.
pub(super) fn decision(text: &str) -> String {
    const HEAD: usize = 12;
    const SECTION: usize = 50;
    let lines: Vec<&str> = lines(text).collect();
    let decides =
        |l: &&str| l.trim_start().starts_with("##") && l.to_lowercase().contains("decision");
    let head = super::numbered(&lines, 1, HEAD);
    let Some(at) = lines.iter().position(decides) else {
        return head;
    };
    let from = (at + 1).max(HEAD + 1);
    let cut = if from > HEAD + 1 { "…\n" } else { "" };
    format!(
        "{head}{cut}{}",
        super::numbered(&lines, from, at + 1 + SECTION)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::judge::pairs::{Why, tests::fact};
    use crate::profile::Profile;
    use crate::project::Repository;

    struct Files(Vec<(&'static str, String)>);

    impl Repository for Files {
        fn revision(&self) -> &'static str {
            "abc"
        }
        fn time(&self) -> &'static str {
            "2026-12-23T09:00:00Z"
        }
        fn files(&self) -> Vec<String> {
            self.0.iter().map(|(p, _)| (*p).to_owned()).collect()
        }
        fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
            let file = self.0.iter().find(|(p, _)| *p == path);
            let (_, text) = file.ok_or(std::io::ErrorKind::NotFound)?;
            Ok(text.clone().into_bytes())
        }
    }

    fn order(a: (&'static str, &str), b: (&'static str, &str)) -> Option<String> {
        let files = Files(vec![(a.0, a.1.to_owned()), (b.0, b.1.to_owned())]);
        let texts = Texts::of(&files);
        let grammar = Grammar::new(&Profile::resolve(None, None, None).0.records).unwrap();
        let records = Records::read(grammar, &texts, &files.files()).unwrap();
        let sides = [fact(("x", "y", "1"), a.0, 1), fact(("x", "y", "2"), b.0, 1)];
        let pair = Pair {
            why: Why::Values,
            subject: "x".to_owned(),
            aspect: "y".to_owned(),
            sides,
            closeness: 1.0,
        };
        records.order(&texts, &pair).unwrap()
    }

    #[test]
    fn a_later_decision_is_told_by_numbers_and_citations() {
        let (old, new, design) = ("d/adr/0016-a.md", "d/adr/0035-b.md", "d/design/b.md");
        let said = |o: Option<String>| o.unwrap_or_default();
        assert!(said(order((old, ""), (new, ""))).contains("Passage B is ADR-0035"));
        assert!(said(order((new, ""), (old, ""))).contains("Passage A is ADR-0035"));
        assert!(
            said(order((old, ""), (design, "per ADR-0035 it owns it"))).contains("cite ADR-0035")
        );
        assert_eq!(order((old, ""), (design, "see ADR-0012")), None);
        assert_eq!(order((design, "ADR-0035"), ("d/x.md", "ADR-0040")), None);
        let own = "gears/graph-storage/docs/adr/0001-x.md";
        assert_eq!(
            order((own, ""), (design, "a role (graph-analytics ADR-0002)")),
            None
        );
        assert!(order((own, ""), (design, "see graph-storage ADR-0005")).is_some());
    }

    #[test]
    fn a_citation_counts_in_the_statements_own_paragraph() {
        let text =
            "# H\nintro ADR-0040\n\nfirst line,\nper ADR-0035 the PDP\nmaps it\n\nlater ADR-0050";
        assert_eq!(
            paragraph(text, 6, 6),
            "first line,\nper ADR-0035 the PDP\nmaps it"
        );
        assert_eq!(paragraph("", 1, 1), "");
    }

    #[test]
    fn a_passage_stands_under_the_notes_of_its_sections() {
        let text = "---\nstatus: accepted\n---\n# T\n> **Addendum**: retired\n> in part.\n\n## S\nStatus: \
                    specified, not built.\n### Part\nThe limit is 5.\nStatus of others: planned here.\n## Other\n\
                    Status: not this one.\n";
        let found = over(text, 11);
        let said: Vec<(usize, &str)> = found.iter().map(|(n, s)| (*n, s.as_str())).collect();
        assert_eq!(
            said,
            [
                (0, "front matter: status: accepted"),
                (5, "> **Addendum**: retired in part."),
                (12, "Status of others: planned here."),
                (9, "Status: specified, not built."),
            ]
        );
    }

    #[test]
    fn a_record_is_shown_by_its_decision() {
        let filler = "x\n".repeat(20);
        let shown = decision(&format!(
            "# ADR\n{filler}## Decision Outcome\nPer tenant.\n"
        ));
        assert!(shown.starts_with("1| # ADR\n"));
        assert!(
            shown.contains("12| x\n…\n22| ## Decision Outcome\n23| Per tenant.\n"),
            "{shown}"
        );
    }
}
