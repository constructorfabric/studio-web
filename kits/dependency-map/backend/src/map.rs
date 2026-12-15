//! A project's dependency map, put together from its repositories' files
//! (issue #1220): what the project is, what it is made of, and how each part
//! is built and deployed.
//!
//! **Nodes.** Each repository; each *unit* in it -- a directory with a
//! package manifest or a Dockerfile -- as a `service` (it is built into an
//! image or deployed by a chart or compose file), an `app` (it runs on its
//! own: a web front end, a binary, a start script) or a `library` (the
//! rest); each Helm `chart`, CI `pipeline` and `compose` file.
//!
//! **Edges**, `from` → `to`:
//! - `contains`: a repository → each node found in it;
//! - `depends-on`: a unit → a unit of the project its manifest depends on (by
//!   package name, or by the path a manifest gives), whose image its
//!   Dockerfile builds `FROM`, or a compose service it `depends_on`; a chart
//!   → a chart it depends on (`file://`);
//! - `deployed-by`: a unit → the chart whose values name its image (or whose
//!   name is its name), the compose file that builds it, the pipeline that
//!   names its directory or Dockerfile; a chart → the pipeline that names
//!   its directory.
//!
//! Every edge says what it was read from (`via`). Nothing here guesses with
//! a model: the same files give the same map.
//!
//! [`to_read`] says which files of a repository the map reads; [`build`]
//! puts them together.

use std::collections::{BTreeMap, BTreeSet};

use crate::scan::{self, Eco, Package, Role};

/// Files read per repository, at most: manifests first, the shallowest first.
pub const MAX_READ_PER_REPO: usize = 240;
/// Units per repository, at most, the shallowest first.
pub const MAX_UNITS_PER_REPO: usize = 80;
/// Charts, pipelines and compose files per repository, at most, of each.
pub const MAX_DEPLOYERS_PER_REPO: usize = 40;
/// External dependency names kept per unit.
pub const MAX_EXTERNAL: usize = 30;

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
    /// `compose` | `readme` | `doc` | `gear`.
    pub role: String,
}

