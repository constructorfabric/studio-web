//! Which decision records replace which, as the records themselves say it:
//!
//! - the old record's front matter: `status: superseded by ADR-0006`, `superseded_by: …`;
//! - a banner in the old record: `> **Superseded by [ADR-0003](./0003-….md)**`;
//! - a field in the new one: `- **Supersedes**: [ADR-0001](./0001-….md)`;
//! - a sentence in the new one: `ADR-0001 is superseded.`, `supersedes ADR-0001`.
//!
//! `supersedes its "…" driver` replaces a part, and `superseded by nothing`
//! replaces none. A number names a record in the same folder; a link names it
//! by its path.

use std::collections::{HashMap, HashSet};

use fancy_regex::{Captures, Regex};

use crate::profile::Records;
use crate::text::{all, beside, captures, first_chars, folder, front_matter, is_fence, lines};

#[derive(Debug)]
pub(crate) struct Grammar {
    folders: Vec<String>,
    file: Regex,
    name: Regex,
    denied: Regex,
    partial: Regex,
    superseded_by: Regex,
    supersedes: Regex,
    banner: Regex,
    is_superseded: Regex,
    /// What marks a decision built, and one that stays open on purpose.
    pub built: Regex,
    pub stays_open: Regex,
    /// A line without one of these states nothing.
    verbs: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Supersession {
    pub old: String,
    /// `None`: it is not said which record replaces it.
    pub new: Option<String>,
    pub scope: &'static str,
    pub how: &'static str,
    /// Where it is said.
    pub path: String,
    pub line: usize,
    pub quote: String,
}

fn any_of(patterns: &[String]) -> String {
    if patterns.is_empty() {
        "(?!x)x".to_owned()
    } else {
        patterns.join("|")
    }
}

impl Grammar {
    pub fn new(r: &Records) -> Result<Self, Box<fancy_regex::Error>> {
        let compile = |p: &str| Regex::new(&format!("(?i:{p})")).map_err(Box::new);
        let words = |list: &[String]| {
            any_of(
                &list
                    .iter()
                    .map(|w| fancy_regex::escape(w).into_owned())
                    .collect::<Vec<_>>(),
            )
        };
        let (prefix, verbs) = (words(&r.prefix), words(&r.replaces));
        // a record's name, with groups for its number and its link
        let name = format!(r"\[?(?:{prefix})[- ]?0*(\d{{1,4}})\]?(?:\(([^)]+)\))?");
        let mut said: Vec<String> = r.replaces.iter().map(|v| v.to_lowercase()).collect();
        said.push("supersed".to_owned());
        Ok(Self {
            folders: r.folders.iter().map(|f| f.to_lowercase()).collect(),
            file: Regex::new(&r.file).map_err(Box::new)?,
            denied: compile(&any_of(&r.denied))?,
            partial: compile(&any_of(&r.partial))?,
            superseded_by: compile(&format!(r"superseded\b[^.\n]{{0,40}}?\bby\s+{name}"))?,
            // "supersedes ADR-0001", "supersedes the v0.1 decision in ADR-0002"
            supersedes: compile(&format!(
                r"(?:\*\*Supersedes\*\*\s*:?\s*|\b(?:{verbs})\b(?:\s+(?!{prefix})[\w.'-]+){{0,5}}?\s+){name}"
            ))?,
            banner: compile(r"^[>*_\s]*(?:status\s*:?\s*[*_]*\s*)?superseded\b")?,
            is_superseded: compile(&format!(
                r"{name}\s+(?:is|was|has been|are)\s+(?:now\s+)?superseded\b(?!\s+by\s+nothing)"
            ))?,
            name: compile(&name)?,
            built: compile(&format!("(?m:{})", any_of(&r.built)))?,
            stays_open: compile(&any_of(&r.stays_open))?,
            verbs: said,
        })
    }

    /// The number of the record at `path`; `None` if no record is there.
    pub fn number(&self, path: &str) -> Option<u32> {
        let in_folder = folder(path)
            .split('/')
            .any(|f| self.folders.contains(&f.to_lowercase()));
        captures(&self.file, path)
            .filter(|_| in_folder)?
            .get(1)?
            .as_str()
            .parse()
            .ok()
    }

