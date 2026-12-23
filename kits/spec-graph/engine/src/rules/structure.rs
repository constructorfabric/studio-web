//! Documents as such.
//!
//! - `id.unique`: an id is defined once;
//! - `type.matches-dir`: a document under `adr/`, `design/` and the like
//!   declares that `type`;
//! - `template.unfilled`: no `{Placeholder}` is left in a title;
//! - `document.reachable`: a reader can get to a document from an entry one, by
//!   links, by ids, or by its file's name in a code span.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::layers::expected_kind;
use super::{Evidence, Ground, Outcome, Verdict, base_name, edge_evidence};
use crate::graph::{document_path, flag, text};
use crate::text::{captures, regex};

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| regex(r"\{[A-Z][^}]*\}"));

/// `typed`: the share of the documents in typed folders that declare a type.
pub(super) fn verdicts(g: &Ground<'_>, typed: f64) -> Vec<Verdict> {
    let mut out = Vec::new();
    for (key, n) in g
        .view
        .nodes
        .iter()
        .filter(|(_, n)| n.payload.contains_key("cpt_id"))
    {
        let evidence: Vec<Evidence> = g
            .into(key, "defines")
            .iter()
            .map(|e| edge_evidence(e))
            .collect();
        let (outcome, reason) = match evidence.len() {
            0 | 1 => (Outcome::Pass, "defined once".to_owned()),
            times => (Outcome::Fail, format!("defined {times} times")),
        };
        out.push(Verdict::new(
            "id.unique",
            key,
            outcome,
            reason,
            evidence,
            text(&n.payload, "gear"),
        ));
    }
    for (_, p) in g.documents() {
        let (path, place) = (text(p, "path"), text(p, "gear"));
        if let Some(want) =
            expected_kind(g, path).filter(|_| base_name(path).to_lowercase() != "readme.md")
        {
            let declared = text(p, "declared_type");
            let folder = want.to_lowercase();
            let quote = (!declared.is_empty()).then(|| format!("type: {declared}"));
            let (outcome, reason) = if declared.eq_ignore_ascii_case(want) {
                (Outcome::Pass, format!("declares type {folder}"))
            } else if declared.is_empty() {
                let share = typed * 100.0;
                (
                    Outcome::Fail,
                    format!("declares no type; {share:.0} % of the repository's specs do"),
                )
            } else {
                (
                    Outcome::Fail,
                    format!("declares type {declared} but lives under a {folder} folder"),
                )
            };
            let evidence = vec![Evidence::at(path, 1, quote.as_deref())];
            out.push(Verdict::new(
                "type.matches-dir",
                path,
                outcome,
                reason,
                evidence,
                place,
            ));
        }
        let title = text(p, "title");
        let (outcome, reason) = match captures(&PLACEHOLDER, title) {
            Some(m) => (
                Outcome::Fail,
                format!("the title still has the placeholder {}", &m[0]),
            ),
            None => (Outcome::Pass, "no placeholder in the title".to_owned()),
        };
        let quote = (!title.is_empty()).then(|| format!("# {title}"));
        let evidence = vec![Evidence {
            path: path.to_owned(),
            lines: None,
            quote,
        }];
        out.push(Verdict::new(
            "template.unfilled",
            path,
            outcome,
            reason,
            evidence,
            place,
        ));
    }
    reachable(g, &mut out);
    out
}

/// From a document to those a reader gets to from it.
type Ways = BTreeMap<String, BTreeSet<String>>;

fn from<'w>(ways: &'w Ways, key: &str) -> impl Iterator<Item = &'w str> + use<'w> {
    ways.get(key).into_iter().flatten().map(String::as_str)
}

