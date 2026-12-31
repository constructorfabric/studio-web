//! A second look at a disagreement: does the rest of the two documents
//! reconcile it? The first look saw the lines around each passage. Here the
//! engine finds the other lines on the same thing, and the notes the passages
//! stand under, and the model is asked to find in them what settles it.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::sync::LazyLock;

use fancy_regex::Regex;
use serde::Deserialize;

use super::facts::{AROUND, QUOTED};
use super::notes::Records;
use super::pairs::Pair;
use super::{Model, Question, Texts, ask, plain};
use crate::project::ProjectError;
use crate::text::{all, captures, first_chars, lines, regex};

const SYSTEM: &str = include_str!("prompts/refute.txt");
const MOST: usize = 24;
const COMMON: [&str; 24] = [
    "the",
    "and",
    "for",
    "with",
    "from",
    "that",
    "this",
    "into",
    "when",
    "each",
    "are",
    "its",
    "per",
    "via",
    "value",
    "values",
    "behavior",
    "behaviour",
    "rule",
    "allowed",
    "choice",
    "option",
    "status",
    "than",
];
/// Words of a line that may settle it: a status, an exception, a deviation.
static SETTLES: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)not built|deferred|specified|target|deviation|except|unless|only when|history|superseded|retired|planned|known limit|status",
    )
});
static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| regex(r"`([^`]{3,60})`"));

/// What the rest of the documents makes of a disagreement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Rest {
    Settles,
    /// It points both ways, or no answer could be checked.
    Unsure,
    /// It stands.
    Stands,
}

/// Another line on the same thing.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mention {
    path: String,
    line: usize,
    text: String,
}

impl Mention {
    fn shown(&self) -> String {
        format!("`{}`:{}| {}", self.path, self.line, self.text)
    }
}

/// The words of the thing and the identifiers in the quotes.
fn terms(pair: &Pair, quotes: [&str; 2]) -> BTreeSet<String> {
    let name = format!("{} {}", pair.subject, pair.aspect).to_lowercase();
    let words = name
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| w.chars().count() >= 4 && !COMMON.contains(w))
        .map(str::to_owned);
    let named = quotes
        .into_iter()
        .flat_map(|q| all(&IDENTIFIER, q).map(|m| m[1].to_lowercase()));
    words.chain(named).collect()
}

/// The lines of both documents outside what the first look saw, the likeliest
/// to settle it first.
fn mentions(
    pair: &Pair,
    texts: &Texts<'_>,
    quotes: [&str; 2],
) -> Result<Vec<Mention>, ProjectError> {
    let terms = terms(pair, quotes);
    let is_word = |t: &&String| t.chars().all(char::is_alphanumeric);
    let (words, names): (Vec<&String>, Vec<&String>) = terms.iter().partition(is_word);
    let exact: Vec<&String> = names.iter().copied().filter(|n| n.contains('_')).collect();
    let mut found: Vec<(Reverse<usize>, Mention)> = Vec::new();
    let seen = |path: &str, line: usize| {
        pair.sides.iter().any(|s| {
            let from = s.first_line.saturating_sub(AROUND);
            s.path == path && (from..=s.last_line + AROUND).contains(&line)
        })
    };
    let paths: BTreeSet<&str> = pair.sides.iter().map(|s| s.path.as_str()).collect();
    for path in paths {
        for (i, line) in lines(&texts.read(path)?).enumerate() {
            let text = line.trim();
            if seen(path, i + 1) || text.chars().count() < 20 {
                continue;
            }
            let low = line.to_lowercase();
            let count = |terms: &[&String]| terms.iter().filter(|t| low.contains(**t)).count();
            // a name with an underscore is the likeliest to be the very thing
            let of_names = count(&names) + count(&exact);
            let of_words = count(&words);
            if of_words >= 2 || of_names > 0 {
                let settles = usize::from(captures(&SETTLES, line).is_some());
                let score = of_words + 3 * of_names + 2 * settles;
                let mention = Mention {
                    path: path.to_owned(),
                    line: i + 1,
                    text: first_chars(text, 400).to_owned(),
                };
                found.push((Reverse(score), mention));
            }
        }
    }
    // equals stay as they stand in the documents
    found.sort_by_key(|(score, _)| *score);
    Ok(found.into_iter().take(MOST).map(|(_, m)| m).collect())
}

