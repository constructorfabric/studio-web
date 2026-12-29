//! Reading documents and code: the Python engine's recorded answers, then what
//! differs on purpose.
//!
//! To compare over a whole repository:
//!
//! ```text
//! python golden/record.py <Python engine> text <repository> <commit> /tmp/answers.json
//! ANSWERS=/tmp/answers.json cargo test --release --test text -- --ignored
//! ```

use std::collections::{BTreeMap, HashMap};

use fancy_regex::Regex;
use serde_json::{Value as Json, json};
use spec_graph_engine::text::document::{Document, anchor, resolve};
use spec_graph_engine::text::ids::IdGrammar;
use spec_graph_engine::text::labels::{LABEL, labels, linked_documents, uses};

fn document(path: &str, text: &str) -> Json {
    let doc = Document::read(text);
    let grammar = IdGrammar::default();
    let ids = grammar.read_document(text);
    let label = Regex::new(LABEL).unwrap();
    let used = Regex::new(r"(?<![\w-])[A-Z][A-Z0-9]{0,7}-\d+(?![\w-])").unwrap();
    let known: BTreeMap<String, String> = used
        .find_iter(text)
        .map(|m| m.unwrap().as_str().to_owned())
        .map(|l| (l.clone(), format!("id of {l}")))
        .collect();
    let known: HashMap<&str, &str> = known
        .iter()
        .map(|(l, i)| (l.as_str(), i.as_str()))
        .collect();
    let is_requirement = |id: &str| id.split('-').any(|t| t == "fr");
    json!({
        "front_matter": doc.front_matter,
        "headings": doc.headings.iter()
            .map(|h| json!([h.line, h.level, h.title, h.anchor, h.text])).collect::<Vec<_>>(),
        "anchors": doc.anchors,
        "status": doc.status,
        "links": doc.links.iter()
            .map(|l| json!([l.line, l.image, l.text, l.target, resolve(path, &l.target)])).collect::<Vec<_>>(),
        "title": ids.title,
        "definitions": ids.definitions.iter().map(|d| json!({
            "id": d.id, "line": d.line, "quote": d.quote, "task": d.task, "done": d.done, "priority": d.priority,
            "heading": d.heading, "heading_level": d.level, "block": d.block,
        })).collect::<Vec<_>>(),
        "references": ids.references.iter().map(|r| json!({
            "id": r.id, "line": r.line, "owner": r.owner, "task": r.task, "done": r.done,
            "in_table": r.in_table, "text": r.text,
        })).collect::<Vec<_>>(),
        "steps": ids.steps.iter().map(|s| json!({
            "parent": s.parent, "inst": s.inst, "line": s.line, "done": s.done, "phase": s.phase,
            "text": s.text, "quote": s.quote,
        })).collect::<Vec<_>>(),
        "linked_definitions": ids.linked_definitions,
        "labels": labels(&ids.definitions, is_requirement, &label),
        "linked_documents": linked_documents(path, text),
        "uses": uses(text, &known, &grammar).iter()
            .map(|u| json!([u.line, u.label, u.id, u.row, ids.owner_of(u.line).map(|d| &d.id)])).collect::<Vec<_>>(),
    })
}

fn code(text: &str) -> Json {
    let ids = IdGrammar::default().read_code(text, &[]);
    json!({
        "markers": ids.markers.iter().map(|m| json!({
            "id": m.id, "kind": m.kind, "phase": m.phase, "inst": m.inst, "line_begin": m.first_line,
            "line_end": m.last_line, "balanced": m.balanced,
        })).collect::<Vec<_>>(),
        "mentions": ids.mentions,
        "malformed": ids.malformed,
    })
}

/// What is read otherwise than recorded, a line for each part.
fn differences(path: &str, text: &str, expected: &Json) -> Vec<String> {
    let is_document = std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e == "md");
    let got = if is_document {
        document(path, text)
    } else {
        code(text)
    };
    let parts = got.as_object().unwrap();
    assert_eq!(parts.len(), expected.as_object().unwrap().len());
    let mut out = Vec::new();
    for (part, got) in parts {
        let expected = &expected[part];
        if got == expected {
            continue;
        }
        // the first item that differs says more than the whole list
        let (got, expected) = match (got.as_array(), expected.as_array()) {
            (Some(g), Some(e)) => {
                let at = (0..).find(|i| g.get(*i) != e.get(*i)).unwrap_or_default();
                (g.get(at).cloned(), e.get(at).cloned())
            }
            _ => (Some(got.clone()), Some(expected.clone())),
        };
        let shown = |v: Option<Json>| v.map_or("nothing".to_owned(), |v| v.to_string());
        out.push(format!(
            "{path}: {part}\n  expected {}\n  got      {}",
            shown(expected),
            shown(got)
        ));
    }
    out
}