fn reachable(g: &Ground<'_>, out: &mut Vec<Verdict>) {
    const RULE: &str = "document.reachable";
    let documents: BTreeSet<&str> = g.documents().map(|(k, _)| k).collect();
    let between = |edge_type| {
        let mut ways = Ways::new();
        for e in g.edges(edge_type) {
            let key = |end: &str| document_path(end).map(|p| format!("doc:{p}"));
            if let (Some(a), Some(b)) = (key(&e.src), key(&e.dst))
                && a != b
                && documents.contains(b.as_str())
            {
                ways.entry(a).or_default().insert(b);
            }
        }
        ways
    };
    let (links, names) = (between("links_to"), between("names_document"));
    // both ways: a link is followed in one direction, an id is found from either end
    let mut ids = Ways::new();
    for e in g.edges("references") {
        let Some(home) = g.into(&e.dst, "defines").first().map(|d| &d.src) else {
            continue;
        };
        if *home != e.src && documents.contains(home.as_str()) && documents.contains(e.src.as_str())
        {
            ids.entry(e.src.clone()).or_default().insert(home.clone());
            ids.entry(home.clone()).or_default().insert(e.src.clone());
        }
    }
    let entries: Vec<&str> = g
        .documents()
        .filter(|(_, p)| flag(p, "entry"))
        .map(|(k, _)| k)
        .collect();
    let reached = |ways: &[&Ways]| {
        let mut seen: BTreeSet<String> = entries.iter().map(|k| (*k).to_owned()).collect();
        let mut queue: VecDeque<String> = seen.iter().cloned().collect();
        while let Some(at) = queue.pop_front() {
            for next in ways.iter().flat_map(|w| from(w, &at)) {
                if seen.insert(next.to_owned()) {
                    queue.push_back(next.to_owned());
                }
            }
        }
        seen
    };
    let (by_links, by_ids) = (reached(&[&links]), reached(&[&links, &ids]));
    let all = [&links, &ids, &names];
    let any = reached(&all);
    // what nothing reaches, by the documents that lead to one another
    let mut back = Ways::new();
    for (a, bs) in all.iter().flat_map(|w| w.iter()) {
        for b in bs {
            back.entry(b.clone()).or_default().insert(a.clone());
        }
    }
    let mut island: BTreeMap<&str, &str> = BTreeMap::new();
    let lost: BTreeSet<&str> = documents
        .iter()
        .copied()
        .filter(|k| !any.contains(*k))
        .collect();
    for first in &lost {
        let mut stack = vec![*first];
        while let Some(at) = stack.pop() {
            if island.contains_key(at) {
                continue;
            }
            island.insert(at, first);
            let near = all.iter().copied().chain([&back]).flat_map(|w| from(w, at));
            stack.extend(near.filter_map(|n| lost.get(n)).copied());
        }
    }
    for (key, p) in g.documents() {
        let (path, place) = (text(p, "path"), text(p, "gear"));
        let evidence = vec![Evidence::at(path, 1, None)];
        if any.contains(key) {
            let how = if entries.contains(&key) {
                "an entry document"
            } else if by_links.contains(key) {
                "links"
            } else if by_ids.contains(key) {
                "links and CPT references (links alone do not reach it)"
            } else {
                "its file named in a code span, not a link"
            };
            out.push(Verdict::new(
                RULE,
                path,
                Outcome::Pass,
                format!("reached through {how}"),
                evidence,
                place,
            ));
            continue;
        }
        let mut reason =
            "not reachable from any entry document by links or CPT references".to_owned();
        let bare = |k: &'_ str| k.strip_prefix("doc:").unwrap_or(k).to_owned();
        let leading: Vec<String> = from(&back, key).take(3).map(bare).collect();
        if !leading.is_empty() {
            let leading = leading.join(", ");
            reason += &format!("; only from documents that are themselves unreachable ({leading})");
        }
        let mut v = Verdict::new(RULE, path, Outcome::Fail, reason, evidence, place);
        v.advice =
            Some("a document nothing links to is a gap in navigation, not in the spec".to_owned());
        v.group = Some(format!("{RULE}|{}", bare(island.get(key).unwrap_or(&key))));
        out.push(v);
    }
}