    /// The supersessions the records among `documents` (path and text) state,
    /// each once: the first way it is said.
    pub fn read(&self, documents: &[(&str, &str)]) -> Vec<Supersession> {
        let records: Vec<(&str, &str, u32)> = documents
            .iter()
            .filter_map(|(path, text)| Some((*path, *text, self.number(path)?)))
            .collect();
        let numbered: HashMap<(&str, u32), &str> = records
            .iter()
            .map(|(path, _, n)| ((folder(path), *n), *path))
            .collect();
        let named = |m: &Captures<'_, str>, here: &str| -> Option<String> {
            let link = m.get(2).map(|l| l.as_str().split('#').next().unwrap_or(""));
            if let Some(link) = link.filter(|l| l.ends_with(".md")) {
                let target = beside(here, link);
                if self.number(&target).is_some() {
                    return Some(target);
                }
            }
            let number = m.get(1)?.as_str().parse().ok()?;
            numbered
                .get(&(folder(here), number))
                .map(|p| (*p).to_owned())
        };
        let mut out = Vec::new();
        for (path, text, number) in &records {
            self.read_record(path, text, *number, &named, &mut out);
        }
        let mut replaced_by: HashMap<String, String> = HashMap::new();
        for s in out.iter().filter(|s| s.scope == "whole") {
            if let Some(new) = &s.new {
                replaced_by
                    .entry(s.old.clone())
                    .or_insert_with(|| new.clone());
            }
        }
        for s in out
            .iter_mut()
            .filter(|s| s.how == "front-matter" && s.new.is_none())
        {
            s.new = replaced_by.get(&s.old).cloned();
        }
        let mut seen = HashSet::new();
        out.retain(|s| seen.insert((s.old.clone(), s.new.clone(), s.scope)));
        out
    }

    fn read_record(
        &self,
        path: &str,
        text: &str,
        number: u32,
        named: &dyn Fn(&Captures<'_, str>, &str) -> Option<String>,
        out: &mut Vec<Supersession>,
    ) {
        let lines: Vec<&str> = lines(text).collect();
        let (front, body) = front_matter(&lines);
        let status = front.get("status").map_or("", String::as_str);
        let by = front
            .get("superseded_by")
            .map(String::as_str)
            .filter(|b| !b.is_empty());
        if status.to_lowercase().contains("superseded") || by.is_some() {
            let new = captures(&self.name, by.unwrap_or(status)).and_then(|m| named(&m, path));
            let status = (!status.is_empty()).then(|| format!("status: {status}"));
            let by = by.map(|b| format!("superseded_by: {b}"));
            out.push(Supersession {
                old: path.to_owned(),
                new,
                scope: "whole",
                how: "front-matter",
                path: path.to_owned(),
                line: 2,
                quote: status.into_iter().chain(by).collect::<Vec<_>>().join("; "),
            });
        }
        let mut fenced = false;
        for (i, raw) in lines.iter().enumerate().skip(body) {
            if is_fence(raw) {
                fenced = !fenced;
            }
            let (line, low) = (raw.trim(), raw.to_lowercase());
            let silent = !self.verbs.iter().any(|v| low.contains(v.as_str()));
            if fenced || silent || captures(&self.denied, line).is_some() {
                continue;
            }
            let partial = captures(&self.partial, line).is_some();
            let mut say = |old: &str, new: String, scope, how| {
                out.push(Supersession {
                    old: old.to_owned(),
                    new: Some(new),
                    scope,
                    how,
                    path: path.to_owned(),
                    line: i + 1,
                    quote: first_chars(line, 300).to_owned(),
                });
            };
            // The old record speaks of itself as a whole in a line that opens
            // with it. Inside a sentence or a list it retires a part.
            let whole = captures(&self.banner, line).is_some() && !partial;
            for new in all(&self.superseded_by, line).filter_map(|m| named(&m, path)) {
                if new != path {
                    say(path, new, if whole { "whole" } else { "partial" }, "banner");
                }
            }
            let scope = if partial { "partial" } else { "whole" };
            let field = if line.contains("**Supersedes**") {
                "supersedes-field"
            } else {
                "sentence"
            };
            for (regex, how) in [(&self.supersedes, field), (&self.is_superseded, "sentence")] {
                for old in all(regex, line).filter_map(|m| named(&m, path)) {
                    // a record replaces only earlier ones
                    if old != path && self.number(&old).is_some_and(|n| n < number) {
                        say(&old, path.to_owned(), scope, how);
                    }
                }
            }
        }
    }
}
