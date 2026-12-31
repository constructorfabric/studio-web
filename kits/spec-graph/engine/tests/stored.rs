//! The graph in its storage: what the Python engine wrote there and read from
//! it, then what differs on purpose. The recording is changed where a finding in
//! code cites its file, which the Python engine left to a phantom.
//!
//! To compare over a whole repository, unpacked at the same commit:
//!
//! ```text
//! python golden/record.py <Python engine> stored <repository> <commit> /tmp/stored.json docs
//! git -C <repository> archive <commit> | tar -x -C /tmp/unpacked
//! STORED=/tmp/stored.json UNPACKED=/tmp/unpacked cargo test --release --test stored -- --ignored
//! ```

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use common::memory::{Memory, now};
use common::stored::{indexed, judged};
use common::{Changed, files, scope, texts, unordered, unpacked};
use serde_json::{Value as Json, json};
use spec_graph_engine::explore::{
    neighbors, node, ontology_with_counts, overview, search, subgraph,
};
use spec_graph_engine::graph::Payload;
use spec_graph_engine::index::index;
use spec_graph_engine::ontology::{Undefined, name, ontology};
use spec_graph_engine::project::Repository;
use spec_graph_engine::rules::{
    Decided, Dismissal, Origin, Outcome, Scope, Settings, check, graphs,
};
use spec_graph_engine::storage::{Batch, Direction, NewEdge, Row, Storage, StorageError};
use spec_graph_engine::stored::{
    fingerprints, judgments, metrics, model_findings, still_true, stored_findings,
};

fn decided(ask: &Json) -> Decided {
    let mut out = Decided::default();
    for fingerprint in ask.get("dismissed").map(texts).unwrap_or_default() {
        let dismissal = Dismissal {
            fingerprint: fingerprint.clone(),
            reason: String::new(),
            by: None,
            at: None,
            from: Origin::Service,
        };
        out.dismissed.insert(fingerprint, dismissal);
    }
    out
}

/// Checks each answer of the screens against the recorded one.
fn answers(storage: &Memory, ask: &Json, golden: &Json) {
    let names = |types: &[&str]| types.iter().map(ToString::to_string).collect::<Vec<_>>();
    let same = |what: &str, got: Json| {
        let expected = &golden[what];
        assert!(!expected.is_null(), "{what} is not recorded");
        if let (Some(got), Some(expected)) = (got.as_object(), expected.as_object()) {
            for (field, expected) in expected {
                assert_eq!(got.get(field), Some(expected), "{what}: {field}");
            }
        }
        assert_eq!(&got, expected, "{what}");
    };
    let keys = texts(&ask["keys"]);
    let each = |answer: &dyn Fn(&str) -> Json| -> Json {
        keys.iter().map(|k| (k.clone(), answer(k))).collect()
    };
    same(
        "ontology",
        json!(now(ontology_with_counts(storage)).unwrap()),
    );

    // edges come in the order the nodes are asked about, some at a time
    let drawn = |mut picture: Json| {
        let edges = picture["edges"].as_array_mut().unwrap();
        edges.sort_by_key(ToString::to_string);
        picture
    };
    let mut everything = golden.clone();
    for (what, types, limit) in [
        ("overview", names(&[]), 4000),
        ("overview of some", names(&["document", "section"]), 20),
    ] {
        let got = json!(now(overview(storage, &types, limit)).unwrap());
        let (got, mut expected) = (drawn(got), drawn(everything[what].take()));
        // the Python engine drew the facts' concepts too: thousands of dots with no line between
        let shown = expected["types"].as_array_mut().unwrap();
        shown.retain(|t| t != "concept");
        for (field, expected) in expected.as_object().unwrap() {
            assert_eq!(&got[field], expected, "{what}: {field}");
        }
    }

    // the Python engine gave a node of the storage's own type that type's whole id
    let mut expected = golden["node"].clone();
    for shown in expected.as_object_mut().unwrap().values_mut() {
        shown["type"] = name(shown["type"].as_str().unwrap()).into();
    }
    assert_eq!(each(&|k| json!(now(node(storage, k)).unwrap())), expected);
    for (what, way) in [("neighbors", ""), ("incoming", "incoming")] {
        let way = Direction::named(way);
        same(
            what,
            each(&|k| json!(now(neighbors(storage, k, way, &[])).unwrap())),
        );
    }
    same(
        "subgraph",
        each(&|k| json!(now(subgraph(storage, k, 2, &[], &[], 300)).unwrap())),
    );
    let some = names(&["document", "requirement"]);
    same(
        "subgraph of some",
        each(&|k| json!(now(subgraph(storage, k, 3, &some, &[], 10)).unwrap())),
    );
    let types = names(&["requirement", "section"]);
    let queries = texts(&ask["queries"]);
    let hits = queries.iter().map(|q| {
        let hits = now(search(storage, q, &types, 5)).unwrap();
        (q.clone(), json!(hits))
    });
    same("search", hits.collect());

    let mut got = json!(now(stored_findings(storage, &decided(ask), 200)).unwrap());
    let mut expected = golden["findings"].clone();
    assert_eq!(
        unordered(&got["documents"].take()),
        unordered(&expected["documents"].take())
    );
    // the Python engine only counts the dismissed
    let dismissed = got.as_object_mut().unwrap().remove("dismissed_documents");
    let dismissed = dismissed.map_or(0, |d| d.as_array().unwrap().len());
    assert_eq!(dismissed > 0, got["dismissed"] != 0);
    assert_eq!(got, expected);
    same(
        "metrics",
        json!(now(metrics(storage, "p", &Decided::default())).unwrap()),
    );
}

