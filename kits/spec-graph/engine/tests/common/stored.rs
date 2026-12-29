//! Filling a storage as the engine does: for [`super::memory::Memory`] here and
//! for graph-storage in the kit's gear (`backend/src/graph_tests.rs`).

use serde_json::Value as Json;
use spec_graph_engine::index::{Found, clear_others, index, keep_findings, make_way};
use spec_graph_engine::ontology::ontology;
use spec_graph_engine::project::Repository;
use spec_graph_engine::rules::{Scope, Settings, check, graphs};
use spec_graph_engine::storage::{Batch, NewEdge, Row, Storage};

/// What an `index` run does.
pub async fn indexed<S: Storage>(
    storage: &S,
    repository: &dyn Repository,
    scope: &Scope,
    at: &str,
    run: i64,
) {
    let places = graphs(repository, scope, Settings::default()).unwrap();
    make_way(storage, &places, run).await.unwrap();
    let names: Vec<String> = places.iter().map(|(name, _)| name.clone()).collect();
    for (place, graph) in places {
        index(storage, &place, graph, run).await.unwrap();
    }
    let check = check(repository, scope, Settings::default()).unwrap();
    let found = Found {
        findings: &check.findings,
        label: "p/rules",
        revision: repository.revision(),
        at,
    };
    keep_findings(storage, found, &check.graph, &check.registry)
        .await
        .unwrap();
    let kept: Vec<&str> = names.iter().map(String::as_str).collect();
    clear_others(storage, &kept, run + 1).await.unwrap();
}

/// What the models wrote between two runs, from `golden/stored.json`.
pub fn judged(case: &Json) -> Batch {
    let text = |v: &Json| v.as_str().unwrap().to_owned();
    let payload = |v: &Json| v["payload"].as_object().unwrap().clone();
    let nodes = case["nodes"].as_array().unwrap().iter().map(|n| Row {
        key: text(&n["node_key"]),
        type_id: ontology().nodes[n["type"].as_str().unwrap()].id.clone(),
        name: Some(text(&n["name"])),
        payload: payload(n),
    });
    let edges = case["edges"].as_array().unwrap().iter().map(|e| NewEdge {
        type_id: ontology().edges[e["type"].as_str().unwrap()].id.clone(),
        src: text(&e["src_node_key"]),
        dst: text(&e["dst_node_key"]),
        discriminator: e["discriminator"].as_str().map(str::to_owned),
        payload: payload(e),
    });
    Batch {
        nodes: nodes.collect(),
        edges: edges.collect(),
        replace: None,
    }
}