#[test]
fn reads_as_the_python_engine_did() {
    let golden: Json = serde_json::from_str(include_str!("golden/text.json")).unwrap();
    let files = [
        ("PRD.md", include_str!("../golden/text/PRD.md")),
        ("DESIGN.md", include_str!("../golden/text/DESIGN.md")),
        ("price.rs.txt", include_str!("../golden/text/price.rs.txt")),
    ];
    assert_eq!(golden.as_object().unwrap().len(), files.len());
    let wrong: Vec<String> = files
        .iter()
        .flat_map(|(name, text)| differences(&format!("docs/{name}"), text, &golden[name]))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
#[ignore = "needs a repository's recorded answers in $ANSWERS"]
fn reads_a_repository_as_the_python_engine_did() {
    let answers = std::fs::read_to_string(std::env::var("ANSWERS").expect("$ANSWERS")).unwrap();
    let answers: BTreeMap<String, Json> = serde_json::from_str(&answers).unwrap();
    assert!(!answers.is_empty());
    let wrong: Vec<String> = answers
        .iter()
        .flat_map(|(path, file)| differences(path, file["text"].as_str().unwrap(), &file["says"]))
        .collect();
    println!("{} files, {} differences", answers.len(), wrong.len());
    assert!(
        wrong.is_empty(),
        "{}",
        wrong[..wrong.len().min(20)].join("\n")
    );
}

#[test]
fn lines_are_numbered_as_an_editor_numbers_them() {
    let text = "# T\r\n\u{c}\r\na\u{2028}b\r\n**ID**: `cpt-x-fr-one`\r\n";
    assert_eq!(
        IdGrammar::default().read_document(text).definitions[0].line,
        4
    );
    assert_eq!(
        Document::read(text).headings[0].text,
        "a b **ID**: `cpt-x-fr-one`"
    );
}

#[test]
fn a_link_from_the_root_names_a_document() {
    let linked = linked_documents("docs/a/DESIGN.md", "[PRD](/docs/PRD.md) [ADR](../ADR/1.md)");
    assert_eq!(
        linked.into_iter().collect::<Vec<_>>(),
        ["docs/ADR/1.md", "docs/PRD.md"]
    );
}

#[test]
fn a_project_writes_ids_its_own_way() {
    let grammar = IdGrammar::new(r"REQ-(?:[A-Z]+)-\d+").unwrap();
    let ids = grammar.read_document("**ID**: `REQ-PAY-1`\n\nNeeds `REQ-PAY-2`.\n");
    assert_eq!(ids.definitions[0].id, "REQ-PAY-1");
    assert_eq!(ids.references[0].id, "REQ-PAY-2");
    assert!(IdGrammar::new("(").is_err());
    let python = grammar.read_code("# `REQ-PAY-1`\n// `REQ-PAY-2`\n", &["#"]);
    assert_eq!(python.mentions.keys().collect::<Vec<_>>(), ["REQ-PAY-1"]);
}

#[test]
fn an_anchor_is_the_one_github_makes() {
    for (title, expected) in [
        ("1. Goals & scope", "1-goals--scope"),
        ("`code` and [a link](x.md)", "code-and-a-link"),
        ("Требования (v2)", "требования-v2"),
    ] {
        assert_eq!(anchor(title), expected);
    }
}

#[test]
fn a_definition_may_end_with_a_remark() {
    let ids = |text: &str| {
        let read = IdGrammar::default().read_document(text);
        let ids = read.definitions.into_iter().map(|d| (d.id, d.priority));
        ids.collect::<Vec<_>>()
    };
    let defined = vec![("cpt-shop-fr-pay".to_owned(), Some("p1".to_owned()))];
    assert_eq!(
        ids("- [ ] `p1` - **ID**: `cpt-shop-fr-pay` (approved)\n"),
        defined
    );
    assert_eq!(ids("- [ ] `p1` - **ID**: `cpt-shop-fr-pay`\n"), defined);
    // a sentence that goes on is no definition
    assert_eq!(ids("**ID**: `cpt-shop-fr-pay` is named here\n"), []);
}
