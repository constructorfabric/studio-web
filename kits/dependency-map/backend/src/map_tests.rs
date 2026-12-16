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

/// A repository with every file's text given (an empty text: listed only),
/// read as the gear reads it: [`to_read`], then what the pipelines include.
fn repo(dir: &str, full_path: &str, commit: &str, files: &[(&str, &str)]) -> RepoInput {
    let paths: Vec<String> = files.iter().map(|(p, _)| (*p).to_owned()).collect();
    let wanted = to_read(&paths);
    let texts: Vec<(&str, &str)> = files
        .iter()
        .filter(|(p, _)| wanted.iter().any(|w| w == p))
        .copied()
        .collect();
    let mut synced = synced(commit, files).read(&texts);
    loop {
        let more = read_next(&synced.files, &synced.texts);
        let found: Vec<(&str, &str)> = files
            .iter()
            .filter(|(p, _)| more.iter().any(|m| m == p))
            .copied()
            .collect();
        if found.is_empty() {
            break;
        }
        synced = synced.read(&found);
    }
    RepoInput {
        dir: dir.to_owned(),
        full_path: full_path.to_owned(),
        synced: Some(synced),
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
    assert_eq!(node(&map, "unit:billing:").name, "billing");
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
    for n in map
        .nodes
        .iter()
        .filter(|n| n.kind != "repository" && !n.repo.is_empty())
    {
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

// ── A product of three repositories, built and deployed as real ones are ──
//
// A front-end workspace (pnpm + Turbo) of static web apps whose pipeline
// includes a file that includes a shared CI component; a .NET backend with a
// solution, a multi-target Dockerfile, a test project, a chart, a compose
// stack on PostgreSQL and Kafka and a pipeline with environments, a manual
// gate and a GitOps hand-over; and a Go service the backend's compose file
// runs by image.

fn product() -> Vec<RepoInput> {
    let web = repo(
        "web",
        "acme/web",
        "w1",
        &[
            ("README.md", "# Acme web\n\nThe web apps. See docs.\n"),
            (
                "docs/architecture/design.md",
                "# Design\n\n## Overview\n\nAcme web is a set of static micro-frontends a host page loads at run time.\n",
            ),
            (
                "package.json",
                r#"{"name":"@acme/web","private":true,"scripts":{"build":"turbo build"},"devDependencies":{"turbo":"2"}}"#,
            ),
            (
                "pnpm-workspace.yaml",
                "packages:\n  - 'apps/*'\n  - 'packages/*'\n  - '!**/dist/**'\n",
            ),
            (
                "turbo.json",
                r#"{"tasks":{"build":{"dependsOn":["^build"],"outputs":["dist/**"]}}}"#,
            ),
            (
                "apps/portal/package.json",
                r#"{"name":"@acme/portal","private":true,"scripts":{"build":"vite build","serve":"vite"},"dependencies":{"react":"19","@acme/kit":"workspace:*","vite":"7"}}"#,
            ),
            (
                "apps/portal/src/api/shop.endpoints.ts",
                "export const orders = '/api/orders/v1/items';\n\
                 export const billing = (base: string) => `${base}/api/billing/v1/invoices`;\n\
                 // don't call it from here: '/api/search/v2'\n\
                 export const search = \"/api/search/v2\";\n\
                 import { x } from '@/api/orders/client';\n",
            ),
            (
                "apps/portal/src/api/shop.endpoints.test.ts",
                "export const x = '/api/tested/v1';\n",
            ),
            (
                "apps/portal/README.md",
                "# portal\n\nThe portal micro-frontend, served under /portal.\n",
            ),
            (
                "packages/kit/package.json",
                r#"{"name":"@acme/kit","private":true,"dependencies":{"react":"19"}}"#,
            ),
            (".gitlab-ci.yml", "include:\n  - /.gitlab/stages/apps.yml\n"),
            (
                ".gitlab/stages/apps.yml",
                "include:\n  - component: $CI_SERVER_FQDN/acme/ci/build-deploy-web@2\n    inputs:\n      app_name: portal\n      app_path: apps/portal\n  - component: $CI_SERVER_FQDN/acme/ci/web-tests@2\n    inputs:\n      app_path: apps/portal\n",
            ),
        ],
    );
    let backend = repo(
        "backend",
        "acme/backend",
        "b1",
        &[
            (
                "README.md",
                "# Acme backend\n\nThe services behind the web apps.\n",
            ),
            (
                "Backend.slnx",
                "<Solution><Project Path=\"services/Orders/Api/Api.csproj\" /><Project Path=\"services/Billing/Api/Api.csproj\" /><Project Path=\"libs/Common/Common.csproj\" /></Solution>",
            ),
            (
                "services/Orders/Api/Api.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk.Web"><ItemGroup>
                   <PackageReference Include="Npgsql" Version="9" />
                   <PackageReference Include="Confluent.Kafka" Version="2" />
                   <ProjectReference Include="..\..\..\libs\Common\Common.csproj" /></ItemGroup></Project>"#,
            ),
            (
                "services/Billing/Api/Api.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk.Web"><ItemGroup>
                   <PackageReference Include="StackExchange.Redis" Version="2" /></ItemGroup></Project>"#,
            ),
            (
                "services/Billing/Api/appsettings.json",
                r#"{"ConnectionStrings":{"Main":"Host=db;Database=billing"},"Accounts":{"BaseUrl":"http://accounts:8080/api/accounts/"}}"#,
            ),
            (
                "services/Orders/Api/Properties/launchSettings.json",
                r#"{"profiles":{"http":{"launchUrl":"api/orders/swagger"},"docker":{"launchUrl":"{Scheme}://{ServiceHost}:{ServicePort}/api/orders/swagger"}}}"#,
            ),
            // Copied from Orders: Billing is named for the API it serves.
            (
                "services/Billing/Api/Properties/launchSettings.json",
                r#"{"profiles":{"http":{"launchUrl":"api/orders/swagger"}}}"#,
            ),
            (
                "libs/Common/Common.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup>
                   <PackageReference Include="RabbitMQ.Client" Version="7" /></ItemGroup></Project>"#,
            ),
            (
                "tests/Orders.Tests/Orders.Tests.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk" Version="17" /></ItemGroup></Project>"#,
            ),
            (
                "Dockerfile",
                "FROM mcr.example/aspnet:10 AS base\nFROM mcr.example/sdk:10 AS build\nWORKDIR /src\nRUN dotnet build\n\
                 FROM build AS publish-orders\nWORKDIR /src/services/Orders/Api\nRUN dotnet publish -o /out\n\
                 FROM base AS orders-api\nCOPY --from=publish-orders /out .\n\
                 FROM build AS publish-billing\nWORKDIR /src/services/Billing/Api\nRUN dotnet publish -o /out\n\
                 FROM base AS billing-api\nCOPY --from=publish-billing /out .\n",
            ),
            (
                "helm/Chart.yaml",
                "apiVersion: v2\nname: backend\ndescription: The backend's services\ndependencies:\n  - name: app\n    alias: orders\n    repository: oci://registry.example/charts\n  - name: app\n    alias: billing\n    repository: oci://registry.example/charts\n",
            ),
            (
                "helm/values.yaml",
                "orders:\n  image:\n    repository: registry.example/acme/backend-orders-api\nbilling:\n  image:\n    repository: registry.example/acme/backend-billing-api\n",
            ),
            (
                ".env",
                "PREFIX=${PREFIX:-registry.example/acme/backend-}\nACCOUNTS_IMAGE=registry.example/acme/accounts:1\n",
            ),
            (
                "docker-compose.yml",
                "services:\n  orders:\n    image: ${PREFIX}orders-api:latest\n    depends_on: [db, kafka, accounts]\n  accounts:\n    image: ${ACCOUNTS_IMAGE}\n  db:\n    image: postgres:16\n  kafka:\n    image: bitnami/kafka:3\n  kafka-ui:\n    image: example/kafka-ui\n",
            ),
            (
                ".gitlab-ci.yml",
                "stages: [build, publish-helm, deploy-dev, deploy-prod]\n\
                 include:\n  - local: .gitlab-ci-release.yml\n  - component: $CI_SERVER_FQDN/acme/ci/helm-publish@1.4\n    inputs:\n      chart_dir: helm\n\
                 build:\n  stage: build\n  script: [docker build --target orders-api .]\n\
                 deploy-dev:\n  stage: deploy-dev\n  environment: dev\n\
                 deploy-prod:\n  stage: deploy-prod\n  environment:\n    name: prod\n  when: manual\n",
            ),
            (
                ".gitlab-ci-release.yml",
                "gitops:\n  stage: deploy-prod\n  trigger:\n    project: acme/gitops\n",
            ),
        ],
    );
    let accounts = repo(
        "accounts",
        "acme/accounts",
        "a1",
        &[
            (
                "go.mod",
                "module example.com/acme/accounts\n\nrequire (\n\tgithub.com/jackc/pgx/v5 v5.7.0\n\tgithub.com/go-sql-driver/mysql v1.8.0 // indirect\n)\n",
            ),
            ("main.go", ""),
            ("Dockerfile", "FROM golang:1.25\n"),
            (".devcontainer/Dockerfile", "FROM golang:1.25\n"),
            (
                "api/openapi.yaml",
                "openapi: 3.0.0\ninfo:\n  title: Accounts\nservers:\n  - url: https://example.test/api/accounts/v1\n    description: dev\npaths: {}\n",
            ),
        ],
    );
    vec![web, backend, accounts]
}

const PORTAL: &str = "unit:web:apps/portal";
const KIT: &str = "unit:web:packages/kit";
const ORDERS_API: &str = "unit:backend:services/Orders/Api";
const BILLING_API: &str = "unit:backend:services/Billing/Api";
const COMMON_LIB: &str = "unit:backend:libs/Common";
const ACCOUNTS: &str = "unit:accounts:";
const BUILD_DEPLOY_WEB: &str = "ci:acme/ci/build-deploy-web@2";
const WEB_PIPELINE: &str = "pipeline:web:.gitlab-ci.yml";
const BACKEND_PIPELINE: &str = "pipeline:backend:.gitlab-ci.yml";
const BACKEND_CHART: &str = "chart:backend:helm";
const BACKEND_COMPOSE: &str = "compose:backend:docker-compose.yml";

fn product_map() -> DependencyMapDto {
    build("p2", &product())
}

#[test]
fn a_workspace_of_static_web_apps_says_how_they_are_built_and_shipped() {
    let map = product_map();
    let repo = node(&map, "repo:web");
    for fact in [
        "A pnpm workspace (pnpm-workspace.yaml): apps/*, packages/*",
        "Tasks run with Turbo (turbo.json); build → dist/**",
    ] {
        assert!(
            repo.facts.iter().any(|f| f == fact),
            "{fact} in {:?}",
            repo.facts
        );
    }
    // The workspace's root is the repository, not a unit.
    assert!(map.nodes.iter().all(|n| n.id != "unit:web:"));

    let portal = node(&map, PORTAL);
    assert_eq!(portal.kind, "app");
    assert_eq!(
        portal.built_as.as_deref(),
        Some("static web bundle (Vite: `vite build`)")
    );
    assert_eq!(
        portal.description.as_deref(),
        Some("The portal micro-frontend, served under /portal.")
    );
    assert_eq!(
        edge(&map, PORTAL, BUILD_DEPLOY_WEB, "deployed-by").as_deref(),
        Some(".gitlab-ci.yml's inputs name apps/portal")
    );
    // A test definition naming it does not deploy it.
    assert!(edge(&map, PORTAL, "ci:acme/ci/web-tests@2", "deployed-by").is_none());
    assert!(
        portal
            .how
            .iter()
            .any(|h| h
                .starts_with("Deployed by the shared CI definition acme/ci/build-deploy-web@2")),
        "{:?}",
        portal.how
    );
    assert_eq!(
        node(&map, KIT).built_as.as_deref(),
        Some("private workspace package (not published)")
    );

    // The root pipeline holds what it includes; the included file is no
    // pipeline of its own.
    let pipeline = node(&map, WEB_PIPELINE);
    assert!(
        pipeline
            .files
            .iter()
            .any(|f| f.path == ".gitlab/stages/apps.yml")
    );
    assert!(
        map.nodes
            .iter()
            .all(|n| n.id != "pipeline:web:.gitlab/stages/apps.yml")
    );
    assert!(edge(&map, WEB_PIPELINE, BUILD_DEPLOY_WEB, "includes").is_some());
    assert!(edge(&map, WEB_PIPELINE, "ci:acme/ci/web-tests@2", "includes").is_some());
    let ci = node(&map, BUILD_DEPLOY_WEB);
    assert_eq!(ci.kind, "ci-definition");
    assert_eq!(ci.repo, "");
    assert_eq!(ci.stack, ["GitLab CI component"]);
    assert!(ci.facts.iter().any(|f| f == "Version 2"));
    assert!(ci.facts.iter().any(
        |f| f == "Included by .gitlab-ci.yml of web with app_name=portal, app_path=apps/portal"
    ));

    // A short README is followed by the design document's overview.
    let summary = map.summary.as_ref().unwrap();
    assert_eq!(
        summary.text,
        "The web apps. See docs. Acme web is a set of static micro-frontends a host page loads at run time."
    );
}

#[test]
fn a_multi_target_dockerfile_builds_each_service_and_tests_stay_off_the_map() {
    let map = product_map();
    let repo = node(&map, "repo:backend");
    for fact in [
        "A .NET solution (Backend.slnx): 3 projects",
        "Dockerfile builds 2 images: orders-api, billing-api",
        "1 test project not on the map",
    ] {
        assert!(
            repo.facts.iter().any(|f| f == fact),
            "{fact} in {:?}",
            repo.facts
        );
    }
    assert!(map.nodes.iter().all(|n| n.id != "unit:backend:"));
    assert!(map.nodes.iter().all(|n| !n.path.starts_with("tests/")));

    let orders = node(&map, ORDERS_API);
    // Two units named `Api` say their parent.
    assert_eq!(orders.name, "Orders/Api");
    assert_eq!(node(&map, BILLING_API).name, "Billing/Api");
    assert_eq!(orders.kind, "service");
    assert_eq!(orders.stack, ["C#", "ASP.NET Core", "Docker"]);
    assert_eq!(
        orders.built_as.as_deref(),
        Some("container image `orders-api` (a target of Dockerfile)")
    );
    assert!(orders.build.iter().any(|f| f.path == "Dockerfile"));
    assert_eq!(
        edge(&map, ORDERS_API, BACKEND_CHART, "deployed-by").as_deref(),
        Some("values image registry.example/acme/backend-orders-api")
    );
    assert_eq!(
        edge(&map, ORDERS_API, BACKEND_COMPOSE, "deployed-by").as_deref(),
        Some("service orders runs its image backend-orders-api")
    );
    assert_eq!(
        edge(&map, ORDERS_API, BACKEND_PIPELINE, "deployed-by").as_deref(),
        Some("builds an image")
    );
    assert_eq!(orders.environments, ["dev", "prod"]);
    assert!(
        orders
            .how
            .iter()
            .any(|h| h == "Environments: dev, prod; by hand only: prod"),
        "{:?}",
        orders.how
    );
    let chart = node(&map, BACKEND_CHART);
    assert!(
        chart
            .facts
            .iter()
            .any(|f| f == "Depends on the chart app (oci://registry.example/charts), 2 times"),
        "{:?}",
        chart.facts
    );
    assert!(
        edge(
            &map,
            BACKEND_CHART,
            "ci:acme/ci/helm-publish@1.4",
            "deployed-by"
        )
        .is_some()
    );
}

#[test]
fn a_pipeline_with_its_parts_names_stages_gates_and_the_hand_over() {
    let map = product_map();
    let p = node(&map, BACKEND_PIPELINE);
    assert_eq!(p.environments, ["dev", "prod"]);
    for fact in [
        "Stages: build → publish-helm → deploy-dev → deploy-prod",
        "4 jobs",
        "Includes .gitlab-ci-release.yml",
        "Starts the pipeline of acme/gitops",
    ] {
        assert!(p.facts.iter().any(|f| f == fact), "{fact} in {:?}", p.facts);
    }
    assert!(
        p.how
            .iter()
            .any(|h| h == "Hands over to the pipeline of acme/gitops")
    );
    assert!(
        map.nodes
            .iter()
            .all(|n| n.id != "pipeline:backend:.gitlab-ci-release.yml")
    );
}

#[test]
fn infrastructure_is_a_node_each_part_that_needs_it_points_at() {
    let map = product_map();
    let labels = |id: &str| node(&map, id).infrastructure.clone();
    // Its own clients, and its library's.
    assert_eq!(labels(ORDERS_API), ["Kafka", "PostgreSQL", "RabbitMQ"]);
    // A client, and a connection string in its settings.
    assert_eq!(labels(BILLING_API), ["PostgreSQL", "Redis"]);
    assert_eq!(
        edge(&map, BILLING_API, "infra:postgresql", "uses").as_deref(),
        Some("appsettings.json")
    );
    assert_eq!(
        edge(&map, COMMON_LIB, "infra:rabbitmq", "uses").as_deref(),
        Some("Common.csproj: RabbitMQ.Client")
    );
    assert_eq!(
        edge(&map, BACKEND_COMPOSE, "infra:postgresql", "uses").as_deref(),
        Some("service db (postgres:16)")
    );
    assert!(edge(&map, ORDERS_API, "infra:kafka", "uses").is_some());
    // An indirect Go dependency is not a need.
    assert_eq!(labels(ACCOUNTS), ["PostgreSQL"]);
    let pg = node(&map, "infra:postgresql");
    assert_eq!(pg.kind, "infrastructure");
    assert_eq!(pg.name, "PostgreSQL");
    assert_eq!(pg.repo, "");
    assert!(map.nodes.iter().all(|n| n.id != "infra:mysql"));
}

#[test]
fn a_compose_file_runs_another_repositorys_image_and_the_overview_says_it_all() {
    let map = product_map();
    assert_eq!(
        edge(&map, ACCOUNTS, BACKEND_COMPOSE, "deployed-by").as_deref(),
        Some("service accounts runs its image accounts")
    );
    assert_eq!(
        edge(&map, ORDERS_API, ACCOUNTS, "depends-on").as_deref(),
        Some("docker-compose.yml: depends_on accounts")
    );
    let o = &map.overview;
    assert_eq!(
        o[0],
        "3 repositories: acme/web, acme/backend, acme/accounts"
    );
    assert_eq!(
        o[1],
        "Made of 3 services, 1 app, 2 libraries, in JavaScript, C#, Go"
    );
    assert_eq!(
        o[2],
        "Built as 3 × container image, 1 .NET library, 1 private workspace package, 1 static web bundle"
    );
    assert!(o.iter().any(|l| l.contains("shared CI definitions that build or deploy parts: acme/ci/build-deploy-web@2, acme/ci/helm-publish@1.4")), "{o:?}");
    assert!(
        o.iter()
            .any(|l| l == "Environments of acme/backend: dev, prod; by hand only: prod"),
        "{o:?}"
    );
    assert!(
        o.iter()
            .any(|l| l.starts_with("Runs on ") && l.contains("PostgreSQL") && l.contains("Kafka")),
        "{o:?}"
    );
    assert!(
        o.iter().any(|l| l == "Across repositories: accounts deployed by backend (1 link), backend calls accounts (1 link), backend depends on accounts (1 link), web calls backend (2 links)"),
        "{o:?}"
    );
}

#[test]
fn the_files_a_pipeline_includes_are_read_next() {
    let files: Vec<String> = [".gitlab-ci.yml", ".gitlab/stages/apps.yml", "README.md"]
        .map(str::to_owned)
        .to_vec();
    let mut texts = BTreeMap::new();
    texts.insert(
        ".gitlab-ci.yml".to_owned(),
        "include:\n  - /.gitlab/stages/apps.yml\n  - /.gitlab/missing.yml\n".to_owned(),
    );
    assert_eq!(included(&files, &texts), [".gitlab/stages/apps.yml"]);
    texts.insert(
        ".gitlab/stages/apps.yml".to_owned(),
        "build: {}\n".to_owned(),
    );
    assert!(included(&files, &texts).is_empty());
}

#[test]
fn a_front_end_calls_the_services_that_serve_its_apis() {
    let map = product_map();
    let call = |from: &str, to: &str| {
        map.edges
            .iter()
            .find(|e| e.from == from && e.to == to && e.kind == "calls")
            .map(|e| (e.via.clone(), e.inferred))
    };
    // Served there, as its launch settings say; not by the sibling that
    // copied them.
    assert_eq!(
        call(PORTAL, ORDERS_API),
        Some((
            "/api/orders (shop.endpoints.ts); served there per launchSettings.json".to_owned(),
            false
        ))
    );
    // Nothing says who serves it: the one service named for it, inferred.
    assert_eq!(
        call(PORTAL, BILLING_API),
        Some((
            "inferred: /api/billing (shop.endpoints.ts) by the name Billing/Api".to_owned(),
            true
        ))
    );
    // A service's settings call another repository's, as its OpenAPI says.
    assert_eq!(
        call(BILLING_API, ACCOUNTS),
        Some((
            "/api/accounts (appsettings.json); served there per openapi.yaml".to_owned(),
            false
        ))
    );
    let portal = node(&map, PORTAL);
    assert!(
        portal
            .facts
            .iter()
            .any(|f| f == "Calls /api/search: nothing in the project says it serves it"),
        "{:?}",
        portal.facts
    );
    assert!(
        portal
            .how
            .iter()
            .any(|h| h == "Calls Billing/Api, Orders/Api"),
        "{:?}",
        portal.how
    );
    assert!(
        portal
            .files
            .iter()
            .any(|f| f.path == "apps/portal/src/api/shop.endpoints.ts" && f.role == "source")
    );
    // A test's literals are no calls.
    assert!(!portal.facts.iter().any(|f| f.contains("/api/tested")));
    let orders = node(&map, ORDERS_API);
    assert!(
        orders
            .facts
            .iter()
            .any(|f| f == "Serves /api/orders (launchSettings.json)")
    );
    assert!(
        orders.how.iter().any(|h| h == "Called by @acme/portal"),
        "{:?}",
        orders.how
    );
    let accounts = node(&map, ACCOUNTS);
    assert_eq!(accounts.name, "accounts");
    assert!(
        accounts
            .files
            .iter()
            .any(|f| f.path == "api/openapi.yaml" && f.role == "openapi")
    );
}

#[test]
fn a_dockerfile_in_a_hidden_directory_is_a_developers_environment() {
    let map = product_map();
    assert!(
        map.nodes
            .iter()
            .all(|n| n.id != "unit:accounts:.devcontainer")
    );
    assert!(
        node(&map, "repo:accounts")
            .facts
            .iter()
            .any(|f| f == "Developer environment, not a part: .devcontainer/Dockerfile")
    );
}

#[test]
fn a_front_ends_endpoint_files_are_read_next_and_tests_are_not() {
    let files: Vec<String> = [
        "apps/portal/package.json",
        "apps/portal/.env",
        "apps/portal/src/api/shop.endpoints.ts",
        "apps/portal/src/api/shop.endpoints.test.ts",
        "apps/portal/src/components/Cart.vue",
        "apps/portal/src/http/client.ts",
        "packages/kit/package.json",
        "packages/kit/src/api.ts",
    ]
    .map(str::to_owned)
    .to_vec();
    let mut texts = BTreeMap::new();
    texts.insert(
        "apps/portal/package.json".to_owned(),
        r#"{"name":"portal","scripts":{"build":"vite build"},"dependencies":{"vue":"3"}}"#
            .to_owned(),
    );
    texts.insert(
        "packages/kit/package.json".to_owned(),
        r#"{"name":"kit","dependencies":{"vue":"3"}}"#.to_owned(),
    );
    assert_eq!(
        read_next(&files, &texts),
        [
            "apps/portal/.env",
            "apps/portal/src/api/shop.endpoints.ts",
            "apps/portal/src/http/client.ts"
        ]
    );
}
