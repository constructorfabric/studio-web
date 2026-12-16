//! A project's dependency map, put together from its repositories' files
//! (issue #1220, ADR-0088 and its Amendment 1): what the project is, what it
//! is made of, how each part is built and deployed, and what it runs on.
//!
//! **Nodes.** Each repository; each *unit* in it -- a directory with a
//! package manifest or a Dockerfile, or a directory a multi-target
//! Dockerfile builds an image from -- as a `service` (it is built into an
//! image or deployed by a chart or compose file), an `app` (it runs on its
//! own: a web front end, a binary, a start script) or a `library` (the
//! rest); each Helm `chart`, CI `pipeline` (a root pipeline with the files it
//! includes) and `compose` file. Project-wide: each shared `ci-definition` a
//! pipeline takes from elsewhere (a CI component, another project's file, a
//! template, a reusable workflow), and each piece of `infrastructure` a part
//! needs (PostgreSQL, Kafka, Redis, ...). Test projects are counted, not
//! drawn.
//!
//! **Edges**, `from` → `to`:
//! - `contains`: a repository → each node found in it;
//! - `depends-on`: a unit → a unit of the project its manifest depends on (by
//!   package name, or by the path a manifest gives), whose image its
//!   Dockerfile builds `FROM`, or a compose service it `depends_on`; a chart
//!   → a chart it depends on (`file://`);
//! - `deployed-by`: a unit → the chart whose values name its image (or whose
//!   name is its name), the compose file that builds or runs it (its image
//!   named, `${VARS}` filled from the `.env` beside), the pipeline that
//!   names its directory or Dockerfile, the shared CI definition whose
//!   inputs name its directory; a chart → the pipeline that names its
//!   directory;
//! - `includes`: a pipeline → a shared CI definition it includes;
//! - `uses`: a unit, chart or compose file → the infrastructure it needs (a
//!   client library, a setting, a compose service, a chart dependency).
//!
//! Every edge says what it was read from (`via`). Nothing here guesses with
//! a model: the same files give the same map. Each node also says, in a few
//! lines, how it is built and deployed (`built_as`, `how`), and the map says
//! it for the project (`overview`).
//!
//! [`to_read`] and [`included`] say which files of a repository the map
//! reads; [`build`] puts them together.

use std::collections::{BTreeMap, BTreeSet};

use crate::scan::{self, Eco, Package, Role};

/// Files read per repository, at most: manifests first, the shallowest first.
pub const MAX_READ_PER_REPO: usize = 400;
/// Units per repository, at most: what is built into an image or runs first,
/// then the shallowest.
pub const MAX_UNITS_PER_REPO: usize = 80;
/// Charts, pipelines and compose files per repository, at most, of each.
pub const MAX_DEPLOYERS_PER_REPO: usize = 40;
/// External dependency names kept per unit.
pub const MAX_EXTERNAL: usize = 30;
/// Source files read per front end for the APIs it calls.
pub const MAX_CALL_SOURCES_PER_UNIT: usize = 80;
/// Source files read per repository for the APIs its front ends call.
pub const MAX_CALL_SOURCES_PER_REPO: usize = 240;

// ── The map as the API answers it ───────────────────────────────────────────

/// A file of a repository, and what it is to its node.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[toolkit_macros::api_dto(response)]
pub struct DependencyMapFileDto {
    /// The repository: the project source's name (its directory).
    pub repo: String,
    /// The file, from the repository's root.
    pub path: String,
    /// `manifest` | `dockerfile` | `chart` | `values` | `pipeline` |
    /// `compose` | `readme` | `doc` | `gear` | `workspace` | `solution` |
    /// `settings` | `env` | `launch-settings` | `openapi` | `source`.
    pub role: String,
}

/// One node of the map.
#[derive(Debug, Clone, PartialEq)]
#[toolkit_macros::api_dto(response)]
pub struct DependencyMapNodeDto {
    /// Stable while the files are: `repo:<repo>`, `unit:<repo>:<dir>`,
    /// `chart:<repo>:<dir>`, `pipeline:<repo>:<file>`, `compose:<repo>:<file>`,
    /// `ci:<definition>[@<version>]`, `infra:<kind>`.
    pub id: String,
    /// `repository` | `service` | `app` | `library` | `chart` | `pipeline` |
    /// `compose` | `ci-definition` | `infrastructure`.
    pub kind: String,
    pub name: String,
    /// The repository it is in (the project source's name); `""` for a
    /// project-wide node (a shared CI definition, infrastructure).
    pub repo: String,
    /// Its directory in the repository (`""` at the root); a pipeline's or
    /// compose file's file.
    pub path: String,
    /// Languages and frameworks, as a person names them.
    pub stack: Vec<String>,
    /// What it says it is: its README's first paragraph, its manifest's
    /// description, a chart's description.
    pub description: Option<String>,
    /// What building it makes, in a phrase: `container image (Dockerfile)`,
    /// `static web bundle (vite build)`, `private workspace package`.
    pub built_as: Option<String>,
    /// How it is built and deployed, and what it needs, in a line each.
    pub how: Vec<String>,
    /// How it is built: its manifests and Dockerfiles.
    pub build: Vec<DependencyMapFileDto>,
    /// How it is deployed: the charts, values, compose and pipeline files
    /// that deploy it.
    pub deploy: Vec<DependencyMapFileDto>,
    /// The environments it is deployed to, as its deployers name them.
    pub environments: Vec<String>,
    /// The infrastructure it needs, as a person names it, what its
    /// libraries need included.
    pub infrastructure: Vec<String>,
    /// Every file it was read from.
    pub files: Vec<DependencyMapFileDto>,
    /// What else the files say, in a line each.
    pub facts: Vec<String>,
    /// Dependencies outside the project, by name: at most 30.
    pub external: Vec<String>,
    /// How many dependencies outside the project it has.
    pub external_count: u32,
}

/// One edge of the map.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[toolkit_macros::api_dto(response)]
pub struct DependencyMapEdgeDto {
    pub from: String,
    pub to: String,
    /// `contains` | `depends-on` | `deployed-by` | `includes` | `uses` |
    /// `calls`.
    pub kind: String,
    /// What it was read from, in a few words.
    pub via: String,
    /// Guessed rather than read: a `calls` edge matched by the service's name
    /// alone, nothing in the repositories saying it serves that path.
    pub inferred: bool,
}

/// What the project is, from its first README (and the documents beside).
#[derive(Debug, Clone, PartialEq)]
#[toolkit_macros::api_dto(response)]
pub struct DependencyMapSummaryDto {
    pub title: Option<String>,
    pub text: String,
    /// The README it is from.
    pub source: DependencyMapFileDto,
    /// The documents that say more: other READMEs, architecture documents.
    pub docs: Vec<DependencyMapFileDto>,
}

/// One of the project's repositories, and how much of it the map read.
#[derive(Debug, Clone, PartialEq)]
#[toolkit_macros::api_dto(response)]
pub struct DependencyMapRepositoryDto {
    /// The project source's name.
    pub dir: String,
    /// `owner/name`, or a GitLab group path.
    pub full_path: String,
    /// The commit the map was read at; null when not synced yet.
    pub commit: Option<String>,
    /// A sync has marked a commit: the map read it.
    pub synced: bool,
    /// The repository has more than the map read (units, deployers or files
    /// over the bounds).
    pub truncated: bool,
}

/// A project's dependency map.
#[derive(Debug, Clone, PartialEq)]
#[toolkit_macros::api_dto(response)]
pub struct DependencyMapDto {
    pub project_id: String,
    pub summary: Option<DependencyMapSummaryDto>,
    /// The project in a few lines: its parts, how they are built and
    /// deployed, to which environments, on what infrastructure, and how
    /// its repositories depend on each other.
    pub overview: Vec<String>,
    pub repositories: Vec<DependencyMapRepositoryDto>,
    pub nodes: Vec<DependencyMapNodeDto>,
    pub edges: Vec<DependencyMapEdgeDto>,
}

/// One node with every edge at it and the nodes at their other ends.
#[derive(Debug, Clone, PartialEq)]
#[toolkit_macros::api_dto(response)]
pub struct DependencyMapNodeDetailDto {
    pub node: DependencyMapNodeDto,
    pub edges: Vec<DependencyMapEdgeDto>,
    pub neighbors: Vec<DependencyMapNodeDto>,
}

impl DependencyMapDto {
    /// Node `id`, its edges and its neighbours; `None` when the map has no
    /// such node.
    pub fn detail(&self, id: &str) -> Option<DependencyMapNodeDetailDto> {
        let node = self.nodes.iter().find(|n| n.id == id)?.clone();
        let edges: Vec<DependencyMapEdgeDto> = self
            .edges
            .iter()
            .filter(|e| e.from == id || e.to == id)
            .cloned()
            .collect();
        let others: BTreeSet<&str> = edges
            .iter()
            .map(|e| {
                if e.from == id {
                    e.to.as_str()
                } else {
                    e.from.as_str()
                }
            })
            .collect();
        let neighbors = self
            .nodes
            .iter()
            .filter(|n| others.contains(n.id.as_str()))
            .cloned()
            .collect();
        Some(DependencyMapNodeDetailDto {
            node,
            edges,
            neighbors,
        })
    }
}

// ── What is read ────────────────────────────────────────────────────────────

/// One repository of the project, as the gear read it.
#[derive(Debug, Clone, Default)]
pub struct RepoInput {
    pub dir: String,
    pub full_path: String,
    /// The synced commit, its files, and the text of [`to_read`] of them;
    /// `None` when the repository is not synced yet.
    pub synced: Option<Synced>,
}

#[derive(Debug, Clone, Default)]
pub struct Synced {
    pub commit: String,
    pub files: Vec<String>,
    pub texts: BTreeMap<String, String>,
}

fn depth(path: &str) -> usize {
    path.matches('/').count()
}

/// The files of a repository the map reads, most telling first, at most
/// [`MAX_READ_PER_REPO`].
pub fn to_read(files: &[String]) -> Vec<String> {
    let chart_dirs: BTreeSet<&str> = files
        .iter()
        .filter(|f| scan::classify(f) == Some(Role::Chart))
        .map(|f| scan::dir_of(f))
        .collect();
    let compose_dirs: BTreeSet<&str> = files
        .iter()
        .filter(|f| scan::classify(f) == Some(Role::Compose))
        .map(|f| scan::dir_of(f))
        .collect();
    let mut wanted: Vec<(u8, usize, &str)> = Vec::new();
    let mut readme = false;
    for f in files {
        let dir = scan::dir_of(f);
        let repo_doc = dir.is_empty() || dir == "docs";
        let rank = match scan::classify(f) {
            Some(Role::Readme) if !readme && repo_doc => {
                readme = dir.is_empty();
                0
            }
            // A test project's files say nothing the map shows.
            Some(
                Role::Manifest(_)
                | Role::Dockerfile
                | Role::Settings
                | Role::Readme
                | Role::LaunchSettings
                | Role::OpenApi,
            ) if scan::is_test_dir(dir) => {
                continue;
            }
            Some(Role::Readme) if depth(f) > 3 => continue,
            Some(Role::Readme | Role::Doc) => 6,
            Some(Role::Chart | Role::Compose | Role::Workspace) => 1,
            Some(Role::Manifest(_)) => 2,
            Some(Role::Dockerfile) => 3,
            Some(Role::Values)
                if chart_dirs.contains(dir)
                    && scan::values_environment(scan::base_of(f)).is_none() =>
            {
                4
            }
            Some(Role::Env) if compose_dirs.contains(dir) => 4,
            Some(Role::Pipeline(_)) => 5,
            Some(Role::Settings | Role::Solution | Role::LaunchSettings | Role::OpenApi) => 5,
            _ => continue,
        };
        wanted.push((rank, depth(f), f));
    }
    wanted.sort();
    wanted
        .into_iter()
        .take(MAX_READ_PER_REPO)
        .map(|(_, _, f)| f.to_owned())
        .collect()
}