fn without_provenance(mut payload: Payload) -> Payload {
    payload.remove("provenance");
    payload
}

/// One thing is not as the Python engine recorded it: it lost a link to a
/// document that was deleted, and here the link ends at a phantom, as any link
/// that leads nowhere does.
#[test]
fn an_indexed_graph_holds_and_answers_what_it_did_in_the_python_engine() {
    let golden: Json = serde_json::from_str(include_str!("golden/stored.json")).unwrap();
    let case: Json = serde_json::from_str(include_str!("../golden/stored.json")).unwrap();
    let change: Json = serde_json::from_str(include_str!("../golden/change.json")).unwrap();
    let runs = golden["runs"].as_array().unwrap();
    let before = unpacked(&common::faults(), &runs[0]);
    let after = Changed {
        faults: unpacked(&common::faults(), &runs[1]),
        files: serde_json::from_value(change["files"].clone()).unwrap(),
    };
    let repositories: [&dyn Repository; 2] = [&before, &after];
    let (storage, scope) = (Memory::default(), scope(&golden["scope"]));
    for (i, repository) in repositories.into_iter().enumerate() {
        let run = i64::try_from(i).unwrap() + 1;
        now(indexed(
            &storage,
            repository,
            &scope,
            &format!("2026-12-23T1{i}:00:00Z"),
            run,
        ));
        if i == 0 {
            now(storage.write(judged(&case))).unwrap();
        }
        {
            let tables = storage.tables();
            let nodes: BTreeMap<_, _> = tables
                .rows
                .iter()
                .map(|(k, r)| {
                    (
                        k,
                        json!([r.type_id, r.name, without_provenance(r.payload.clone())]),
                    )
                })
                .collect();
            let recorded = runs[i]["nodes"].as_object().unwrap();
            for (key, expected) in recorded {
                assert_eq!(nodes.get(key), Some(expected), "{key}");
            }
            assert_eq!(nodes.len(), recorded.len());
            let edges: BTreeMap<_, _> = tables
                .links
                .iter()
                .map(|(k, (_, p))| (k, json!(without_provenance(p.clone()))))
                .collect();
            let recorded = runs[i]["edges"].as_object().unwrap();
            for (key, expected) in recorded {
                assert_eq!(edges.get(key), Some(expected), "{key}");
            }
            assert_eq!(edges.len(), recorded.len());
        }
        answers(&storage, &case["ask"], &runs[i]["answers"]);
    }
}

#[test]
#[ignore = "needs recorded answers in $STORED and the repository's files in $UNPACKED"]
fn a_repositorys_graph_answers_what_it_did_in_the_python_engine() {
    let at = |name: &str| PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("${name}")));
    let golden: Json =
        serde_json::from_str(&std::fs::read_to_string(at("STORED")).unwrap()).unwrap();
    let repository = unpacked(&at("UNPACKED"), &golden);
    let storage = Memory::default();
    let scope = scope(&golden["scope"]);
    now(indexed(
        &storage,
        &repository,
        &scope,
        "2026-12-23T09:00:00Z",
        1,
    ));
    answers(&storage, &golden["ask"], &golden["answers"]);
    let tables = storage.tables();
    println!(
        "{} nodes, {} edges, {} keys asked about",
        tables.rows.len(),
        tables.links.len(),
        golden["ask"]["keys"].as_array().unwrap().len()
    );
}

