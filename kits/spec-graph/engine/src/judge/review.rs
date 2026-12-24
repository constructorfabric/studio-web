//! What a model finds in a change: contradictions its lines bring, and the
//! answers to the repository's own questions about them. All of it is advice.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::contradictions::{Judge, Judged, OUTDATED};
use super::facts;
use super::kinds::{self, confirmed};
use super::layer::layer;
use super::pairs::{self, Alike, Pair};
use super::suggest::suggest;
use super::{JobError, Model, Texts, each, plain, rank, step};
use crate::graph::{GraphView, text};
use crate::project::{Place, ProjectError, Repository};
use crate::rules::data::coverage;
use crate::rules::{Comparison, Finding, Ground, Rule, Scope, delta};

/// Pairs with two values judged in each place.
const JUDGED: usize = 30;

/// The two versions of a repository a review compares.
#[derive(Clone, Copy)]
pub struct Change<'a> {
    pub base: &'a dyn Repository,
    pub head: &'a dyn Repository,
    pub scope: &'a Scope,
    /// The rules' own comparison of them.
    pub compared: &'a Comparison,
    /// By document, the lines of `head` that are new ([`changed_lines`]).
    pub lines: &'a BTreeMap<String, BTreeSet<usize>>,
}

#[derive(Debug, Default)]
pub struct Reviewed {
    pub findings: Vec<Finding>,
    /// Pairs the change brings, and those judged of them.
    pub pairs: usize,
    pub judged: usize,
    pub undecided: usize,
}

/// The lines a patch adds or rewrites; where it only removes some, the line
/// after them.
#[must_use]
pub fn changed_lines(patch: &str) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    let (mut at, mut removed) = (0, false);
    for line in patch.split('\n') {
        if let Some(hunk) = line.strip_prefix("@@ ") {
            if removed {
                out.insert(at);
            }
            let new = hunk.split_once('+').map_or("", |(_, n)| n);
            let first = new.split([',', ' ']).next().and_then(|n| n.parse().ok());
            (at, removed) = (first.unwrap_or(0), false);
        } else if at > 0 && line.starts_with('-') {
            removed = true;
        } else if at > 0 && line.starts_with(['+', ' ']) {
            if removed || line.starts_with('+') {
                out.insert(at);
            }
            removed = false;
            at += 1;
        }
    }
    if removed {
        out.insert(at);
    }
    out
}

/// What a change touches.
pub(super) struct Touched<'c>(&'c BTreeMap<String, BTreeSet<usize>>);

impl Touched<'_> {
    pub fn lines(&self, path: &str, first: usize, last: usize) -> bool {
        let of = self.0.get(path);
        first <= last && of.is_some_and(|l| l.range(first..=last).next().is_some())
    }

    fn pair(&self, p: &Pair) -> bool {
        let touched = |f: &facts::Fact| self.lines(&f.path, f.first_line, f.last_line);
        p.sides.iter().any(touched)
    }
}

/// Reviews a change with a model.
///
/// # Errors
/// The job was stopped, or a file cannot be read.
pub async fn review<M: Model>(m: &M, change: Change<'_>) -> Result<Reviewed, JobError> {
    let (texts, base) = (Texts::of(change.head), Texts::of(change.base));
    let touched = Touched(change.lines);
    let mut out = Reviewed::default();
    for place in change.scope.places() {
        let documents = texts.documents(&place.documents);
        if !documents.iter().any(|d| change.lines.contains_key(d)) {
            continue;
        }
        let at = kinds::Place {
            name: &place.name,
            documents: &documents,
            texts: &texts,
            base: &base,
            touched: &touched,
        };
        let facts = facts::extract(m, &texts, &place).await?;
        contradicted(m, &change, &at, &facts.facts, &mut out).await?;
        for rule in change.compared.head.registry.asking() {
            let found = by_rule(m, &change, &at, &place, rule, &facts).await?;
            out.findings.extend(found);
        }
    }
    let mut seen = BTreeSet::new();
    out.findings.retain(|f| seen.insert(f.fingerprint.clone()));
    let findings = std::mem::take(&mut out.findings);
    let (texts, touched) = (&texts, &touched);
    out.findings = each(m, "suggestions", findings, |mut f| async move {
        f.suggestion = suggest(m, &f, texts, touched).await?;
        Ok::<_, JobError>(f)
    })
    .await?;
    Ok(out)
}

