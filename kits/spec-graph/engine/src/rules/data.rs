//! Running the rules written as data ([`super::rule`] says what they may hold).

use std::collections::{BTreeMap, BTreeSet};

use fancy_regex::RegexBuilder;
use serde_json::{Value, json};

use super::layers::line_of;
use super::rule::{hops, kind};
use super::{Finding, Gate, Ground, Location, Rule};
use crate::datalog::{self, Budget, DatalogError, Facts};
use crate::graph::{Payload, document_path, number, text};

/// The findings of a rule. `facts`: the graph's, made for the first program.
///
/// # Errors
/// Why its program did not finish.
pub(super) fn run(
    g: &Ground<'_>,
    rule: &Rule,
    project: &str,
    facts: &mut Option<Facts>,
    budget: Budget,
) -> Result<Vec<Finding>, DatalogError> {
    if kind(rule) == "datalog" {
        let facts = facts
            .get_or_insert_with(|| datalog::facts_of(g.view))
            .clone();
        program(g, rule, project, facts, budget)
    } else {
        Ok(coverage(g, rule, project))
    }
}

pub(crate) fn finding(
    rule: &Rule,
    project: &str,
    subject: &str,
    message: String,
    at: Vec<Location>,
) -> Finding {
    let gate = if text(rule, "gate") == "block" {
        Gate::Block
    } else {
        Gate::Advise
    };
    Finding::new(
        text(rule, "rule"),
        gate,
        subject,
        message,
        at,
        Some(project.to_owned()),
    )
}

fn location(path: &str, p: &Payload) -> Location {
    let quote = Some(text(p, "quote"))
        .filter(|q| !q.is_empty())
        .map(str::to_owned);
    Location {
        path: path.to_owned(),
        first_line: line_of(p),
        last_line: line_of(p),
        quote,
    }
}

// -- programs -------------------------------------------------------------------------

fn program(
    g: &Ground<'_>,
    rule: &Rule,
    project: &str,
    facts: Facts,
    budget: Budget,
) -> Result<Vec<Finding>, DatalogError> {
    let parsed = datalog::parse(text(rule, "program"))?;
    let mut found = datalog::run(&parsed, facts, budget)?;
    let rows = found.remove("finding").unwrap_or_default();
    let nothing = Payload::new();
    Ok(rows
        .iter()
        .map(|row| {
            let key = row[0].to_string();
            let p = g.payload(&key).unwrap_or(&nothing);
            let path = Some(text(p, "path"))
                .filter(|p| !p.is_empty())
                .or_else(|| document_path(&key));
            let message = row.get(1).map_or_else(
                || {
                    let name = g
                        .view
                        .nodes
                        .get(&key)
                        .and_then(|n| n.name.as_deref())
                        .unwrap_or(&key);
                    let says = Some(text(rule, "says")).filter(|s| !s.is_empty());
                    format!(
                        "`{name}` ({key}) {}.",
                        says.unwrap_or("is found by the rule")
                    )
                },
                ToString::to_string,
            );
            let at = path.map(|path| location(path, p)).into_iter().collect();
            finding(rule, project, &key, message, at)
        })
        .collect())
}

// -- coverage -------------------------------------------------------------------------

/// The fields a `where` reads: a node's own, and over an edge that edge's too.
type Seen = Payload;

