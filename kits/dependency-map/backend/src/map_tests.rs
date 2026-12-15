#![allow(clippy::unwrap_used, clippy::expect_used)]

//! The map of a vendor's product made of several existing repositories: a
//! monorepo with two front ends, a shared UI library and two Rust services,
//! each with its Dockerfile and chart, a release pipeline and a compose file;
//! a deploy repository whose chart deploys a Go service of a third
//! repository; and a repository not synced yet.

use std::collections::BTreeMap;

use crate::map::*;

fn synced(commit: &str, files: &[(&str, &str)]) -> Synced {
    let files: Vec<String> = files.iter().map(|(p, _)| (*p).to_owned()).collect();
    Synced {
        commit: commit.to_owned(),
        texts: BTreeMap::new(),
        files,
    }
    .read(&[])
}

trait Read {
    fn read(self, texts: &[(&str, &str)]) -> Self;
}
impl Read for Synced {
    fn read(mut self, texts: &[(&str, &str)]) -> Self {
        for (p, t) in texts {
            self.texts.insert((*p).to_owned(), (*t).to_owned());
        }
        self
    }
}

/// A repository with every file's text given (an empty text: listed only).
fn repo(dir: &str, full_path: &str, commit: &str, files: &[(&str, &str)]) -> RepoInput {
    let wanted = to_read(
        &files
            .iter()
            .map(|(p, _)| (*p).to_owned())
            .collect::<Vec<_>>(),
    );
    let texts: Vec<(&str, &str)> = files
        .iter()
        .filter(|(p, _)| wanted.iter().any(|w| w == p))
        .copied()
        .collect();
    RepoInput {
        dir: dir.to_owned(),
        full_path: full_path.to_owned(),
        synced: Some(synced(commit, files).read(&texts)),
    }
}

