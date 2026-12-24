//! The changed side of a contradiction rewritten to agree with the other,
//! offered as a suggestion. The change may be the one meant: a person decides.

use std::collections::HashSet;

use serde::Deserialize;

use super::review::Touched;
use super::{JobError, Model, Question, Texts, ask};
use crate::rules::{Finding, Replacement};
use crate::text::lines;

const SYSTEM: &str = include_str!("prompts/suggest.txt");
/// Lines a suggestion may replace.
const LONGEST: usize = 4;
/// The share of the words it keeps, in percent.
const KEPT: usize = 60;

#[derive(Deserialize)]
struct Says {
    replacement: String,
}

pub(super) async fn suggest<M: Model>(
    m: &M,
    f: &Finding,
    texts: &Texts<'_>,
    touched: &Touched<'_>,
) -> Result<Option<Replacement>, JobError> {
    if !f.rule.starts_with("contradiction.") && !f.rule.starts_with("stale.") {
        return Ok(None);
    }
    let changed = |l: &&crate::rules::Location| touched.lines(&l.path, l.first_line, l.last_line);
    let Some(here) = f.locations.iter().find(changed) else {
        return Ok(None);
    };
    let Some(other) = f.locations.iter().find(|l| *l != here) else {
        return Ok(None);
    };
    let count = here.last_line - here.first_line + 1;
    if count > LONGEST {
        return Ok(None);
    }
    let held = |path: &str, first: usize, last: usize| {
        let text = texts.read(path)?;
        let held = lines(&text).take(last).skip(first.max(1) - 1);
        Ok::<_, JobError>(held.collect::<Vec<_>>().join("\n"))
    };
    let a = held(&here.path, here.first_line, here.last_line)?;
    let b = held(&other.path, other.first_line - 1, other.last_line + 1)?;
    let question = Question {
        system: SYSTEM.to_owned(),
        prompt: format!(
            "Why they conflict: {}\n\nPassage A (`{}` lines {}-{}):\n{a}\n\nPassage B (`{}`):\n{b}",
            f.message, here.path, here.first_line, here.last_line, other.path
        ),
        max_tokens: 2000,
    };
    let answer = ask(m, &question, |s: Says| Ok(s.replacement)).await?;
    let text = answer.map(|a| a.says.trim_end_matches('\n').to_owned());
    Ok(text
        .filter(|t| is_small_fix(&a, t))
        .map(|text| Replacement {
            path: here.path.clone(),
            first_line: here.first_line,
            last_line: here.last_line,
            text,
        }))
}

/// The value rewritten, not the passage.
fn is_small_fix(was: &str, now: &str) -> bool {
    let words = |t: &str| {
        let low = t.to_lowercase();
        let words = low
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty());
        words.map(str::to_owned).collect::<HashSet<_>>()
    };
    let (before, after) = (words(was), words(now));
    let kept = before.intersection(&after).count();
    let count = |t: &str| t.split('\n').count();
    was.trim() != now.trim()
        && !before.is_empty()
        && kept * 100 >= before.len() * KEPT
        && count(now) <= count(was) + 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suggestion_changes_the_value_and_not_the_passage() {
        let was = "The page size is at most 200 items.";
        assert!(is_small_fix(was, "The page size is at most 500 items."));
        assert!(!is_small_fix(was, was));
        assert!(!is_small_fix(was, "Clients ask for pages of any size."));
        assert!(!is_small_fix(was, &format!("{was} 500\n\n\n\n")));
    }
}
