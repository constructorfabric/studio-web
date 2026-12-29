//! The findings in the graph, and the figures of a project's specifications.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use crate::graph::{Payload, text};
use crate::index::SEEDS;
use crate::ontology::{self, ontology};
use crate::project::Repository;
use crate::rules::{Anchor, Decided, DocumentFindings, Gate, Judgment, Related, SpecFinding};
use crate::storage::{Direction, Link, Row, Storage, StorageError, Walk};
use crate::text::first_chars;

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
    /// The dismissed ones, with why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dismissed_documents: Vec<DocumentFindings>,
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
    let mut cites = cites(storage, &rows).await?;
    let found = rows.iter().map(|r| {
        let cites = cites.remove(&r.key).unwrap_or_default();
        let (path, finding) = shaped(r, gate(r), &cites);
        (path, decided.marked(finding))
    });
    let (dismissed, open): (Vec<InDocument>, Vec<InDocument>) =
        found.partition(|(_, f)| decided.dismissed.contains_key(&f.id));
    Ok(StoredFindings {
        count,
        shown: open.len(),
        dismissed: dismissed.len(),
        documents: DocumentFindings::group(open.into_iter()),
        dismissed_documents: DocumentFindings::group(dismissed.into_iter()),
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
pub(crate) async fn links<S: Storage>(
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

fn shaped(finding: &Row, gate: Gate, cites: &[Cite]) -> (Option<String>, SpecFinding) {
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
        gate,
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

/// The answers of the realization judge, one for a requirement: the latest.
///
/// # Errors
/// The storage's.
pub async fn judgments<S: Storage>(storage: &S) -> Answer<Vec<Judgment>> {
    let requirements = storage.nodes(ontology().node("requirement")).await?;
    let keys: Vec<String> = requirements.into_iter().map(|r| r.key).collect();
    let mut said: BTreeMap<String, Vec<(Payload, String)>> = BTreeMap::new();
    let mut found = links(storage, &keys, &["judged_realizes"], Direction::In).await?;
    found.sort_by(|a, b| a.key.cmp(&b.key));
    for link in found {
        let says = storage.edge(&link.key).await?;
        said.entry(link.dst).or_default().push((says, link.src));
    }
    let when = |p: &Payload| {
        let of = p.get("provenance").and_then(Value::as_object);
        of.map(|p| text(p, "produced_at").to_owned())
            .unwrap_or_default()
    };
    let latest = said.into_iter().filter_map(|(requirement, rows)| {
        let last = rows.iter().map(|(p, _)| when(p)).max()?;
        let of_last: Vec<_> = rows.iter().filter(|(p, _)| when(p) == last).collect();
        let (p, _) = of_last.first()?;
        let by = p.get("provenance").and_then(Value::as_object);
        let model = by.map_or("", |b| text(b, "model"));
        let elements = of_last.iter().map(|(_, src)| src.clone());
        let lines = text(p, "lines").split(',').map(str::trim);
        Some(Judgment {
            requirement,
            realized: text(p, "realized") == "yes",
            elements: elements
                .filter(|s| !s.starts_with("doc:") && !s.starts_with("sec:"))
                .collect(),
            quote: Some(text(p, "quote").to_owned()).filter(|q| !q.is_empty()),
            model: if model.is_empty() {
                text(p, "tier").to_owned()
            } else {
                model.to_owned()
            },
            path: text(p, "path").to_owned(),
            lines: lines.filter(|l| !l.is_empty()).map(str::to_owned).collect(),
        })
    });
    Ok(latest.collect())
}

/// A finding a model made in an earlier run, and the document it is in.
#[derive(Debug, Clone)]
pub struct ModelFinding(Option<String>, SpecFinding);

/// The findings of the models, but for those a check makes itself of
/// [`judgments`].
///
/// # Errors
/// The storage's.
pub async fn model_findings<S: Storage>(storage: &S) -> Answer<Vec<ModelFinding>> {
    let mut rows = storage.nodes(ontology().node("finding")).await?;
    rows.retain(|r| {
        let p = &r.payload;
        let by = text(p, "source");
        let by = if by.is_empty() { text(p, "tier") } else { by };
        by.starts_with("llm:") && text(p, "rule") != "coverage.requirement-realized"
    });
    let mut rows = once(rows);
    rows.sort_by_cached_key(|r| (gate(r) == Gate::Advise, r.key.clone()));
    let mut cites = cites(storage, &rows).await?;
    let found = rows.iter().filter_map(|r| {
        let (path, mut finding) = shaped(r, Gate::Advise, &cites.remove(&r.key)?);
        let at = first_chars(text(&r.payload, "revision"), 12);
        finding.judged_at = Some(at.to_owned()).filter(|a| !a.is_empty());
        Some(ModelFinding(path, finding))
    });
    Ok(found.collect())
}

/// A finding with its document's path.
pub type InDocument = (Option<String>, SpecFinding);

/// How many of the models' findings a check shows.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Judged {
    pub shown: usize,
    /// A passage they cite reads differently now.
    pub stale: usize,
    /// The commits they were found at.
    #[serde(rename = "revision")]
    pub revisions: BTreeSet<String>,
    /// The stale ones, as they were found.
    #[serde(skip)]
    pub outdated: Vec<InDocument>,
}

/// The fingerprints of every finding the graph holds.
///
/// # Errors
/// The storage's.
pub async fn fingerprints<S: Storage>(storage: &S) -> Answer<HashSet<String>> {
    let rows = storage.nodes(ontology().node("finding")).await?;
    let of = |r: &Row| text(&r.payload, "fingerprint").to_owned();
    Ok(rows.iter().map(of).collect())
}

/// The models' findings that hold in `repository` still: every passage they
/// cite is in its document word for word. Its lines follow it. Each comes with
/// its document, for [`DocumentFindings::group`].
///
/// `seen`: the fingerprints of findings already shown.
///
/// # Errors
/// A file cannot be read.
pub fn still_true(
    found: Vec<ModelFinding>,
    repository: &dyn Repository,
    seen: &HashSet<&str>,
) -> std::io::Result<(Vec<InDocument>, Judged)> {
    let mut texts: HashMap<String, Option<Vec<String>>> = HashMap::new();
    let (mut kept, mut figures) = (Vec::new(), Judged::default());
    for ModelFinding(path, mut finding) in found {
        if seen.contains(finding.id.as_str()) {
            continue;
        }
        let first = path.clone().map(|p| (p, &mut finding.anchor)).into_iter();
        let rest = finding.related.iter_mut();
        let mut holds = true;
        for (path, anchor) in first.chain(rest.map(|r| (r.path.clone(), &mut r.anchor))) {
            if !texts.contains_key(&path) {
                let lines = match repository.read(&path) {
                    Ok(bytes) => {
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        Some(text.split('\n').map(plain).collect())
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(e),
                };
                texts.insert(path.clone(), lines);
            }
            let lines = texts.get(&path).and_then(Option::as_ref);
            holds = lines.is_some_and(|l| follow(anchor, l));
            if !holds {
                break;
            }
        }
        if holds {
            figures.shown += 1;
            figures.revisions.extend(finding.judged_at.clone());
            kept.push((path, finding));
        } else {
            figures.stale += 1;
            figures.outdated.push((path, finding));
        }
    }
    Ok((kept, figures))
}

/// Text as a quote is compared: without markup and spacing.
fn plain(text: &str) -> String {
    let text: String = text
        .chars()
        .filter(|c| !"*_`".contains(*c))
        .map(|c| if ">#|".contains(c) { ' ' } else { c })
        .collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// Moves a place to where its quote stands in `lines`; false when it is gone.
fn follow(anchor: &mut Anchor, lines: &[String]) -> bool {
    let quote = plain(anchor.quote.as_deref().unwrap_or(""));
    // a quote runs over empty lines too, and has no word for them
    let written = lines.iter().map(String::as_str).filter(|l| !l.is_empty());
    let written: Vec<&str> = written.collect();
    if quote.is_empty() || !written.join(" ").contains(&quote) {
        return false;
    }
    let start = first_chars(&quote, 40);
    let at = lines
        .iter()
        .position(|l| l.contains(start) || !l.is_empty() && quote.starts_with(l.as_str()));
    if let Some(at) = at.map(|i| i + 1) {
        let first = anchor.line_start.unwrap_or(at);
        let last = anchor.line_end.unwrap_or(first);
        anchor.line_start = Some(at);
        anchor.line_end = Some(at + last.saturating_sub(first));
    }
    true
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
    /// Without the dismissed ones, as every figure here.
    pub total: usize,
    #[serde(skip_serializing_if = "is_none")]
    pub dismissed: usize,
    pub block: usize,
    pub advise: usize,
    /// Those a person checked by reading.
    pub checked_by_reading: usize,
    /// By `<rule> (<gate>)`.
    pub by_rule: BTreeMap<String, usize>,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "as serde asks")]
fn is_none(count: &usize) -> bool {
    *count == 0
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
pub async fn metrics<S: Storage>(storage: &S, project: &str, decided: &Decided) -> Answer<Metrics> {
    let mut findings = storage.nodes(ontology().node("finding")).await?;
    findings.retain(|r| {
        let label = text(&r.payload, "scope").strip_prefix("findings:");
        let rest = label.and_then(|l| l.strip_prefix(project));
        rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    });
    let mut findings = once(findings);
    // of all of them: a dismissal changes no requirement
    let gears: BTreeSet<String> = findings
        .iter()
        .map(|r| text(&r.payload, "gear").to_owned())
        .filter(|g| !g.is_empty())
        .collect();
    let all = findings.len();
    findings.retain(|r| !decided.dismissed.contains_key(identity(r)));
    let mut figures = FindingFigures {
        dismissed: all - findings.len(),
        ..FindingFigures::default()
    };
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
    let types = ["realizes", "addresses", "judged_realizes"];
    let (mut markup, mut judged) = (HashSet::new(), HashSet::new());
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
