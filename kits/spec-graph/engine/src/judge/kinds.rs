//! The rules a repository writes with a question of its own, on what a change
//! touches:
//!
//! - `pair-judge`: of two paragraphs close in meaning;
//! - `node-judge`: of each node of a type;
//! - `coverage` with a `question`: of each place the rule's own test finds.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex;
use serde::Deserialize;
use serde_json::Value;

use super::pairs::closeness;
use super::review::Touched;
use super::{JobError, Model, Question, Stop, Texts, ask, each, plain, words};
use crate::graph::{number, text};
use crate::project::ProjectError;
use crate::rules::data::{finding, matches, seen};
use crate::rules::{Finding, Ground, Location, Rule, fingerprint_by_text};
use crate::text::{captures, first_chars, lines, regex};

const SYSTEM: &str = include_str!("prompts/question.txt");
static ITEM: LazyLock<Regex> = LazyLock::new(|| regex(r"^([-*+]|\d+[.)]) "));

/// Lines shown of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Passage {
    path: String,
    first_line: usize,
    last_line: usize,
    text: String,
}

/// A rule's selector.
struct Selector<'r>(&'r Rule);

impl<'r> Selector<'r> {
    fn part(&self, name: &str) -> Option<&'r Value> {
        self.0.get("selector")?.get(name).filter(|v| !v.is_null())
    }

    fn number(&self, name: &str, otherwise: usize) -> usize {
        let n = self.part(name).and_then(Value::as_u64);
        n.and_then(|n| usize::try_from(n).ok()).unwrap_or(otherwise)
    }

    #[expect(clippy::cast_possible_truncation, reason = "a cosine to two places")]
    fn share(&self, name: &str) -> Option<f32> {
        self.part(name).and_then(Value::as_f64).map(|n| n as f32)
    }
}

/// The paragraphs and list items of a document; headings, tables, code and
/// front matter are none.
fn paragraphs(path: &str, text: &str, least: usize) -> Vec<Passage> {
    let (mut out, mut held, mut first) = (Vec::new(), Vec::<&str>::new(), 0);
    let mut end = |held: &mut Vec<&str>, first: usize, last: usize| {
        let text = words(&held.join(" "));
        held.clear();
        if text.split(' ').filter(|w| !w.is_empty()).count() >= least {
            out.push(Passage {
                path: path.to_owned(),
                first_line: first,
                last_line: last,
                text,
            });
        }
    };
    let mut front = lines(text).next().is_some_and(|l| l.trim() == "---");
    let (mut fenced, mut count) = (false, 0);
    for (i, line) in lines(text).enumerate() {
        count = i + 1;
        let line = line.trim();
        if front {
            front = i == 0 || line != "---";
            continue;
        }
        let fence = line.starts_with("```") || line.starts_with("~~~");
        fenced ^= fence;
        let no_prose = line.is_empty() || line.starts_with(['#', '|']) || line.starts_with("<!--");
        if fence || fenced || no_prose {
            end(&mut held, first, i);
            continue;
        }
        if captures(&ITEM, line).is_some() {
            end(&mut held, first, i);
        }
        if held.is_empty() {
            first = i + 1;
        }
        held.push(line);
    }
    end(&mut held, first, count);
    out
}

#[derive(Deserialize)]
struct Says {
    answer: String,
    #[serde(default)]
    reason: String,
}

/// Asks a rule's question of some passages; the reason of a yes, and the model.
async fn asked<M: Model>(
    m: &M,
    question: &str,
    passages: &[Passage],
) -> Result<Option<(String, String)>, Stop> {
    let shown: Vec<String> = passages
        .iter()
        .zip('A'..='Z')
        .map(|(p, name)| {
            format!(
                "Passage {name} (`{}` lines {}-{}):\n{}",
                p.path, p.first_line, p.last_line, p.text
            )
        })
        .collect();
    let question = Question {
        system: SYSTEM.to_owned(),
        prompt: format!("Question: {question}\n\n{}", shown.join("\n\n")),
        max_tokens: 1500,
    };
    let check = |a: Says| match a.answer.trim().to_lowercase().as_str() {
        "yes" => Ok(Some(a.reason)),
        "no" => Ok(None),
        other => Err(format!("`answer` is \"{other}\"")),
    };
    let answer = ask(m, &question, check).await?;
    Ok(answer.and_then(|a| Some((a.says?, a.model))))
}

