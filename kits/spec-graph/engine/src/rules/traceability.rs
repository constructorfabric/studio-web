//! From a requirement to the design and the code, and back.
//!
//! Some of these rules are `cfs validate`'s (Constructor Studio, Apache-2.0):
//! its name for one is in the rule's comment.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::{Evidence, Ground, Outcome, Verdict, base_name, edge_evidence, says, status};
use crate::graph::{Edge, Payload, flag, number, text};
use crate::project::ProjectError;
use crate::text::ids::IdGrammar;
use crate::text::{captures, first_chars, group, regex};

static MARKER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"@cpt-(?P<what>begin|end|[a-z][a-z0-9-]*):(?P<rest>\S+)"));
static MARK: LazyLock<Regex> = LazyLock::new(|| regex(r"@cpt-\S+"));
static PHASE: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:p|ph-)\d+$"));

pub(super) fn verdicts(g: &Ground<'_>) -> Result<Vec<Verdict>, ProjectError> {
    let mut out = Vec::new();
    for (id, n) in g.nodes("requirement") {
        out.extend(realized(g, id, &n.payload));
        out.extend(superseded_only(g, id, &n.payload));
    }
    steps(g, &mut out);
    markers(g, &mut out);
    malformed(g, &mut out)?;
    done(g, &mut out);
    references(g, &mut out);
    Ok(out)
}

/// A way a requirement is realized: its edges, and the status of the decision on it.
type Way<'a> = (Vec<&'a Edge>, Option<String>);

/// By a design element, or by a decision that a design element materializes.
fn ways<'a>(g: &Ground<'a>, requirement: &str) -> Vec<Way<'a>> {
    let mut out: Vec<Way<'a>> = g
        .into(requirement, "realizes")
        .iter()
        .map(|e| (vec![*e], None))
        .collect();
    for a in g.into(requirement, "addresses") {
        let said = g.payload(&a.src).map(status).unwrap_or_default();
        for m in g.out(&a.src, "materialized_by") {
            out.push((vec![*a, *m], Some(said.clone())));
        }
    }
    out
}

/// `coverage.requirement-realized`: every p1 requirement in force is realized.
fn realized(g: &Ground<'_>, id: &str, p: &Payload) -> Option<Verdict> {
    const RULE: &str = "coverage.requirement-realized";
    if !["fr", "nfr"].contains(&text(p, "kind"))
        || text(p, "priority") != "p1"
        || text(p, "status") == "withdrawn"
    {
        return None;
    }
    let verdict = |outcome, reason: String, evidence| {
        Verdict::new(RULE, id, outcome, reason, evidence, text(p, "gear"))
    };
    let ways = ways(g, id);
    if !ways.is_empty() {
        let evidence = ways
            .iter()
            .flat_map(|(edges, _)| edges)
            .map(|e| edge_evidence(e))
            .collect();
        return Some(verdict(
            Outcome::Pass,
            format!("{} realization path(s)", ways.len()),
            evidence,
        ));
    }
    if !has_design(g, p) {
        let why = "its specification has no DESIGN or ADR document (coverage.prd-has-design says so once)";
        return Some(verdict(
            Outcome::Unknown,
            why.to_owned(),
            vec![g.node_evidence(id)],
        ));
    }
    let named: Vec<Evidence> = g
        .into(id, "references")
        .iter()
        .filter(|e| g.field(&e.src, "doc_kind") == "DESIGN")
        .map(|e| edge_evidence(e))
        .collect();
    if !named.is_empty() {
        // answered in prose, a drivers table for one: a link no rule can check
        let why = "DESIGN names it but links no design element (candidate for the judge)";
        let evidence = named.into_iter().chain([g.node_evidence(id)]).collect();
        let v = verdict(Outcome::Unknown, why.to_owned(), evidence);
        return Some(Verdict {
            for_judge: true,
            ..v
        });
    }
    let mut reason =
        "DESIGN does not mention it, no design element realizes it, no decision addresses it"
            .to_owned();
    let beside = g.beside(text(p, "path"), "DESIGN").next();
    if let Some((_, design)) = beside {
        let name = base_name(text(design, "path"));
        reason += &format!("; {name} may answer it in prose: a question for the realization judge");
    }
    let v = verdict(Outcome::Fail, reason, vec![g.node_evidence(id)]);
    Some(Verdict {
        for_judge: beside.is_some(),
        advice: known_gap(g, p),
        ..v
    })
}