fn docs() -> Scope {
    Scope::Documents {
        project: "p".into(),
        folders: vec!["docs".into()],
        gears: Vec::new(),
    }
}

#[test]
fn a_batch_too_slow_to_embed_is_sent_in_smaller_ones() {
    use std::fmt::Write;
    let mut page = String::new();
    for i in 0..150 {
        write!(page, "# Part {i}\n\nText.\n\n").unwrap();
    }
    let repository = files(&[("docs/README.md", &page)]);
    let storage = Memory::default();
    storage.tables().slow_over = Some(30);
    let (place, graph) = graphs(&repository, &docs(), Settings::default())
        .unwrap()
        .remove(0);
    now(index(&storage, &place, graph.clone(), 1)).unwrap();
    // the last one, with the scope to replace, has nothing new
    let all = graph.nodes.len();
    assert_eq!(storage.tables().batches[..4], [100, 50, 25, 25]);
    assert_eq!(storage.tables().batches.last(), Some(&all));
    assert_eq!(storage.tables().rows.len(), all);

    let stuck = Memory::default();
    stuck.tables().slow_over = Some(0);
    let end = now(index(&stuck, &place, graph, 1));
    assert!(matches!(end, Err(StorageError::OutOfTime)));
    assert_eq!(stuck.tables().batches, [100, 50, 25, 12, 10]);
}

/// The storage has seconds for a batch: a large place is written in parts.
#[test]
fn a_large_place_is_written_in_parts_and_divided_anew_as_it_grows() {
    use std::fmt::Write;
    let part = |many: usize| {
        let mut page = "# Start\n\nSee [the last](#part-0) and [nowhere](#gone).\n\n".to_owned();
        for i in 0..many {
            write!(page, "# Part {i}\n\nAfter [it](#part-{}).\n\n", i / 2).unwrap();
        }
        files(&[("docs/README.md", &page)])
    };
    let storage = Memory::default();
    let mut at = 0;
    for (many, scopes) in [(20, 1), (2500, 4), (2400, 4), (1500, 2), (20, 1)] {
        at += 10;
        let repository = part(many);
        let time = format!("2026-12-23T09:{at}:00Z");
        now(indexed(&storage, &repository, &docs(), &time, at));
        let (_, graph) = graphs(&repository, &docs(), Settings::default())
            .unwrap()
            .remove(0);
        let tables = storage.tables();
        let of = |r: &&Row| {
            r.payload
                .get("scope")
                .is_some_and(|s| s.as_str().unwrap().starts_with("gear:"))
        };
        let written: Vec<&Row> = tables.rows.values().filter(of).collect();
        assert_eq!(written.len(), graph.nodes.len());
        let held: BTreeSet<&str> = written
            .iter()
            .map(|r| r.payload["scope"].as_str().unwrap())
            .collect();
        assert_eq!(held.len(), scopes, "{many}: {held:?}");
        let stated = tables
            .links
            .values()
            .filter(|(l, _)| l.type_id.contains("static_edge"));
        assert_eq!(stated.count(), graph.edges.len(), "{many}");
    }
}

/// In the Python engine the second took the first one's place.
#[test]
fn two_places_in_one_section_are_both_kept() {
    let page = "# Pay\n\n- [ ] `p1` - **ID**: `cpt-cf-pay-fr-a`\n\n- [ ] `p1` - **ID**: `cpt-cf-pay-fr-a`\n";
    let repository = files(&[("gears/pay/docs/PRD.md", page)]);
    let storage = Memory::default();
    let scope = Scope::Gears(vec!["gears/pay".into()]);
    now(indexed(
        &storage,
        &repository,
        &scope,
        "2026-12-23T09:00:00Z",
        1,
    ));
    let found = now(stored_findings(&storage, &Decided::default(), 200)).unwrap();
    let twice = found
        .documents
        .iter()
        .flat_map(|d| &d.findings)
        .find(|f| f.rule == "id.unique");
    let twice = twice.unwrap();
    let section = twice.anchor.section.as_deref();
    assert_eq!((section, twice.anchor.line_start), (Some("pay"), Some(3)));
    assert_eq!(twice.related[0].anchor.line_start, Some(5));
}

