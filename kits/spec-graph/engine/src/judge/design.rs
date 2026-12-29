//! What of a design to show a model about one requirement: the lines that name
//! it, and the sections they stand in or name.

use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex;

use crate::text::document::anchor;
use crate::text::{all, captures, first_chars, regex};

/// Characters of a section shown.
pub(super) const SECTION: usize = 3000;

static HEADING: LazyLock<Regex> = LazyLock::new(|| regex(r"^(#{1,6})\s+(.+?)\s*$"));
static NUMBERING: LazyLock<Regex> = LazyLock::new(|| regex(r"^[\d.]+\s+"));
static ANCHOR_LINK: LazyLock<Regex> = LazyLock::new(|| regex(r"\]\(#([^)\s]+)\)"));
/// A heading to the next one of its level or above; lines from 0.
struct Section {
    start: usize,
    end: usize,
    level: usize,
    title: String,
    anchor: String,
}

pub(super) struct Design<'t> {
    lines: Vec<&'t str>,
    sections: Vec<Section>,
}

fn is_row(line: &str) -> bool {
    line.trim_start().starts_with('|')
}

impl<'t> Design<'t> {
    pub fn read(text: &'t str) -> Self {
        let lines: Vec<&str> = crate::text::lines(text).collect();
        let headings: Vec<(usize, usize, String)> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                let m = captures(&HEADING, l)?;
                Some((i, m[1].len(), m[2].to_owned()))
            })
            .collect();
        let section = |(k, (start, level, title)): (usize, &(usize, usize, String))| {
            let after = headings[k + 1..].iter().find(|(_, l, _)| l <= level);
            Section {
                start: *start,
                end: after.map_or(lines.len(), |(i, ..)| *i),
                level: *level,
                title: NUMBERING.replace(title, "").trim().to_lowercase(),
                anchor: anchor(title),
            }
        };
        let sections = headings.iter().enumerate().map(section).collect();
        Self { lines, sections }
    }

    /// A line as it reads in its place: under its heading, and its table's.
    fn line(&self, i: usize) -> Vec<String> {
        let above = |i: usize| self.lines[..i].iter().rev();
        let heading = above(i).find(|l| l.trim_start().starts_with('#'));
        let rows = above(i).take_while(|l| is_row(l)).count();
        let head = (is_row(self.lines[i]) && rows > 0).then(|| self.lines[i - rows]);
        let all = [heading.copied(), head, Some(self.lines[i])];
        all.into_iter()
            .flatten()
            .map(|l| l.trim().to_owned())
            .collect()
    }

    fn text(&self, s: &Section) -> String {
        let lines = self.lines[s.start..s.end].iter().map(|l| l.trim());
        let text = lines
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        first_chars(&text, SECTION).to_owned()
    }

    fn holding(&self, i: usize) -> Option<&Section> {
        let holds = |s: &&Section| s.start <= i && i < s.end && s.level >= 2;
        self.sections.iter().filter(holds).max_by_key(|s| s.start)
    }

    /// The sections a line names: `§ Read Consistency Contract`,
    /// `(Readiness Matrix)`, a link to an anchor.
    fn named(&self, line: &str) -> impl Iterator<Item = &Section> {
        let line = line.to_lowercase();
        let anchors: HashSet<String> = all(&ANCHOR_LINK, &line).map(|m| m[1].to_owned()).collect();
        self.sections.iter().filter(move |s| {
            let t = &s.title;
            let telling = t.chars().count() >= 12 && t.contains(char::is_whitespace);
            let ways = [
                format!("§ {t}"),
                format!("§{t}"),
                format!("({t})"),
                format!("({t},"),
            ];
            anchors.contains(&s.anchor) || telling && ways.iter().any(|w| line.contains(w))
        })
    }

    fn existing(&self, numbers: &[usize]) -> impl Iterator<Item = usize> {
        let known = self.lines.len();
        let from_zero = numbers.iter().filter_map(|n| n.checked_sub(1));
        from_zero.filter(move |i| *i < known)
    }

    /// The lines that name a requirement, each in its place.
    pub fn rows(&self, numbers: &[usize]) -> Vec<String> {
        distinct(self.existing(numbers).flat_map(|i| self.line(i)))
    }

    /// These lines and the sections they stand in and name.
    pub fn around(&self, numbers: &[usize]) -> Vec<String> {
        let mut out = self.rows(numbers);
        let mut used = BTreeSet::new();
        for i in self.existing(numbers) {
            let line = self.lines[i];
            let own = self.holding(i).filter(|_| !is_row(line));
            for s in own.into_iter().chain(self.named(line)) {
                if used.insert(s.start) {
                    out.push(self.text(s));
                }
            }
        }
        distinct(out)
    }
}

pub(super) fn distinct(texts: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let new = texts
        .into_iter()
        .filter(|t| !t.is_empty() && seen.insert(t.clone()));
    new.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_is_shown_that_a_line_links_by_anchor() {
        let text = "# Design\n## NFR allocation\n| Id | How | Where |\n| `x` | Migrations | [Upgrade \
                    Procedure](#upgrade-procedure) |\n## Other\nNothing.\n### Upgrade Procedure\nCopy \
                    the table, then swap it.";
        let shown = Design::read(text).around(&[4]);
        assert_eq!(shown[..2], ["## NFR allocation", "| Id | How | Where |"]);
        assert_eq!(
            shown[3],
            "### Upgrade Procedure\nCopy the table, then swap it."
        );
        assert_eq!(shown.len(), 4);
        // a line the file no longer has is no line
        assert!(Design::read(text).around(&[99]).is_empty());
    }
}