/// Whether the requirement's specification has a DESIGN or a decision at all.
fn has_design(g: &Ground<'_>, p: &Payload) -> bool {
    let answers = |d: &Payload| ["DESIGN", "ADR"].contains(&text(d, "doc_kind"));
    let home = format!("doc:{}", text(p, "path"));
    let in_unit = g.units.get(home.as_str()).is_some_and(|u| !u.is_empty());
    if g.profile.documents.units.by == "gear" || !in_unit {
        return g
            .documents()
            .any(|(_, d)| text(d, "gear") == text(p, "gear") && answers(d));
    }
    g.with(&home)
        .into_iter()
        .chain([home.as_str()])
        .filter_map(|k| g.payload(k))
        .any(answers)
}

/// Why a gap is no news to the authors, so that it is advice.
fn known_gap(g: &Ground<'_>, p: &Payload) -> Option<String> {
    if text(p, "status") == "deferred" {
        return Some(format!("the PRD defers it ({})", text(p, "status_word")));
    }
    let path = text(p, "path");
    let prd = g
        .payload(&format!("doc:{path}"))
        .map(status)
        .unwrap_or_default();
    if g.profile.words("draft").contains(&prd) {
        return Some(format!("the PRD is still {prd}"));
    }
    if says(&g.words.gap_known, text(p, "text")) {
        return Some("the PRD records it as a known gap".to_owned());
    }
    g.beside(path, "DESIGN").find_map(|(key, design)| {
        let open = g
            .out(key, "has_section")
            .iter()
            .filter_map(|e| g.payload(&e.dst))
            .find(|s| {
                says(&g.words.drivers, text(s, "title"))
                    && says(&g.words.to_be_decided, text(s, "text"))
            })?;
        let name = base_name(text(design, "path"));
        Some(format!(
            "{name} leaves its design responses TBD ({})",
            text(open, "title")
        ))
    })
}

/// `stale.superseded`: a requirement held up only by decisions that no longer stand.
fn superseded_only(g: &Ground<'_>, id: &str, p: &Payload) -> Option<Verdict> {
    let ways = ways(g, id);
    let stands = |(_, s): &&Way<'_>| s.as_deref() != Some("superseded");
    let live: Vec<&Way<'_>> = ways.iter().filter(stands).collect();
    if live.len() == ways.len() {
        return None;
    }
    let edges = |ways: &[&Way<'_>]| -> Vec<Evidence> {
        ways.iter()
            .flat_map(|(edges, _)| edges)
            .map(|e| edge_evidence(e))
            .collect()
    };
    let (outcome, reason, evidence) = if live.is_empty() {
        let all: Vec<&Way<'_>> = ways.iter().collect();
        let mut evidence = edges(&all);
        let decisions = ways
            .iter()
            .map(|(edges, _)| &edges[0].src)
            .filter(|k| g.defined(k));
        evidence.extend(decisions.map(|k| g.node_evidence(k)));
        (
            Outcome::Fail,
            "realized only through superseded decision(s)",
            evidence,
        )
    } else {
        (Outcome::Pass, "a non-superseded path exists", edges(&live))
    };
    Some(Verdict::new(
        "stale.superseded",
        id,
        outcome,
        reason,
        evidence,
        text(p, "gear"),
    ))
}

