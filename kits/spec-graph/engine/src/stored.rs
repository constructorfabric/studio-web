//! The findings in the graph, and the figures of a project's specifications.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use crate::graph::{Payload, text};
use crate::index::SEEDS;
use crate::ontology::{self, ontology};
use crate::rules::{Anchor, Decided, DocumentFindings, Gate, Related, SpecFinding};
use crate::storage::{Direction, Link, Row, Storage, StorageError, Walk};

type Answer<T> = Result<T, StorageError>;

/// A project's findings in the graph, by document.
#[derive(Debug, Clone, Serialize)]
pub struct StoredFindings {
    /// All there are.
    pub count: usize,
    pub shown: usize,
    /// Left out: somebody dismissed them.
    pub dismissed: usize,
    pub documents: Vec<DocumentFindings>,
}

/// At most `limit` findings, the blocking ones first.
///
/// # Errors
/// The storage's.
pub async fn stored_findings<S: Storage>(
    storage: &S,
    decided: &Decided,
    limit: usize,
) -> Answer<StoredFindings> {
    let mut rows = once(storage.nodes(ontology().node("finding")).await?);
    let count = rows.len();
    rows.sort_by_cached_key(|r| (gate(r) == Gate::Advise, r.key.clone()));
    rows.truncate(limit.clamp(1, 500));
    let read = rows.len();
    rows.retain(|r| !decided.dismissed.contains_key(identity(r)));
    let mut cites = cites(storage, &rows).await?;
    let shown = rows.len();
    let found = rows.iter().map(|r| {
        let cites = cites.remove(&r.key).unwrap_or_default();
        shaped(r, &cites)
    });
    Ok(StoredFindings {
        count,
        shown,
        dismissed: read - shown,
        documents: DocumentFindings::group(found),
    })
}

/// A finding once: two runs may both have kept it, and a repository's own
/// label (without a `/`) goes first.
fn once(mut rows: Vec<Row>) -> Vec<Row> {
    rows.sort_by_key(|r| text(&r.payload, "scope").contains('/'));
    let mut seen = HashSet::new();
    rows.retain(|r| seen.insert(identity(r).to_owned()));
    rows
}

/// The fingerprint.
fn identity(finding: &Row) -> &str {
    match text(&finding.payload, "fingerprint") {
        "" => &finding.key,
        found => found,
    }
}

fn gate(finding: &Row) -> Gate {
    match text(&finding.payload, "gate") {
        "block" => Gate::Block,
        _ => Gate::Advise,
    }
}

/// A place a finding rests on.
struct Cite {
    /// Its section's key, or the document's.
    section: String,
    says: Payload,
}

/// The places findings rest on, by the finding's key, by side, then as they
/// stand in the documents: the storage gives them in any order.
async fn cites<S: Storage>(storage: &S, findings: &[Row]) -> Answer<HashMap<String, Vec<Cite>>> {
    let keys: Vec<String> = findings.iter().map(|r| r.key.clone()).collect();
    let mut out: HashMap<String, Vec<Cite>> = HashMap::new();
    for link in links(storage, &keys, &["finding_cites"], Direction::Out).await? {
        let says = storage.edge(&link.key).await?;
        out.entry(link.src).or_default().push(Cite {
            section: link.dst,
            says,
        });
    }
    for places in out.values_mut() {
        places.sort_by_cached_key(|c| {
            let of = |field| text(&c.says, field).to_owned();
            (of("role"), of("path"), anchor(c).line_start)
        });
    }
    Ok(out)
}

/// The edges of some types at some nodes.
async fn links<S: Storage>(
    storage: &S,
    keys: &[String],
    types: &[&str],
    direction: Direction,
) -> Answer<Vec<Link>> {
    let mut out = Vec::new();
    for seeds in keys.chunks(SEEDS) {
        let walk = Walk {
            seeds: seeds.to_vec(),
            depth: 1,
            direction,
            edge_types: types
                .iter()
                .map(|t| ontology().edge(t).to_owned())
                .collect(),
            max_nodes: 1000,
            ..Walk::default()
        };
        out.extend(storage.walk(walk).await?.edges);
    }
    Ok(out)
}