fn by_model(mut f: Finding, model: &str) -> Finding {
    f.model = Some(format!("llm:{model}@{}", f.rule));
    f
}

/// What a rule is run on.
pub(super) struct Place<'t, 'r> {
    pub name: &'t str,
    pub documents: &'t [String],
    pub texts: &'t Texts<'r>,
    pub base: &'t Texts<'r>,
    pub touched: &'t Touched<'t>,
}

/// Pairs of paragraphs, one of them changed, that are close in meaning.
pub(super) async fn pair_judge<M: Model>(
    m: &M,
    rule: &Rule,
    at: &Place<'_, '_>,
) -> Result<Vec<Finding>, JobError> {
    let of = Selector(rule);
    let least = of.number("min_words", 15);
    let across = of.part("cross_document").and_then(Value::as_bool) != Some(false);
    // a change pairs its own passages alone, so that looser pairs cost little
    let near = of
        .share("min_cosine_change")
        .or_else(|| of.share("min_cosine"));
    let near = near.unwrap_or(0.93);
    let mut units = Vec::new();
    for path in at.documents {
        units.extend(paragraphs(path, &at.texts.read(path)?, least));
    }
    let changed: Vec<bool> = units
        .iter()
        .map(|u| at.touched.lines(&u.path, u.first_line, u.last_line))
        .collect();
    if !changed.contains(&true) {
        return Ok(Vec::new());
    }
    let mut before = HashSet::new();
    for path in at.documents {
        let was = paragraphs(path, &at.base.read(path)?, least);
        before.extend(was.into_iter().map(|u| (u.path, plain(&u.text))));
    }
    let as_before = |u: &Passage| before.contains(&(u.path.clone(), plain(&u.text)));
    let Some(vectors) = m
        .vectors(units.iter().map(|u| u.text.clone()).collect())
        .await?
    else {
        return Ok(Vec::new());
    };
    let vector = |u: &Passage| vectors.get(&u.text).map_or(&[][..], Vec::as_slice);
    let mut pairs = Vec::new();
    for (i, a) in units.iter().enumerate().filter(|(i, _)| changed[*i]) {
        for (j, b) in units.iter().enumerate() {
            let twice = changed[j] && j <= i;
            if i == j || twice || across && a.path == b.path || as_before(a) && as_before(b) {
                continue;
            }
            let c = closeness(vector(a), vector(b));
            if c >= near {
                let (a, b) = if i < j { (a, b) } else { (b, a) };
                pairs.push((c, a.clone(), b.clone()));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    pairs.truncate(of.number("max_pairs", 30));
    let question = text(rule, "question");
    let found = each(m, "rules", pairs, |(c, a, b)| async move {
        let sides = [a, b];
        let Some((why, model)) = asked(m, question, &sides).await? else {
            return Ok::<_, JobError>(None);
        };
        let [a, b] = &sides;
        let subject = format!("{}:{} ~ {}:{}", a.path, a.first_line, b.path, b.first_line);
        let places = sides.iter().map(|p| Location {
            path: p.path.clone(),
            first_line: p.first_line,
            last_line: p.last_line,
            quote: Some(first_chars(&p.text, 300).to_owned()),
        });
        let message = format!("{why} (cosine {c:.2})");
        let mut f = finding(rule, at.name, &subject, message, places.collect());
        f.fingerprint = fingerprint_by_text(&f.rule, &f.locations, |p, n| at.texts.line(p, n));
        Ok(Some(by_model(f, &model)))
    })
    .await?;
    Ok(found.into_iter().flatten().collect())
}

/// The nodes of a type that a change touches; each runs to the next one.
pub(super) async fn node_judge<M: Model>(
    m: &M,
    rule: &Rule,
    at: &Place<'_, '_>,
    g: &Ground<'_>,
) -> Result<Vec<Finding>, JobError> {
    let of = Selector(rule);
    let kind = of.part("node").and_then(Value::as_str).unwrap_or("");
    let mut starts: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (_, n) in g.nodes(kind) {
        let line = number(&n.payload, "line");
        starts
            .entry(text(&n.payload, "path"))
            .or_default()
            .extend(line);
    }
    let mut asks = Vec::new();
    for (key, n) in g.nodes(kind) {
        let p = &n.payload;
        let path = text(p, "path");
        let Some(line) = number(p, "line").filter(|_| at.documents.iter().any(|d| d == path))
        else {
            continue;
        };
        let next = starts[path].iter().filter(|s| **s > line).min();
        let last_line = next.map_or(line + 15, |n| n - 1);
        if !at.touched.lines(path, line, last_line)
            || !matches(&seen(g, key, None), of.part("where"))
        {
            continue;
        }
        let says = [text(p, "text"), text(p, "quote")];
        let says = says.into_iter().find(|s| !s.is_empty()).unwrap_or("");
        let passage = Passage {
            path: path.to_owned(),
            first_line: line,
            last_line,
            text: format!("{}\n{says}", n.name.as_deref().unwrap_or(key)),
        };
        let quote = Some(text(p, "quote").to_owned()).filter(|q| !q.is_empty());
        asks.push((key, passage, quote));
    }
    asks.truncate(of.number("max_nodes", 30));
    let question = text(rule, "question");
    let found = each(m, "rules", asks, |(key, passage, quote)| async move {
        let passages = [passage];
        let answer = asked(m, question, &passages).await?;
        let [p] = passages;
        Ok::<_, JobError>(answer.map(|(why, model)| {
            let place = Location {
                path: p.path,
                first_line: p.first_line,
                last_line: p.first_line,
                quote,
            };
            by_model(finding(rule, at.name, key, why, vec![place]), &model)
        }))
    })
    .await?;
    Ok(found.into_iter().flatten().collect())
}

/// The findings of a rule's own test that its question confirms; all of them
/// for a rule without one.
pub(super) async fn confirmed<M: Model>(
    m: &M,
    rule: &Rule,
    mut found: Vec<Finding>,
    texts: &Texts<'_>,
) -> Result<Vec<Finding>, JobError> {
    let question = text(rule, "question");
    if question.is_empty() {
        return Ok(found);
    }
    found.truncate(Selector(rule).number("max_nodes", 40));
    let mut asks = Vec::new();
    for f in found {
        let passages = f.locations.iter().take(4).map(|l| shown(texts, l));
        let passages: Vec<Passage> = passages.collect::<Result<_, _>>()?;
        let term = f.message.split('`').nth(1).unwrap_or(&f.subject);
        asks.push((question.replace("{term}", term), passages, f));
    }
    let found = each(m, "rules", asks, |(question, passages, mut f)| async move {
        let answer = asked(m, &question, &passages).await?;
        Ok::<_, JobError>(answer.map(|(why, model)| {
            f.message = format!("{} {why}", f.message);
            by_model(f, &model)
        }))
    })
    .await?;
    Ok(found.into_iter().flatten().collect())
}

/// A place with a line on each side.
fn shown(texts: &Texts<'_>, l: &Location) -> Result<Passage, ProjectError> {
    let text = texts.read(&l.path)?;
    let lines: Vec<&str> = lines(&text).collect();
    let first_line = l.first_line.saturating_sub(1).clamp(1, lines.len().max(1));
    let last_line = (l.last_line + 1).clamp(first_line, lines.len().max(first_line));
    let held = lines.get(first_line - 1..last_line.min(lines.len()));
    Ok(Passage {
        path: l.path.clone(),
        first_line,
        last_line,
        text: held.unwrap_or(&[]).join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraphs_and_list_items_are_units() {
        let text = "---\ntitle: not this one\n---\n# A heading of several words\nOne two three\nfour \
                    five.\n- item of four words\n  goes on\n- short\n| a | table | of | cells |\n```\n\
                    code that is no prose\n```\nThe last of them.";
        let found = paragraphs("a.md", text, 4);
        let found: Vec<_> = found
            .iter()
            .map(|p| (p.first_line, p.last_line, p.text.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (5, 6, "One two three four five."),
                (7, 8, "- item of four words goes on"),
                (14, 14, "The last of them."),
            ]
        );
    }
}
