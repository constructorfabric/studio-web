//! A Markdown document: front matter, headings with their anchors, and links.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::{all, beside, captures, first_chars, is_fence, lines, regex};

/// Characters of a section kept: what is embedded and judged is shorter.
const SECTION_TEXT: usize = 4000;
/// Lines after the front matter in which a `Status: …` line speaks for the document.
const STATUS_WITHIN: usize = 40;

static HEADING: LazyLock<Regex> = LazyLock::new(|| regex(r"^(#{1,6})\s+(.+?)\s*#*\s*$"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(```|~~~)"));
static INLINE_LINK: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"(!?)\[((?:[^\[\]]|\[[^\]]*\])*)\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)"#)
});
static LINK_TARGET: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"^\s{0,3}\[([^\]]+)\]:\s*<?(\S+?)>?(?:\s+"[^"]*")?\s*$"#));
static LINK_BY_NAME: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\[((?:[^\[\]]|\[[^\]]*\])+)\]\[([^\]]*)\]"));
static HTML_ANCHOR: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)<a\s+(?:id|name)="([^"]+)""#));
static CODE_SPAN: LazyLock<Regex> = LazyLock::new(|| regex(r"`[^`]*`"));
static STATUS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)^\s*\**Status\**\s*:\s*\**\s*([A-Za-z][A-Za-z-]*)"));
static LINK_IN_TITLE: LazyLock<Regex> = LazyLock::new(|| regex(r"\[([^\]]*)\]\([^)]*\)"));
static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"<[^>]+>"));
static NOT_IN_ANCHOR: LazyLock<Regex> = LazyLock::new(|| regex(r"[^\p{L}\p{N}\p{M} _-]"));
static FILE_IN_CODE: LazyLock<Regex> = LazyLock::new(|| regex(r"`([^`\s]+\.md)(?:#[^`\s]*)?`"));
static SCHEME: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^[a-z][a-z0-9+.-]*:"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub line: usize,
    pub level: usize,
    pub title: String,
    /// What a link to it writes after `#`.
    pub anchor: String,
    /// The text under it, up to the next heading of any level, on one line.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub line: usize,
    pub image: bool,
    pub text: String,
    /// As written.
    pub target: String,
}

#[derive(Debug, Clone, Default)]
pub struct Document {
    /// Keys in lower case.
    pub front_matter: BTreeMap<String, String>,
    pub headings: Vec<Heading>,
    /// Anchors set in HTML (`<a id="…">`).
    pub anchors: BTreeSet<String>,
    /// Links in the text, then those that name their target (`[text][name]`).
    pub links: Vec<Link>,
    /// The word of a `Status: …` line near the top, in lower case.
    pub status: Option<String>,
}

