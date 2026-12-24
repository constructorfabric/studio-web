//! Which pairs of passages disagree.
//!
//! Each is judged with the lines around both passages, and an answer counts
//! only with the words it rests on. A disagreement gets a second look with the
//! rest of the two documents, and is found only when nothing there settles it.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::facts::{self, Fact, QUOTED, around};
use super::notes::{Records, decision};
use super::pairs::{self, Alike, Pair, SAME, Why};
use super::refute::{Rest, rest};
use super::{JobError, Model, Question, Texts, amended, ask, each, plain, rank, step};
use crate::project::records::Grammar;
use crate::project::{Place, ProjectError, Repository};
use crate::rules::{Check, Finding, Gate, Location, Scope, fingerprint_by_text};
use crate::text::lines;

const VERSION: &str = "contradiction-judge/2";
const SYSTEM: &str = include_str!("prompts/judge.txt");
const LATER_DECISION: &str = include_str!("prompts/later_decision.txt");
/// The rule of an earlier record that a later decision changed.
pub(super) const OUTDATED: &str = "stale.decision-record";

/// What the documents contradict one another in.
#[derive(Debug, Default)]
pub struct Contradictions {
    pub findings: Vec<Finding>,
    /// Pairs that may disagree, and those judged of them.
    pub pairs: usize,
    pub judged: usize,
    /// Pairs without an answer that could be checked, or with one that points
    /// both ways.
    pub undecided: usize,
}

/// What was answered about a pair.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Judged {
    Agree,
    /// The earlier record's text is out of date, and does not say so.
    Outdated {
        why: String,
        by: String,
    },
    Conflict {
        why: String,
        by: String,
    },
    Undecided,
}

/// Judges a place's pairs with its documents.
pub(super) struct Judge<'t, 'r> {
    pub texts: &'t Texts<'r>,
    pub records: Records,
}

#[derive(Deserialize)]
struct Says {
    conflict: bool,
    #[serde(default)]
    quote_a: String,
    #[serde(default)]
    quote_b: String,
    #[serde(default)]
    explanation: String,
    #[serde(default)]
    confidence: String,
    #[serde(default)]
    superseded_by_later_decision: bool,
}

/// The question about a pair, and what it shows of each side.
struct Asked {
    question: Question,
    shown: [String; 2],
    order: bool,
}

impl<'t, 'r> Judge<'t, 'r> {
    pub fn of(
        texts: &'t Texts<'r>,
        documents: &[String],
        check: &Check,
    ) -> Result<Self, ProjectError> {
        let grammar = Grammar::new(&check.profile.records)?;
        let records = Records::read(grammar, texts, documents)?;
        Ok(Self { texts, records })
    }

    fn question(&self, pair: &Pair) -> Result<Asked, ProjectError> {
        let (s, a) = (&pair.subject, &pair.aspect);
        let (reason, rule) = match pair.why {
            Why::Values => (
                format!("two statements about \"{s}\" ({a}) give different values."),
                None,
            ),
            Why::Superseded => (
                format!(
                    "passage A, in force, describes \"{s}\" ({a}) the way passage B says was \
                     replaced."
                ),
                Some(include_str!("prompts/ask_stale_superseded.txt")),
            ),
            Why::TakenAsMade => (
                format!(
                    "passage A says something about \"{s}\" ({a}) that the decision in B settles \
                     differently, or treats as made a decision B only proposes."
                ),
                Some(include_str!("prompts/ask_contradiction_decision.txt")),
            ),
            Why::Citation => (
                format!(
                    "passage A cites the decision record B (\"{s}\") for something its words do \
                     not share with the record's title; check whether B decides what A cites it \
                     for."
                ),
                Some(include_str!("prompts/ask_reference_misattributed.txt")),
            ),
        };
        let order = match pair.why {
            Why::Values => self.records.order(self.texts, pair)?,
            _ => None,
        };
        let mut prompt = format!("The check's reason: {reason}");
        if let Some(order) = &order {
            prompt += &format!("\nDecision order: {order}");
        }
        let mut shown = [String::new(), String::new()];
        for (i, side) in pair.sides.iter().enumerate() {
            let text = side.text(self.texts)?;
            // a cited record is judged by its decision, not by the lines at its title
            shown[i] = if pair.why == Why::Citation && i == 1 {
                decision(&text)
            } else {
                let lines: Vec<&str> = lines(&text).collect();
                around(&lines, side.first_line, side.last_line)
            };
            let about = order
                .as_ref()
                .map(|_| self.records.about(&side.path, &text));
            prompt += &format!(
                "\n\nPassage {}: `{}`{} lines {}-{}, extracted as {} ({}): \"{}\"\nAround it:\n{}",
                ["A", "B"][i],
                side.path,
                about.map(|a| format!(" ({a})")).unwrap_or_default(),
                side.first_line,
                side.last_line,
                side.status.word(),
                side.value,
                side.quote,
                shown[i]
            );
        }
        let system = match (&order, rule) {
            (Some(_), _) => amended(SYSTEM, LATER_DECISION),
            (None, Some(rule)) => amended(SYSTEM, rule),
            (None, None) => SYSTEM.to_owned(),
        };
        Ok(Asked {
            question: Question {
                system,
                prompt,
                max_tokens: 1500,
            },
            shown,
            order: order.is_some(),
        })
    }