#[derive(Deserialize)]
struct Says {
    reconciled: String,
    #[serde(default)]
    quote: String,
}

/// The question about a disagreement.
fn question(
    pair: &Pair,
    texts: &Texts<'_>,
    records: &Records,
    quotes: [&str; 2],
    why: &str,
) -> Result<Question, ProjectError> {
    let found = mentions(pair, texts, quotes)?;
    let mut prompt = format!(
        "Claimed conflict about \"{}\" ({}).\nThe judge: {why}\n",
        pair.subject, pair.aspect
    );
    for (name, (side, quote)) in ["A", "B"].iter().zip(pair.sides.iter().zip(quotes)) {
        prompt += &format!(
            "\nPassage {name}: `{}` lines {}-{}: \"{quote}\"",
            side.path, side.first_line, side.last_line
        );
        for note in records.notes(texts, side)? {
            prompt += &format!("\n- status note: {note}");
        }
        prompt.push('\n');
    }
    let shown: Vec<String> = found.iter().map(Mention::shown).collect();
    let shown = if shown.is_empty() {
        "(none)".to_owned()
    } else {
        shown.join("\n")
    };
    prompt += &format!("\nOther lines of these documents that mention the same thing:\n{shown}");
    Ok(Question {
        system: SYSTEM.to_owned(),
        prompt,
        max_tokens: 1200,
    })
}

pub(super) async fn rest<M: Model>(
    m: &M,
    texts: &Texts<'_>,
    records: &Records,
    pair: &Pair,
    quotes: [&str; 2],
    why: &str,
) -> Result<Rest, super::JobError> {
    let question = question(pair, texts, records, quotes, why)?;
    let shown = plain(&question.prompt);
    let check = |a: Says| match a.reconciled.trim().to_lowercase().as_str() {
        "yes" => {
            let quote = plain(&a.quote);
            if quote.chars().count() < QUOTED || !shown.contains(&quote) {
                return Err("`quote` is not word for word one of the lines shown".to_owned());
            }
            Ok(Rest::Settles)
        }
        "no" => Ok(Rest::Stands),
        "unsure" => Ok(Rest::Unsure),
        other => Err(format!("`reconciled` is \"{other}\"")),
    };
    let answer = ask(m, &question, check).await?;
    Ok(answer.map_or(Rest::Unsure, |a| a.says))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::judge::pairs::{Why, tests::fact};
    use crate::project::Repository;

    struct One(String);

    impl Repository for One {
        fn revision(&self) -> &'static str {
            "abc"
        }
        fn time(&self) -> &'static str {
            ""
        }
        fn files(&self) -> Vec<String> {
            vec!["D.md".to_owned()]
        }
        fn read(&self, _: &str) -> std::io::Result<Vec<u8>> {
            Ok(self.0.clone().into_bytes())
        }
    }

    #[test]
    fn other_lines_come_with_identifiers_and_status_notes_first() {
        let mut lines = vec!["intro"; 100];
        lines[9] = "Idempotency record retention is a configurable window.";
        lines[69] =
            "**Status: specified, not built.** No idempotency_retention_days cleanup runs yet.";
        lines[79] =
            "The record of an idempotency key and its retention are discussed in a long line.";
        lines[89] = "Unrelated text about embeddings and search arms only.";
        let one = One(lines.join("\n"));
        let pair = Pair {
            why: Why::Values,
            subject: "idempotency record".to_owned(),
            aspect: "retention".to_owned(),
            sides: [
                fact(("a", "b", "c"), "D.md", 10),
                fact(("a", "b", "c"), "D.md", 12),
            ],
            closeness: 1.0,
        };
        let quotes = ["", "`idempotency_retention_days`"];
        let found = mentions(&pair, &Texts::of(&one), quotes).unwrap();
        let at: Vec<usize> = found.iter().map(|m| m.line).collect();
        assert_eq!(at, [70, 80]);
    }
}