/// A conflict is between its first two sides, whatever comes first in the storage.
#[test]
fn a_conflicts_two_sides_are_the_first_by_name() {
    let storage = Memory::default();
    let fields = |v: Json| v.as_object().unwrap().clone();
    let finding = Row {
        key: "finding:x:1".into(),
        type_id: ontology().nodes["finding"].id.clone(),
        name: None,
        payload: fields(json!({"scope": "findings:p/rules", "rule": "stale.superseded"})),
    };
    let sides = [
        ("sec:b.md#z", "b.md", "a"),
        ("sec:c.md#y", "c.md", "b"),
        ("sec:b.md#a", "b.md", "c"),
    ];
    let edges = sides.map(|(section, path, side)| NewEdge {
        type_id: ontology().edges["finding_cites"].id.clone(),
        src: finding.key.clone(),
        dst: section.to_owned(),
        discriminator: Some(side.to_owned()),
        payload: fields(json!({"role": format!("side_{side}"), "path": path})),
    });
    let batch = Batch {
        nodes: vec![finding.clone()],
        edges: edges.to_vec(),
        replace: None,
    };
    now(storage.write(batch)).unwrap();
    let pairs = now(metrics(&storage, "p", &Decided::default()))
        .unwrap()
        .conflicting_pairs;
    assert_eq!((pairs.pairs, pairs.same_document), (1, 0));
}

/// Findings of one text have one fingerprint and are kept as one.
#[test]
fn a_finding_in_several_places_is_shown_at_the_first() {
    let page = "# Guide\n\n## Zeta\n\nSee [it](#none).\n\n## Alpha\n\nSee [it](#none).\n";
    let repository = files(&[("docs/README.md", page)]);
    let storage = Memory::default();
    now(indexed(
        &storage,
        &repository,
        &docs(),
        "2026-12-23T09:00:00Z",
        1,
    ));
    let found = now(stored_findings(&storage, &Decided::default(), 200)).unwrap();
    let broken = found.documents.iter().flat_map(|d| &d.findings);
    let broken: Vec<_> = broken.filter(|f| f.rule == "anchor.resolves").collect();
    let lines = |f: &spec_graph_engine::rules::SpecFinding| {
        let related = f.related.iter().map(|r| r.anchor.line_start);
        (f.anchor.line_start, related.collect::<Vec<_>>())
    };
    assert_eq!(broken.len(), 1);
    assert_eq!(lines(broken[0]), (Some(5), vec![Some(9)]));
}

/// The storage refuses an edge that another place has brought. The Python engine
/// was refused so.
#[test]
fn code_of_a_gear_inside_another_is_the_inner_ones() {
    let page = "# Pay\n\n- [ ] `p1` - **ID**: `cpt-cf-pay-algo-a`\n";
    let repository = files(&[
        ("gears/pay/docs/PRD.md", page),
        ("gears/pay/sdk/docs/PRD.md", "# SDK\n"),
        (
            "gears/pay/sdk/src/lib.rs",
            "// @cpt-algo:cpt-cf-pay-algo-a:p1\n",
        ),
    ]);
    let scope = |gears: &[&str]| Scope::Gears(gears.iter().map(ToString::to_string).collect());
    let storage = Memory::default();
    let (alone, both) = (
        scope(&["gears/pay"]),
        scope(&["gears/pay/sdk", "gears/pay"]),
    );
    let links = || {
        let tables = storage.tables();
        let ends = tables.links.values().map(|(l, _)| (&l.src, &l.dst));
        ends.filter(|(a, b)| a.starts_with("code:") || b.starts_with("code:"))
            .count()
    };
    let at = "2026-12-23T09:00:00Z";
    now(indexed(&storage, &repository, &alone, at, 1));
    let before = links();
    assert!(before > 0);
    // the outer one lets go of what it brought alone
    now(indexed(&storage, &repository, &both, at, 2));
    now(indexed(&storage, &repository, &both, at, 3));
    assert_eq!(links(), before);
    let places = graphs(&repository, &both, Settings::default()).unwrap();
    let names: Vec<&str> = places.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["pay", "pay/sdk"]);
}

