use std::collections::HashSet;

use serde_json::Value as Json;

use super::GRAPH_FACTS;
use super::value::{Facts, Value};
use crate::graph::GraphView;

/// The facts of a graph. A list field gives a fact for each of its values; a
/// node's `provenance` and nested objects give none.
pub fn facts_of(view: &GraphView) -> Facts {
    let mut facts: Facts = GRAPH_FACTS
        .iter()
        .map(|(p, _)| ((*p).to_owned(), HashSet::new()))
        .collect();
    let mut add = |predicate: &str, row: Vec<Value>| {
        if let Some(rows) = facts.get_mut(predicate) {
            rows.insert(row.into());
        }
    };
    let text = |s: &str| Value::from(s);
    for (key, node) in &view.nodes {
        add("node", vec![text(key), text(&node.node_type)]);
        for (field, value) in &node.payload {
            let values = match value {
                Json::Array(items) => items.iter().collect(),
                _ if field == "provenance" => Vec::new(),
                one => vec![one],
            };
            for v in values.into_iter().filter_map(scalar) {
                add("prop", vec![text(key), text(field), v]);
            }
        }
        if let Some(name) = node.name.as_deref().filter(|n| !n.is_empty()) {
            add("prop", vec![text(key), text("name"), text(name)]);
        }
        if let Some(doc) = view.document_of(key) {
            add("in_doc", vec![text(key), text(&doc)]);
        }
    }
    for e in &view.edges {
        let ends = [text(&e.edge_type), text(&e.src), text(&e.dst)];
        for (field, value) in &e.payload {
            if let Some(v) = scalar(value) {
                let mut row = ends.to_vec();
                row.extend([text(field), v]);
                add("edge_prop", row);
            }
        }
        add("edge", ends.to_vec());
        for key in [&e.src, &e.dst] {
            if let Some(doc) = view.document_of(key) {
                add("in_doc", vec![text(key), text(&doc)]);
            }
        }
    }
    facts
}

fn scalar(v: &Json) -> Option<Value> {
    match v {
        Json::Bool(b) => Some(Value::from(if *b { "true" } else { "false" })),
        Json::String(s) => Some(Value::from(s.as_str())),
        Json::Number(n) => n
            .as_i64()
            .map(Value::Int)
            .or_else(|| n.as_f64().map(Value::Float)),
        _ => None,
    }
}