pub(crate) fn coverage(g: &Ground<'_>, rule: &Rule, project: &str) -> Vec<Finding> {
    let nothing = json!({});
    let selector = rule.get("selector").unwrap_or(&nothing);
    let part = |name: &str| selector.get(name).filter(|v| !v.is_null());
    let mut out = Vec::new();
    for (key, _) in g.nodes(part("node").and_then(Value::as_str).unwrap_or("")) {
        let p = seen(g, key, None);
        if !matches(&p, part("where")) || part("exclude").is_some_and(|e| matches(&p, Some(e))) {
            continue;
        }
        let mut shown = Vec::new();
        if let Some(spread) = part("spread") {
            shown = hop(g, &BTreeSet::from([key.to_owned()]), spread)
                .into_values()
                .collect();
            let field = spread
                .get("distinct")
                .and_then(Value::as_str)
                .unwrap_or("path");
            let least = spread.get(">=").and_then(Value::as_u64).unwrap_or(2);
            if distinct(&shown, field) < least {
                continue;
            }
        }
        if let Some(when) = part("when") {
            let (met, by) = holds(g, key, when);
            if !met {
                continue;
            }
            if shown.is_empty() {
                shown = by;
            }
        }
        let lacks = part("require").is_some_and(|c| !holds(g, key, c).0);
        if !lacks {
            match part("forbid").map(|c| holds(g, key, c)) {
                Some((true, by)) => shown = by,
                _ => continue,
            }
        }
        let mut at: Vec<Location> = Vec::new();
        for s in &shown {
            let path = text(s, "path");
            if !path.is_empty() && !at.iter().any(|l| l.path == path) {
                at.push(shown_at(path, s));
            }
        }
        let documents = at.len();
        let own = text(&p, "path");
        if at.is_empty() && !own.is_empty() {
            at.push(location(own, &p));
        }
        at.truncate(4);
        let otherwise = if lacks {
            "lacks the required relation"
        } else {
            "has a forbidden relation"
        };
        let says = part("says").and_then(Value::as_str).unwrap_or(otherwise);
        let name = text(&p, "name");
        let message = if part("spread").is_some() {
            let places = shown.len();
            format!(
                "`{name}` is used in {places} place(s) across {documents} document(s); none of them {says}."
            )
        } else {
            format!("`{name}` ({key}) {says}.")
        };
        out.push(finding(rule, project, key, message, at));
    }
    out
}

/// Where an edge or a node seen over it stands.
fn shown_at(path: &str, s: &Seen) -> Location {
    let listed = s
        .get("lines")
        .and_then(Value::as_array)
        .and_then(|l| l.first()?.as_u64());
    let first = number(s, "line_start").or_else(|| number(s, "line"));
    let first = first.or_else(|| usize::try_from(listed?).ok()).unwrap_or(1);
    let last_line = number(s, "line_end").unwrap_or(first);
    Location {
        first_line: first,
        last_line,
        ..location(path, s)
    }
}

pub(crate) fn seen(g: &Ground<'_>, key: &str, edge: Option<&Payload>) -> Seen {
    let node = g.view.nodes.get(key);
    let mut out = node.map(|n| n.payload.clone()).unwrap_or_default();
    let name = node.map(|n| n.name.as_deref().unwrap_or(key));
    out.insert("name".to_owned(), json!(name));
    out.insert("key".to_owned(), json!(key));
    out.extend(edge.cloned().unwrap_or_default());
    out
}

fn distinct(shown: &[Seen], field: &str) -> u64 {
    let values = shown
        .iter()
        .filter_map(|s| s.get(field))
        .filter(|v| !v.is_null());
    values
        .map(ToString::to_string)
        .collect::<BTreeSet<_>>()
        .len() as u64
}

/// The other ends of the edges a step takes from any of `keys`.
fn hop(g: &Ground<'_>, keys: &BTreeSet<String>, step: &Value) -> BTreeMap<String, Seen> {
    let edge = step.get("edge").and_then(Value::as_str).unwrap_or("");
    let dir = step.get("dir").and_then(Value::as_str).unwrap_or("out");
    let mut out = BTreeMap::new();
    for key in keys {
        let forward = g
            .out(key, edge)
            .iter()
            .filter(|_| dir != "in")
            .map(|e| (*e, &e.dst));
        let back = g
            .into(key, edge)
            .iter()
            .filter(|_| dir != "out")
            .map(|e| (*e, &e.src));
        for (e, other) in forward.chain(back) {
            let s = seen(g, other, Some(&e.payload));
            if matches(&s, step.get("where")) {
                out.entry(other.clone()).or_insert(s);
            }
        }
    }
    out
}