fn shop() -> Vec<RepoInput> {
    let monorepo = repo(
        "shop",
        "acme/shop",
        "c1",
        &[
            (
                "README.md",
                "# Acme Shop\n\n[![ci](https://x/b.svg)](https://x)\n\nAcme Shop is an online store: a storefront, an admin console and the order API.\n",
            ),
            ("docs/architecture.md", "# Architecture\n"),
            (
                "package.json",
                r#"{"private":true,"workspaces":["apps/*","packages/*"]}"#,
            ),
            (
                "apps/storefront/package.json",
                r#"{"name":"@acme/storefront","scripts":{"build":"vite build"},"dependencies":{"react":"19","@acme/ui":"workspace:*"},"devDependencies":{"vite":"6"}}"#,
            ),
            ("apps/storefront/tsconfig.json", "{}"),
            (
                "apps/storefront/Dockerfile",
                "FROM node:20 AS build\nRUN npm run build\nFROM nginx:1.27\nEXPOSE 80\n",
            ),
            (
                "apps/admin/package.json",
                r#"{"name":"@acme/admin","scripts":{"dev":"vite"},"dependencies":{"vue":"3","@acme/ui":"workspace:*"}}"#,
            ),
            (
                "packages/ui/package.json",
                r#"{"name":"@acme/ui","dependencies":{"react":"19"}}"#,
            ),
            (
                "services/orders/Cargo.toml",
                "[package]\nname = \"orders\"\n[dependencies]\naxum = \"0.8\"\ncommon = { path = \"../common\", package = \"acme-common\" }\n",
            ),
            ("services/orders/src/main.rs", ""),
            (
                "services/orders/Dockerfile",
                "FROM rust:1.97 AS build\nFROM ghcr.io/acme/base-runtime:1\nEXPOSE 8080\n",
            ),
            (
                "services/common/Cargo.toml",
                "[package]\nname = \"acme-common\"\n[dependencies]\nserde = \"1\"\n",
            ),
            ("services/base-runtime/Dockerfile", "FROM debian:12\n"),
            (
                "deploy/helm/storefront/Chart.yaml",
                "apiVersion: v2\nname: storefront\ndescription: The storefront\n",
            ),
            (
                "deploy/helm/storefront/values.yaml",
                "image:\n  repository: ghcr.io/acme/storefront\n",
            ),
            ("deploy/helm/storefront/values-prod.yaml", "replicas: 3\n"),
            (
                "deploy/helm/storefront/values-staging.yaml",
                "replicas: 1\n",
            ),
            (
                "deploy/helm/orders/Chart.yaml",
                "apiVersion: v2\nname: orders-api\n",
            ),
            (
                "deploy/helm/orders/values.yaml",
                "image:\n  repository: orders\n",
            ),
            (
                ".github/workflows/release.yml",
                "name: Release\non: push\njobs:\n  deploy:\n    environment: production\n    steps:\n      - run: docker build -f apps/storefront/Dockerfile .\n      - run: helm upgrade --install web deploy/helm/storefront\n",
            ),
            (
                "docker-compose.yml",
                "services:\n  orders:\n    build: ./services/orders\n    depends_on: [db]\n  storefront:\n    build:\n      context: apps/storefront\n    depends_on: [orders]\n  db:\n    image: postgres:17\n",
            ),
            (
                "node_modules/left-pad/package.json",
                r#"{"name":"left-pad"}"#,
            ),
        ],
    );
    let billing = repo(
        "billing",
        "acme/billing",
        "c2",
        &[
            (
                "go.mod",
                "module github.com/acme/billing\n\nrequire github.com/gin-gonic/gin v1.10.0\n",
            ),
            ("main.go", ""),
            ("Dockerfile", "FROM golang:1.23\n"),
        ],
    );
    let deploy = repo(
        "deploy",
        "acme/deploy",
        "c3",
        &[
            (
                "charts/billing/Chart.yaml",
                "apiVersion: v2\nname: payments\n",
            ),
            (
                "charts/billing/values.yaml",
                "image:\n  repository: ghcr.io/acme/billing\n",
            ),
            ("charts/billing/values-prod.yaml", ""),
        ],
    );
    let infra = RepoInput {
        dir: "infra".into(),
        full_path: "acme/infra".into(),
        synced: None,
    };
    vec![monorepo, billing, deploy, infra]
}

fn node<'m>(map: &'m DependencyMapDto, id: &str) -> &'m DependencyMapNodeDto {
    map.nodes.iter().find(|n| n.id == id).unwrap_or_else(|| {
        panic!(
            "no node {id}: {:#?}",
            map.nodes.iter().map(|n| &n.id).collect::<Vec<_>>()
        )
    })
}

fn edge(map: &DependencyMapDto, from: &str, to: &str, kind: &str) -> Option<String> {
    map.edges
        .iter()
        .find(|e| e.from == from && e.to == to && e.kind == kind)
        .map(|e| e.via.clone())
}

const STOREFRONT: &str = "unit:shop:apps/storefront";
const ADMIN: &str = "unit:shop:apps/admin";
const UI: &str = "unit:shop:packages/ui";
const ORDERS: &str = "unit:shop:services/orders";
const COMMON: &str = "unit:shop:services/common";
const RUNTIME: &str = "unit:shop:services/base-runtime";
const STOREFRONT_CHART: &str = "chart:shop:deploy/helm/storefront";
const ORDERS_CHART: &str = "chart:shop:deploy/helm/orders";
const RELEASE: &str = "pipeline:shop:.github/workflows/release.yml";
const COMPOSE: &str = "compose:shop:docker-compose.yml";

#[test]
fn the_project_is_summarized_from_its_first_readme() {
    let map = build("p1", &shop());
    let summary = map.summary.as_ref().unwrap();
    assert_eq!(summary.title.as_deref(), Some("Acme Shop"));
    assert!(summary.text.starts_with("Acme Shop is an online store"));
    assert_eq!(summary.source.path, "README.md");
    assert_eq!(summary.docs[0].path, "docs/architecture.md");
    assert_eq!(map.project_id, "p1");
}

