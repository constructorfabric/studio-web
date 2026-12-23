//! What a rule written as data may say.
//!
//! ```json
//! {"id": "gts.cf.ns.spec.rule.v1~acme.docs.rules.prd_owner.v1", "rule": "prd.owner",
//!  "title": "A PRD without an owner", "kind": "coverage", "gate": "advise",
//!  "selector": {"node": "document", "where": {"doc_kind": "PRD"},
//!               "require": {"edge": "links_to", "where": {"text": {"matches": "owner"}}}}}
//! ```
//!
//! A `coverage` rule finds the nodes that meet `when` and lack `require`, or
//! have `forbid`. A condition is `{edge, dir: in|out|either, where, count}`,
//! `{path: [{edge, dir, where}, …], where, count}`, `{any|all|none: […]}` or, on
//! a document, `{in_unit: {where}}`. `where` is `{field: value}` or
//! `{field: {operator: value}}`; on an edge it sees the other end's fields and
//! the edge's. A `datalog` rule is a program ([`crate::datalog`]).

use std::collections::BTreeSet;
use std::sync::LazyLock;

use fancy_regex::Regex;
use serde_json::Value;

use super::Rule;
use crate::graph::{EDGES, NODES};
use crate::text::{captures, listed, regex};

const ID: &str =
    r"^gts\.cf\.ns\.spec\.rule\.v1~[a-z0-9_]+\.[a-z0-9_]+\.[a-z0-9_]+\.[a-z0-9_]+\.v\d+$";
const NAME: &str = r"^[a-z][a-z0-9-]*\.[a-z0-9.-]+$";
static ID_PATTERN: LazyLock<Regex> = LazyLock::new(|| regex(ID));
static NAME_PATTERN: LazyLock<Regex> = LazyLock::new(|| regex(NAME));

const REQUIRED: [&str; 5] = ["id", "rule", "title", "kind", "gate"];
const TEXTS: [&str; 12] = [
    "id", "rule", "title", "kind", "gate", "severity", "question", "fix", "program", "says",
    "model", "impl",
];
const KINDS: [&str; 5] = [
    "graph-query",
    "pair-judge",
    "node-judge",
    "coverage",
    "datalog",
];
const OPERATORS: [&str; 11] = [
    "!=",
    "<",
    "<=",
    "==",
    ">",
    ">=",
    "exists",
    "in",
    "matches",
    "not_in",
    "not_matches",
];

/// Whether a model answers for the rule.
pub(super) fn needs_model(rule: &Rule) -> bool {
    let node = rule
        .get("selector")
        .and_then(|s| s.get("node"))
        .and_then(Value::as_str);
    match kind(rule) {
        "datalog" => false,
        "coverage" => said(rule, "question") || matches!(node, Some("fact" | "concept")),
        _ => true,
    }
}

pub(super) fn kind(rule: &Rule) -> &str {
    rule.get("kind").and_then(Value::as_str).unwrap_or("")
}

fn said(rule: &Rule, field: &str) -> bool {
    rule.get(field)
        .and_then(Value::as_str)
        .is_some_and(|v| !v.is_empty())
}

/// What is wrong with a rule; empty when it can run.
#[must_use]
pub fn problems(rule: &Rule) -> Vec<String> {
    let mut out: Vec<String> = REQUIRED
        .iter()
        .filter(|k| !rule.contains_key(**k))
        .map(|k| format!("missing `{k}`"))
        .collect();
    for (key, value) in rule {
        if TEXTS.contains(&key.as_str()) {
            let known = |list: &[&str]| {
                let v = value.as_str().unwrap_or("");
                (!list.contains(&v)).then(|| format!("`{key}` must be one of {}", list.join(", ")))
            };
            let like = |pattern: &Regex, says: &str| {
                let v = value.as_str().unwrap_or("");
                captures(pattern, v)
                    .is_none()
                    .then(|| format!("`{key}` does not match {says}"))
            };
            out.extend(match key.as_str() {
                _ if !value.is_string() => Some(format!("`{key}` must be a string")),
                "kind" => known(&KINDS),
                "gate" => known(&["block", "advise"]),
                "severity" => known(&["error", "warning", "note"]),
                "id" => like(&ID_PATTERN, ID),
                "rule" => like(&NAME_PATTERN, NAME),
                _ => None,
            });
        } else if key == "selector" {
            out.extend((!value.is_object()).then(|| "`selector` must be an object".to_owned()));
        } else if key == "enabled" {
            out.extend((!value.is_boolean()).then(|| "`enabled` must be true or false".to_owned()));
        } else {
            out.push(format!("unknown field `{key}`"));
        }
    }
    if !out.is_empty() {
        return out;
    }
    let (kind, built_in) = (kind(rule), said(rule, "impl"));
    let judge = ["pair-judge", "node-judge"].contains(&kind);
    if kind == "graph-query" && !built_in {
        out.push(
            "a graph-query rule needs built-in code (`impl`); a user rule uses coverage or a judge kind"
                .to_owned(),
        );
    }
    if judge && !built_in && !said(rule, "question") {
        out.push(format!("a {kind} rule needs a `question`"));
    }
    if (judge || said(rule, "question")) && !built_in && rule["gate"] == "block" {
        out.push(
            "a rule that rests on a model's answer advises; it cannot block before calibration"
                .to_owned(),
        );
    }
    if kind == "datalog" {
        match rule
            .get("program")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
        {
            None => out.push("a datalog rule needs `program`".to_owned()),
            Some(program) => {
                if let Err(e) = crate::datalog::parse(program) {
                    out.extend(e.0.lines().map(|l| format!("program: {l}")));
                }
            }
        }
    } else if !built_in {
        selector(kind, rule.get("selector").unwrap_or(&Value::Null), &mut out);
    }
    out
}