/// Whether a node meets a condition, and what shows it.
fn holds(g: &Ground<'_>, key: &str, condition: &Value) -> (bool, Vec<Seen>) {
    let any = |list: &Value| {
        let mut shown = Vec::new();
        for c in list.as_array().into_iter().flatten() {
            let (met, by) = holds(g, key, c);
            if met {
                return (true, by);
            }
            shown.extend(by);
        }
        (false, shown)
    };
    if condition.is_array() {
        return any(condition);
    }
    if let Some(unit) = condition.get("in_unit") {
        let others = g.with(key).into_iter().map(|k| seen(g, k, None));
        let shown: Vec<Seen> = others.filter(|s| matches(s, unit.get("where"))).collect();
        return (counted(shown.len() as u64, condition.get("count")), shown);
    }
    if let Some(list) = condition.get("any") {
        return any(list);
    }
    if let Some(list) = condition.get("all") {
        let mut shown = Vec::new();
        for c in list.as_array().into_iter().flatten() {
            let (met, by) = holds(g, key, c);
            if !met {
                return (false, by);
            }
            shown.extend(by);
        }
        return (true, shown);
    }
    if let Some(list) = condition.get("none") {
        let (met, shown) = any(list);
        return (!met, shown);
    }
    let mut keys = BTreeSet::from([key.to_owned()]);
    let mut shown = Vec::new();
    for step in hops(condition) {
        let ends = hop(g, &keys, step);
        keys = ends.keys().cloned().collect();
        shown = ends.into_values().collect();
    }
    shown.retain(|s| matches(s, condition.get("where")));
    let count = condition.get("count");
    let n = match count
        .and_then(|c| c.get("distinct"))
        .and_then(Value::as_str)
    {
        Some(field) => distinct(&shown, field),
        None => shown.len() as u64,
    };
    (counted(n, count), shown)
}

fn counted(n: u64, count: Option<&Value>) -> bool {
    let Some(count) = count.and_then(Value::as_object).filter(|c| !c.is_empty()) else {
        return n > 0;
    };
    count
        .iter()
        .filter(|(op, _)| *op != "distinct")
        .all(|(op, than)| compared(&json!(n), op, than))
}

fn compared(have: &Value, op: &str, than: &Value) -> bool {
    let (Some(a), Some(b)) = (have.as_f64(), than.as_f64()) else {
        return false;
    };
    match op {
        ">=" => a >= b,
        "<=" => a <= b,
        ">" => a > b,
        "<" => a < b,
        _ => (a - b).abs() < f64::EPSILON,
    }
}

pub(crate) fn matches(p: &Seen, says: Option<&Value>) -> bool {
    let says = says.and_then(Value::as_object);
    says.into_iter().flatten().all(|(field, wanted)| {
        let have = p.get(field).unwrap_or(&Value::Null);
        let Some(wanted) = wanted.as_object() else {
            return have == wanted;
        };
        wanted.iter().all(|(op, wanted)| {
            let listed = || wanted.as_array().is_some_and(|l| l.contains(have));
            match op.as_str() {
                "==" => have == wanted,
                "!=" => have != wanted,
                "in" => listed(),
                "not_in" => !listed(),
                "exists" => have.is_null() != wanted.as_bool().unwrap_or(true),
                "matches" => found(have, wanted),
                "not_matches" => !found(have, wanted),
                _ => compared(have, op, wanted),
            }
        })
    })
}

fn found(have: &Value, pattern: &Value) -> bool {
    let have = match have {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let regex = RegexBuilder::new(pattern.as_str().unwrap_or(""))
        .case_insensitive(true)
        .build();
    regex.is_ok_and(|r| r.is_match(&have).unwrap_or(false))
}