#[test]
fn units_are_services_apps_and_libraries_and_a_workspace_root_is_its_repository() {
    let map = build("p1", &shop());
    let kind = |id: &str| node(&map, id).kind.clone();
    assert_eq!(kind(STOREFRONT), "service");
    assert_eq!(kind(ADMIN), "app");
    assert_eq!(kind(UI), "library");
    assert_eq!(kind(ORDERS), "service");
    assert_eq!(kind(COMMON), "library");
    assert_eq!(kind(RUNTIME), "service");
    assert_eq!(kind("unit:billing:"), "service");
    // The workspace root is no unit; build output is not read.
    assert!(map.nodes.iter().all(|n| n.id != "unit:shop:"));
    assert!(map.nodes.iter().all(|n| !n.path.contains("node_modules")));
    let repo = node(&map, "repo:shop");
    assert!(
        repo.facts
            .iter()
            .any(|f| f == "A workspace (package.json): apps/*, packages/*"),
        "{:?}",
        repo.facts
    );
    assert_eq!(
        repo.facts[0],
        "3 services, 1 app, 2 libraries, 2 charts, 1 pipeline"
    );
    assert_eq!(repo.stack, ["JavaScript", "Rust", "TypeScript"]);

    let storefront = node(&map, STOREFRONT);
    assert_eq!(storefront.name, "@acme/storefront");
    assert_eq!(storefront.stack, ["TypeScript", "React", "Vite", "Docker"]);
    assert!(
        storefront
            .facts
            .iter()
            .any(|f| f == "Built with `vite build`")
    );
    assert!(storefront.facts.iter().any(|f| f == "Exposes 80"));
    assert!(
        storefront
            .facts
            .iter()
            .any(|f| f == "Image built from nginx:1.27")
    );
    assert_eq!(
        storefront
            .build
            .iter()
            .map(|f| (f.path.as_str(), f.role.as_str()))
            .collect::<Vec<_>>(),
        [
            ("apps/storefront/package.json", "manifest"),
            ("apps/storefront/Dockerfile", "dockerfile")
        ]
    );
    assert_eq!(node(&map, ORDERS).stack, ["Rust", "axum", "Docker"]);
    assert_eq!(node(&map, "unit:billing:").stack, ["Go", "Gin", "Docker"]);
    assert_eq!(node(&map, "unit:billing:").name, "github.com/acme/billing");
}

#[test]
fn units_depend_on_each_other_by_package_path_image_and_compose() {
    let map = build("p1", &shop());
    assert_eq!(
        edge(&map, STOREFRONT, UI, "depends-on").as_deref(),
        Some("package.json: @acme/ui")
    );
    assert!(edge(&map, ADMIN, UI, "depends-on").is_some());
    assert_eq!(
        edge(&map, ORDERS, COMMON, "depends-on").as_deref(),
        Some("Cargo.toml: acme-common")
    );
    assert_eq!(
        edge(&map, ORDERS, RUNTIME, "depends-on").as_deref(),
        Some("FROM ghcr.io/acme/base-runtime:1")
    );
    assert_eq!(
        edge(&map, STOREFRONT, ORDERS, "depends-on").as_deref(),
        Some("docker-compose.yml: depends_on orders")
    );
    // What is not the project's is counted, not drawn.
    let ui = node(&map, UI);
    assert_eq!(ui.external, ["react"]);
    assert_eq!(ui.external_count, 1);
    assert!(map.edges.iter().all(|e| e.to != "react"));
}