fn selector(kind: &str, selector: &Value, out: &mut Vec<String>) {
    let known: &[&str] = match kind {
        "pair-judge" => &[
            "unit",
            "min_cosine",
            "min_cosine_change",
            "min_words",
            "cross_document",
            "max_pairs",
        ],
        "node-judge" => &["node", "where", "max_nodes"],
        "coverage" => &[
            "node",
            "where",
            "spread",
            "require",
            "forbid",
            "when",
            "exclude",
            "says",
            "max_nodes",
        ],
        _ => &[],
    };
    let keys = selector
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| k.as_str());
    let extra: BTreeSet<&str> = keys.filter(|k| !known.contains(k)).collect();
    if !extra.is_empty() {
        let extra = extra.into_iter().collect::<Vec<_>>().join(", ");
        out.push(format!("selector keys not known for {kind}: {extra}"));
    }
    if !["coverage", "node-judge"].contains(&kind) {
        return;
    }
    let node = selector.get("node");
    if node.is_none() {
        out.push(format!("a {kind} selector needs `node` (a node type)"));
    }
    if kind == "coverage" && selector.get("require").is_none() && selector.get("forbid").is_none() {
        out.push(
            "a coverage selector needs `require` (a relation every selected node must have) or `forbid` \
             (one it must not have)"
                .to_owned(),
        );
    }
    let Some(node) = node else { return };
    let Some(node) = node.as_str().filter(|n| NODES.contains(n)) else {
        let known: BTreeSet<&str> = NODES.into();
        let known = known.into_iter().collect::<Vec<_>>().join(", ");
        let node = node
            .as_str()
            .map_or_else(|| node.to_string(), str::to_owned);
        out.push(format!("node `{node}` is not a node type; known: {known}"));
        return;
    };
    fields(selector.get("where"), "selector", out);
    fields(selector.get("exclude"), "selector.exclude", out);
    for key in ["when", "require", "forbid"] {
        if let Some(c) = selector.get(key).filter(|c| !c.is_null()) {
            condition(c, node, key, out);
        }
    }
}

/// A `where`.
fn fields(says: Option<&Value>, at: &str, out: &mut Vec<String>) {
    let Some(says) = says.filter(|s| !s.is_null()) else {
        return;
    };
    let Some(says) = says.as_object() else {
        out.push(format!(
            "{at}.where must be an object of field: value or field: {{operator: value}}"
        ));
        return;
    };
    for (field, wanted) in says {
        let Some(wanted) = wanted.as_object() else {
            continue;
        };
        let bad: BTreeSet<&str> = wanted
            .keys()
            .map(String::as_str)
            .filter(|k| !OPERATORS.contains(k))
            .collect();
        if !bad.is_empty() {
            let (bad, known) = (listed(bad), listed(OPERATORS));
            out.push(format!(
                "{at}.where.{field}: unknown operator(s) {bad}; use {known}"
            ));
        }
        for pattern in ["matches", "not_matches"]
            .iter()
            .filter_map(|k| wanted.get(*k))
        {
            match pattern.as_str().map(Regex::new) {
                Some(Ok(_)) => {}
                Some(Err(e)) => out.push(format!("{at}.where.{field}: bad regex ({e})")),
                None => out.push(format!("{at}.where.{field}: bad regex (not a text)")),
            }
        }
    }
}