#[test]
fn a_finding_in_code_cites_the_file_and_phantoms_are_told_apart() {
    let prd = "# PRD\n\n#### Pay\n\n- [ ] `p1` - **ID**: `cpt-cf-pay-fr-take`\n\nSee \
               `cpt-cf-pay-fr-lost`, [a heading](#nowhere) and [a file](gone.md).\n";
    let repository = files(&[
        ("gears/pay/docs/PRD.md", prd),
        (
            "gears/pay/src/lib.rs",
            "// @cpt-algo:cpt-cf-pay-algo-gone:p1\n",
        ),
    ]);
    let scope = Scope::Gears(vec!["gears/pay".to_owned()]);
    let storage = Memory::default();
    let at = "2026-12-23T09:00:00Z";
    now(indexed(&storage, &repository, &scope, at, 1));
    let code = now(neighbors(
        &storage,
        "code:gears/pay/src/lib.rs",
        Direction::In,
        &[],
    ));
    assert_eq!(code.unwrap().incoming["finding_cites"].len(), 1);
    let read = now(ontology_with_counts(&storage)).unwrap();
    assert_eq!(
        read.undefined,
        Some(Undefined {
            markers: 1,
            ids: 1,
            headings: 1,
            files: 1,
        })
    );
    assert_eq!(read.counts.unwrap()["phantom_node"], 4);
    // once nothing names them they are no more, though the storage keeps the nodes
    let mended = files(&[("gears/pay/docs/PRD.md", "# PRD\n")]);
    now(indexed(
        &storage,
        &mended,
        &scope,
        "2026-12-23T10:00:00Z",
        2,
    ));
    let read = now(ontology_with_counts(&storage)).unwrap();
    assert_eq!(read.undefined, Some(Undefined::default()));
    assert!(!read.counts.unwrap().contains_key("phantom_node"));
}

/// A reference to something undefined ends at a node of the storage's own.
#[test]
fn a_node_of_an_unknown_type_goes_by_its_short_name() {
    let page = "# Pay\n\nSee [nothing](./NONE.md).\n";
    let repository = files(&[("docs/README.md", page)]);
    let storage = Memory::default();
    now(indexed(
        &storage,
        &repository,
        &docs(),
        "2026-12-23T09:00:00Z",
        1,
    ));
    let none = now(node(&storage, "doc:docs/NONE.md")).unwrap();
    assert_eq!(none.node_type, "phantom_node");
    let missing = now(subgraph(&storage, "doc:elsewhere.md", 2, &[], &[], 300));
    assert!(matches!(missing, Err(StorageError::Missing(_))));
}

/// The storage refuses a payload with a field its type does not have, or
/// without one it needs, and an edge between other types.
#[test]
fn what_is_written_fits_the_ontology() {
    let golden: Json = serde_json::from_str(include_str!("golden/stored.json")).unwrap();
    let repository = unpacked(&common::faults(), &golden["runs"][0]);
    let storage = Memory::default();
    now(indexed(
        &storage,
        &repository,
        &scope(&golden["scope"]),
        "2026-12-23T09:00:00Z",
        1,
    ));
    let tables = storage.tables();
    let types = || ontology().nodes.values().chain(ontology().edges.values());
    let fits = |type_id: &str, payload: &Payload| {
        let found = types().find(|t| t.id == type_id).unwrap();
        let schema = &found.schema["allOf"][1]["properties"]["payload"];
        for field in payload.keys() {
            assert!(
                schema["properties"].get(field).is_some(),
                "{type_id}: {field}"
            );
        }
        for field in schema["required"].as_array().into_iter().flatten() {
            let field = field.as_str().unwrap();
            assert!(payload.contains_key(field), "{type_id}: no {field}");
        }
    };
    for row in tables
        .rows
        .values()
        .filter(|r| !r.type_id.contains("phantom"))
    {
        fits(&row.type_id, &row.payload);
    }
    for (link, payload) in tables.links.values() {
        fits(&link.type_id, payload);
        let edge = ontology()
            .edges
            .values()
            .find(|t| t.id == link.type_id)
            .unwrap();
        for (end, types) in [(&link.src, &edge.from), (&link.dst, &edge.to)] {
            let end = &tables.rows[end].type_id;
            let known = types.iter().any(|t| ontology().nodes[t].id == *end);
            assert!(known || end.contains("phantom"), "{}: {end}", link.key);
        }
    }
}