/// The files the pipelines already read include from the same repository
/// (GitLab `include: local`, a local reusable workflow) and that are not
/// read yet: what to read next. The gear reads them and asks again, a few
/// times, so a chain of includes is followed.
pub fn included(files: &[String], texts: &BTreeMap<String, String>) -> Vec<String> {
    let all: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let mut out: Vec<String> = Vec::new();
    for (path, text) in texts {
        let lower = path.to_ascii_lowercase();
        let pipeline = match scan::classify(path) {
            Some(Role::Pipeline(system)) => system != "Jenkins",
            // A file read because a pipeline included it.
            None => lower.ends_with(".yml") || lower.ends_with(".yaml"),
            _ => false,
        };
        if !pipeline {
            continue;
        }
        for inc in scan::pipeline(text).includes {
            if inc.kind == "local"
                && all.contains(inc.target.as_str())
                && !texts.contains_key(&inc.target)
                && !out.contains(&inc.target)
            {
                out.push(inc.target);
            }
        }
    }
    out.truncate(MAX_DEPLOYERS_PER_REPO);
    out
}

/// What to read next, once [`to_read`]'s files are read: the files the
/// pipelines include ([`included`]), and the source files of each web front
/// end that may say which APIs it calls (endpoint, URL, API and client
/// files, its `.env`), at most [`MAX_CALL_SOURCES_PER_UNIT`] a front end.
/// The gear reads them and asks again, a few times.
pub fn read_next(files: &[String], texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = included(files, texts);
    // The front ends, from the manifests already read.
    let web: Vec<&str> = texts
        .iter()
        .filter(|(p, _)| scan::base_of(p) == "package.json" && !scan::is_test_dir(scan::dir_of(p)))
        .filter_map(|(p, t)| {
            let pkg = scan::package_json(t)?;
            let front = scan::stack_of(&pkg.deps)
                .iter()
                .any(|s| scan::FRONTEND.contains(s));
            (front && pkg.build_script.is_some()).then(|| scan::dir_of(p))
        })
        .collect();
    let mut per_unit: BTreeMap<&str, Vec<(u8, &str)>> = BTreeMap::new();
    for f in files {
        if texts.contains_key(f) || out.contains(f) {
            continue;
        }
        let Some(owner) = web
            .iter()
            .filter(|d| d.is_empty() || f.starts_with(&format!("{d}/")))
            .max_by_key(|d| d.len())
        else {
            continue;
        };
        let rank = if scan::classify(f) == Some(Role::Env) && scan::dir_of(f) == *owner {
            Some(0)
        } else {
            scan::call_source_rank(f)
        };
        if let Some(r) = rank {
            per_unit.entry(owner).or_default().push((r, f));
        }
    }
    let mut sources: Vec<String> = Vec::new();
    for (_, mut v) in per_unit {
        v.sort();
        sources.extend(
            v.into_iter()
                .take(MAX_CALL_SOURCES_PER_UNIT)
                .map(|(_, f)| f.to_owned()),
        );
    }
    sources.truncate(MAX_CALL_SOURCES_PER_REPO);
    out.extend(sources);
    out
}

// ── Putting it together ─────────────────────────────────────────────────────

/// A unit as it is found, before the project-wide links.
#[derive(Debug, Default)]
struct Unit {
    repo: String,
    dir: String,
    manifests: Vec<(String, Eco)>,
    dockerfiles: Vec<String>,
    gear: Vec<String>,
    typescript: bool,
    name: String,
    /// Names its package goes by, normalized: what another manifest names.
    package_names: BTreeSet<String>,
    /// Names its image may go by: its name, its directory, compose services.
    image_names: BTreeSet<String>,
    /// Names its image is given outright -- a Dockerfile target, a compose
    /// service: an image `<prefix>-<name>` is its too.
    explicit_images: BTreeSet<String>,
    deps: Vec<(scan::Dep, String)>,
    stack: Vec<String>,
    runnable: bool,
    /// Its manifest's build command (`scripts.build`).
    build_script: Option<String>,
    facts: Vec<String>,
    bases: Vec<String>,
    description: Option<String>,
    private: bool,
    test: bool,
    sdk: Option<&'static str>,
    /// The targets of a multi-target Dockerfile built from its directory:
    /// `(target, Dockerfile)`.
    targets: Vec<(String, String)>,
    settings: Vec<String>,
    env: Option<String>,
    readme: Option<String>,
    /// The APIs it calls: `(prefix, file it is named in)`.
    calls: Vec<(String, String)>,
    /// The APIs it says it serves: `(prefix, what says so)`.
    serves: Vec<(String, String)>,
}

impl Unit {
    /// It runs on its own without an image: a binary, a start script, or a
    /// web front end with a build of its own. A component library that
    /// depends on React is not one.
    fn is_app(&self) -> bool {
        self.runnable || self.is_web_front_end()
    }

    fn is_web_front_end(&self) -> bool {
        self.build_script.is_some()
            && self
                .stack
                .iter()
                .any(|s| scan::FRONTEND.contains(&s.as_str()))
    }

    fn imaged(&self) -> bool {
        !self.dockerfiles.is_empty() || !self.targets.is_empty()
    }

    fn eco(&self) -> Option<Eco> {
        self.manifests.first().map(|(_, e)| *e)
    }

    /// Whether image `short` (an image's short name) is this unit's.
    fn has_image(&self, short: &str) -> bool {
        self.image_names.contains(short)
            || self
                .explicit_images
                .iter()
                .any(|n| n.len() >= 3 && short.ends_with(&format!("-{n}")))
    }
}

#[derive(Debug, Default)]
struct ChartDraft {
    repo: String,
    dir: String,
    file: String,
    name: String,
    description: Option<String>,
    values: Vec<String>,
    images: Vec<String>,
    environments: Vec<String>,
    dependencies: Vec<(String, String)>,
}

#[derive(Debug)]
struct PipelineDraft {
    repo: String,
    file: String,
    system: &'static str,
    name: String,
    /// What it and the files it includes say, merged.
    parsed: scan::Pipeline,
    /// The files of the repository it includes, in the order read.
    parts: Vec<String>,
    /// Its text and its parts', for what they name.
    text: String,
}

#[derive(Debug)]
struct ComposeDraft {
    repo: String,
    file: String,
    services: Vec<scan::ComposeService>,
    /// The `.env` beside it, when there is one.
    env: Option<String>,
}

type Edges = BTreeMap<(String, String, String), String>;

/// An edge, once: the first `via` it was read from stays.
fn add_edge(edges: &mut Edges, from: &str, to: &str, kind: &str, via: String) {
    if from != to {
        edges
            .entry((from.to_owned(), to.to_owned(), kind.to_owned()))
            .or_insert(via);
    }
}

/// The unit at `dir` of `repo`, made when it is not yet.
fn unit_at<'m>(units: &'m mut BTreeMap<String, Unit>, repo: &str, dir: &str) -> &'m mut Unit {
    units.entry(dir.to_owned()).or_insert_with(|| Unit {
        repo: repo.to_owned(),
        dir: dir.to_owned(),
        ..Unit::default()
    })
}

fn unit_id(repo: &str, dir: &str) -> String {
    format!("unit:{repo}:{dir}")
}

fn infra_id(kind: &str) -> String {
    format!("infra:{kind}")
}

fn norm(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('_', "-")
}

fn file(repo: &str, path: &str, role: &str) -> DependencyMapFileDto {
    DependencyMapFileDto {
        repo: repo.to_owned(),
        path: path.to_owned(),
        role: role.to_owned(),
    }
}

fn push_unique<T: PartialEq>(v: &mut Vec<T>, x: T) {
    if !v.contains(&x) {
        v.push(x);
    }
}

/// `a, b, c` and `… (n more)` past `max`.
fn list(items: &[String], max: usize) -> String {
    if items.len() <= max {
        items.join(", ")
    } else {
        format!(
            "{}, … ({} more)",
            items[..max].join(", "),
            items.len() - max
        )
    }
}

/// `1 service`, `3 services`.
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The repository's name as a person says it: `web` of `acme/web`.
fn repo_name(full_path: &str, dir: &str) -> String {
    full_path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(dir)
        .to_owned()
}

/// Read one manifest into `unit`.
fn read_manifest(
    unit: &mut Unit,
    path: &str,
    eco: Eco,
    text: Option<&str>,
    files: &BTreeSet<&str>,
) {
    let dir = scan::dir_of(path);
    let beside = |name: &str| files.contains(scan::join(dir, name).unwrap_or_default().as_str());
    let base = scan::base_of(path);
    let Some(text) = text else { return };
    let text = &text[..text.floor_char_boundary(scan::MAX_TEXT)];
    let pkg: Option<Package> = match (eco, base.to_ascii_lowercase().as_str()) {
        (Eco::Node, _) => scan::package_json(text),
        (Eco::Rust, _) => scan::cargo_toml(text, beside("src/main.rs")),
        (Eco::Go, _) => scan::go_mod(
            text,
            beside("main.go")
                || files.iter().any(|f| {
                    f.starts_with(&format!("{dir}/cmd/"))
                        || (dir.is_empty() && f.starts_with("cmd/"))
                }),
        ),
        (Eco::Python, "pyproject.toml") => scan::pyproject(text),
        (Eco::Python, "setup.py") => Some(scan::setup_py(text)),
        (Eco::Python, _) => Some(scan::requirements(text)),
        (Eco::Java, "pom.xml") => Some(scan::pom_xml(text)),
        (Eco::Java | Eco::Kotlin, _) => Some(scan::gradle(text)),
        (Eco::Dotnet, _) => {
            let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
            Some(scan::dotnet_project(text, stem))
        }
    };
    let Some(pkg) = pkg else {
        unit.facts.push(format!("{base} could not be read"));
        return;
    };
    if let Some(name) = &pkg.name {
        unit.package_names.insert(norm(name));
        if unit.name.is_empty() {
            // A Go module goes by its path; a person names it by its last part.
            unit.name = if eco == Eco::Go {
                name.rsplit('/').next().unwrap_or(name).to_owned()
            } else {
                name.clone()
            };
        }
    }
    if let Some(members) = &pkg.workspace {
        unit.facts.push(if members.is_empty() {
            format!("A workspace ({base})")
        } else {
            format!("A workspace ({base}): {}", members.join(", "))
        });
    }
    if let Some(script) = &pkg.build_script {
        unit.build_script.get_or_insert_with(|| script.clone());
        unit.facts
            .push(format!("Built with `{}`", scan::cut(script, 120)));
    }
    if eco == Eco::Dotnet && base.to_ascii_lowercase().ends_with(".fsproj") {
        push_unique(&mut unit.stack, "F#".to_owned());
    }
    if let Some(sdk) = pkg.sdk {
        unit.sdk.get_or_insert(sdk);
        if sdk == "ASP.NET Core" {
            push_unique(&mut unit.stack, sdk.to_owned());
        }
    }
    if unit.description.is_none() {
        unit.description = pkg.description.clone();
    }
    unit.private |= pkg.private;
    unit.test |= pkg.test;
    unit.runnable |= pkg.runnable;
    for label in scan::stack_of(&pkg.deps) {
        push_unique(&mut unit.stack, label.to_owned());
    }
    if eco == Eco::Node && pkg.deps.iter().any(|d| d.name == "typescript") {
        unit.typescript = true;
    }
    unit.deps
        .extend(pkg.deps.into_iter().map(|d| (d, path.to_owned())));
}

/// Whether a root unit is only a workspace's root: its manifests name
/// members and nothing of their own (or a workspace file beside them says
/// so), and nothing builds it.
fn only_a_workspace(unit: &Unit, texts: &BTreeMap<String, String>, workspace_file: bool) -> bool {
    unit.dockerfiles.is_empty()
        && !unit.manifests.is_empty()
        && unit.manifests.iter().all(|(path, eco)| {
            let Some(text) = texts.get(path) else {
                return false;
            };
            match eco {
                Eco::Node => {
                    workspace_file
                        || scan::package_json(text).is_some_and(|p| p.workspace.is_some())
                }
                Eco::Rust => scan::cargo_toml(text, false).is_some_and(|p| p.workspace.is_some()),
                Eco::Java if path.ends_with("pom.xml") => scan::pom_xml(text).workspace.is_some(),
                _ => false,
            }
        })
}