#[test]
fn units_are_deployed_by_charts_pipelines_and_compose_with_their_environments() {
    let map = build("p1", &shop());
    assert_eq!(
        edge(&map, STOREFRONT, STOREFRONT_CHART, "deployed-by").as_deref(),
        Some("values image ghcr.io/acme/storefront")
    );
    assert_eq!(
        edge(&map, STOREFRONT, RELEASE, "deployed-by").as_deref(),
        Some("names apps/storefront/Dockerfile")
    );
    assert_eq!(
        edge(&map, STOREFRONT, COMPOSE, "deployed-by").as_deref(),
        Some("service storefront")
    );
    assert_eq!(
        edge(&map, ORDERS, ORDERS_CHART, "deployed-by").as_deref(),
        Some("values image orders")
    );
    assert_eq!(
        edge(&map, STOREFRONT_CHART, RELEASE, "deployed-by").as_deref(),
        Some("names deploy/helm/storefront")
    );
    // A chart of another repository deploys the unit whose image it names.
    assert!(
        edge(
            &map,
            "unit:billing:",
            "chart:deploy:charts/billing",
            "deployed-by"
        )
        .is_some()
    );
    assert_eq!(node(&map, "unit:billing:").environments, ["prod"]);

    let storefront = node(&map, STOREFRONT);
    assert_eq!(storefront.environments, ["prod", "staging", "production"]);
    let deploy: Vec<&str> = storefront.deploy.iter().map(|f| f.path.as_str()).collect();
    for f in [
        "deploy/helm/storefront/Chart.yaml",
        "deploy/helm/storefront/values-prod.yaml",
        ".github/workflows/release.yml",
        "docker-compose.yml",
    ] {
        assert!(deploy.contains(&f), "{f} in {deploy:?}");
    }
    let chart = node(&map, STOREFRONT_CHART);
    assert_eq!(chart.description.as_deref(), Some("The storefront"));
    assert_eq!(chart.environments, ["prod", "staging", "production"]);
    assert_eq!(node(&map, RELEASE).name, "Release");
    assert_eq!(node(&map, RELEASE).environments, ["production"]);
}

#[test]
fn every_node_is_contained_by_its_repository_and_unsynced_ones_say_so() {
    let map = build("p1", &shop());
    for n in map.nodes.iter().filter(|n| n.kind != "repository") {
        assert!(
            edge(&map, &format!("repo:{}", n.repo), &n.id, "contains").is_some(),
            "{}",
            n.id
        );
    }
    let infra = map.repositories.iter().find(|r| r.dir == "infra").unwrap();
    assert!(!infra.synced);
    assert_eq!(infra.commit, None);
    assert!(node(&map, "repo:infra").facts[0].starts_with("Not synced yet"));
    assert_eq!(map.repositories[0].commit.as_deref(), Some("c1"));
    assert!(!map.repositories[0].truncated);
}

#[test]
fn the_map_is_deterministic_and_a_node_answers_with_its_neighbours() {
    let a = build("p1", &shop());
    let b = build("p1", &shop());
    assert_eq!(a, b);
    // Repositories in the project's order, each repository first.
    assert_eq!(a.nodes[0].id, "repo:shop");
    let detail = a.detail(UI).unwrap();
    assert_eq!(detail.node.id, UI);
    let from: Vec<&str> = detail
        .edges
        .iter()
        .filter(|e| e.kind == "depends-on")
        .map(|e| e.from.as_str())
        .collect();
    assert_eq!(from, [ADMIN, STOREFRONT]);
    assert!(detail.neighbors.iter().any(|n| n.id == "repo:shop"));
    assert!(a.detail("unit:nowhere:").is_none());
}

#[test]
fn only_what_the_map_needs_is_read_the_readme_first() {
    let files: Vec<String> = [
        "src/lib.rs",
        "apps/web/package.json",
        "README.md",
        "node_modules/x/package.json",
        "deploy/web/Chart.yaml",
        "deploy/web/values.yaml",
        "deploy/web/values-prod.yaml",
        "Dockerfile",
        ".github/workflows/ci.yml",
    ]
    .map(str::to_owned)
    .to_vec();
    assert_eq!(
        to_read(&files),
        [
            "README.md",
            "deploy/web/Chart.yaml",
            "apps/web/package.json",
            "Dockerfile",
            "deploy/web/values.yaml",
            ".github/workflows/ci.yml",
        ]
    );
}