/// An edge's schema names its ends' types: they are registered before it.
#[test]
fn types_are_registered_after_those_they_name() {
    let mut seen = Vec::new();
    for (id, schema) in ontology().schemas() {
        for side in ["src_types", "dst_types"] {
            for end in schema["x-gts-traits"][side]
                .as_array()
                .into_iter()
                .flatten()
            {
                assert!(seen.contains(&end.as_str().unwrap()), "{id}: {end}");
            }
        }
        seen.push(id);
    }
    assert_eq!(seen.len(), ontology().nodes.len() + ontology().edges.len());
}

/// What the realization judge wrote is applied by the next check, with no model.
#[test]
fn a_check_applies_the_judges_answers() {
    let case: Json = serde_json::from_str(include_str!("../golden/stored.json")).unwrap();
    let golden: Json = serde_json::from_str(include_str!("golden/rules.json")).unwrap();
    let repository = unpacked(&common::faults(), &golden["gears"]);
    let scope = scope(&golden["gears"]["scope"]);
    let storage = Memory::default();
    now(indexed(
        &storage,
        &repository,
        &scope,
        "2026-12-23T09:00:00Z",
        1,
    ));
    now(storage.write(judged(&case))).unwrap();
    let answers = now(judgments(&storage)).unwrap();
    let settings = Settings {
        judgments: &answers,
        ..Settings::default()
    };
    let check = check(&repository, &scope, settings).unwrap();
    let says = |id: &str| {
        let of = |v: &&spec_graph_engine::rules::Verdict| {
            v.rule == "coverage.requirement-realized" && v.subject == id
        };
        check.verdicts.iter().find(of).unwrap()
    };
    let refund = says("cpt-cf-pay-fr-refund");
    assert_eq!(
        (refund.outcome, refund.reason.as_str()),
        (
            Outcome::Pass,
            "judge: realized by cpt-cf-pay-component-till"
        )
    );
    let report = says("cpt-cf-pay-fr-report");
    assert_eq!(
        (report.outcome, report.reason.as_str()),
        (
            Outcome::Fail,
            "judge: the DESIGN prose does not realize it (read DESIGN.md:1)"
        )
    );
    let of = |f: &&spec_graph_engine::rules::Finding| f.subject == "cpt-cf-pay-fr-report";
    let finding = check.findings.iter().find(of).unwrap();
    assert_eq!(finding.source(), "llm:some-model@realization-judge/2");
    assert_eq!(finding.gate, spec_graph_engine::rules::Gate::Advise);
    // the requirement first, then what the model read
    let paths: Vec<&str> = finding.locations.iter().map(|l| l.path.as_str()).collect();
    assert_eq!(paths, ["gears/pay/docs/PRD.md", "gears/pay/docs/DESIGN.md"]);
}

#[test]
fn a_models_finding_holds_while_its_passages_do() {
    let storage = Memory::default();
    let payload = |v: Json| v.as_object().unwrap().clone();
    let finding = |name: &str| Row {
        key: format!("finding:{name}:1"),
        type_id: ontology().nodes["finding"].id.clone(),
        name: None,
        payload: payload(json!({
            "scope": "findings:p", "rule": "contradiction.value", "gate": "block", "fingerprint": name,
            "explanation": "why", "source": "llm:m@1", "revision": "0123456789abcdef",
        })),
    };
    let cite = |name: &str, lines: &str, quote: &str| NewEdge {
        type_id: ontology().edges["finding_cites"].id.clone(),
        src: format!("finding:{name}:1"),
        dst: "doc:a.md".into(),
        discriminator: Some(quote.into()),
        payload: payload(json!({"role": "at", "path": "a.md", "lines": lines, "quote": quote})),
    };
    now(storage.write(Batch {
        nodes: ["moved", "gone", "seen", "bare", "apart"]
            .map(finding)
            .into(),
        edges: vec![
            cite("moved", "1-2", "The limit is **10 MB**, no more"),
            cite("gone", "1", "The limit is 20 MB"),
            cite("seen", "1", "The limit"),
            // over an empty line
            cite("apart", "3-6", "no more.\n\n1. Per file\n2. Per day"),
        ],
        replace: None,
    }))
    .unwrap();
    let repository = files(&[(
        "a.md",
        "# Limits\n\n> The limit is `10 MB`,\n> no more.\n\n1. Per file\n2. Per day\n",
    )]);
    let found = now(model_findings(&storage)).unwrap();
    let (kept, figures) = still_true(
        found,
        &repository,
        &std::collections::HashSet::from(["seen"]),
    )
    .unwrap();
    assert_eq!(
        json!(figures),
        json!({"shown": 2, "stale": 1, "revision": ["0123456789ab"]})
    );
    assert_eq!(figures.outdated[0].1.id, "gone");
    let stored = now(fingerprints(&storage)).unwrap();
    assert_eq!((stored.len(), stored.contains("gone")), (5, true));
    let moved = kept.iter().find(|(_, f)| f.id == "moved").unwrap();
    assert_eq!(moved.0.as_deref(), Some("a.md"));
    let shown = json!(moved.1);
    assert_eq!(
        (&shown["id"], &shown["gate"], &shown["judged_at"]),
        (&json!("moved"), &json!("advise"), &json!("0123456789ab"))
    );
    assert_eq!(
        (&shown["anchor"]["line_start"], &shown["anchor"]["line_end"]),
        (&json!(3), &json!(4))
    );
}