/// What a workspace file says, in a line: `A pnpm workspace: apps/**,
/// packages/*`, `Tasks run with Turbo (build → dist/**)`.
fn workspace_fact(path: &str, text: &str) -> Option<String> {
    let base = scan::base_of(path).to_ascii_lowercase();
    if base.starts_with("pnpm-workspace") {
        let v: serde_yaml::Value = serde_yaml::from_str(text).ok()?;
        let pkgs: Vec<String> = v
            .get("packages")
            .and_then(serde_yaml::Value::as_sequence)
            .map(|s| {
                s.iter()
                    .filter_map(serde_yaml::Value::as_str)
                    .filter(|p| !p.starts_with('!'))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        return Some(if pkgs.is_empty() {
            "A pnpm workspace (pnpm-workspace.yaml)".to_owned()
        } else {
            format!(
                "A pnpm workspace (pnpm-workspace.yaml): {}",
                pkgs.join(", ")
            )
        });
    }
    if base == "turbo.json" {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let tasks = v.get("tasks").or_else(|| v.get("pipeline"));
        let outputs: Vec<String> = tasks
            .and_then(|t| t.pointer("/build/outputs"))
            .and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        return Some(if outputs.is_empty() {
            "Tasks run with Turbo (turbo.json)".to_owned()
        } else {
            format!(
                "Tasks run with Turbo (turbo.json); build → {}",
                outputs.join(", ")
            )
        });
    }
    match base.as_str() {
        "nx.json" => Some("Tasks run with Nx (nx.json)".to_owned()),
        "lerna.json" => Some("Packages managed with Lerna (lerna.json)".to_owned()),
        _ => None,
    }
}

/// How many projects a .NET solution names.
fn solution_projects(text: &str) -> usize {
    text.matches(".csproj").count() + text.matches(".fsproj").count()
}

/// The tool a front end's build command runs.
fn web_tool(script: &str) -> Option<&'static str> {
    let s = script.to_ascii_lowercase();
    [
        ("vite", "Vite"),
        ("next build", "Next.js"),
        ("nuxt", "Nuxt"),
        ("astro", "Astro"),
        ("ng build", "Angular CLI"),
        ("react-scripts", "Create React App"),
        ("rspack", "Rspack"),
        ("webpack", "webpack"),
        ("parcel", "Parcel"),
        ("rollup", "Rollup"),
        ("esbuild", "esbuild"),
        ("vue-cli-service", "Vue CLI"),
    ]
    .iter()
    .find(|(w, _)| s.contains(w))
    .map(|(_, l)| *l)
}

/// What building `u` makes, in a phrase.
fn built_as(u: &Unit) -> Option<String> {
    if !u.targets.is_empty() {
        let names: Vec<String> = u.targets.iter().map(|(t, _)| format!("`{t}`")).collect();
        return Some(format!(
            "container image {} (a target of {})",
            names.join(", "),
            u.targets[0].1
        ));
    }
    if let Some(df) = u.dockerfiles.first() {
        return Some(format!("container image ({df})"));
    }
    if u.is_web_front_end() && !u.runnable_server() {
        let script = u.build_script.as_deref().unwrap_or_default();
        if let Some(tool) = web_tool(script) {
            return Some(format!(
                "static web bundle ({tool}: `{}`)",
                scan::cut(script, 60)
            ));
        }
    }
    let phrase = match (u.eco()?, u.runnable) {
        (Eco::Dotnet, true) => match u.sdk {
            Some("ASP.NET Core") => ".NET web service (ASP.NET Core)",
            Some("Worker") => ".NET worker service",
            _ => ".NET executable",
        },
        (Eco::Dotnet, false) => ".NET library",
        (Eco::Rust, true) => "Rust binary",
        (Eco::Rust, false) => "Rust crate",
        (Eco::Go, true) => "Go binary",
        (Eco::Go, false) => "Go module",
        (Eco::Node, true) => "Node.js program",
        (Eco::Node, false) if u.private => "private workspace package (not published)",
        (Eco::Node, false) => "npm package",
        (Eco::Python, true) => "Python program",
        (Eco::Python, false) => "Python package",
        (Eco::Java | Eco::Kotlin, true) => "JVM application",
        (Eco::Java | Eco::Kotlin, false) => "JVM library",
    };
    Some(phrase.to_owned())
}

impl Unit {
    /// A front end that is also a server of its own (Next.js, Nuxt with a
    /// start script) is not a static bundle.
    fn runnable_server(&self) -> bool {
        self.stack.iter().any(|s| s == "Next.js") && self.runnable
    }
}

/// The category of what building a unit makes, for counting: the phrase
/// without its particulars.
fn built_category(phrase: &str) -> String {
    phrase
        .split(" (")
        .next()
        .unwrap_or(phrase)
        .split(" `")
        .next()
        .unwrap_or(phrase)
        .to_owned()
}

/// A repository's pipelines, each root with the files it includes merged in.
fn assemble_pipelines(
    repo: &str,
    classified: &[(String, &'static str)],
    text: &dyn Fn(&str) -> Option<String>,
    all: &BTreeSet<&str>,
) -> Vec<PipelineDraft> {
    let mut parsed: BTreeMap<String, scan::Pipeline> = BTreeMap::new();
    let system_of: BTreeMap<&str, &'static str> =
        classified.iter().map(|(f, s)| (f.as_str(), *s)).collect();
    let mut queue: Vec<String> = classified.iter().map(|(f, _)| f.clone()).collect();
    while let Some(f) = queue.pop() {
        if parsed.contains_key(&f) {
            continue;
        }
        let body = text(&f).unwrap_or_default();
        let p = if body.is_empty() || system_of.get(f.as_str()) == Some(&"Jenkins") {
            scan::Pipeline::default()
        } else {
            scan::pipeline(&body)
        };
        for inc in p.includes.iter().filter(|i| i.kind == "local") {
            if all.contains(inc.target.as_str()) {
                queue.push(inc.target.clone());
            }
        }
        parsed.insert(f, p);
    }
    let included: BTreeSet<&str> = parsed
        .values()
        .flat_map(|p| p.includes.iter().filter(|i| i.kind == "local"))
        .map(|i| i.target.as_str())
        .filter(|t| parsed.contains_key(*t))
        .collect();
    let mut out = Vec::new();
    for (root, system) in classified {
        if included.contains(root.as_str()) {
            continue;
        }
        let mut merged = parsed.get(root).cloned().unwrap_or_default();
        let mut body = text(root).unwrap_or_default();
        let mut parts: Vec<String> = Vec::new();
        let mut visit: Vec<String> = merged
            .includes
            .iter()
            .filter(|i| i.kind == "local")
            .map(|i| i.target.clone())
            .rev()
            .collect();
        while let Some(part) = visit.pop() {
            if part == *root || parts.contains(&part) {
                continue;
            }
            let Some(p) = parsed.get(&part) else { continue };
            parts.push(part.clone());
            body.push('\n');
            body.push_str(&text(&part).unwrap_or_default());
            for e in &p.environments {
                push_unique(&mut merged.environments, e.clone());
            }
            for e in &p.manual {
                push_unique(&mut merged.manual, e.clone());
            }
            for s in &p.stages {
                push_unique(&mut merged.stages, s.clone());
            }
            for t in &p.triggers {
                push_unique(&mut merged.triggers, t.clone());
            }
            merged.jobs += p.jobs;
            for inc in p.includes.iter().rev() {
                if inc.kind == "local" {
                    visit.push(inc.target.clone());
                }
            }
            merged.includes.extend(p.includes.iter().cloned());
        }
        merged.includes.retain(|i| i.kind != "local");
        out.push(PipelineDraft {
            repo: repo.to_owned(),
            name: merged.name.clone().unwrap_or_else(|| root.clone()),
            file: root.clone(),
            system,
            parsed: merged,
            parts,
            text: body,
        });
    }
    out
}

/// The unit a compose service builds: the one its build `target` names (a
/// stage of a multi-target Dockerfile), else the one at its context.
fn built_unit(units: &[Unit], c: &ComposeDraft, s: &scan::ComposeService) -> Option<usize> {
    let ctx = s
        .context
        .as_deref()
        .and_then(|x| scan::join(scan::dir_of(&c.file), x))?;
    if let Some(t) = &s.target
        && let Some(i) = units
            .iter()
            .position(|u| u.repo == c.repo && u.targets.iter().any(|(n, _)| norm(n) == norm(t)))
    {
        return Some(i);
    }
    units.iter().position(|u| u.repo == c.repo && u.dir == ctx)
}

/// A pipeline system's shared definitions, as a person names their kind.
/// Whether repository `repo` has file `path` read.
fn all_files_of(
    texts_of: &BTreeMap<String, &BTreeMap<String, String>>,
    repo: &str,
    path: &str,
) -> bool {
    texts_of.get(repo).is_some_and(|t| t.contains_key(path))
}

/// The services (other than `caller`) whose name is the API's: `(score,
/// units)` of the best score -- 3 for the same name (`orders` and
/// `orders-api`), 2 for the API's last word (`shop-orders` and `orders`).
fn by_api_name(units: &[Unit], caller: usize, api: &str) -> (u8, Vec<usize>) {
    let api_stem = scan::name_stem(api);
    let last = api
        .rsplit(|c: char| !c.is_ascii_alphanumeric())
        .find(|t| !t.is_empty())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut top = 0u8;
    let mut best: Vec<usize> = Vec::new();
    for (j, u) in units.iter().enumerate() {
        if j == caller || !(u.imaged() || u.runnable_server()) || u.is_web_front_end() {
            continue;
        }
        let mut names: Vec<String> = vec![u.name.clone(), scan::base_of(&u.dir).to_owned()];
        names.extend(u.explicit_images.iter().cloned());
        names.extend(u.image_names.iter().cloned());
        names.extend(u.package_names.iter().cloned());
        let score = names
            .iter()
            .map(|n| scan::name_stem(n))
            .filter(|s| !s.is_empty())
            .map(|s| {
                if s == api_stem {
                    3
                } else if last.len() >= 2 && s == last {
                    2
                } else {
                    0
                }
            })
            .max()
            .unwrap_or(0);
        if score > top {
            top = score;
            best = vec![j];
        } else if score == top && score > 0 {
            best.push(j);
        }
    }
    (top, best)
}

fn ci_kind(kind: &str) -> &'static str {
    match kind {
        "component" => "GitLab CI component",
        "project" => "GitLab CI file of another project",
        "template" => "GitLab CI template",
        "remote" => "remote CI file",
        "workflow" => "GitHub reusable workflow",
        _ => "CI definition",
    }
}

fn ci_id(inc: &scan::CiInclude) -> String {
    format!("ci:{}", inc.label())
}

/// One project-wide node: a shared CI definition or infrastructure.
#[derive(Debug, Default)]
struct SharedDraft {
    kind: &'static str,
    name: String,
    stack: Vec<String>,
    facts: Vec<String>,
}

/// The map of `repos`, in the project's order.
pub fn build(project_id: &str, repos: &[RepoInput]) -> DependencyMapDto {
    let mut repositories = Vec::new();
    let mut nodes: Vec<DependencyMapNodeDto> = Vec::new();
    let mut edges: Edges = BTreeMap::new();
    let mut units: Vec<Unit> = Vec::new();
    let mut charts: Vec<ChartDraft> = Vec::new();
    let mut pipelines: Vec<PipelineDraft> = Vec::new();
    let mut composes: Vec<ComposeDraft> = Vec::new();
    let mut summary: Option<DependencyMapSummaryDto> = None;
    let mut repo_nodes: Vec<DependencyMapNodeDto> = Vec::new();
    // Each repository's texts, for what is read after the units.
    let mut texts_of: BTreeMap<String, &BTreeMap<String, String>> = BTreeMap::new();
    let mut extra_summary: Option<String> = None;

    for repo in repos {
        let mut repo_node = DependencyMapNodeDto {
            id: format!("repo:{}", repo.dir),
            kind: "repository".into(),
            name: repo.full_path.clone(),
            repo: repo.dir.clone(),
            path: String::new(),
            stack: Vec::new(),
            description: None,
            built_as: None,
            how: Vec::new(),
            build: Vec::new(),
            deploy: Vec::new(),
            environments: Vec::new(),
            infrastructure: Vec::new(),
            files: Vec::new(),
            facts: Vec::new(),
            external: Vec::new(),
            external_count: 0,
        };
        let Some(synced) = &repo.synced else {
            repo_node
                .facts
                .push("Not synced yet: sync the project's sources to read it".into());
            repositories.push(DependencyMapRepositoryDto {
                dir: repo.dir.clone(),
                full_path: repo.full_path.clone(),
                commit: None,
                synced: false,
                truncated: false,
            });
            repo_nodes.push(repo_node);
            continue;
        };
        texts_of.insert(repo.dir.clone(), &synced.texts);
        let mut truncated = to_read(&synced.files).len() >= MAX_READ_PER_REPO;
        let all: BTreeSet<&str> = synced.files.iter().map(String::as_str).collect();
        let text = |p: &str| synced.texts.get(p).map(String::as_str);

        // What each file is.
        let mut unit_dirs: BTreeMap<String, Unit> = BTreeMap::new();
        let mut chart_dirs: BTreeMap<String, ChartDraft> = BTreeMap::new();
        let mut values: Vec<&str> = Vec::new();
        let mut docs: Vec<DependencyMapFileDto> = Vec::new();
        let mut readme: Option<&str> = None;
        let mut repo_pipelines: Vec<(String, &'static str)> = Vec::new();
        let mut repo_composes = Vec::new();
        let mut unit_readmes: BTreeMap<String, String> = BTreeMap::new();
        let mut settings: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut envs: BTreeMap<String, String> = BTreeMap::new();
        let mut workspace_files: Vec<String> = Vec::new();
        let mut solutions: Vec<String> = Vec::new();
        let mut test_dirs: BTreeSet<String> = BTreeSet::new();
        let mut dev_dockerfiles: Vec<String> = Vec::new();
        let mut launch_files: Vec<String> = Vec::new();
        let mut openapi_files: Vec<String> = Vec::new();
        for f in &synced.files {
            let dir = scan::dir_of(f).to_owned();
            match scan::classify(f) {
                Some(Role::Manifest(_) | Role::Dockerfile) if scan::is_test_dir(&dir) => {
                    test_dirs.insert(dir);
                }
                // A Dockerfile in a hidden directory (`.devcontainer`,
                // `.docker-compose`) builds a developer's environment, not a part.
                Some(Role::Dockerfile)
                    if dir
                        .split('/')
                        .any(|seg| seg.starts_with('.') && seg.len() > 1) =>
                {
                    dev_dockerfiles.push(f.clone());
                }
                Some(Role::LaunchSettings | Role::OpenApi) if scan::is_test_dir(&dir) => {}
                Some(Role::LaunchSettings) => launch_files.push(f.clone()),
                Some(Role::OpenApi) => openapi_files.push(f.clone()),
                Some(Role::Manifest(eco)) => {
                    unit_at(&mut unit_dirs, &repo.dir, &dir)
                        .manifests
                        .push((f.clone(), eco));
                }
                Some(Role::Dockerfile) => {
                    unit_at(&mut unit_dirs, &repo.dir, &dir)
                        .dockerfiles
                        .push(f.clone());
                }
                Some(Role::Gear) => unit_at(&mut unit_dirs, &repo.dir, &dir)
                    .gear
                    .push(f.clone()),
                Some(Role::Tsconfig) => {}
                Some(Role::Chart) => {
                    chart_dirs.insert(
                        dir.clone(),
                        ChartDraft {
                            repo: repo.dir.clone(),
                            dir: dir.clone(),
                            file: f.clone(),
                            ..ChartDraft::default()
                        },
                    );
                }
                Some(Role::Values) => values.push(f),
                Some(Role::Pipeline(system)) => repo_pipelines.push((f.clone(), system)),
                Some(Role::Compose) if !scan::is_test_dir(&dir) => repo_composes.push(f.clone()),
                Some(Role::Compose) => {}
                Some(Role::Readme) if dir.is_empty() || dir == "docs" => {
                    if readme.is_none() && text(f).is_some() {
                        readme = Some(f.as_str());
                    } else {
                        docs.push(file(&repo.dir, f, "readme"));
                    }
                }
                Some(Role::Readme) => {
                    if text(f).is_some() {
                        unit_readmes.entry(dir).or_insert_with(|| f.clone());
                    }
                }
                Some(Role::Doc) => docs.push(file(&repo.dir, f, "doc")),
                Some(Role::Workspace) => workspace_files.push(f.clone()),
                Some(Role::Solution) => solutions.push(f.clone()),
                Some(Role::Settings) => settings.entry(dir).or_default().push(f.clone()),
                Some(Role::Env) => {
                    envs.entry(dir).or_insert_with(|| f.clone());
                }
                None => {}
            }
        }
        // A subchart (`<chart>/charts/<sub>`) is its chart's part, not a chart.
        let subcharts: Vec<String> = chart_dirs
            .keys()
            .filter(|d| {
                d.rsplit_once("/charts/")
                    .is_some_and(|(parent, _)| chart_dirs.contains_key(parent))
            })
            .cloned()
            .collect();
        for d in subcharts {
            chart_dirs.remove(&d);
        }
        // A Dockerfile or manifest inside a chart is the chart's.
        unit_dirs.retain(|d, _| !chart_dirs.contains_key(d));
        // Units only where something marks one: a gear manifest alone does not.
        unit_dirs.retain(|_, u| !u.manifests.is_empty() || !u.dockerfiles.is_empty());
        // A root that only lists its workspace's members is the repository.
        let root_workspace_file = workspace_files.iter().any(|f| scan::dir_of(f).is_empty());
        if unit_dirs.len() > 1
            && let Some(root) = unit_dirs.get("")
            && only_a_workspace(root, &synced.texts, root_workspace_file)
        {
            let root = unit_dirs.remove("").unwrap_or_default();
            let mut probe = Unit::default();
            for (path, eco) in &root.manifests {
                read_manifest(&mut probe, path, *eco, text(path), &all);
                repo_node.files.push(file(&repo.dir, path, "manifest"));
            }
            repo_node.facts.extend(probe.facts);
        }
        for f in &workspace_files {
            if let Some(fact) = workspace_fact(f, text(f).unwrap_or_default()) {
                repo_node.facts.push(fact);
                repo_node.files.push(file(&repo.dir, f, "workspace"));
            }
        }
        for f in &solutions {
            let n = solution_projects(text(f).unwrap_or_default());
            repo_node.facts.push(if n > 0 {
                format!("A .NET solution ({f}): {}", count(n, "project", "projects"))
            } else {
                format!("A .NET solution ({f})")
            });
            repo_node.files.push(file(&repo.dir, f, "solution"));
        }

        // The README: the project's summary when it is the first.
        if let Some(path) = readme
            && let (title, Some(para)) = scan::readme(text(path).unwrap_or_default())
        {
            repo_node.description = Some(para.clone());
            repo_node.files.push(file(&repo.dir, path, "readme"));
            if summary.is_none() {
                summary = Some(DependencyMapSummaryDto {
                    title,
                    text: para,
                    source: file(&repo.dir, path, "readme"),
                    docs: Vec::new(),
                });
            }
        }
        // A short README points elsewhere: the first design document says more.
        if extra_summary.is_none() {
            extra_summary = docs
                .iter()
                .filter(|d| d.role == "doc")
                .find_map(|d| scan::prose(text(&d.path).unwrap_or_default()));
        }
        if let Some(s) = summary.as_mut() {
            s.docs.extend(docs.iter().cloned());
        }
        repo_node.files.extend(docs);

        // Each unit's manifests, Dockerfiles, README and settings.
        let name = repo_name(&repo.full_path, &repo.dir);
        let mut repo_units: Vec<Unit> = Vec::new();
        let mut dockerfile_targets: Vec<(String, scan::Dockerfile)> = Vec::new();
        for (dir, mut unit) in unit_dirs {
            unit.manifests.sort();
            for (path, eco) in unit.manifests.clone() {
                read_manifest(&mut unit, &path, eco, text(&path), &all);
            }
            if unit.test {
                test_dirs.insert(dir);
                continue;
            }
            unit.typescript |= all.contains(
                scan::join(&dir, "tsconfig.json")
                    .unwrap_or_default()
                    .as_str(),
            );
            for df in unit.dockerfiles.clone() {
                let parsed = scan::dockerfile(text(&df).unwrap_or_default());
                for b in &parsed.bases {
                    push_unique(&mut unit.bases, b.clone());
                }
                for p in &parsed.ports {
                    push_unique(&mut unit.facts, format!("Exposes {p}"));
                }
                if !parsed.targets.is_empty() {
                    dockerfile_targets.push((df, parsed));
                }
            }
            if !unit.gear.is_empty() {
                push_unique(&mut unit.stack, "Gears".to_owned());
                unit.facts
                    .push("A gear: it declares itself in gear.toml or gear.gdl".into());
            }
            if let Some(path) = unit_readmes.get(&dir) {
                let body = text(path).unwrap_or_default();
                if let Some(para) = scan::readme(body).1.or_else(|| scan::prose(body)) {
                    unit.description = Some(para);
                }
                unit.readme = Some(path.clone());
            }
            unit.settings = settings.get(&dir).cloned().unwrap_or_default();
            unit.env = envs.get(&dir).cloned();
            if unit.name.is_empty() {
                unit.name = if dir.is_empty() {
                    name.clone()
                } else {
                    scan::base_of(&dir).to_owned()
                };
            }
            let short = unit
                .name
                .rsplit('/')
                .next()
                .unwrap_or(&unit.name)
                .to_owned();
            unit.image_names.insert(norm(&short));
            unit.image_names.insert(norm(if dir.is_empty() {
                &name
            } else {
                scan::base_of(&dir)
            }));
            repo_units.push(unit);
        }
        // A multi-target Dockerfile: each target is the image of the unit
        // whose directory it is built in.
        for (df, parsed) in &dockerfile_targets {
            let mut resolved: Vec<(usize, String)> = Vec::new();
            for t in &parsed.targets {
                let Some(w) = &t.workdir else { continue };
                let w = w.trim_end_matches('/');
                let found = repo_units
                    .iter()
                    .enumerate()
                    .filter(|(_, u)| {
                        !u.dir.is_empty() && (w == u.dir || w.ends_with(&format!("/{}", u.dir)))
                    })
                    .max_by_key(|(_, u)| u.dir.len())
                    .map(|(i, _)| i);
                if let Some(i) = found {
                    resolved.push((i, t.name.clone()));
                }
            }
            // A target per unit, of two units at least: else the Dockerfile
            // is one unit's own, its stages its business.
            let distinct: BTreeSet<usize> = resolved.iter().map(|(i, _)| *i).collect();
            if distinct.len() < 2 {
                continue;
            }
            let mut built = Vec::new();
            for (i, name) in resolved {
                let u = &mut repo_units[i];
                u.targets.push((name.clone(), df.clone()));
                u.explicit_images.insert(norm(&name));
                u.image_names.insert(norm(&name));
                built.push(name);
            }
            {
                repo_node.facts.push(format!(
                    "{df} builds {}: {}",
                    count(built.len(), "image", "images"),
                    list(&built, 12)
                ));
                // The Dockerfile's own directory is no part of its own when it
                // has no manifest: it is the others' build file.
                let ddir = scan::dir_of(df).to_owned();
                repo_units.retain(|u| {
                    !(u.dir == ddir && u.manifests.is_empty() && u.dockerfiles.len() == 1)
                });
            }
        }
        if !test_dirs.is_empty() {
            repo_node.facts.push(format!(
                "{} not on the map",
                count(test_dirs.len(), "test project", "test projects")
            ));
        }
        if !dev_dockerfiles.is_empty() {
            repo_node.facts.push(format!(
                "Developer environment, not a part: {}",
                list(&dev_dockerfiles, 4)
            ));
        }
        // What each unit says it serves, and what its front end or its
        // settings call.
        let owner = |path: &str, units: &[Unit]| -> Option<usize> {
            let d = scan::dir_of(path);
            units
                .iter()
                .enumerate()
                .filter(|(_, u)| {
                    u.dir.is_empty() || d == u.dir || d.starts_with(&format!("{}/", u.dir))
                })
                .max_by_key(|(_, u)| u.dir.len())
                .map(|(i, _)| i)
        };
        for f in &launch_files {
            let d = scan::dir_of(f);
            let unit_dir = if scan::base_of(d) == "Properties" {
                scan::dir_of(d)
            } else {
                d
            };
            if let Some(u) = repo_units.iter_mut().find(|u| u.dir == unit_dir) {
                for p in scan::launch_prefixes(text(f).unwrap_or_default()) {
                    push_unique(&mut u.serves, (p, f.clone()));
                }
            }
        }
        for f in &openapi_files {
            if let Some(i) = owner(f, &repo_units) {
                for p in scan::openapi_prefixes(text(f).unwrap_or_default()) {
                    push_unique(&mut repo_units[i].serves, (p, f.clone()));
                }
            }
        }
        for (path, body) in &synced.texts {
            let env_file = scan::classify(path) == Some(Role::Env);
            let settings_file = scan::classify(path) == Some(Role::Settings);
            if !env_file && !settings_file && scan::call_source_rank(path).is_none() {
                continue;
            }
            let Some(i) = owner(path, &repo_units) else {
                continue;
            };
            let u = &repo_units[i];
            let calls = if settings_file {
                scan::called_prefixes(body)
            } else if !u.is_web_front_end() {
                continue;
            } else if env_file {
                if scan::dir_of(path) != u.dir {
                    continue;
                }
                scan::env_called_prefixes(body)
            } else {
                scan::called_prefixes(body)
            };
            for p in calls {
                if !repo_units[i].calls.iter().any(|(x, _)| *x == p) {
                    repo_units[i].calls.push((p, path.clone()));
                }
            }
        }
        // Names said twice in a repository (`Api`, `Handlers`) say their parent.
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for u in &repo_units {
            *seen.entry(u.name.clone()).or_default() += 1;
        }
        for u in &mut repo_units {
            if seen.get(&u.name).copied().unwrap_or(0) > 1 && !u.dir.is_empty() {
                let parent = scan::base_of(scan::dir_of(&u.dir));
                if !parent.is_empty() {
                    u.name = format!("{parent}/{}", u.name);
                }
            }
        }
        if repo_units.len() > MAX_UNITS_PER_REPO {
            truncated = true;
            repo_units.sort_by_key(|u| (!(u.imaged() || u.is_app()), depth(&u.dir), u.dir.clone()));
            repo_units.truncate(MAX_UNITS_PER_REPO);
            repo_units.sort_by(|a, b| a.dir.cmp(&b.dir));
        }
        units.extend(repo_units);

        // Charts.
        for (dir, mut c) in chart_dirs.into_iter().take(MAX_DEPLOYERS_PER_REPO) {
            let parsed = scan::chart(text(&c.file).unwrap_or_default());
            c.name = parsed
                .name
                .unwrap_or_else(|| scan::base_of(&dir).to_owned());
            c.description = parsed.description;
            c.dependencies = parsed.dependencies;
            for v in values.iter().filter(|v| scan::dir_of(v) == dir) {
                c.values.push((*v).to_owned());
                match scan::values_environment(scan::base_of(v)) {
                    Some(env) => push_unique(&mut c.environments, env),
                    None => {
                        for img in scan::values_images(text(v).unwrap_or_default()) {
                            push_unique(&mut c.images, img);
                        }
                    }
                }
            }
            charts.push(c);
        }
        let owned_text = |p: &str| text(p).map(str::to_owned);
        let assembled = assemble_pipelines(&repo.dir, &repo_pipelines, &owned_text, &all);
        pipelines.extend(assembled.into_iter().take(MAX_DEPLOYERS_PER_REPO));
        for file in repo_composes.into_iter().take(MAX_DEPLOYERS_PER_REPO) {
            composes.push(ComposeDraft {
                repo: repo.dir.clone(),
                services: scan::compose(text(&file).unwrap_or_default()),
                env: envs.get(scan::dir_of(&file)).cloned(),
                file,
            });
        }
        repositories.push(DependencyMapRepositoryDto {
            dir: repo.dir.clone(),
            full_path: repo.full_path.clone(),
            commit: Some(synced.commit.clone()),
            synced: true,
            truncated,
        });
        repo_nodes.push(repo_node);
    }
    let text_in = |repo: &str, path: &str| -> &str {
        texts_of
            .get(repo)
            .and_then(|t| t.get(path))
            .map_or("", String::as_str)
    };

    let ids: Vec<String> = units.iter().map(|u| unit_id(&u.repo, &u.dir)).collect();
    let mut shared: BTreeMap<String, SharedDraft> = BTreeMap::new();
    // What uses which infrastructure: (from node id, infra kind, via).
    let mut infra_uses: Vec<(String, &'static str, String)> = Vec::new();

    // Compose: what it builds names the unit's image too; an image it runs
    // may be another unit's, of any repository; the rest may be
    // infrastructure.
    let mut compose_links: Vec<(usize, usize, String, String)> = Vec::new();
    let mut compose_infra: Vec<BTreeMap<String, &'static str>> = Vec::new();
    let mut compose_images: Vec<BTreeMap<String, String>> = Vec::new();
    for c in &composes {
        let vars = c
            .env
            .as_deref()
            .map(|e| scan::env_file(text_in(&c.repo, e)))
            .unwrap_or_default();
        let mut infra = BTreeMap::new();
        let mut images = BTreeMap::new();
        for s in &c.services {
            if let Some(img) = &s.image {
                images.insert(s.name.clone(), scan::expand(img, &vars));
            }
            if s.context.is_some() {
                let Some(ui) = built_unit(&units, c, s) else {
                    continue;
                };
                units[ui].image_names.insert(norm(&s.name));
                units[ui].explicit_images.insert(norm(&s.name));
                if let Some(img) = images.get(&s.name) {
                    units[ui].image_names.insert(scan::image_name(img));
                }
                continue;
            }
            if let Some(img) = images.get(&s.name)
                && let Some(kind) = scan::infra_of_image(img)
            {
                infra.insert(s.name.clone(), kind);
            }
        }
        compose_infra.push(infra);
        compose_images.push(images);
    }
    for (ci, c) in composes.iter().enumerate() {
        for s in &c.services {
            if s.context.is_some() {
                if let Some(ui) = built_unit(&units, c, s) {
                    compose_links.push((ci, ui, s.name.clone(), format!("service {}", s.name)));
                }
                continue;
            }
            let Some(img) = compose_images[ci].get(&s.name) else {
                continue;
            };
            if img.contains('$') || compose_infra[ci].contains_key(&s.name) {
                continue;
            }
            let short = scan::image_name(img);
            // An image another unit builds: that unit runs here.
            let found = units
                .iter()
                .position(|u| u.imaged() && u.has_image(&short) && u.repo == c.repo)
                .or_else(|| units.iter().position(|u| u.imaged() && u.has_image(&short)));
            if let Some(ui) = found {
                compose_links.push((
                    ci,
                    ui,
                    s.name.clone(),
                    format!("service {} runs its image {short}", s.name),
                ));
            }
        }
    }

    // Package names, project-wide: what a manifest's dependency resolves to.
    let mut by_package: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, u) in units.iter().enumerate() {
        for n in &u.package_names {
            by_package.entry(n.clone()).or_default().push(i);
        }
    }
    let mut externals: Vec<BTreeSet<String>> = vec![BTreeSet::new(); units.len()];
    for (i, u) in units.iter().enumerate() {
        for (dep, manifest) in &u.deps {
            let manifest_base = scan::base_of(manifest);
            // A path a manifest gives: the unit at that directory.
            let by_path = dep.path.as_deref().and_then(|p| {
                let target = scan::join(scan::dir_of(manifest), p)?;
                units
                    .iter()
                    .position(|o| o.repo == u.repo && o.dir == target)
            });
            let target = by_path.or_else(|| {
                let found = by_package.get(&norm(&dep.name))?;
                // The same repository's first, then the project's.
                found
                    .iter()
                    .find(|&&o| units[o].repo == u.repo && o != i)
                    .or_else(|| found.iter().find(|&&o| o != i))
                    .copied()
            });
            match target {
                Some(t) if t != i => add_edge(
                    &mut edges,
                    &ids[i],
                    &ids[t],
                    "depends-on",
                    format!("{manifest_base}: {}", dep.name),
                ),
                Some(_) => {}
                None => {
                    externals[i].insert(dep.name.clone());
                    if !dep.indirect
                        && let Some(kind) = scan::infra_of_dependency(&dep.name)
                    {
                        infra_uses.push((
                            ids[i].clone(),
                            kind,
                            format!("{manifest_base}: {}", dep.name),
                        ));
                    }
                }
            }
        }
        // An image another unit builds, built FROM.
        for base in &u.bases {
            let short = scan::image_name(base);
            if let Some(t) = units
                .iter()
                .position(|o| o.imaged() && o.has_image(&short))
                .filter(|t| *t != i)
            {
                add_edge(
                    &mut edges,
                    &ids[i],
                    &ids[t],
                    "depends-on",
                    format!("FROM {base}"),
                );
            }
        }
        for s in &u.settings {
            for kind in scan::settings_infra(text_in(&u.repo, s)) {
                infra_uses.push((ids[i].clone(), kind, scan::base_of(s).to_owned()));
            }
        }
        if let Some(e) = &u.env {
            for kind in scan::env_infra(&scan::env_file(text_in(&u.repo, e))) {
                infra_uses.push((ids[i].clone(), kind, scan::base_of(e).to_owned()));
            }
        }
    }

    // Compose files: what they build or run is deployed by them; `depends_on`
    // between two units is a dependency, on infrastructure a need.
    let compose_ids: Vec<String> = composes
        .iter()
        .map(|c| format!("compose:{}:{}", c.repo, c.file))
        .collect();
    for (ci, ui, _, via) in &compose_links {
        add_edge(
            &mut edges,
            &ids[*ui],
            &compose_ids[*ci],
            "deployed-by",
            via.clone(),
        );
    }
    for (ci, c) in composes.iter().enumerate() {
        let unit_of = |service: &str| {
            compose_links
                .iter()
                .find(|(x, _, s, _)| *x == ci && s == service)
                .map(|(_, u, _, _)| *u)
        };
        for (service, kind) in &compose_infra[ci] {
            let img = compose_images[ci].get(service).cloned().unwrap_or_default();
            infra_uses.push((
                compose_ids[ci].clone(),
                kind,
                format!("service {service} ({img})"),
            ));
        }
        for s in &c.services {
            let Some(from) = unit_of(&s.name) else {
                continue;
            };
            for d in &s.depends_on {
                if let Some(to) = unit_of(d) {
                    add_edge(
                        &mut edges,
                        &ids[from],
                        &ids[to],
                        "depends-on",
                        format!("{}: depends_on {d}", scan::base_of(&c.file)),
                    );
                } else if let Some(kind) = compose_infra[ci].get(d) {
                    infra_uses.push((
                        ids[from].clone(),
                        kind,
                        format!("{}: depends_on {d}", scan::base_of(&c.file)),
                    ));
                }
            }
        }
    }

    // Charts: the units whose image their values name, or whose name they bear.
    let chart_ids: Vec<String> = charts
        .iter()
        .map(|c| format!("chart:{}:{}", c.repo, c.dir))
        .collect();
    for (ci, c) in charts.iter().enumerate() {
        let mut names: Vec<(String, String)> = c
            .images
            .iter()
            .map(|img| (scan::image_name(img), format!("values image {img}")))
            .collect();
        names.push((norm(&c.name), format!("chart {}", c.name)));
        for (short, via) in names {
            let matching = |same_repo: bool| -> Vec<usize> {
                let all: Vec<usize> = (0..units.len())
                    .filter(|&u| {
                        units[u].has_image(&short) && (units[u].repo == c.repo) == same_repo
                    })
                    .collect();
                // Units that build an image first.
                let built: Vec<usize> =
                    all.iter().copied().filter(|&u| units[u].imaged()).collect();
                if built.is_empty() { all } else { built }
            };
            let mut found = matching(true);
            if found.is_empty() {
                found = matching(false);
            }
            for u in found {
                add_edge(
                    &mut edges,
                    &ids[u],
                    &chart_ids[ci],
                    "deployed-by",
                    via.clone(),
                );
            }
        }
        for img in &c.images {
            if let Some(kind) = scan::infra_of_image(img) {
                infra_uses.push((chart_ids[ci].clone(), kind, format!("values image {img}")));
            }
        }
        for (dep, repository) in &c.dependencies {
            if let Some(kind) = scan::infra_of_image(dep) {
                infra_uses.push((chart_ids[ci].clone(), kind, format!("Chart.yaml: {dep}")));
            }
            if let Some(rel) = repository.strip_prefix("file://")
                && let Some(target) = scan::join(&c.dir, rel)
                && let Some(t) = charts
                    .iter()
                    .position(|o| o.repo == c.repo && o.dir == target)
            {
                add_edge(
                    &mut edges,
                    &chart_ids[ci],
                    &chart_ids[t],
                    "depends-on",
                    format!("Chart.yaml: {dep}"),
                );
            }
        }
    }

    // Routes a chart's values give an ingress: served by the unit of the
    // section's image, else by the chart's only unit.
    let mut routed: Vec<(usize, String, String)> = Vec::new();
    for (ci, c) in charts.iter().enumerate() {
        let deployed: Vec<usize> = (0..units.len())
            .filter(|&u| {
                edges.contains_key(&(
                    ids[u].clone(),
                    chart_ids[ci].clone(),
                    "deployed-by".to_owned(),
                ))
            })
            .collect();
        for v in &c.values {
            if scan::values_environment(scan::base_of(v)).is_some() {
                continue;
            }
            for (img, path) in scan::values_routes(text_in(&c.repo, v)) {
                let Some(prefix) = scan::api_prefix(&path) else {
                    continue;
                };
                let target = match img {
                    Some(img) => {
                        let short = scan::image_name(&img);
                        deployed
                            .iter()
                            .copied()
                            .find(|&u| units[u].has_image(&short))
                    }
                    None if deployed.len() == 1 => Some(deployed[0]),
                    None => None,
                };
                if let Some(u) = target {
                    routed.push((u, prefix, format!("{} ingress", scan::base_of(v))));
                }
            }
        }
    }
    for (u, prefix, via) in routed {
        push_unique(&mut units[u].serves, (prefix, via));
    }

    // Calls: an API a part names is served by the unit that says it serves
    // it; failing that, by the one service whose name is the API's.
    let mut unserved: Vec<Vec<String>> = vec![Vec::new(); units.len()];
    // A unit named for an API nobody says they serve serves that one: when
    // it also says it serves another one with others (a launch URL copied
    // from a sibling), the others serve that.
    let declared_anywhere = |prefix: &str| {
        units
            .iter()
            .any(|u| u.serves.iter().any(|(p, _)| p == prefix))
    };
    let mut named_for_other: BTreeSet<usize> = BTreeSet::new();
    for (i, u) in units.iter().enumerate() {
        for (prefix, _) in &u.calls {
            if declared_anywhere(prefix) {
                continue;
            }
            let (top, best) = by_api_name(&units, i, scan::api_name(prefix));
            if top == 3 && best.len() == 1 {
                named_for_other.insert(best[0]);
            }
        }
    }
    for i in 0..units.len() {
        for (prefix, named_in) in &units[i].calls {
            if units[i].serves.iter().any(|(p, _)| p == prefix) {
                continue;
            }
            let mut declared: Vec<(usize, &String)> = units
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .filter_map(|(j, u)| {
                    u.serves
                        .iter()
                        .find(|(p, _)| p == prefix)
                        .map(|(_, src)| (j, src))
                })
                .collect();
            if declared.len() > 1 && declared.iter().any(|(j, _)| !named_for_other.contains(j)) {
                declared.retain(|(j, _)| !named_for_other.contains(j));
            }
            let named = scan::base_of(named_in);
            if !declared.is_empty() {
                if declared.len() <= 3 {
                    for (j, src) in declared {
                        add_edge(
                            &mut edges,
                            &ids[i],
                            &ids[j],
                            "calls",
                            format!(
                                "{prefix} ({named}); served there per {}",
                                scan::base_of(src)
                            ),
                        );
                    }
                } else {
                    unserved[i].push(prefix.clone());
                }
                continue;
            }
            let (top, best) = by_api_name(&units, i, scan::api_name(prefix));
            if top > 0 && best.len() <= 2 {
                for j in best {
                    add_edge(
                        &mut edges,
                        &ids[i],
                        &ids[j],
                        "calls",
                        format!("inferred: {prefix} ({named}) by the name {}", units[j].name),
                    );
                }
            } else {
                unserved[i].push(prefix.clone());
            }
        }
    }

    // Pipelines: what they name by its directory or Dockerfile, and the
    // shared definitions they include.
    let pipeline_ids: Vec<String> = pipelines
        .iter()
        .map(|p| format!("pipeline:{}:{}", p.repo, p.file))
        .collect();
    for (pi, p) in pipelines.iter().enumerate() {
        let mut named_one = false;
        for (ui, u) in units.iter().enumerate() {
            if u.repo != p.repo {
                continue;
            }
            let hit = u
                .dockerfiles
                .iter()
                .find(|df| scan::mentions(&p.text, df))
                .cloned()
                .or_else(|| {
                    (!u.dir.is_empty() && scan::mentions(&p.text, &u.dir)).then(|| u.dir.clone())
                });
            let library = !u.imaged() && !u.is_app();
            if let Some(hit) = hit
                && !library
            {
                named_one = true;
                add_edge(
                    &mut edges,
                    &ids[ui],
                    &pipeline_ids[pi],
                    "deployed-by",
                    format!("names {hit}"),
                );
            }
        }
        // A pipeline that builds an image and names no unit builds the root's
        // (or, with a multi-target Dockerfile at the root, each target's).
        if !named_one && scan::builds_image(&p.text) {
            for (ui, u) in units.iter().enumerate() {
                let root_image = u.dir.is_empty() && !u.dockerfiles.is_empty();
                let root_target = u.targets.iter().any(|(_, df)| scan::dir_of(df).is_empty());
                if u.repo == p.repo && (root_image || root_target) {
                    add_edge(
                        &mut edges,
                        &ids[ui],
                        &pipeline_ids[pi],
                        "deployed-by",
                        "builds an image".into(),
                    );
                }
            }
        }
        for (ci, c) in charts.iter().enumerate() {
            if c.repo == p.repo && !c.dir.is_empty() && scan::mentions(&p.text, &c.dir) {
                add_edge(
                    &mut edges,
                    &chart_ids[ci],
                    &pipeline_ids[pi],
                    "deployed-by",
                    format!("names {}", c.dir),
                );
            }
        }
        for inc in &p.parsed.includes {
            let id = ci_id(inc);
            let draft = shared.entry(id.clone()).or_insert_with(|| SharedDraft {
                kind: "ci-definition",
                name: inc.target.clone(),
                stack: vec![ci_kind(inc.kind).to_owned()],
                facts: inc.version.iter().map(|v| format!("Version {v}")).collect(),
            });
            let inputs: Vec<String> = inc
                .inputs
                .iter()
                .filter(|(_, v)| !v.contains('$'))
                .map(|(k, v)| format!("{k}={}", scan::cut(v, 60)))
                .collect();
            draft.facts.push(if inputs.is_empty() {
                format!("Included by {} of {}", p.file, p.repo)
            } else {
                format!(
                    "Included by {} of {} with {}",
                    p.file,
                    p.repo,
                    list(&inputs, 4)
                )
            });
            add_edge(
                &mut edges,
                &pipeline_ids[pi],
                &id,
                "includes",
                format!("include {}", inc.kind),
            );
            if !scan::ci_delivers(&inc.target) {
                continue;
            }
            // A delivering definition whose inputs name a part: it builds or
            // deploys that part.
            let said: Vec<&str> = inc.inputs.iter().map(|(_, v)| v.as_str()).collect();
            let said_text = said.join("\n");
            for (ui, u) in units.iter().enumerate() {
                if u.repo != p.repo || u.dir.is_empty() || (!u.imaged() && !u.is_app()) {
                    continue;
                }
                if scan::mentions(&said_text, &u.dir) {
                    add_edge(
                        &mut edges,
                        &ids[ui],
                        &id,
                        "deployed-by",
                        format!("{}'s inputs name {}", p.file, u.dir),
                    );
                }
            }
            for (ci, c) in charts.iter().enumerate() {
                if c.repo == p.repo && !c.dir.is_empty() && scan::mentions(&said_text, &c.dir) {
                    add_edge(
                        &mut edges,
                        &chart_ids[ci],
                        &id,
                        "deployed-by",
                        format!("{}'s inputs name {}", p.file, c.dir),
                    );
                }
            }
        }
    }

    // Infrastructure: one node per kind, an edge from each part that needs it.
    for (from, kind, via) in &infra_uses {
        let id = infra_id(kind);
        shared.entry(id.clone()).or_insert_with(|| SharedDraft {
            kind: "infrastructure",
            name: scan::infra_label(kind).to_owned(),
            stack: Vec::new(),
            facts: Vec::new(),
        });
        add_edge(&mut edges, from, &id, "uses", via.clone());
    }
    // What a deployable part needs, what its libraries need included.
    let direct_infra = |id: &str, edges: &Edges| -> BTreeSet<String> {
        edges
            .keys()
            .filter(|(f, t, k)| f == id && k == "uses" && t.starts_with("infra:"))
            .map(|(_, t, _)| t.clone())
            .collect()
    };
    let mut unit_infra: Vec<BTreeSet<String>> = Vec::with_capacity(units.len());
    for id in &ids {
        let mut needs = direct_infra(id, &edges);
        let mut visit = vec![id.clone()];
        let mut seen = BTreeSet::new();
        while let Some(d) = visit.pop() {
            if !seen.insert(d.clone()) {
                continue;
            }
            for (f, t, k) in edges.keys() {
                if f == &d && k == "depends-on" && t.starts_with("unit:") {
                    needs.extend(direct_infra(t, &edges));
                    visit.push(t.clone());
                }
            }
        }
        unit_infra.push(needs);
    }

    // The nodes, now that every link is known.
    let deployers = |id: &str| -> Vec<String> {
        edges
            .keys()
            .filter(|(f, _, k)| f == id && k == "deployed-by")
            .map(|(_, t, _)| t.clone())
            .collect()
    };
    let chart_of = |id: &str| {
        charts
            .iter()
            .zip(&chart_ids)
            .find(|(_, cid)| *cid == id)
            .map(|(c, _)| c)
    };
    let pipeline_of = |id: &str| {
        pipelines
            .iter()
            .zip(&pipeline_ids)
            .find(|(_, pid)| *pid == id)
            .map(|(p, _)| p)
    };
    let compose_of = |id: &str| {
        composes
            .iter()
            .zip(&compose_ids)
            .find(|(_, cid)| *cid == id)
            .map(|(c, _)| c)
    };
    // Where a deployer deploys to, which of them only by hand, and its files,
    // a chart's pipelines included.
    let deploy_of = |id: &str| -> (Vec<DependencyMapFileDto>, Vec<String>, Vec<String>) {
        let mut files = Vec::new();
        let mut envs: Vec<String> = Vec::new();
        let mut manual: Vec<String> = Vec::new();
        let mut visit = vec![id.to_owned()];
        let mut seen = BTreeSet::new();
        while let Some(d) = visit.pop() {
            if !seen.insert(d.clone()) {
                continue;
            }
            if let Some(c) = chart_of(&d) {
                push_unique(&mut files, file(&c.repo, &c.file, "chart"));
                for v in &c.values {
                    push_unique(&mut files, file(&c.repo, v, "values"));
                }
                c.environments
                    .iter()
                    .for_each(|e| push_unique(&mut envs, e.clone()));
                visit.extend(deployers(&d));
            } else if let Some(p) = pipeline_of(&d) {
                push_unique(&mut files, file(&p.repo, &p.file, "pipeline"));
                for part in &p.parts {
                    push_unique(&mut files, file(&p.repo, part, "pipeline"));
                }
                p.parsed
                    .environments
                    .iter()
                    .for_each(|e| push_unique(&mut envs, e.clone()));
                p.parsed
                    .manual
                    .iter()
                    .for_each(|e| push_unique(&mut manual, e.clone()));
            } else if let Some(c) = compose_of(&d) {
                push_unique(&mut files, file(&c.repo, &c.file, "compose"));
            }
        }
        (files, envs, manual)
    };
    let deployer_phrase = |id: &str| -> Option<String> {
        if let Some(c) = chart_of(id) {
            Some(format!("the Helm chart {}", c.name))
        } else if let Some(p) = pipeline_of(id) {
            Some(format!("the {} pipeline {}", p.system, p.file))
        } else if let Some(c) = compose_of(id) {
            Some(format!("the compose file {}", c.file))
        } else {
            id.strip_prefix("ci:")
                .map(|d| format!("the shared CI definition {d}"))
        }
    };
    let envs_line = |envs: &[String], manual: &[String]| -> Option<String> {
        if envs.is_empty() {
            return None;
        }
        let gated: Vec<String> = envs
            .iter()
            .filter(|e| manual.contains(e))
            .cloned()
            .collect();
        Some(if gated.is_empty() {
            format!("Environments: {}", envs.join(", "))
        } else {
            format!(
                "Environments: {}; by hand only: {}",
                envs.join(", "),
                gated.join(", ")
            )
        })
    };
    let infra_labels = |set: &BTreeSet<String>| -> Vec<String> {
        set.iter()
            .map(|id| scan::infra_label(id.trim_start_matches("infra:")).to_owned())
            .collect()
    };

    let mut categories: BTreeMap<String, usize> = BTreeMap::new();
    for (i, u) in units.iter().enumerate() {
        let mut deploy = Vec::new();
        let mut environments = Vec::new();
        let mut manual = Vec::new();
        let mut deployed = false;
        let mut deployed_by: Vec<String> = Vec::new();
        for d in deployers(&ids[i]) {
            deployed |= d.starts_with("chart:") || d.starts_with("compose:");
            let (f, e, m) = deploy_of(&d);
            f.into_iter().for_each(|x| push_unique(&mut deploy, x));
            e.into_iter()
                .for_each(|x| push_unique(&mut environments, x));
            m.into_iter().for_each(|x| push_unique(&mut manual, x));
            if let Some(phrase) = deployer_phrase(&d) {
                deployed_by.push(phrase);
            }
        }
        let kind = if u.imaged() || deployed {
            "service"
        } else if u.is_app() {
            "app"
        } else {
            "library"
        };
        let mut stack: Vec<String> = Vec::new();
        for (_, eco) in &u.manifests {
            let lang = if *eco == Eco::Node && u.typescript {
                "TypeScript"
            } else if *eco == Eco::Dotnet && u.stack.iter().any(|s| s == "F#") {
                continue;
            } else if *eco == Eco::Dotnet {
                "C#"
            } else {
                eco.language()
            };
            push_unique(&mut stack, lang.to_owned());
        }
        u.stack
            .iter()
            .for_each(|s| push_unique(&mut stack, s.clone()));
        if u.imaged() {
            push_unique(&mut stack, "Docker".to_owned());
        }
        let mut build: Vec<DependencyMapFileDto> = u
            .manifests
            .iter()
            .map(|(p, _)| file(&u.repo, p, "manifest"))
            .collect();
        build.extend(u.dockerfiles.iter().map(|p| file(&u.repo, p, "dockerfile")));
        for (_, df) in &u.targets {
            push_unique(&mut build, file(&u.repo, df, "dockerfile"));
        }
        let mut files = build.clone();
        files.extend(u.gear.iter().map(|p| file(&u.repo, p, "gear")));
        files.extend(u.readme.iter().map(|p| file(&u.repo, p, "readme")));
        files.extend(u.settings.iter().map(|p| file(&u.repo, p, "settings")));
        files.extend(u.env.iter().map(|p| file(&u.repo, p, "env")));
        files.extend(deploy.iter().cloned());
        let mut facts = u.facts.clone();
        for b in &u.bases {
            facts.push(format!("Image built from {b}"));
        }
        for (p, src) in &u.serves {
            facts.push(format!("Serves {p} ({})", scan::base_of(src)));
            let role = match scan::classify(src) {
                Some(Role::OpenApi) => "openapi",
                Some(Role::LaunchSettings) => "launch-settings",
                _ => continue,
            };
            if all_files_of(&texts_of, &u.repo, src) {
                push_unique(&mut files, file(&u.repo, src, role));
            }
        }
        for (_, named_in) in &u.calls {
            if scan::classify(named_in) != Some(Role::Settings) {
                push_unique(&mut files, file(&u.repo, named_in, "source"));
            }
        }
        if !unserved[i].is_empty() {
            facts.push(format!(
                "Calls {}: nothing in the project says it serves {}",
                list(&unserved[i], 6),
                if unserved[i].len() == 1 { "it" } else { "them" }
            ));
        }
        let infrastructure = infra_labels(&unit_infra[i]);
        let built = built_as(u);
        let mut how: Vec<String> = Vec::new();
        if let Some(b) = &built {
            *categories.entry(built_category(b)).or_default() += 1;
            how.push(format!("Built as a {b}"));
        }
        if !deployed_by.is_empty() {
            how.push(format!("Deployed by {}", list(&deployed_by, 4)));
        } else if kind != "library" {
            how.push("Nothing in the repositories says how it is deployed".to_owned());
        }
        if let Some(line) = envs_line(&environments, &manual) {
            how.push(line);
        }
        if !infrastructure.is_empty() {
            how.push(format!("Needs {}", infrastructure.join(", ")));
        }
        let called: Vec<String> = edges
            .keys()
            .filter(|(f, _, k)| f == &ids[i] && k == "calls")
            .filter_map(|(_, t, _)| ids.iter().position(|x| x == t))
            .map(|j| units[j].name.clone())
            .collect();
        if !called.is_empty() {
            how.push(format!("Calls {}", list(&called, 6)));
        }
        let callers: Vec<String> = edges
            .keys()
            .filter(|(_, t, k)| t == &ids[i] && k == "calls")
            .filter_map(|(f, _, _)| ids.iter().position(|x| x == f))
            .map(|j| units[j].name.clone())
            .collect();
        if !callers.is_empty() {
            how.push(format!("Called by {}", list(&callers, 6)));
        }
        let external: Vec<String> = externals[i].iter().take(MAX_EXTERNAL).cloned().collect();
        nodes.push(DependencyMapNodeDto {
            id: ids[i].clone(),
            kind: kind.into(),
            name: u.name.clone(),
            repo: u.repo.clone(),
            path: u.dir.clone(),
            stack,
            description: u.description.clone(),
            built_as: built,
            how,
            build,
            deploy,
            environments,
            infrastructure,
            files,
            facts,
            external_count: u32::try_from(externals[i].len()).unwrap_or(u32::MAX),
            external,
        });
    }
    for (ci, c) in charts.iter().enumerate() {
        let (mut deploy, environments, manual) = deploy_of(&chart_ids[ci]);
        let own: Vec<DependencyMapFileDto> = deploy
            .iter()
            .filter(|f| f.role == "chart" || f.role == "values")
            .cloned()
            .collect();
        deploy.retain(|f| f.role == "pipeline");
        let mut facts: Vec<String> = c
            .images
            .iter()
            .map(|i| format!("Deploys the image {i}"))
            .collect();
        // A dependency the chart names many times (one per alias) is one line.
        let mut deps: Vec<(String, usize)> = Vec::new();
        for (n, r) in &c.dependencies {
            let line = if r.is_empty() {
                format!("Depends on the chart {n}")
            } else {
                format!("Depends on the chart {n} ({r})")
            };
            match deps.iter_mut().find(|(l, _)| *l == line) {
                Some((_, k)) => *k += 1,
                None => deps.push((line, 1)),
            }
        }
        facts.extend(deps.into_iter().map(
            |(l, k)| {
                if k > 1 { format!("{l}, {k} times") } else { l }
            },
        ));
        let infrastructure = infra_labels(&direct_infra(&chart_ids[ci], &edges));
        let deployed: Vec<&str> = edges
            .keys()
            .filter(|(_, t, k)| t == &chart_ids[ci] && k == "deployed-by")
            .map(|(f, _, _)| f.as_str())
            .collect();
        let mut how = vec![format!(
            "A Helm chart deploying {}",
            count(deployed.len(), "part", "parts")
        )];
        let mut by: Vec<String> = Vec::new();
        for d in deployers(&chart_ids[ci]) {
            if let Some(p) = deployer_phrase(&d) {
                by.push(p);
            }
        }
        if !by.is_empty() {
            how.push(format!("Released by {}", list(&by, 4)));
        }
        if let Some(line) = envs_line(&environments, &manual) {
            how.push(line);
        }
        nodes.push(DependencyMapNodeDto {
            id: chart_ids[ci].clone(),
            kind: "chart".into(),
            name: c.name.clone(),
            repo: c.repo.clone(),
            path: c.dir.clone(),
            stack: vec!["Helm".into()],
            description: c.description.clone(),
            built_as: None,
            how,
            build: Vec::new(),
            files: own.iter().chain(deploy.iter()).cloned().collect(),
            deploy,
            environments,
            infrastructure,
            facts,
            external: Vec::new(),
            external_count: 0,
        });
    }
    for (pi, p) in pipelines.iter().enumerate() {
        let mut files = vec![file(&p.repo, &p.file, "pipeline")];
        files.extend(p.parts.iter().map(|f| file(&p.repo, f, "pipeline")));
        let mut facts = Vec::new();
        if !p.parsed.stages.is_empty() {
            facts.push(format!("Stages: {}", p.parsed.stages.join(" → ")));
        }
        if p.parsed.jobs > 0 {
            facts.push(count(p.parsed.jobs, "job", "jobs"));
        }
        if !p.parts.is_empty() {
            facts.push(format!("Includes {}", list(&p.parts, 8)));
        }
        let uses: Vec<String> =
            p.parsed
                .includes
                .iter()
                .map(scan::CiInclude::label)
                .fold(Vec::new(), |mut v, l| {
                    push_unique(&mut v, l);
                    v
                });
        for t in &p.parsed.triggers {
            facts.push(format!("Starts the pipeline of {t}"));
        }
        let mut how = Vec::new();
        if !uses.is_empty() {
            how.push(format!("Uses the shared CI definitions {}", list(&uses, 6)));
        }
        if !p.parsed.triggers.is_empty() {
            how.push(format!(
                "Hands over to the pipeline of {}",
                p.parsed.triggers.join(", ")
            ));
        }
        if let Some(line) = envs_line(&p.parsed.environments, &p.parsed.manual) {
            how.push(line);
        }
        nodes.push(DependencyMapNodeDto {
            id: pipeline_ids[pi].clone(),
            kind: "pipeline".into(),
            name: p.name.clone(),
            repo: p.repo.clone(),
            path: p.file.clone(),
            stack: vec![p.system.into()],
            description: None,
            built_as: None,
            how,
            build: Vec::new(),
            deploy: files.clone(),
            environments: p.parsed.environments.clone(),
            infrastructure: Vec::new(),
            files,
            facts,
            external: Vec::new(),
            external_count: 0,
        });
    }
    for (ci, c) in composes.iter().enumerate() {
        let f = file(&c.repo, &c.file, "compose");
        let mut files = vec![f.clone()];
        files.extend(c.env.iter().map(|e| file(&c.repo, e, "env")));
        let infrastructure = infra_labels(&direct_infra(&compose_ids[ci], &edges));
        let parts = compose_links.iter().filter(|(x, ..)| *x == ci).count();
        let mut how = vec![format!(
            "A compose stack of {}, {} of the project",
            count(c.services.len(), "service", "services"),
            count(parts, "part", "parts")
        )];
        if !infrastructure.is_empty() {
            how.push(format!("Runs {}", infrastructure.join(", ")));
        }
        nodes.push(DependencyMapNodeDto {
            id: compose_ids[ci].clone(),
            kind: "compose".into(),
            name: c.file.clone(),
            repo: c.repo.clone(),
            path: c.file.clone(),
            stack: vec!["Docker Compose".into()],
            description: None,
            built_as: None,
            how,
            build: Vec::new(),
            deploy: vec![f],
            environments: Vec::new(),
            infrastructure,
            files,
            facts: c
                .services
                .iter()
                .map(|s| match (&s.context, compose_images[ci].get(&s.name)) {
                    (Some(ctx), _) => format!("Service {} built from {ctx}", s.name),
                    (None, Some(img)) => format!("Service {} runs {img}", s.name),
                    _ => format!("Service {}", s.name),
                })
                .collect(),
            external: Vec::new(),
            external_count: 0,
        });
    }
    let node_name: BTreeMap<String, String> = nodes
        .iter()
        .map(|n| (n.id.clone(), n.name.clone()))
        .collect();
    for (id, d) in &shared {
        let users: Vec<String> = edges
            .keys()
            .filter(|(_, t, k)| t == id && (k == "uses" || k == "includes"))
            .filter_map(|(f, _, _)| node_name.get(f).cloned())
            .fold(Vec::new(), |mut v, n| {
                push_unique(&mut v, n);
                v
            });
        let delivers: Vec<String> = edges
            .keys()
            .filter(|(_, t, k)| t == id && k == "deployed-by")
            .filter_map(|(f, _, _)| node_name.get(f).cloned())
            .collect();
        let mut how = Vec::new();
        if d.kind == "infrastructure" {
            how.push(format!(
                "Needed by {}: {}",
                count(users.len(), "part", "parts"),
                list(&users, 8)
            ));
        } else {
            how.push(format!(
                "Defined outside the project ({})",
                d.stack.join(", ")
            ));
            if !delivers.is_empty() {
                how.push(format!("Builds or deploys {}", list(&delivers, 8)));
            }
        }
        let mut facts = Vec::new();
        for f in &d.facts {
            push_unique(&mut facts, f.clone());
        }
        nodes.push(DependencyMapNodeDto {
            id: id.clone(),
            kind: d.kind.into(),
            name: d.name.clone(),
            repo: String::new(),
            path: String::new(),
            stack: d.stack.clone(),
            description: None,
            built_as: None,
            how,
            build: Vec::new(),
            deploy: Vec::new(),
            environments: Vec::new(),
            infrastructure: Vec::new(),
            files: Vec::new(),
            facts,
            external: Vec::new(),
            external_count: 0,
        });
    }

    // Each repository contains what was found in it, and says what it holds.
    for repo in &mut repo_nodes {
        let inside: Vec<&DependencyMapNodeDto> =
            nodes.iter().filter(|n| n.repo == repo.repo).collect();
        for n in &inside {
            add_edge(
                &mut edges,
                &repo.id,
                &n.id,
                "contains",
                "found in the repository".into(),
            );
            if matches!(n.kind.as_str(), "service" | "app" | "library") {
                for s in n.stack.iter().filter(|s| !matches!(s.as_str(), "Docker")) {
                    if [
                        "Rust",
                        "Go",
                        "Python",
                        "Java",
                        "Kotlin",
                        "C#",
                        "F#",
                        "JavaScript",
                        "TypeScript",
                    ]
                    .contains(&s.as_str())
                    {
                        push_unique(&mut repo.stack, s.clone());
                    }
                }
                for x in &n.infrastructure {
                    push_unique(&mut repo.infrastructure, x.clone());
                }
                for e in &n.environments {
                    push_unique(&mut repo.environments, e.clone());
                }
            }
        }
        let count_of = |k: &str| inside.iter().filter(|n| n.kind == k).count();
        let parts: Vec<String> = [
            ("service", "services"),
            ("app", "apps"),
            ("library", "libraries"),
            ("chart", "charts"),
            ("pipeline", "pipelines"),
        ]
        .iter()
        .filter_map(|(k, plural)| match count_of(k) {
            0 => None,
            n => Some(count(n, k, plural)),
        })
        .collect();
        if !parts.is_empty() {
            repo.facts.insert(0, parts.join(", "));
        }
        repo.stack.sort();
        repo.infrastructure.sort();
    }

    let overview = overview(&repo_nodes, &nodes, &edges, &pipelines, &categories);
    if let (Some(s), Some(more)) = (summary.as_mut(), extra_summary)
        && s.text.chars().count() < 160
        && !s.text.contains(&more)
    {
        s.text = format!("{} {more}", s.text);
    }

    let order = |k: &str| match k {
        "repository" => 0,
        "service" => 1,
        "app" => 2,
        "library" => 3,
        "chart" => 4,
        "compose" => 5,
        "pipeline" => 6,
        "ci-definition" => 7,
        "infrastructure" => 8,
        _ => 9,
    };
    let repo_index = |r: &str| repos.iter().position(|x| x.dir == r).unwrap_or(usize::MAX);
    let mut all_nodes = repo_nodes;
    all_nodes.extend(nodes);
    all_nodes.sort_by(|a, b| {
        (repo_index(&a.repo), order(&a.kind), &a.path, &a.id).cmp(&(
            repo_index(&b.repo),
            order(&b.kind),
            &b.path,
            &b.id,
        ))
    });
    DependencyMapDto {
        project_id: project_id.to_owned(),
        summary,
        overview,
        repositories,
        nodes: all_nodes,
        edges: edges
            .into_iter()
            .map(|((from, to, kind), via)| DependencyMapEdgeDto {
                inferred: kind == "calls" && via.starts_with("inferred"),
                from,
                to,
                kind,
                via,
            })
            .collect(),
    }
}

/// The project in a few lines: its repositories and parts, how they are
/// built and deployed, to which environments, on what, and how the
/// repositories depend on each other.
fn overview(
    repo_nodes: &[DependencyMapNodeDto],
    nodes: &[DependencyMapNodeDto],
    edges: &Edges,
    pipelines: &[PipelineDraft],
    categories: &BTreeMap<String, usize>,
) -> Vec<String> {
    let mut out = Vec::new();
    if repo_nodes.is_empty() {
        return out;
    }
    let names: Vec<String> = repo_nodes.iter().map(|r| r.name.clone()).collect();
    out.push(format!(
        "{}: {}",
        count(repo_nodes.len(), "repository", "repositories"),
        list(&names, 8)
    ));
    let of = |k: &str| nodes.iter().filter(|n| n.kind == k).count();
    let mut langs: Vec<String> = Vec::new();
    for r in repo_nodes {
        for s in &r.stack {
            push_unique(&mut langs, s.clone());
        }
    }
    let parts: Vec<String> = [
        ("service", "services"),
        ("app", "apps"),
        ("library", "libraries"),
    ]
    .iter()
    .filter(|(k, _)| of(k) > 0)
    .map(|(k, p)| count(of(k), k, p))
    .collect();
    if !parts.is_empty() {
        out.push(if langs.is_empty() {
            format!("Made of {}", parts.join(", "))
        } else {
            format!("Made of {}, in {}", parts.join(", "), langs.join(", "))
        });
    }
    if !categories.is_empty() {
        let mut cats: Vec<(&String, &usize)> = categories.iter().collect();
        cats.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let line: Vec<String> = cats
            .iter()
            .map(|(c, n)| {
                if **n == 1 {
                    format!("1 {c}")
                } else {
                    format!("{n} × {c}")
                }
            })
            .collect();
        out.push(format!("Built as {}", list(&line, 6)));
    }
    let mut deploy: Vec<String> = Vec::new();
    let mut systems: Vec<String> = Vec::new();
    for p in pipelines {
        push_unique(&mut systems, p.system.to_owned());
    }
    if !pipelines.is_empty() {
        deploy.push(format!(
            "{} ({})",
            count(pipelines.len(), "pipeline", "pipelines"),
            systems.join(", ")
        ));
    }
    let cis: Vec<String> = nodes
        .iter()
        .filter(|n| n.kind == "ci-definition")
        .filter(|n| {
            edges
                .keys()
                .any(|(_, t, k)| t == &n.id && k == "deployed-by")
        })
        .map(|n| n.id.trim_start_matches("ci:").to_owned())
        .collect();
    if !cis.is_empty() {
        deploy.push(format!(
            "shared CI definitions that build or deploy parts: {}",
            list(&cis, 6)
        ));
    }
    let charts: Vec<String> = nodes
        .iter()
        .filter(|n| n.kind == "chart")
        .map(|n| n.name.clone())
        .collect();
    if !charts.is_empty() {
        deploy.push(format!(
            "{}: {}",
            count(charts.len(), "Helm chart", "Helm charts"),
            list(&charts, 6)
        ));
    }
    if of("compose") > 0 {
        deploy.push(count(of("compose"), "compose file", "compose files"));
    }
    if !deploy.is_empty() {
        out.push(format!("Built and deployed by {}", deploy.join("; ")));
    }
    // Environments per pipeline (each its own gates), then what a chart's
    // values name that no pipeline of its repository does.
    let repo_label = |dir: &str| {
        repo_nodes
            .iter()
            .find(|r| r.repo == dir)
            .map_or_else(|| dir.to_owned(), |r| r.name.clone())
    };
    for r in repo_nodes {
        let mine: Vec<&PipelineDraft> = pipelines
            .iter()
            .filter(|p| p.repo == r.repo && !p.parsed.environments.is_empty())
            .collect();
        let mut covered: Vec<String> = Vec::new();
        for p in &mine {
            let envs = &p.parsed.environments;
            envs.iter()
                .for_each(|e| push_unique(&mut covered, e.clone()));
            let who = if mine.len() > 1 {
                format!("{} ({})", repo_label(&p.repo), p.file)
            } else {
                repo_label(&p.repo)
            };
            let gated: Vec<String> = envs
                .iter()
                .filter(|e| p.parsed.manual.contains(e))
                .cloned()
                .collect();
            out.push(if gated.is_empty() {
                format!("Environments of {who}: {}", envs.join(", "))
            } else {
                format!(
                    "Environments of {who}: {}; by hand only: {}",
                    envs.join(", "),
                    gated.join(", ")
                )
            });
        }
        for n in nodes
            .iter()
            .filter(|n| n.kind == "chart" && n.repo == r.repo)
        {
            let rest: Vec<String> = n
                .environments
                .iter()
                .filter(|e| !covered.contains(e))
                .cloned()
                .collect();
            if !rest.is_empty() {
                out.push(format!(
                    "Environments of {} (chart {}): {}",
                    repo_label(&r.repo),
                    n.name,
                    rest.join(", ")
                ));
            }
        }
    }
    let infra: Vec<String> = nodes
        .iter()
        .filter(|n| n.kind == "infrastructure")
        .map(|n| {
            let users = edges
                .keys()
                .filter(|(_, t, k)| t == &n.id && k == "uses")
                .count();
            format!("{} ({})", n.name, count(users, "user", "users"))
        })
        .collect();
    if !infra.is_empty() {
        out.push(format!("Runs on {}", infra.join(", ")));
    }
    // Repository to repository: the edges that cross.
    let repo_of: BTreeMap<&str, &str> = nodes
        .iter()
        .map(|n| (n.id.as_str(), n.repo.as_str()))
        .collect();
    let mut across: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    for (f, t, k) in edges.keys() {
        if k != "depends-on" && k != "deployed-by" && k != "calls" {
            continue;
        }
        let (Some(a), Some(b)) = (repo_of.get(f.as_str()), repo_of.get(t.as_str())) else {
            continue;
        };
        if a != b && !a.is_empty() && !b.is_empty() {
            *across
                .entry(((*a).to_owned(), (*b).to_owned(), k.clone()))
                .or_default() += 1;
        }
    }
    if !across.is_empty() {
        let lines: Vec<String> = across
            .iter()
            .map(|((a, b, k), n)| {
                let what = match k.as_str() {
                    "deployed-by" => "deployed by",
                    "calls" => "calls",
                    _ => "depends on",
                };
                format!("{a} {what} {b} ({})", count(*n, "link", "links"))
            })
            .collect();
        out.push(format!("Across repositories: {}", lines.join(", ")));
    }
    out
}