/// Judges the pairs a change brings: one passage is touched, and the two did
/// not both read so before.
async fn contradicted<M: Model>(
    m: &M,
    change: &Change<'_>,
    at: &kinds::Place<'_, '_>,
    facts: &[facts::Fact],
    out: &mut Reviewed,
) -> Result<(), JobError> {
    let check = &change.compared.head;
    let judge = Judge::of(at.texts, at.documents, check)?;
    step(m, "embeddings", 0, 0).await?;
    let vectors = m.vectors(pairs::texts_of(facts)).await?;
    let one_of = |f: &facts::Fact| at.touched.lines(&f.path, f.first_line, f.last_line);
    let mut before: BTreeMap<String, String> = BTreeMap::new();
    let mut read_so = |f: &facts::Fact| {
        if !before.contains_key(&f.path) {
            before.insert(f.path.clone(), plain(&at.base.read(&f.path)?));
        }
        Ok::<_, ProjectError>(before[&f.path].contains(&plain(&f.quote)))
    };
    let old = facts
        .iter()
        .map(&mut read_so)
        .collect::<Result<Vec<_>, _>>()?;
    let alike = Alike::of(facts, vectors.as_ref(), m.near(), one_of).without(&old);
    let mut others = alike.superseded();
    others.extend(alike.taken_as_made());
    let touched = |p: &Pair| at.touched.pair(p);
    others.extend(pairs::citations(
        at.texts,
        at.documents,
        &judge.records.grammar,
        touched,
    )?);
    let mut new = [alike.values(), others];
    for pairs in &mut new {
        let mut kept = Vec::new();
        for pair in std::mem::take(pairs) {
            let as_before = read_so(&pair.sides[0])? && read_so(&pair.sides[1])?;
            if !as_before && check.registry.enabled(pair.rule()) {
                kept.push(pair);
            }
        }
        *pairs = kept;
    }
    let [values, others] = new;
    out.pairs += values.len() + others.len();
    let mut pairs = rank::likeliest(m, values, JUDGED).await?;
    pairs.extend(others);
    out.judged += pairs.len();
    let judge = &judge;
    let answers = each(m, "judging", pairs, |pair| async move {
        let judged = judge.judge(m, &pair).await?;
        let finding = judge.finding(&pair, &judged, at.name);
        Ok::<_, JobError>((judged, finding))
    })
    .await?;
    for (judged, finding) in answers {
        out.undecided += usize::from(judged == Judged::Undecided);
        // an old record is no fault of the change that decides anew
        out.findings.extend(finding.filter(|f| f.rule != OUTDATED));
    }
    Ok(())
}

/// What one of the rules with a question finds in a change.
async fn by_rule<M: Model>(
    m: &M,
    change: &Change<'_>,
    at: &kinds::Place<'_, '_>,
    place: &Place,
    rule: &Rule,
    facts: &facts::Extracted,
) -> Result<Vec<Finding>, JobError> {
    let head = &change.compared.head;
    let ground = |graph, repository| {
        let names = vec![at.name.to_owned()];
        Ground::new(graph, &head.profile, repository, names)
    };
    let kind = text(rule, "kind");
    match kind {
        "pair-judge" => return kinds::pair_judge(m, rule, at).await,
        "node-judge" => {
            return kinds::node_judge(m, rule, at, &ground(&head.graph, change.head)?).await;
        }
        _ => {}
    }
    let node = rule.get("selector").and_then(|s| s.get("node"));
    let of_facts = matches!(node.and_then(Value::as_str), Some("fact" | "concept"));
    let layers: Option<[GraphView; 2]> = if of_facts {
        let before = facts::extract(m, at.base, place).await?;
        let graph = &change.compared.base;
        Some([
            layer(&before.facts, at.name, graph, change.base, &before.model),
            layer(
                &facts.facts,
                at.name,
                &head.graph,
                change.head,
                &facts.model,
            ),
        ])
    } else {
        None
    };
    let [before, after] = match &layers {
        Some([before, after]) => [before, after],
        None => [&change.compared.base, &head.graph],
    };
    let before = coverage(&ground(before, change.base)?, rule, at.name);
    let after = coverage(&ground(after, change.head)?, rule, at.name);
    let new = delta(&before, &after).0.into_iter().cloned().collect();
    confirmed(m, rule, new, at.texts).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_lines_of_a_patch_are_the_new_ones_and_those_after_a_gap() {
        let patch = "@@ -1,4 +1,4 @@\n one\n-two\n+2\n three\n four\n@@ -10,3 +10,2 @@ ## H\n ten\n-eleven\n \
                     twelve";
        assert_eq!(changed_lines(patch), BTreeSet::from([2, 11]));
        assert_eq!(
            changed_lines("@@ -0,0 +1,2 @@\n+a\n+b"),
            BTreeSet::from([1, 2])
        );
        assert_eq!(changed_lines("@@ -3 +2,0 @@\n-gone"), BTreeSet::from([2]));
        assert!(changed_lines("").is_empty());
    }
}