/// A project once read as gears, then as one folder of documents.
#[test]
fn a_place_no_longer_read_leaves_the_graph() {
    let requirement = "# Pay\n\n- [ ] `p1` - **ID**: `cpt-cf-pay-fr-a`\n";
    let repository = files(&[
        ("gears/pay/docs/PRD.md", requirement),
        ("docs/README.md", "# Docs\n"),
    ]);
    let storage = Memory::default();
    let scope = Scope::Gears(vec!["gears/pay".into()]);
    let at = "2026-12-23T09:00:00Z";
    now(indexed(&storage, &repository, &scope, at, 1));
    assert!(storage.tables().rows.contains_key("cpt-cf-pay-fr-a"));
    now(indexed(&storage, &repository, &docs(), at, 2));
    let tables = storage.tables();
    let left: Vec<&String> = tables
        .rows
        .keys()
        .filter(|k| !k.starts_with("finding:"))
        .collect();
    assert_eq!(left, ["doc:docs/README.md", "sec:docs/README.md#docs"]);
}

/// Studio's domain model keeps its own nodes in the project's storage.
#[test]
fn what_others_write_of_the_project_is_not_of_its_spec_graph() {
    let storage = Memory::default();
    let mine = &ontology().nodes["document"].id;
    let theirs = "gts.cf.core.graph.node.v1~cf.studio.domain.object_type.v1~";
    let phantom = "gts.cf.core.graph.node.v1~cf.core.graph.phantom_node.v1~";
    for (key, type_id) in [
        ("doc:a.md", mine.as_str()),
        ("t1", theirs),
        ("doc:b.md", phantom),
    ] {
        let row = Row {
            key: key.to_owned(),
            type_id: type_id.to_owned(),
            name: Some(format!("Person {key}")),
            payload: Payload::new(),
        };
        storage.tables().rows.insert(key.to_owned(), row);
    }
    let link = NewEdge {
        type_id: ontology().edges["links_to"].id.clone(),
        src: "doc:a.md".to_owned(),
        dst: "doc:b.md".to_owned(),
        discriminator: None,
        payload: Payload::new(),
    };
    now(storage.write(Batch {
        edges: vec![link],
        ..Batch::default()
    }))
    .unwrap();
    let counted = json!({"document": 1, "phantom_node": 1});
    let read = now(ontology_with_counts(&storage)).unwrap();
    assert_eq!(json!(read.counts), counted);
    let types = ["document", "object_type"].map(str::to_owned);
    let seen = now(overview(&storage, &types, 10)).unwrap();
    assert_eq!(json!(seen.counts), counted);
    let keys: Vec<_> = seen.picture.nodes.iter().map(|n| n.key.as_str()).collect();
    assert_eq!(keys, ["doc:a.md"]);
    let found = now(search(&storage, "person", &[], 10)).unwrap();
    let keys: Vec<_> = found.hits.iter().map(|h| h.key.as_str()).collect();
    assert_eq!(keys, ["doc:a.md"]);
}