/// A condition on nodes of a type. An edge's direction is checked against the
/// types a path can be at.
fn condition(c: &Value, node: &str, at: &str, out: &mut Vec<String>) {
    if let Some(list) = c.as_array() {
        for (i, c) in list.iter().enumerate() {
            condition(c, node, &format!("{at}[{i}]"), out);
        }
        return;
    }
    if !c.is_object() {
        out.push(format!("{at}: a condition is an object"));
        return;
    }
    if let Some(unit) = c.get("in_unit") {
        if node != "document" {
            out.push(format!("{at}: in_unit applies to documents, not `{node}`"));
        } else if unit.is_object() {
            fields(unit.get("where"), &format!("{at}.in_unit"), out);
        } else {
            out.push(format!(
                "{at}.in_unit: an object, e.g. {{where: {{doc_kind: DESIGN}}}}"
            ));
        }
        return;
    }
    for key in ["any", "all", "none"] {
        let Some(list) = c.get(key) else { continue };
        match list.as_array().filter(|l| !l.is_empty()) {
            Some(list) => {
                for (i, c) in list.iter().enumerate() {
                    condition(c, node, &format!("{at}.{key}[{i}]"), out);
                }
            }
            None => out.push(format!("{at}.{key} must be a non-empty list of conditions")),
        }
        return;
    }
    let hops = hops(c);
    if hops.is_empty() {
        out.push(format!(
            "{at}: needs `edge`, `path`, or one of any/all/none"
        ));
        return;
    }
    let mut types = BTreeSet::from([node]);
    for (i, hop) in hops.iter().enumerate() {
        let here = if c.get("path").is_some() {
            format!("{at}.path[{i}]")
        } else {
            at.to_owned()
        };
        let edge = hop.get("edge").and_then(Value::as_str).unwrap_or("");
        let Some((_, src, dst)) = EDGES.iter().find(|(name, _, _)| *name == edge) else {
            let known: BTreeSet<&str> = EDGES.iter().map(|(name, _, _)| *name).collect();
            let known = known.into_iter().collect::<Vec<_>>().join(", ");
            out.push(format!(
                "{here}: `{edge}` is not an edge type; known: {known}"
            ));
            return;
        };
        let dir = hop
            .get("dir")
            .map_or(Some("out"), Value::as_str)
            .unwrap_or("");
        if !["in", "out", "either"].contains(&dir) {
            out.push(format!(
                "{here}: dir must be one of ('in', 'out', 'either')"
            ));
            return;
        }
        let mut next = BTreeSet::new();
        for (way, near, far) in [("out", src, dst), ("in", dst, src)] {
            if [way, "either"].contains(&dir) && near.iter().any(|t| types.contains(t)) {
                next.extend(far.iter().copied());
            }
        }
        if next.is_empty() {
            let (side, other) = if dir == "out" {
                ("start at", "in")
            } else {
                ("end at", "out")
            };
            let sorted =
                |types: &[&'static str]| listed(types.iter().copied().collect::<BTreeSet<_>>());
            out.push(format!(
                "{here}: `{edge}` edges do not {side} {} (they go {} -> {}); try dir {other} or another edge",
                listed(types),
                sorted(src),
                sorted(dst),
            ));
            return;
        }
        types = next;
        // the one edge of a condition is the condition itself
        if !std::ptr::eq(*hop, c) {
            fields(hop.get("where"), &here, out);
        }
    }
    fields(c.get("where"), at, out);
    let counts = |c: &Value| {
        let c = c.as_object()?;
        let known = ["<", "<=", "==", ">", ">=", "distinct"];
        c.keys().all(|k| known.contains(&k.as_str())).then_some(())
    };
    if c.get("count")
        .filter(|c| !c.is_null())
        .is_some_and(|c| counts(c).is_none())
    {
        out.push(format!(
            "{at}.count: use {{\">=\": n}} (also <=, ==, >, <) and optionally \"distinct\": field"
        ));
    }
}

/// The steps of a condition over edges: its `path`, or its one `edge`.
pub(super) fn hops(condition: &Value) -> Vec<&Value> {
    match condition.get("path") {
        Some(path) => path.as_array().into_iter().flatten().collect(),
        None => condition
            .get("edge")
            .map(|_| condition)
            .into_iter()
            .collect(),
    }
}