    pub async fn judge<M: Model>(&self, m: &M, pair: &Pair) -> Result<Judged, JobError> {
        let asked = self.question(pair)?;
        let shown = asked.shown.each_ref().map(|s| unnumbered(s));
        let check = |a: Says| {
            if a.explanation.trim().is_empty() {
                return Err("it has no `explanation`".to_owned());
            }
            for (name, quote, shown) in [
                ("quote_a", &a.quote_a, &shown[0]),
                ("quote_b", &a.quote_b, &shown[1]),
            ] {
                let quote = plain(quote);
                if quote.chars().count() < QUOTED || !shown.contains(&quote) {
                    return Err(format!("`{name}` is not word for word in its passage"));
                }
            }
            if a.conflict && a.confidence == "low" {
                return Err("a conflict needs more than low confidence".to_owned());
            }
            Ok(a)
        };
        let Some(answer) = ask(m, &asked.question, check).await? else {
            return Ok(Judged::Undecided);
        };
        let (says, by) = (answer.says, format!("llm:{}@{VERSION}", answer.model));
        if !says.conflict {
            // only where the text itself gives the decisions' order
            return Ok(if says.superseded_by_later_decision && asked.order {
                let why = says.explanation;
                Judged::Outdated { why, by }
            } else {
                Judged::Agree
            });
        }
        let quotes = [says.quote_a.as_str(), says.quote_b.as_str()];
        let why = &says.explanation;
        Ok(
            match rest(m, self.texts, &self.records, pair, quotes, why).await? {
                Rest::Settles => Judged::Agree,
                Rest::Unsure => Judged::Undecided,
                Rest::Stands => Judged::Conflict {
                    why: says.explanation,
                    by,
                },
            },
        )
    }

    /// The finding an answer makes, if any.
    pub fn finding(&self, pair: &Pair, judged: &Judged, place: &str) -> Option<Finding> {
        let (rule, message, by) = match judged {
            Judged::Conflict { why, by } => (pair.rule(), why.clone(), by),
            Judged::Outdated { why, by } => (
                OUTDATED,
                format!(
                    "a later decision changed this; the earlier record still states it as \
                     current: {why}"
                ),
                by,
            ),
            Judged::Agree | Judged::Undecided => return None,
        };
        let name = |s: &Fact| {
            let file = s.path.rsplit('/').next().unwrap_or("");
            format!("{file}:{}", s.first_line)
        };
        let [a, b] = &pair.sides;
        let subject = format!(
            "{} / {}: {} vs {}",
            pair.subject,
            pair.aspect,
            name(a),
            name(b)
        );
        let at = pair.sides.iter().map(|s| Location {
            path: s.path.clone(),
            first_line: s.first_line,
            last_line: s.last_line,
            quote: Some(s.quote.clone()),
        });
        let at: Vec<Location> = at.collect();
        let fingerprint = fingerprint_by_text(rule, &at, |path, n| self.texts.line(path, n));
        let place = Some(place.to_owned());
        let mut finding = Finding::new(rule, Gate::Advise, &subject, message, at, place);
        finding.fingerprint = fingerprint;
        finding.model = Some(by.clone());
        Some(finding)
    }
}

/// What the model was shown, as its quotes are compared: without line numbers.
fn unnumbered(shown: &str) -> String {
    let line = |l: &str| match l.split_once("| ") {
        Some((n, text)) if n.chars().all(|c| c.is_ascii_digit()) => text.to_owned(),
        _ => l.to_owned(),
    };
    plain(&shown.lines().map(line).collect::<Vec<_>>().join("\n"))
}

/// Finds the contradictions of a scope's documents. `most`: pairs with two
/// values to judge in each place. `check`: of the same commit.
///
/// # Errors
/// The job was stopped, or a file cannot be read.
pub async fn contradictions<M: Model>(
    m: &M,
    repository: &dyn Repository,
    scope: &Scope,
    check: &Check,
    most: usize,
) -> Result<Contradictions, JobError> {
    let texts = Texts::of(repository);
    let mut out = Contradictions::default();
    let mut found: BTreeMap<String, Finding> = BTreeMap::new();
    for place in scope.places() {
        let documents = texts.documents(&place.documents);
        let judge = Judge::of(&texts, &documents, check)?;
        let pairs = of_place(m, &texts, &place, &judge, check, most, &mut out).await?;
        let (judge, name) = (&judge, &place.name);
        let answers = each(m, "judging", pairs, |pair| async move {
            let judged = judge.judge(m, &pair).await?;
            let finding = judge.finding(&pair, &judged, name);
            Ok::<_, JobError>((judged, finding))
        })
        .await?;
        out.judged += answers.len();
        for (judged, finding) in answers {
            out.undecided += usize::from(judged == Judged::Undecided);
            if let Some(f) = finding.filter(|f| check.registry.enabled(&f.rule)) {
                found.entry(f.fingerprint.clone()).or_insert(f);
            }
        }
    }
    out.findings = found.into_values().collect();
    out.findings
        .sort_by(|a, b| (&a.rule, &a.subject).cmp(&(&b.rule, &b.subject)));
    Ok(out)
}

async fn of_place<M: Model>(
    m: &M,
    texts: &Texts<'_>,
    place: &Place,
    judge: &Judge<'_, '_>,
    check: &Check,
    most: usize,
    out: &mut Contradictions,
) -> Result<Vec<Pair>, JobError> {
    let facts = facts::extract(m, texts, place).await?.facts;
    step(m, "embeddings", 0, 0).await?;
    let vectors = m.vectors(pairs::texts_of(&facts)).await?;
    let alike = Alike::of(&facts, vectors.as_ref(), SAME, |_| true);
    let on = |p: &Pair| check.registry.enabled(p.rule());
    let mut values = alike.values();
    values.retain(on);
    let mut others = alike.superseded();
    others.extend(alike.taken_as_made());
    let documents = texts.documents(&place.documents);
    others.extend(pairs::citations(
        texts,
        &documents,
        &judge.records.grammar,
        |_| true,
    )?);
    others.retain(on);
    out.pairs += values.len() + others.len();
    let mut pairs = rank::likeliest(m, values, most).await?;
    pairs.extend(others);
    Ok(pairs)
}
