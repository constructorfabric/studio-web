//! A repository's graph: the Python engine's recorded answers, then what
//! differs on purpose.
//!
//! To compare over a whole repository, unpacked at the same commit:
//!
//! ```text
//! python golden/record.py <Python engine> graph <repository> <commit> /tmp/graph.json docs
//! git -C <repository> archive <commit> | tar -x -C /tmp/unpacked
//! GRAPH=/tmp/graph.json UNPACKED=/tmp/unpacked cargo test --release --test project -- --ignored
//! ```

mod common;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use common::{Unpacked, files};
use serde_json::{Value as Json, json};
use spec_graph_engine::profile::Profile;
use spec_graph_engine::project::{Place, Projection, project, project_all};

/// What differs from the recorded graph, a line for each node or edge.
fn differences(root: PathBuf, golden: &Json) -> Vec<String> {
    let text = |v: &Json| v.as_str().unwrap().to_owned();
    let repository = Unpacked {
        root,
        revision: text(&golden["revision"]),
        files: golden["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect(),
    };
    let mut layout = None;
    let mut places = Vec::new();
    for p in golden["places"].as_array().unwrap() {
        let folder = text(&p[1]);
        layout = p[2].as_str();
        places.push(match layout {
            Some(documents) => Place {
                name: text(&p[0]),
                folder,
                documents: vec![documents.to_owned()],
                others: Vec::new(),
            },
            None => Place::gear(&folder),
        });
    }
    let parts = project_all(&repository, &places, &Profile::preset(layout), true).unwrap();
    let mut warnings: Vec<String> = parts.iter().flat_map(|p| p.warnings.clone()).collect();
    warnings.sort();
    let view = Projection::view(parts);
    let mut out = Vec::new();
    let mut compare = |got: BTreeMap<String, Json>, expected: BTreeMap<String, Json>| {
        assert!(!expected.is_empty());
        for key in got
            .keys()
            .chain(expected.keys().filter(|k| !got.contains_key(*k)))
        {
            if got.get(key) != expected.get(key) {
                let shown = |v: Option<&Json>| v.map_or("nothing".to_owned(), ToString::to_string);
                let (expected, got) = (shown(expected.get(key)), shown(got.get(key)));
                out.push(format!("{key}\n  expected {expected}\n  got      {got}"));
            }
        }
    };
    let nodes = view.nodes.iter().map(|(k, n)| {
        let mut payload = n.payload.clone();
        assert!(payload.remove("provenance").is_some());
        (k.clone(), json!([n.node_type, n.name, payload]))
    });
    let recorded = golden["nodes"].as_object().unwrap();
    compare(
        nodes.collect(),
        recorded
            .iter()
            .map(|(k, n)| (k.clone(), n.clone()))
            .collect(),
    );
    // two gears may state one edge: counted, so that both are compared
    let numbered = |edges: Vec<Json>| {
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut out = BTreeMap::new();
        for e in edges {
            let key = format!("{} {} -> {} {}", e[0], e[1], e[2], e[3]);
            let n = seen.entry(key.clone()).or_default();
            *n += 1;
            out.insert(format!("{key} #{n}"), e[4].clone());
        }
        out
    };
    let edges = view
        .edges
        .iter()
        .map(|e| json!([e.edge_type, e.src, e.dst, e.discriminator, e.payload]));
    compare(
        numbered(edges.collect()),
        numbered(golden["edges"].as_array().unwrap().clone()),
    );
    if json!(warnings) != golden["warnings"] {
        out.push(format!(
            "warnings\n  expected {}\n  got      {}",
            golden["warnings"],
            json!(warnings)
        ));
    }
    println!(
        "{} nodes, {} edges, {} differences",
        view.nodes.len(),
        view.edges.len(),
        out.len()
    );
    out
}

fn sample() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/golden/repository"))
}

#[test]
fn a_graph_is_the_one_the_python_engine_made() {
    let golden: Json = serde_json::from_str(include_str!("golden/project.json")).unwrap();
    for layout in ["gears", "documents"] {
        let wrong = differences(sample(), &golden[layout]);
        assert!(wrong.is_empty(), "{layout}\n{}", wrong.join("\n"));
    }
}

#[test]
#[ignore = "needs a repository's recorded graph in $GRAPH and its files in $UNPACKED"]
fn a_repositorys_graph_is_the_one_the_python_engine_made() {
    let golden = std::fs::read_to_string(std::env::var("GRAPH").expect("$GRAPH")).unwrap();
    let golden: Json = serde_json::from_str(&golden).unwrap();
    let wrong = differences(
        std::env::var("UNPACKED").expect("$UNPACKED").into(),
        &golden,
    );
    assert!(
        wrong.is_empty(),
        "{}",
        wrong[..wrong.len().min(20)].join("\n")
    );
}

fn shop() -> Place {
    Place {
        name: "shop".into(),
        folder: String::new(),
        documents: vec!["docs".into()],
        others: Vec::new(),
    }
}

#[test]
fn a_node_says_where_it_comes_from() {
    let files = files(&[("docs/a.md", "# A\n")]);
    let p = project(
        &files,
        &shop(),
        &Profile::preset(Some("docs")),
        true,
        &HashMap::new(),
    )
    .unwrap();
    let provenance = &p.nodes["doc:docs/a.md"].payload["provenance"];
    assert_eq!(provenance["produced_at"], "2026-12-23T09:00:00Z");
    assert_eq!(provenance["method"], "deterministic");
}

#[test]
fn without_the_markup_documents_and_links_remain() {
    let text = "# P\n\n**ID**: `cpt-shop-fr-pay`\n\n[a](a.md)\n";
    let files = files(&[
        ("docs/PRD.md", text),
        ("src/a.rs", "// `cpt-shop-fr-pay`\n"),
    ]);
    let p = project(
        &files,
        &shop(),
        &Profile::preset(Some("docs")),
        false,
        &HashMap::new(),
    )
    .unwrap();
    assert_eq!(
        p.nodes.keys().collect::<Vec<_>>(),
        ["doc:docs/PRD.md", "sec:docs/PRD.md#p"]
    );
    assert!(
        Projection::view(vec![p])
            .edges
            .iter()
            .any(|e| e.edge_type == "links_to")
    );
}

/// The Python engine quoted a missing status as `status: None`.
#[test]
fn a_supersession_quotes_only_what_the_record_says() {
    let old = "---\nsuperseded_by: ADR-0002\n---\n# One\n";
    let files = files(&[
        ("docs/adr/0001-a.md", old),
        ("docs/adr/0002-b.md", "# Two\n"),
    ]);
    let p = project(
        &files,
        &shop(),
        &Profile::preset(Some("docs")),
        true,
        &HashMap::new(),
    )
    .unwrap();
    let edges = Projection::view(vec![p]).edges;
    let supersedes = edges.iter().find(|e| e.edge_type == "supersedes").unwrap();
    assert_eq!(supersedes.payload["quote"], "superseded_by: ADR-0002");
}