fn shaped(finding: &Row, cites: &[Cite]) -> (Option<String>, SpecFinding) {
    let p = &finding.payload;
    let or = |a: &str, b: &str| if a.is_empty() { b } else { a }.to_owned();
    let mut places = cites.iter().map(|c| Related {
        path: text(&c.says, "path").to_owned(),
        anchor: anchor(c),
    });
    let first = places.next();
    let message = or(text(p, "explanation"), text(p, "subject"));
    let source = or(text(p, "source"), text(p, "tier"));
    let shaped = SpecFinding::stored(
        identity(finding).to_owned(),
        text(p, "rule").to_owned(),
        gate(finding),
        or(text(p, "title"), text(p, "rule")),
        message,
        source,
    );
    let path = first.as_ref().map(|f| f.path.clone());
    let shaped = SpecFinding {
        anchor: first.map(|f| f.anchor).unwrap_or_default(),
        related: places.collect(),
        ..shaped
    };
    (path, shaped)
}

fn anchor(c: &Cite) -> Anchor {
    // `92-95`, `92`
    let mut lines = text(&c.says, "lines")
        .split('-')
        .filter_map(|n| n.trim().parse().ok());
    let first = lines.next();
    let quote = c.says.get("quote").and_then(Value::as_str);
    Anchor {
        section: c.section.split_once('#').map(|(_, a)| a.to_owned()),
        line_start: first,
        line_end: lines.next_back().or(first),
        quote: quote.map(str::to_owned),
    }
}

