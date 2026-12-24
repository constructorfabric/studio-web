//! What a file says, read from its text alone: a document's headings and
//! links ([`document`]), the ids and code markers of the traceability markup
//! ([`ids`]), and the short labels of requirements ([`labels`]).
//!
//! Lines are numbered as git and editors number them, from 1. The Python
//! engine also ended a line at a form feed or a Unicode separator when it read
//! ids, so its numbers could drift from the headings' in such a file.

pub mod document;
pub mod ids;
pub mod labels;

use fancy_regex::{Captures, Regex};

pub(crate) use document::front_matter;

pub(crate) fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l))
}

/// One of the engine's own patterns.
pub(crate) fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("`{pattern}`: {e}"))
}

/// The match in a line. A pattern that gives up on a line has none in it.
pub(crate) fn captures<'t>(regex: &Regex, line: &'t str) -> Option<Captures<'t, str>> {
    regex.captures(line).ok().flatten()
}

pub(crate) fn all<'r, 't>(
    regex: &'r Regex,
    line: &'t str,
) -> impl Iterator<Item = Captures<'t, str>> + use<'r, 't> {
    regex.captures_iter(line).map_while(Result::ok)
}

pub(crate) fn group<'t>(m: &Captures<'t, str>, name: &str) -> Option<&'t str> {
    m.name(name).map(|g| g.as_str())
}

pub(crate) fn first_chars(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

/// `path` without `.`, `..` and repeated slashes, as `posixpath.normpath` gives it.
fn normal(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// A path written in the document at `from`, as a repository path. One that
/// opens with `/` starts at the repository's root.
pub(crate) fn beside(from: &str, path: &str) -> String {
    if path.starts_with('/') {
        return normal(path);
    }
    normal(&format!("{}/{path}", folder(from)))
}

/// The folder a path is in; empty at the root.
pub(crate) fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// Names in a message: `['a', 'b']`.
pub(crate) fn listed<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let quoted: Vec<String> = names.into_iter().map(|n| format!("'{n}'")).collect();
    format!("[{}]", quoted.join(", "))
}

pub(crate) fn is_fence(line: &str) -> bool {
    line.trim_start().starts_with("```")
}