impl Document {
    #[must_use]
    pub fn read(text: &str) -> Self {
        let lines: Vec<&str> = lines(text).collect();
        let (front_matter, body) = front_matter(&lines);
        let mut doc = Self {
            front_matter,
            ..Self::default()
        };
        let mut targets = HashMap::new();
        let mut by_name = Vec::new();
        let mut same_anchor: HashMap<String, usize> = HashMap::new();
        let mut fenced = false;
        for (i, line) in lines.iter().enumerate().skip(body) {
            let n = i + 1;
            if captures(&FENCE, line).is_some() {
                fenced = !fenced;
                continue;
            }
            if fenced {
                continue;
            }
            if doc.status.is_none() && n <= body + STATUS_WITHIN {
                doc.status = captures(&STATUS, line).map(|m| m[1].to_lowercase());
            }
            doc.anchors
                .extend(all(&HTML_ANCHOR, line).map(|m| m[1].to_owned()));
            if let Some(m) = captures(&HEADING, line) {
                let base = anchor(&m[2]);
                let before = same_anchor.entry(base.clone()).or_default();
                doc.headings.push(Heading {
                    line: n,
                    level: m[1].len(),
                    title: m[2].trim().to_owned(),
                    anchor: if *before == 0 {
                        base
                    } else {
                        format!("{base}-{before}")
                    },
                    text: String::new(),
                });
                *before += 1;
                continue;
            }
            if let Some(m) = captures(&LINK_TARGET, line) {
                targets.insert(m[1].to_lowercase(), m[2].to_owned());
                continue;
            }
            // a link shown as code is no link
            let shown = CODE_SPAN.replace_all(line, |m: &fancy_regex::Captures<'_, str>| {
                " ".repeat(m[0].chars().count())
            });
            doc.links.extend(all(&INLINE_LINK, &shown).map(|m| Link {
                line: n,
                image: !m[1].is_empty(),
                text: m[2].to_owned(),
                target: m[3].to_owned(),
            }));
            by_name.extend(all(&LINK_BY_NAME, &shown).map(|m| {
                let name = if m[2].is_empty() { &m[1] } else { &m[2] };
                (n, m[1].to_owned(), name.to_lowercase())
            }));
        }
        doc.links
            .extend(by_name.into_iter().filter_map(|(line, text, name)| {
                let target = targets.get(&name)?.clone();
                Some(Link {
                    line,
                    image: false,
                    text,
                    target,
                })
            }));
        for k in 0..doc.headings.len() {
            let end = doc
                .headings
                .get(k + 1)
                .map_or(lines.len(), |next| next.line - 1);
            let under = &lines[doc.headings[k].line..end];
            let words: Vec<&str> = under.iter().flat_map(|l| l.split_whitespace()).collect();
            doc.headings[k].text = first_chars(&words.join(" "), SECTION_TEXT).to_owned();
        }
        doc
    }

    /// The heading a line stands under.
    #[must_use]
    pub fn heading_at(&self, line: usize) -> Option<&Heading> {
        self.headings.iter().take_while(|h| h.line <= line).last()
    }
}

/// The Markdown files a document names in code spans (`research-notes.md`)
/// rather than links, each once a line.
#[must_use]
pub fn files_in_code(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut fenced = false;
    for (i, raw) in lines(text).enumerate() {
        if is_fence(raw) {
            fenced = !fenced;
            continue;
        }
        if fenced || !raw.contains('`') {
            continue;
        }
        for m in all(&FILE_IN_CODE, raw) {
            let named = (i + 1, m[1].to_owned());
            if !named.1.contains("://")
                && !out
                    .iter()
                    .rev()
                    .take_while(|o| o.0 == i + 1)
                    .any(|o| *o == named)
            {
                out.push(named);
            }
        }
    }
    out
}

/// The front matter's top-level `key: value` lines, and how many lines it takes.
pub(crate) fn front_matter(lines: &[&str]) -> (BTreeMap<String, String>, usize) {
    let mut out = BTreeMap::new();
    if lines.first().is_none_or(|l| l.trim() != "---") {
        return (out, 0);
    }
    for (i, line) in lines.iter().enumerate().skip(1) {
        if line.trim() == "---" {
            return (out, i + 1);
        }
        if let Some((key, value)) = line.split_once(':')
            && !line.starts_with([' ', '\t'])
        {
            let value = value.trim().trim_matches(['\'', '"']);
            out.insert(key.trim().to_lowercase(), value.to_owned());
        }
    }
    (BTreeMap::new(), 0)
}

/// The anchor GitHub gives a heading, before it numbers equal ones.
#[must_use]
pub fn anchor(title: &str) -> String {
    let text = LINK_IN_TITLE.replace_all(title, "$1");
    let text = TAG.replace_all(&text, "").trim().to_lowercase();
    NOT_IN_ANCHOR.replace_all(&text, "").replace(' ', "-")
}

/// Where a link leads: a repository path (empty for its root) and an anchor.
/// `None` for an address with a scheme (`https:`, `mailto:`).
#[must_use]
pub fn resolve(from: &str, target: &str) -> Option<(String, String)> {
    if captures(&SCHEME, target).is_some() {
        return None;
    }
    let target = percent_decoded(target);
    let (file, anchor) = target.split_once('#').unwrap_or((&target, ""));
    let path = if file.is_empty() {
        from.to_owned()
    } else {
        beside(from, file)
    };
    Some((
        if path == "." { String::new() } else { path },
        anchor.to_owned(),
    ))
}

fn percent_decoded(s: &str) -> String {
    let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let (Some(high), Some(low)) = (hex(b.get(i + 1)), hex(b.get(i + 2)))
        {
            out.extend(u8::try_from(high * 16 + low));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