/// Figures over a project's graph.
#[derive(Debug, Clone, Serialize)]
pub struct Metrics {
    /// Whose findings are counted.
    pub repo: String,
    /// The places that have findings.
    pub gears: BTreeSet<String>,
    pub findings: FindingFigures,
    pub requirements_p1: RequirementFigures,
    pub conflicting_pairs: PairFigures,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct FindingFigures {
    pub total: usize,
    pub block: usize,
    pub advise: usize,
    /// Those a person checked by reading.
    pub checked_by_reading: usize,
    /// By `<rule> (<gate>)`.
    pub by_rule: BTreeMap<String, usize>,
}

/// Functional and other requirements of the first priority.
#[derive(Debug, Clone, Serialize)]
pub struct RequirementFigures {
    pub count: usize,
    pub realized_in_markup: usize,
    /// Those a model found realized among them.
    pub realized_with_judge: usize,
    pub share_in_markup: Option<f64>,
    pub share_with_judge: Option<f64>,
    pub build_status_by_judge: BTreeMap<String, usize>,
}

/// Findings of two passages that say different things.
#[derive(Debug, Clone, Serialize)]
pub struct PairFigures {
    pub pairs: usize,
    pub same_document: usize,
    /// No link leads from either passage to the other: a reader of one does
    /// not learn of the other.
    pub passages_not_linked: usize,
}

/// `project`: the first part of the labels its findings are kept under
/// (`<project>/rules`).
///
/// # Errors
/// The storage's.
pub async fn metrics<S: Storage>(storage: &S, project: &str) -> Answer<Metrics> {
    let mut findings = storage.nodes(ontology().node("finding")).await?;
    findings.retain(|r| {
        let label = text(&r.payload, "scope").strip_prefix("findings:");
        let rest = label.and_then(|l| l.strip_prefix(project));
        rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    });
    let findings = once(findings);
    let gears: BTreeSet<String> = findings
        .iter()
        .map(|r| text(&r.payload, "gear").to_owned())
        .filter(|g| !g.is_empty())
        .collect();
    let mut figures = FindingFigures::default();
    for f in &findings {
        let (gate, name) = match gate(f) {
            Gate::Block => (&mut figures.block, "block"),
            Gate::Advise => (&mut figures.advise, "advise"),
        };
        *gate += 1;
        figures.total += 1;
        let reading = text(&f.payload, "source").contains("manual check");
        figures.checked_by_reading += usize::from(reading);
        let rule = format!("{} ({name})", text(&f.payload, "rule"));
        *figures.by_rule.entry(rule).or_default() += 1;
    }
    Ok(Metrics {
        repo: project.to_owned(),
        requirements_p1: requirements(storage, &gears).await?,
        conflicting_pairs: pairs(storage, findings).await?,
        findings: figures,
        gears,
    })
}

async fn requirements<S: Storage>(
    storage: &S,
    gears: &BTreeSet<String>,
) -> Answer<RequirementFigures> {
    let mut rows = storage.nodes(ontology().node("requirement")).await?;
    rows.retain(|r| {
        let p = &r.payload;
        gears.contains(text(p, "gear"))
            && ["fr", "nfr"].contains(&text(p, "kind"))
            && text(p, "priority") == "p1"
    });
    let keys: Vec<String> = rows.into_iter().map(|r| r.key).collect();
    let asked: HashSet<&str> = keys.iter().map(String::as_str).collect();
    let types = ["realizes", "addresses", "judged_realizes", "judged_built"];
    let (mut markup, mut judged) = (HashSet::new(), HashSet::new());
    let mut built: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen = HashSet::new();
    for link in links(storage, &keys, &types, Direction::Either).await? {
        if !seen.insert(link.key.clone()) {
            continue;
        }
        let requirement = asked.contains(link.dst.as_str());
        match ontology::name(&link.type_id) {
            "judged_realizes" if requirement => {
                if text(&storage.edge(&link.key).await?, "realized") == "yes" {
                    judged.insert(link.dst);
                }
            }
            "judged_built" if asked.contains(link.src.as_str()) => {
                let says = storage.edge(&link.key).await?;
                *built.entry(text(&says, "built").to_owned()).or_default() += 1;
            }
            "realizes" | "addresses" if requirement => {
                markup.insert(link.dst);
            }
            _ => {}
        }
    }
    let count = keys.len();
    let either = markup.union(&judged).count();
    Ok(RequirementFigures {
        count,
        realized_in_markup: markup.len(),
        realized_with_judge: either,
        share_in_markup: share(markup.len(), count),
        share_with_judge: share(either, count),
        build_status_by_judge: built,
    })
}

/// To two digits.
fn share(part: usize, of: usize) -> Option<f64> {
    #[expect(clippy::cast_precision_loss, reason = "counts of requirements")]
    let share = (of > 0).then(|| part as f64 / of as f64)?;
    format!("{share:.2}").parse().ok()
}

async fn pairs<S: Storage>(storage: &S, mut findings: Vec<Row>) -> Answer<PairFigures> {
    findings.retain(|r| {
        let rule = text(&r.payload, "rule");
        rule.starts_with("contradiction.") || rule.starts_with("stale.superseded")
    });
    let mut cites = cites(storage, &findings).await?;
    cites.retain(|_, c| c.len() >= 2);
    let sections: BTreeSet<String> = cites
        .values()
        .flatten()
        .map(|c| c.section.clone())
        .collect();
    let sections: Vec<String> = sections.into_iter().collect();
    let linked: HashSet<(String, String)> =
        links(storage, &sections, &["links_to"], Direction::Out)
            .await?
            .into_iter()
            .map(|l| (l.src, l.dst))
            .collect();
    let mut out = PairFigures {
        pairs: cites.len(),
        same_document: 0,
        passages_not_linked: 0,
    };
    for c in cites.values() {
        let path = |c: &Cite| text(&c.says, "path").to_owned();
        let leads = |a: &Cite, b: &Cite| {
            let to = |end: String| linked.contains(&(a.section.clone(), end));
            to(b.section.clone()) || to(format!("doc:{}", path(b)))
        };
        let (a, b) = (&c[0], &c[1]);
        let near = a.section == b.section || leads(a, b) || leads(b, a);
        out.same_document += usize::from(path(a) == path(b));
        out.passages_not_linked += usize::from(!near);
    }
    Ok(out)
}