/// `coverage.step-implemented` (`code-inst-missing`): a ticked step has its block in code.
fn steps(g: &Ground<'_>, out: &mut Vec<Verdict>) {
    let mut markers: HashMap<&str, usize> = HashMap::new();
    for e in g.edges("implemented_by") {
        *markers.entry(g.field(&e.dst, "gear")).or_default() += 1;
    }
    for (key, n) in g.nodes("step") {
        let p = &n.payload;
        if !flag(p, "done") {
            continue; // it claims nothing yet
        }
        let gear = text(p, "gear");
        let bound: Vec<Evidence> = g
            .out(key, "implemented_by")
            .iter()
            .map(|e| edge_evidence(e))
            .collect();
        let (outcome, reason, evidence) = if !bound.is_empty() {
            (Outcome::Pass, "bound by a code marker", bound)
        } else if markers.contains_key(gear) {
            let why = "ticked step with no @cpt-begin/end block in the gear's code";
            (Outcome::Fail, why, vec![g.node_evidence(key)])
        } else {
            let why = "the gear's code carries no @cpt markers, so absence proves nothing";
            (Outcome::Unknown, why, vec![g.node_evidence(key)])
        };
        out.push(Verdict::new(
            "coverage.step-implemented",
            key,
            outcome,
            reason,
            evidence,
            gear,
        ));
    }
}

/// The system an id belongs to: `cf` in `cpt-cf-…`.
fn system(id: &str) -> &str {
    let mut parts = id.splitn(3, '-').skip(1);
    parts
        .next()
        .filter(|_| parts.next().is_some())
        .unwrap_or("")
}

/// The systems of the ids the documents define.
fn systems<'g>(g: &'g Ground<'_>) -> BTreeSet<&'g str> {
    let ids = g.view.nodes.values().map(|n| text(&n.payload, "cpt_id"));
    ids.filter(|id| !id.is_empty()).map(system).collect()
}

/// `orphan.code-marker` (`code-inst-orphan`) and `marker.balanced` (`marker-begin-no-end`).
fn markers(g: &Ground<'_>, out: &mut Vec<Verdict>) {
    let own = systems(g);
    for e in g.edges("implemented_by") {
        let path = e.dst.strip_prefix("code:").unwrap_or(&e.dst);
        let gear = g.field(&e.dst, "gear");
        let subject = format!(
            "{}@{path}:{}",
            e.src,
            number(&e.payload, "line_begin").unwrap_or(0)
        );
        let mut evidence = vec![edge_evidence(e)];
        let id = e.src.split('#').next().unwrap_or("");
        let (outcome, reason) = if g.defined(&e.src) {
            evidence.push(g.node_evidence(&e.src));
            (Outcome::Pass, "marker resolves to a defined item")
        } else if own.contains(system(id)) {
            (
                Outcome::Fail,
                "marker names an id/instruction no document defines",
            )
        } else {
            let why = "marker names an id of another system, whose documents are not in the graph";
            (Outcome::Unknown, why)
        };
        out.push(Verdict::new(
            "orphan.code-marker",
            subject.clone(),
            outcome,
            reason,
            evidence,
            gear,
        ));
        if text(&e.payload, "marker") == "block" {
            let (outcome, reason) = if flag(&e.payload, "balanced") {
                (Outcome::Pass, "begin/end pair")
            } else {
                (
                    Outcome::Fail,
                    "begin without end, end without begin, or duplicate begin",
                )
            };
            let evidence = vec![edge_evidence(e)];
            out.push(Verdict::new(
                "marker.balanced",
                subject,
                outcome,
                reason,
                evidence,
                gear,
            ));
        }
    }
}

/// `marker.malformed`: a line shaped like a marker that binds nothing, because
/// it cannot be read as one.
fn malformed(g: &Ground<'_>, out: &mut Vec<Verdict>) -> Result<(), ProjectError> {
    let id = &g.profile.ids.pattern;
    let ids = IdGrammar::new(id)?;
    let whole_id = Regex::new(&format!("^(?:{id})$")).map_err(Box::new)?;
    for (_, n) in g.nodes("code_file") {
        let path = text(&n.payload, "path");
        let Some(code) = g.text(path) else { continue };
        for (line, said) in ids.read_code(&code, &[]).malformed {
            let mark = captures(&MARK, &said).map_or(String::new(), |m| m[0].to_owned());
            // the marker is in the subject, since a fingerprint drops line numbers
            let subject = format!("{path}:{line} {}", first_chars(&mark, 120));
            let reason = format!(
                "a marker the scanner cannot read: {}",
                what_it_lacks(&said, &whole_id)
            );
            let evidence = vec![Evidence::at(path, line, Some(&said))];
            let gear = text(&n.payload, "gear");
            let mut v = Verdict::new(
                "marker.malformed",
                subject,
                Outcome::Fail,
                reason,
                evidence,
                gear,
            );
            v.group = Some(format!("marker.malformed|{path}"));
            out.push(v);
        }
    }
    Ok(())
}

