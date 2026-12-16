#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

//! A developer's harness, not part of the gear: the map of repositories on
//! disk, printed as text, to see what the kit makes of a real product.
//!
//! Ignored, so `cargo test` never runs it. Point it at snapshots of git
//! trees, one JSON file per repository (`{dir, full_path, commit, files,
//! texts}`: every file of the tree and the text of any file the map might
//! read), in the project's order, and run it by name:
//!
//! ```text
//! DEPENDENCY_MAP_SNAPSHOTS=a.json,b.json \
//!   cargo test -p dependency-map-kit print_local_map -- --ignored --nocapture
//! ```
//!
//! The texts are narrowed with [`to_read`] and [`read_next`], as the gear
//! reads them. With `DEPENDENCY_MAP_JSON=<file>` the map is also written as
//! the gear answers it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Deserialize;

use crate::map::*;

#[derive(Deserialize)]
struct Snapshot {
    dir: String,
    full_path: String,
    commit: String,
    files: Vec<String>,
    texts: BTreeMap<String, String>,
}

fn input(path: &str) -> RepoInput {
    let raw = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let s: Snapshot = serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{path}: {e}"));
    let wanted = to_read(&s.files);
    let mut texts: BTreeMap<String, String> = s
        .texts
        .iter()
        .filter(|(p, _)| wanted.contains(p))
        .map(|(p, t)| (p.clone(), t.clone()))
        .collect();
    // As the gear does: the files the pipelines include, a few levels down.
    for _ in 0..3 {
        let more = read_next(&s.files, &texts);
        if more.is_empty() {
            break;
        }
        for p in more {
            if let Some(t) = s.texts.get(&p) {
                texts.insert(p, t.clone());
            }
        }
    }
    RepoInput {
        dir: s.dir,
        full_path: s.full_path,
        synced: Some(Synced {
            commit: s.commit,
            files: s.files,
            texts,
        }),
    }
}

/// The map as a person reads it: the summary, then each node with what it
/// says, then the edges.
pub fn render(map: &DependencyMapDto) -> String {
    let mut out = String::new();
    if let Some(s) = &map.summary {
        let _ = writeln!(out, "# {}", s.title.as_deref().unwrap_or("(no title)"));
        let _ = writeln!(out, "{}", s.text);
        let _ = writeln!(out);
    }
    for line in &map.overview {
        let _ = writeln!(out, "* {line}");
    }
    let _ = writeln!(out);
    for n in &map.nodes {
        let _ = writeln!(out, "[{}] {}  ({})", n.kind, n.name, n.id);
        if !n.stack.is_empty() {
            let _ = writeln!(out, "    stack: {}", n.stack.join(", "));
        }
        if let Some(d) = &n.description {
            let _ = writeln!(
                out,
                "    about: {}",
                d.chars().take(200).collect::<String>()
            );
        }
        if let Some(b) = &n.built_as {
            let _ = writeln!(out, "    built as: {b}");
        }
        for line in &n.how {
            let _ = writeln!(out, "    how: {line}");
        }
        if !n.environments.is_empty() {
            let _ = writeln!(out, "    environments: {}", n.environments.join(", "));
        }
        if !n.infrastructure.is_empty() {
            let _ = writeln!(out, "    infrastructure: {}", n.infrastructure.join(", "));
        }
        for f in &n.facts {
            let _ = writeln!(out, "    - {f}");
        }
        if n.external_count > 0 {
            let _ = writeln!(out, "    external deps: {}", n.external_count);
        }
    }
    let _ = writeln!(out, "\n## Edges ({})", map.edges.len());
    for e in map.edges.iter().filter(|e| e.kind != "contains") {
        let _ = writeln!(out, "{} -[{}]-> {}   ({})", e.from, e.kind, e.to, e.via);
    }
    let count = |k: &str| map.nodes.iter().filter(|n| n.kind == k).count();
    let _ = writeln!(
        out,
        "\n## Counts: {} nodes, {} edges; kinds: {}",
        map.nodes.len(),
        map.edges.len(),
        [
            "repository",
            "service",
            "app",
            "library",
            "chart",
            "pipeline",
            "compose",
            "ci-definition",
            "infrastructure"
        ]
        .iter()
        .map(|k| format!("{k}={}", count(k)))
        .collect::<Vec<_>>()
        .join(" ")
    );
    out
}

#[test]
#[ignore = "a developer's harness: needs DEPENDENCY_MAP_SNAPSHOTS"]
fn print_local_map() {
    let paths = std::env::var("DEPENDENCY_MAP_SNAPSHOTS").expect("DEPENDENCY_MAP_SNAPSHOTS");
    let repos: Vec<RepoInput> = paths.split(',').map(str::trim).map(input).collect();
    let map = build("local", &repos);
    println!("{}", render(&map));
    // The map as the gear answers it, for a look at the screen with it.
    if let Ok(path) = std::env::var("DEPENDENCY_MAP_JSON") {
        std::fs::write(
            path,
            serde_json::to_string(&map).expect("the map serializes"),
        )
        .expect("the map is written");
    }
}
