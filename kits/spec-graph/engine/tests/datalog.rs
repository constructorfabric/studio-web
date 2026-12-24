//! The rule programs: the Python engine's recorded answers, then what differs on purpose.

use std::collections::HashSet;
use std::time::Duration;

use serde_json::{Value as Json, json};
use spec_graph_engine::datalog::{Budget, Facts, Row, Value, facts_of, parse, run};
use spec_graph_engine::graph::{Edge, GraphView, Node};

fn value(v: &Json) -> Value {
    match v {
        Json::String(s) => Value::from(s.as_str()),
        n => n
            .as_i64()
            .map_or_else(|| Value::Float(n.as_f64().unwrap()), Value::Int),
    }
}

fn row(r: &Json) -> Row {
    r.as_array().unwrap().iter().map(value).collect()
}

fn facts(of: &Json) -> Facts {
    let rows = |v: &Json| v.as_array().unwrap().iter().map(row).collect();
    of.as_object()
        .unwrap()
        .iter()
        .map(|(p, v)| (p.clone(), rows(v)))
        .collect()
}

fn findings(program: &str, facts: Facts) -> Result<HashSet<Row>, String> {
    let program = parse(program).map_err(|e| e.0)?;
    let mut all = run(&program, facts, Budget::default()).map_err(|e| e.0)?;
    Ok(all.remove("finding").unwrap_or_default())
}

#[test]
fn answers_as_the_python_engine_did() {
    let cases: Json = serde_json::from_str(include_str!("../golden/datalog_cases.json")).unwrap();
    let golden: Json = serde_json::from_str(include_str!("golden/datalog.json")).unwrap();
    let programs = cases["programs"].as_object().unwrap();
    assert_eq!(programs.len(), golden.as_object().unwrap().len());
    let mut wrong = Vec::new();
    for (name, program) in programs {
        let expected = &golden[name];
        let got = findings(program.as_str().unwrap(), facts(&cases["facts"]));
        let same = match (&got, expected.get("error")) {
            (Err(e), Some(error)) => e == error.as_str().unwrap(),
            (Ok(rows), None) => {
                *rows
                    == expected["finding"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(row)
                        .collect()
            }
            _ => false,
        };
        if !same {
            wrong.push(format!("{name}\n  expected {expected}\n  got      {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn two_documents() -> Facts {
    facts(&json!({
        "node": [["a", "document"], ["b", "document"]],
        "prop": [["a", "title", "Введение"], ["b", "title", "Intro"]],
        "edge": [["links_to", "a", "a"], ["links_to", "a", "b"], ["links_to", "b", "a"]],
    }))
}

fn keys(program: &str) -> Vec<String> {
    let mut out: Vec<String> = findings(program, two_documents())
        .unwrap()
        .iter()
        .map(|r| match &r[0] {
            Value::Text(s) => s.to_string(),
            v => format!("{v:?}"),
        })
        .collect();
    out.sort();
    out
}

#[test]
fn a_negated_match_negates() {
    assert_eq!(
        keys(r#"finding(X) :- node(X, _), not match(X, "b")."#),
        ["a"]
    );
}

#[test]
fn text_outside_ascii_is_kept() {
    assert_eq!(
        keys(r#"finding(X) :- prop(X, "title", "Введение")."#),
        ["a"]
    );
    assert_eq!(
        keys(r#"finding(X) :- prop(X, "title", T), match(T, "введ")."#),
        ["a"]
    );
}

#[test]
fn a_count_is_compared_with_the_value_its_variable_has() {
    let program = r#"finding(X) :- node(X, _), N = count(Y : edge("links_to", X, Y)), N = 1."#;
    assert_eq!(keys(program), ["b"]);
}

#[test]
fn a_text_differs_from_a_number() {
    assert_eq!(keys("finding(X) :- node(X, _), X != 1."), ["a", "b"]);
}

#[test]
fn an_unreadable_regular_expression_is_the_rules_error() {
    let e = findings(
        r#"finding(X) :- node(X, _), match(X, "(")."#,
        two_documents(),
    )
    .unwrap_err();
    assert!(e.starts_with("match: `(`: "), "{e}");
}

#[test]
fn a_wildcard_where_a_value_is_needed_is_an_error() {
    for program in [
        "finding(_) :- node(_, _).",
        "finding(X) :- node(X, _), X != _.",
        "finding(X) :- node(X, _), match(_, \"a\").",
    ] {
        let e = parse(program).unwrap_err();
        assert!(e.0.contains("`_` has no value"), "{program}: {e}");
    }
}

#[test]
fn a_run_stops_at_its_budget() {
    let wide =
        parse("p(A, B, C) :- node(A, _), node(B, _), node(C, _).\nfinding(A) :- p(A, _, _).");
    let wide = wide.unwrap();
    let few = Budget {
        derived_facts: 3,
        ..Budget::default()
    };
    let e = run(&wide, two_documents(), few).unwrap_err();
    assert!(e.0.contains("more than 3 derived facts"), "{e}");
    let short = Budget {
        time: Duration::ZERO,
        ..Budget::default()
    };
    let e = run(&wide, two_documents(), short).unwrap_err();
    assert!(e.0.contains("ran out of time"), "{e}");
}

#[test]
fn a_graph_gives_its_facts() {
    let payload = |v: Json| v.as_object().unwrap().clone();
    let mut view = GraphView::default();
    view.nodes.insert(
        "fr-1".to_owned(),
        Node {
            node_type: "requirement".to_owned(),
            name: Some("One".to_owned()),
            payload: payload(json!({
                "path": "docs/PRD.md", "line": 3, "done": true, "unit": ["u1", "u2"],
                "provenance": {"method": "deterministic"}, "priority": null,
            })),
        },
    );
    view.edges.push(Edge {
        edge_type: "links_to".to_owned(),
        src: "sec:docs/a.md#x".to_owned(),
        dst: "doc:docs/b.md".to_owned(),
        discriminator: None,
        payload: payload(json!({"line": 7, "lines": [7]})),
    });
    let expected = json!({
        "node": [["fr-1", "requirement"]],
        "prop": [["fr-1", "path", "docs/PRD.md"], ["fr-1", "line", 3], ["fr-1", "done", "true"],
                 ["fr-1", "unit", "u1"], ["fr-1", "unit", "u2"], ["fr-1", "name", "One"]],
        "edge": [["links_to", "sec:docs/a.md#x", "doc:docs/b.md"]],
        "edge_prop": [["links_to", "sec:docs/a.md#x", "doc:docs/b.md", "line", 7]],
        "in_doc": [["fr-1", "doc:docs/PRD.md"], ["sec:docs/a.md#x", "doc:docs/a.md"],
                   ["doc:docs/b.md", "doc:docs/b.md"]],
    });
    assert_eq!(facts_of(&view), facts(&expected));
}

#[test]
fn a_missing_comparison_is_named() {
    let e = parse("finding(X) :- node(X, _), X X.").unwrap_err();
    assert_eq!(
        e.0,
        "line 1: expected a comparison (= != < <= > >=), found `X`"
    );
}