fn what_it_lacks(line: &str, whole_id: &Regex) -> String {
    let unread = || "it does not read as a marker".to_owned();
    let Some(m) = captures(&MARKER, line) else {
        return unread();
    };
    let parts: Vec<&str> = m["rest"].split(':').collect();
    let what = group(&m, "what").unwrap_or("");
    if captures(whole_id, parts[0]).is_none() {
        return format!("`{}` is not an id the profile's id grammar reads", parts[0]);
    }
    if !parts.get(1).is_some_and(|p| captures(&PHASE, p).is_some()) {
        return "it has no phase after the id (`:p1`)".to_owned();
    }
    if ["begin", "end"].contains(&what) && !parts.get(2).is_some_and(|p| p.starts_with("inst-")) {
        return format!(
            "a block marker needs its instruction after the phase (`@cpt-{what}:<id>:p1:inst-<name>`)"
        );
    }
    unread()
}

/// `status.done-consistency` (`ref-done-def-not-done`): a reference ticked
/// done to an item whose definition is not.
fn done(g: &Ground<'_>, out: &mut Vec<Verdict>) {
    const RULE: &str = "status.done-consistency";
    for e in g
        .edges("references")
        .filter(|e| flag(&e.payload, "checked"))
    {
        let Some(d) = g.payload(&e.dst).filter(|d| flag(d, "task")) else {
            continue;
        };
        let from = e.src.strip_prefix("doc:").unwrap_or(&e.src);
        let (subject, home) = (format!("{from}->{}", e.dst), text(d, "path"));
        let evidence = vec![edge_evidence(e), g.node_evidence(&e.dst)];
        if flag(d, "done") {
            let why = "reference and definition both done";
            out.push(Verdict::new(
                RULE,
                subject,
                Outcome::Pass,
                why,
                evidence,
                text(d, "gear"),
            ));
            continue;
        }
        let ticks = g
            .out(&format!("doc:{home}"), "defines")
            .iter()
            .filter_map(|e| g.payload(&e.dst));
        let unused = !ticks.into_iter().any(|p| flag(p, "done"));
        let why = "reference is ticked done, the definition is not";
        let mut v = Verdict::new(RULE, subject, Outcome::Fail, why, evidence, text(d, "gear"));
        v.group = Some(format!("{RULE}|{from}|{home}"));
        v.advice = unused.then(|| {
            "the defining document ticks none of its items, so its checkboxes look unused"
                .to_owned()
        });
        out.push(v);
    }
}

/// `reference.defined` (`ref-no-definition`): every id named is defined. An id
/// that names no gear may be of a document the graph does not read: advice.
fn references(g: &Ground<'_>, out: &mut Vec<Verdict>) {
    let own = systems(g);
    for e in g
        .edges("references")
        .chain(g.edges("mentions"))
        .filter(|e| !g.defined(&e.dst))
    {
        let from = e
            .src
            .strip_prefix("doc:")
            .or_else(|| e.src.strip_prefix("code:"))
            .unwrap_or(&e.src);
        let mut advice = None;
        let (outcome, reason) = match g.owner(&e.dst) {
            Some(owner) => (
                Outcome::Fail,
                format!("{} is not defined in {owner}", e.dst),
            ),
            None if !e.dst.starts_with("cpt-cf-") && own.contains(system(&e.dst)) => {
                advice = Some("it may be defined in a document the graph does not read".to_owned());
                (
                    Outcome::Fail,
                    format!("{} is defined in none of the documents read", e.dst),
                )
            }
            None => (
                Outcome::Unknown,
                "id of a gear outside the graph".to_owned(),
            ),
        };
        let (subject, gear) = (format!("{from}->{}", e.dst), g.field(&e.src, "gear"));
        let mut verdict = Verdict::new(
            "reference.defined",
            subject,
            outcome,
            reason,
            vec![edge_evidence(e)],
            gear,
        );
        verdict.advice = advice;
        out.push(verdict);
    }
}