/// One node of the map.
#[derive(Debug, Clone, PartialEq)]
#[toolkit_macros::api_dto(response)]
pub struct DependencyMapNodeDto {
    /// Stable while the files are: `repo:<repo>`, `unit:<repo>:<dir>`,
    /// `chart:<repo>:<dir>`, `pipeline:<repo>:<file>`, `compose:<repo>:<file>`.
    pub id: String,
    /// `repository` | `service` | `app` | `library` | `chart` | `pipeline` |
    /// `compose`.
    pub kind: String,
    pub name: String,
    /// The repository it is in (the project source's name).
    pub repo: String,
    /// Its directory in the repository (`""` at the root); a pipeline's or
    /// compose file's file.
    pub path: String,
    /// Languages and frameworks, as a person names them.
    pub stack: Vec<String>,
    /// What it says it is: a README's first paragraph, a chart's
    /// description.
    pub description: Option<String>,
    /// How it is built: its manifests and Dockerfiles.
    pub build: Vec<DependencyMapFileDto>,
    /// How it is deployed: the charts, values, compose and pipeline files
    /// that deploy it.
    pub deploy: Vec<DependencyMapFileDto>,
    /// The environments it is deployed to, as its deployers name them.
    pub environments: Vec<String>,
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
    /// `contains` | `depends-on` | `deployed-by`.
    pub kind: String,
    /// What it was read from, in a few words.
    pub via: String,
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
    let mut wanted: Vec<(u8, usize, &str)> = Vec::new();
    let mut readme = false;
    for f in files {
        let rank = match scan::classify(f) {
            Some(Role::Readme) if !readme => {
                readme = scan::dir_of(f).is_empty();
                0
            }
            Some(Role::Readme | Role::Doc) => 6,
            Some(Role::Chart | Role::Compose) => 1,
            Some(Role::Manifest(_)) => 2,
            Some(Role::Dockerfile) => 3,
            Some(Role::Values)
                if chart_dirs.contains(scan::dir_of(f))
                    && scan::values_environment(scan::base_of(f)).is_none() =>
            {
                4
            }
            Some(Role::Pipeline(_)) => 5,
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
    deps: Vec<(scan::Dep, String)>,
    stack: Vec<String>,
    runnable: bool,
    /// Its manifest names a build command (`scripts.build`).
    built: bool,
    facts: Vec<String>,
    bases: Vec<String>,
}

impl Unit {
    /// It runs on its own without an image: a binary, a start script, or a
    /// web front end with a build of its own. A component library that
    /// depends on React is not one.
    fn is_app(&self) -> bool {
        self.runnable
            || (self.built
                && self
                    .stack
                    .iter()
                    .any(|s| scan::FRONTEND.contains(&s.as_str())))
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
    environments: Vec<String>,
    text: String,
}

#[derive(Debug)]
struct ComposeDraft {
    repo: String,
    file: String,
    services: Vec<scan::ComposeService>,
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
    let text = &text[..text.len().min(scan::MAX_TEXT)];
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
            unit.name.clone_from(name);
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
        unit.built = true;
        unit.facts
            .push(format!("Built with `{}`", scan::cut(script, 120)));
    }
    if eco == Eco::Dotnet && base.to_ascii_lowercase().ends_with(".fsproj") {
        push_unique(&mut unit.stack, "F#".to_owned());
    }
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
/// members and nothing of their own, and nothing builds it.
fn only_a_workspace(unit: &Unit, texts: &BTreeMap<String, String>) -> bool {
    unit.dockerfiles.is_empty()
        && !unit.manifests.is_empty()
        && unit.manifests.iter().all(|(path, eco)| {
            let Some(text) = texts.get(path) else {
                return false;
            };
            match eco {
                Eco::Node => scan::package_json(text).is_some_and(|p| p.workspace.is_some()),
                Eco::Rust => scan::cargo_toml(text, false).is_some_and(|p| p.workspace.is_some()),
                Eco::Java if path.ends_with("pom.xml") => scan::pom_xml(text).workspace.is_some(),
                _ => false,
            }
        })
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

    for repo in repos {
        let mut repo_node = DependencyMapNodeDto {
            id: format!("repo:{}", repo.dir),
            kind: "repository".into(),
            name: repo.full_path.clone(),
            repo: repo.dir.clone(),
            path: String::new(),
            stack: Vec::new(),
            description: None,
            build: Vec::new(),
            deploy: Vec::new(),
            environments: Vec::new(),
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
        let mut truncated = to_read(&synced.files).len() >= MAX_READ_PER_REPO;
        let all: BTreeSet<&str> = synced.files.iter().map(String::as_str).collect();
        let text = |p: &str| synced.texts.get(p).map(String::as_str);

        // What each file is.
        let mut unit_dirs: BTreeMap<String, Unit> = BTreeMap::new();
        let mut chart_dirs: BTreeMap<String, ChartDraft> = BTreeMap::new();
        let mut values: Vec<&str> = Vec::new();
        let mut docs: Vec<DependencyMapFileDto> = Vec::new();
        let mut readme: Option<&str> = None;
        let mut repo_pipelines = Vec::new();
        let mut repo_composes = Vec::new();
        for f in &synced.files {
            let dir = scan::dir_of(f).to_owned();
            match scan::classify(f) {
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
                Some(Role::Compose) => repo_composes.push(f.clone()),
                Some(Role::Readme) => {
                    if readme.is_none() && text(f).is_some() {
                        readme = Some(f.as_str());
                    } else {
                        docs.push(file(&repo.dir, f, "readme"));
                    }
                }
                Some(Role::Doc) => docs.push(file(&repo.dir, f, "doc")),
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
        if unit_dirs.len() > 1
            && let Some(root) = unit_dirs.get("")
            && only_a_workspace(root, &synced.texts)
        {
            let root = unit_dirs.remove("").unwrap_or_default();
            let mut probe = Unit::default();
            for (path, eco) in &root.manifests {
                read_manifest(&mut probe, path, *eco, text(path), &all);
                repo_node.files.push(file(&repo.dir, path, "manifest"));
            }
            repo_node.facts.extend(probe.facts);
        }
        if unit_dirs.len() > MAX_UNITS_PER_REPO {
            truncated = true;
            let mut keep: Vec<String> = unit_dirs.keys().cloned().collect();
            keep.sort_by_key(|d| (depth(d), d.clone()));
            keep.truncate(MAX_UNITS_PER_REPO);
            unit_dirs.retain(|d, _| keep.contains(d));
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
        if let Some(s) = summary.as_mut() {
            s.docs.extend(docs.iter().cloned());
        }
        repo_node.files.extend(docs);

        // Each unit's manifests and Dockerfiles.
        let name = repo_name(&repo.full_path, &repo.dir);
        for (dir, mut unit) in unit_dirs {
            unit.manifests.sort();
            for (path, eco) in unit.manifests.clone() {
                read_manifest(&mut unit, &path, eco, text(&path), &all);
            }
            unit.typescript |= all.contains(
                scan::join(&dir, "tsconfig.json")
                    .unwrap_or_default()
                    .as_str(),
            );
            for df in unit.dockerfiles.clone() {
                let parsed = scan::dockerfile(text(&df).unwrap_or_default());
                for b in parsed.bases {
                    push_unique(&mut unit.bases, b);
                }
                for p in parsed.ports {
                    push_unique(&mut unit.facts, format!("Exposes {p}"));
                }
            }
            if !unit.gear.is_empty() {
                push_unique(&mut unit.stack, "Gears".to_owned());
                unit.facts
                    .push("A gear: it declares itself in gear.toml or gear.gdl".into());
            }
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
            units.push(unit);
        }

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
        for (file, system) in repo_pipelines.into_iter().take(MAX_DEPLOYERS_PER_REPO) {
            let body = text(&file).unwrap_or_default();
            let parsed = if body.is_empty() || system == "Jenkins" {
                scan::Pipeline::default()
            } else {
                scan::pipeline(body)
            };
            pipelines.push(PipelineDraft {
                repo: repo.dir.clone(),
                name: parsed.name.unwrap_or_else(|| file.clone()),
                environments: parsed.environments,
                text: body.to_owned(),
                file,
                system,
            });
        }
        for file in repo_composes.into_iter().take(MAX_DEPLOYERS_PER_REPO) {
            composes.push(ComposeDraft {
                repo: repo.dir.clone(),
                services: scan::compose(text(&file).unwrap_or_default()),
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

    // Compose: what it builds names the unit's image too.
    let mut compose_links: Vec<(usize, usize, String)> = Vec::new();
    for (ci, c) in composes.iter().enumerate() {
        let cdir = scan::dir_of(&c.file);
        for s in &c.services {
            let Some(ctx) = s.context.as_deref().and_then(|x| scan::join(cdir, x)) else {
                continue;
            };
            if let Some(ui) = units.iter().position(|u| u.repo == c.repo && u.dir == ctx) {
                units[ui].image_names.insert(norm(&s.name));
                if let Some(img) = &s.image {
                    units[ui].image_names.insert(scan::image_name(img));
                }
                compose_links.push((ci, ui, s.name.clone()));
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
    let ids: Vec<String> = units.iter().map(|u| unit_id(&u.repo, &u.dir)).collect();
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
                }
            }
        }
        // An image another unit builds, built FROM.
        for base in &u.bases {
            let short = scan::image_name(base);
            if let Some(t) = units
                .iter()
                .position(|o| !o.dockerfiles.is_empty() && o.image_names.contains(&short))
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
    }

    // Compose files: what they build is deployed by them; `depends_on`
    // between two units is a dependency.
    let compose_ids: Vec<String> = composes
        .iter()
        .map(|c| format!("compose:{}:{}", c.repo, c.file))
        .collect();
    for (ci, ui, service) in &compose_links {
        add_edge(
            &mut edges,
            &ids[*ui],
            &compose_ids[*ci],
            "deployed-by",
            format!("service {service}"),
        );
    }
    for (ci, c) in composes.iter().enumerate() {
        let unit_of = |service: &str| {
            compose_links
                .iter()
                .find(|(x, _, s)| *x == ci && s == service)
                .map(|(_, u, _)| *u)
        };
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
                        units[u].image_names.contains(&short)
                            && (units[u].repo == c.repo) == same_repo
                    })
                    .collect();
                // Units that build an image first.
                let built: Vec<usize> = all
                    .iter()
                    .copied()
                    .filter(|&u| !units[u].dockerfiles.is_empty())
                    .collect();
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
        for (dep, repository) in &c.dependencies {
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

    // Pipelines: what they name by its directory or Dockerfile.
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
            let library = u.dockerfiles.is_empty() && !u.is_app();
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
        // A pipeline that builds an image and names no unit builds the root's.
        if !named_one && scan::builds_image(&p.text) {
            if let Some(ui) = units
                .iter()
                .position(|u| u.repo == p.repo && u.dir.is_empty() && !u.dockerfiles.is_empty())
            {
                add_edge(
                    &mut edges,
                    &ids[ui],
                    &pipeline_ids[pi],
                    "deployed-by",
                    "builds an image".into(),
                );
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
    // Where a deployer deploys to, and its files, a chart's pipelines included.
    let deploy_of = |id: &str| -> (Vec<DependencyMapFileDto>, Vec<String>) {
        let mut files = Vec::new();
        let mut envs: Vec<String> = Vec::new();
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
                p.environments
                    .iter()
                    .for_each(|e| push_unique(&mut envs, e.clone()));
            } else if let Some(c) = compose_of(&d) {
                push_unique(&mut files, file(&c.repo, &c.file, "compose"));
            }
        }
        (files, envs)
    };

    for (i, u) in units.iter().enumerate() {
        let mut deploy = Vec::new();
        let mut environments = Vec::new();
        let mut deployed = false;
        for d in deployers(&ids[i]) {
            deployed |= d.starts_with("chart:") || d.starts_with("compose:");
            let (f, e) = deploy_of(&d);
            f.into_iter().for_each(|x| push_unique(&mut deploy, x));
            e.into_iter()
                .for_each(|x| push_unique(&mut environments, x));
        }
        let kind = if !u.dockerfiles.is_empty() || deployed {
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
        if !u.dockerfiles.is_empty() {
            push_unique(&mut stack, "Docker".to_owned());
        }
        let mut build: Vec<DependencyMapFileDto> = u
            .manifests
            .iter()
            .map(|(p, _)| file(&u.repo, p, "manifest"))
            .collect();
        build.extend(u.dockerfiles.iter().map(|p| file(&u.repo, p, "dockerfile")));
        let mut files = build.clone();
        files.extend(u.gear.iter().map(|p| file(&u.repo, p, "gear")));
        files.extend(deploy.iter().cloned());
        let mut facts = u.facts.clone();
        for b in &u.bases {
            facts.push(format!("Image built from {b}"));
        }
        let external: Vec<String> = externals[i].iter().take(MAX_EXTERNAL).cloned().collect();
        nodes.push(DependencyMapNodeDto {
            id: ids[i].clone(),
            kind: kind.into(),
            name: u.name.clone(),
            repo: u.repo.clone(),
            path: u.dir.clone(),
            stack,
            description: None,
            build,
            deploy,
            environments,
            files,
            facts,
            external_count: u32::try_from(externals[i].len()).unwrap_or(u32::MAX),
            external,
        });
    }
    for (ci, c) in charts.iter().enumerate() {
        let (mut deploy, environments) = deploy_of(&chart_ids[ci]);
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
        facts.extend(c.dependencies.iter().map(|(n, r)| {
            if r.is_empty() {
                format!("Depends on the chart {n}")
            } else {
                format!("Depends on the chart {n} ({r})")
            }
        }));
        nodes.push(DependencyMapNodeDto {
            id: chart_ids[ci].clone(),
            kind: "chart".into(),
            name: c.name.clone(),
            repo: c.repo.clone(),
            path: c.dir.clone(),
            stack: vec!["Helm".into()],
            description: c.description.clone(),
            build: Vec::new(),
            files: own.iter().chain(deploy.iter()).cloned().collect(),
            deploy,
            environments,
            facts,
            external: Vec::new(),
            external_count: 0,
        });
    }
    for (pi, p) in pipelines.iter().enumerate() {
        let f = file(&p.repo, &p.file, "pipeline");
        nodes.push(DependencyMapNodeDto {
            id: pipeline_ids[pi].clone(),
            kind: "pipeline".into(),
            name: p.name.clone(),
            repo: p.repo.clone(),
            path: p.file.clone(),
            stack: vec![p.system.into()],
            description: None,
            build: Vec::new(),
            deploy: vec![f.clone()],
            environments: p.environments.clone(),
            files: vec![f],
            facts: Vec::new(),
            external: Vec::new(),
            external_count: 0,
        });
    }
    for (ci, c) in composes.iter().enumerate() {
        let f = file(&c.repo, &c.file, "compose");
        nodes.push(DependencyMapNodeDto {
            id: compose_ids[ci].clone(),
            kind: "compose".into(),
            name: c.file.clone(),
            repo: c.repo.clone(),
            path: c.file.clone(),
            stack: vec!["Docker Compose".into()],
            description: None,
            build: Vec::new(),
            deploy: vec![f.clone()],
            environments: Vec::new(),
            files: vec![f],
            facts: c
                .services
                .iter()
                .map(|s| match (&s.context, &s.image) {
                    (Some(ctx), _) => format!("Service {} built from {ctx}", s.name),
                    (None, Some(img)) => format!("Service {} runs {img}", s.name),
                    _ => format!("Service {}", s.name),
                })
                .collect(),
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
            }
        }
        let count = |k: &str| inside.iter().filter(|n| n.kind == k).count();
        let parts: Vec<String> = [
            ("service", "services"),
            ("app", "apps"),
            ("library", "libraries"),
            ("chart", "charts"),
            ("pipeline", "pipelines"),
        ]
        .iter()
        .filter_map(|(k, plural)| match count(k) {
            0 => None,
            1 => Some(format!("1 {k}")),
            n => Some(format!("{n} {plural}")),
        })
        .collect();
        if !parts.is_empty() {
            repo.facts.insert(0, parts.join(", "));
        }
        repo.stack.sort();
    }

    let order = |k: &str| match k {
        "repository" => 0,
        "service" => 1,
        "app" => 2,
        "library" => 3,
        "chart" => 4,
        "compose" => 5,
        _ => 6,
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
        repositories,
        nodes: all_nodes,
        edges: edges
            .into_iter()
            .map(|((from, to, kind), via)| DependencyMapEdgeDto {
                from,
                to,
                kind,
                via,
            })
            .collect(),
    }
}
