//! A project's build derived from its repositories (ADR-0089): every
//! deployable part found in them, each with the recipe that builds it, the
//! evidence it was read from and how sure the reading is.
//!
//! - `dockerfile`: the repository's own Dockerfile; each final target of a
//!   multi-target Dockerfile is an image of its own.
//! - `static-web`: a Vite / webpack / Create React App / Next.js export app
//!   without a Dockerfile, built by a Dockerfile Studio generates (Node and
//!   the package manager the repository pins, the workspace filter, the
//!   output folder) and served by unprivileged nginx.
//! - `dotnet-service`: a `Microsoft.NET.Sdk.Web` project without a
//!   Dockerfile: `dotnet publish` onto the ASP.NET runtime.
//! - `node-service`, `go-service`, `rust-service`, `python-service`: found and
//!   shown, not generated yet (`supported: false` with the reason).
//!
//! A Dockerfile the repository has always wins over a generated one: a part
//! a Dockerfile builds (in its folder, or naming its folder) gets no recipe
//! of its own. A generated Dockerfile is kept with the build setup
//! ([`GeneratedDockerfile`]) and reaches BuildKit from the build's work
//! folder, never committed (`build::prepare_own`).
//!
//! Pure: the service lists each repository's files at its synced commit and
//! reads the ones [`wanted`] names; nothing here does I/O. Detection lives in
//! the core, beside the own build it proposes, and not in the Dependency map
//! kit: the core knows no kit (ADR-0079), and a build needs more than the map
//! says of a part (the exact Node and package-manager versions, the output
//! folder, the project file to publish).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value as Json;

use super::build_detect::{self, image_name};
use super::default_chart::WebApp;
use super::model::{
    GeneratedDockerfile, OwnBuild, OwnComponent, OwnImage, PartOverride, ValuesPaths,
};

/// At most this many files are read from one repository.
pub const MAX_READ: usize = 300;
/// At most this many parts are proposed from one repository.
pub const MAX_PARTS: usize = 20;

/// The Node version a static web app is built with when the repository pins
/// none: the active LTS line.
pub const DEFAULT_NODE: &str = "22";
/// The .NET version a project is built with when it names no target
/// framework.
pub const DEFAULT_DOTNET: &str = "8.0";
/// The image that serves a static bundle: nginx as uid 101, on port 8080.
pub const STATIC_RUNTIME: &str = "nginxinc/nginx-unprivileged:1.29-alpine";
/// The uid the ASP.NET images' `app` user has (`APP_UID`).
pub const DOTNET_UID: u32 = 1654;
/// nginx-unprivileged's uid.
pub const NGINX_UID: u32 = 101;

/// One repository's files, as the service read them at its synced commit.
#[derive(Debug, Clone, Default)]
pub struct RepoFiles {
    /// The component's `source`: `None` for the project's home repository.
    pub source: Option<String>,
    /// `owner/name`.
    pub full_path: String,
    /// Every file's path.
    pub paths: Vec<String>,
    /// The texts of the files [`wanted`] named that exist.
    pub texts: BTreeMap<String, String>,
}

impl RepoFiles {
    fn has(&self, path: &str) -> bool {
        self.paths.iter().any(|p| p == path)
    }

    fn text(&self, path: &str) -> Option<&str> {
        self.texts.get(path).map(String::as_str)
    }

    /// The first of `names` in `dir` that the repository has.
    fn first_in(&self, dir: &str, names: &[&str]) -> Option<String> {
        names.iter().map(|n| join(dir, n)).find(|p| self.has(p))
    }
}

/// How a part is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Recipe {
    Dockerfile,
    StaticWeb,
    NodeService,
    DotnetService,
    GoService,
    RustService,
    PythonService,
}

impl Recipe {
    pub fn as_str(self) -> &'static str {
        match self {
            Recipe::Dockerfile => "dockerfile",
            Recipe::StaticWeb => "static-web",
            Recipe::NodeService => "node-service",
            Recipe::DotnetService => "dotnet-service",
            Recipe::GoService => "go-service",
            Recipe::RustService => "rust-service",
            Recipe::PythonService => "python-service",
        }
    }

    /// The recipes whose Dockerfile Studio generates.
    pub fn generated(self) -> bool {
        matches!(self, Recipe::StaticWeb | Recipe::DotnetService)
    }
}

/// How sure the reading is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// The repository says it outright (its own Dockerfile, a pinned
    /// toolchain).
    High,
    /// Read from conventions the files follow; one thing was assumed.
    Medium,
    /// Several things were assumed: check the Dockerfile before building.
    Low,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Confidence::High => "high",
            Confidence::Medium => "medium",
            Confidence::Low => "low",
        }
    }
}

/// One thing a file said that the proposal rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub path: String,
    pub says: String,
}

fn ev(path: impl Into<String>, says: impl Into<String>) -> Evidence {
    Evidence {
        path: path.into(),
        says: says.into(),
    }
}

/// What a question asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionKind {
    /// A build arg: its answer goes into the image's `build_args`.
    BuildArg,
    /// The path the default chart's probes ask (`web.health_path`).
    HealthPath,
}

impl QuestionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            QuestionKind::BuildArg => "build_arg",
            QuestionKind::HealthPath => "health_path",
        }
    }
}

/// What the proposal could not tell from the files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// The build arg's name, or `health_path`.
    pub key: String,
    pub kind: QuestionKind,
    pub prompt: String,
    /// What it is when nobody answers.
    pub default: Option<String>,
    /// The part cannot be applied without an answer.
    pub required: bool,
}

/// One deployable part of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Stable across reads of the same files: `<repository>:<locator>`.
    pub id: String,
    pub source: Option<String>,
    pub repository: String,
    /// Its folder in the repository (`.` for the root).
    pub dir: String,
    pub recipe: Recipe,
    /// Studio can build it as proposed.
    pub supported: bool,
    /// Why not, when it cannot.
    pub reason: Option<String>,
    pub confidence: Confidence,
    pub evidence: Vec<Evidence>,
    pub questions: Vec<Question>,
    pub notes: Vec<String>,
    /// The image it builds; for a generated recipe with its Dockerfile.
    pub image: Option<OwnImage>,
    /// The repository's chart that deploys it; else Studio's default chart
    /// with [`Self::web`].
    pub chart: Option<String>,
    pub web: Option<WebApp>,
    /// The workspace filter that builds it (`@acme/admin`), in a workspace.
    pub filter: Option<String>,
    /// What builds it, as `(tool, version)`: `("Node", "24.22.2")`.
    pub toolchain: Vec<(String, String)>,
    /// How it is built, in plain words, in order.
    pub steps: Vec<String>,
    /// What building it makes.
    pub output: Output,
    /// What deploys or runs what it makes: the repository's chart, a
    /// compose file, a CI pipeline.
    pub consumers: Vec<Evidence>,
    /// Built unless the person left it out (supported parts only).
    pub included: bool,
    /// The Dockerfile Studio generated, when the configuration edited it
    /// (the image then carries the edit): what "reset" goes back to.
    pub studio_dockerfile: Option<String>,
}

/// What building a part makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// `container-image`, `static-bundle-image` (a static bundle served by
    /// nginx in an image), or `none` for a part Studio cannot build yet.
    pub kind: &'static str,
    /// The image's name under the project's path in the registry.
    pub image: Option<String>,
}

/// How an image a build publishes is named (`build::prepare`): the
/// registry's prefix, the project's path, the image, the commit.
pub const IMAGE_REFERENCE: &str = "{registry}/{project}/{image}:sha-{commit12}";

fn output_of(recipe: Recipe, image: Option<&OwnImage>) -> Output {
    Output {
        kind: match (recipe, image) {
            (_, None) => "none",
            (Recipe::StaticWeb, _) => "static-bundle-image",
            _ => "container-image",
        },
        image: image.map(|i| i.name.clone()),
    }
}

/// What [`propose`] answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub parts: Vec<Part>,
    /// Every supported part assembled into an own build; `None` when there
    /// is none.
    pub build: Option<OwnBuild>,
    pub notes: Vec<String>,
}

// ------------------------------------------------------------ paths

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(".", |(d, _)| d)
}

fn base_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, b)| b)
}

fn join(dir: &str, name: &str) -> String {
    if dir == "." || dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn depth(dir: &str) -> usize {
    if dir == "." {
        0
    } else {
        dir.split('/').count()
    }
}

/// Folders no deployable part lives in.
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "vendor",
    "bin",
    "obj",
    "dist",
    "target",
    "test",
    "tests",
    "__tests__",
    "e2e",
    "fixtures",
    "testdata",
    "examples",
    "example",
    "samples",
];

fn skipped(dir: &str) -> bool {
    dir != "."
        && dir.split('/').any(|s| {
            s.starts_with('.')
                || SKIP_DIRS.contains(&s)
                || s.ends_with(".Tests")
                || s.ends_with(".Test")
                || s.ends_with("-e2e")
        })
}

/// A compose file or a CI pipeline: what may deploy or run a part.
fn is_consumer_file(path: &str) -> bool {
    let dir = dir_of(path);
    let name = base_of(path);
    let yaml = name.ends_with(".yml") || name.ends_with(".yaml");
    (yaml
        && depth(dir) <= 2
        && !skipped(dir)
        && (name.starts_with("docker-compose") || name.starts_with("compose")))
        || (yaml && dir == ".github/workflows")
        || path == ".gitlab-ci.yml"
        || (yaml && dir == ".gitlab" && depth(dir) == 1)
        || path == "Jenkinsfile"
        || path == "azure-pipelines.yml"
}

fn is_dockerfile(name: &str) -> bool {
    // `Dockerfile.dockerignore` is the ignore file of `Dockerfile`, not a
    // Dockerfile of its own.
    !name.ends_with(".dockerignore")
        && (name == "Dockerfile"
            || name.starts_with("Dockerfile.")
            || name.ends_with(".Dockerfile"))
}

const VITE_CONFIGS: &[&str] = &[
    "vite.config.ts",
    "vite.config.mts",
    "vite.config.js",
    "vite.config.mjs",
    "vite.config.cts",
    "vite.config.cjs",
];
const NEXT_CONFIGS: &[&str] = &["next.config.js", "next.config.mjs", "next.config.ts"];
const WEBPACK_CONFIGS: &[&str] = &[
    "webpack.config.js",
    "webpack.config.ts",
    "webpack.config.cjs",
    "webpack.config.mjs",
];
const ENV_FILES: &[&str] = &[".env", ".env.example", ".env.sample", ".env.production"];
const NODE_PINS: &[&str] = &[".nvmrc", ".node-version"];

/// The files [`detect`] reads from a repository whose files are `paths`,
/// most telling first, at most [`MAX_READ`].
pub fn wanted(paths: &[String]) -> Vec<String> {
    let mut first: Vec<String> = Vec::new();
    let mut then: Vec<String> = Vec::new();
    let has: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    for root in [
        "package.json",
        "pnpm-workspace.yaml",
        "turbo.json",
        "nx.json",
        ".nvmrc",
        ".node-version",
        ".npmrc",
        "Directory.Build.props",
        "global.json",
        "nuget.config",
        "NuGet.Config",
    ] {
        if has.contains(root) {
            first.push(root.to_owned());
        }
    }
    for p in paths {
        let dir = dir_of(p);
        let name = base_of(p);
        if is_consumer_file(p) {
            then.push(p.clone());
            continue;
        }
        if skipped(dir) || depth(dir) > 4 {
            continue;
        }
        if is_dockerfile(name)
            || name == "Chart.yaml"
            || name.ends_with(".csproj")
            || (name == "package.json" && dir != ".")
        {
            first.push(p.clone());
        } else if name == "values.yaml" && has.contains(join(dir, "Chart.yaml").as_str()) {
            then.push(p.clone());
        }
    }
    // What a package's or a project's folder says beside its manifest.
    let unit_dirs: BTreeSet<String> = first
        .iter()
        .filter(|p| base_of(p) == "package.json" || p.ends_with(".csproj"))
        .map(|p| dir_of(p).to_owned())
        .collect();
    for dir in &unit_dirs {
        for name in VITE_CONFIGS
            .iter()
            .chain(NEXT_CONFIGS)
            .chain(WEBPACK_CONFIGS)
            .chain(ENV_FILES)
            .chain(NODE_PINS)
            .chain(["Program.cs"].iter())
        {
            let p = join(dir, name);
            if has.contains(p.as_str()) && !first.contains(&p) {
                then.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for p in first.into_iter().chain(then) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out.truncate(MAX_READ);
    out
}

// ------------------------------------------------------------ Dockerfiles

/// One `FROM`'s stage of a Dockerfile.
#[derive(Debug, Clone)]
struct Stage {
    name: Option<String>,
    /// Its instructions, `FROM` first, continuation lines joined.
    lines: Vec<String>,
    /// The stages it builds on: its `FROM`, `COPY --from`, `--mount=from=`.
    uses: Vec<String>,
}

/// The logical instructions of a Dockerfile: continuation lines joined,
/// comments and blank lines dropped.
fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    for raw in text.lines() {
        let t = raw.trim_end_matches('\r').trim();
        if t.starts_with('#') || t.is_empty() {
            continue;
        }
        let (body, more) = match t.strip_suffix('\\') {
            Some(b) => (b.trim_end(), true),
            None => (t, false),
        };
        let joined = match current.take() {
            Some(mut c) => {
                c.push(' ');
                c.push_str(body);
                c
            }
            None => body.to_owned(),
        };
        if more {
            current = Some(joined);
        } else {
            out.push(joined);
        }
    }
    if let Some(c) = current {
        out.push(c);
    }
    out
}

/// The global `ARG`s (before the first `FROM`) and the stages.
fn stages(text: &str) -> (Vec<String>, Vec<Stage>) {
    let mut global = Vec::new();
    let mut out: Vec<Stage> = Vec::new();
    for line in logical_lines(text) {
        let mut words = line.split_whitespace();
        let keyword = words.next().unwrap_or("").to_ascii_uppercase();
        if keyword == "FROM" {
            let args: Vec<&str> = words.filter(|w| !w.starts_with("--")).collect();
            let name = match args.as_slice() {
                [_, a, n, ..] if a.eq_ignore_ascii_case("as") => Some((*n).to_owned()),
                _ => None,
            };
            let base = args.first().map(|b| (*b).to_owned()).unwrap_or_default();
            out.push(Stage {
                name,
                lines: vec![line.clone()],
                uses: vec![base],
            });
            continue;
        }
        match out.last_mut() {
            None => global.push(line),
            Some(s) => {
                for w in line.split_whitespace() {
                    if let Some(f) = w.strip_prefix("--from=") {
                        s.uses.push(f.to_owned());
                    } else if let Some(m) = w.strip_prefix("--mount=") {
                        for kv in m.split(',') {
                            if let Some(f) = kv.strip_prefix("from=") {
                                s.uses.push(f.to_owned());
                            }
                        }
                    }
                }
                s.lines.push(line);
            }
        }
    }
    (global, out)
}

/// Stage names that build no image to deploy.
const NOT_DEPLOYED_STAGES: &[&str] = &[
    "test",
    "tests",
    "lint",
    "dev",
    "debug",
    "development",
    "devcontainer",
    "check",
];

fn not_deployed(name: &str) -> bool {
    NOT_DEPLOYED_STAGES.contains(&name.to_ascii_lowercase().as_str())
}

/// The targets of a Dockerfile worth an image each: the named stages no
/// deployed stage builds on, but a test or development stage (a test
/// stage built on `app` does not hide `app`). Empty for a Dockerfile whose
/// only final stage is its last (one image, no target); one target when
/// the last stage is one not deployed (a trailing `test`), which BuildKit
/// would otherwise build.
pub fn final_targets(text: &str) -> Vec<String> {
    let (_, all) = stages(text);
    let used: BTreeSet<String> = all
        .iter()
        .filter(|s| !s.name.as_deref().is_some_and(not_deployed))
        .flat_map(|s| s.uses.iter().map(|u| u.to_ascii_lowercase()))
        .collect();
    let finals: Vec<String> = all
        .iter()
        .filter_map(|s| s.name.clone())
        .filter(|n| !used.contains(&n.to_ascii_lowercase()))
        .filter(|n| !not_deployed(n))
        .collect();
    let last_not_deployed = all
        .last()
        .and_then(|s| s.name.as_deref())
        .is_some_and(not_deployed);
    if finals.len() > 1 || (finals.len() == 1 && last_not_deployed) {
        finals
    } else {
        Vec::new()
    }
}

/// One target's stage as a Dockerfile of its own (the global `ARG`s and
/// that stage), for [`build_detect::parse_dockerfile`] to read its port,
/// user and health check.
fn target_text(text: &str, target: &str) -> String {
    let (global, all) = stages(text);
    let stage = all
        .iter()
        .find(|s| s.name.as_deref() == Some(target))
        .map(|s| s.lines.clone())
        .unwrap_or_default();
    global
        .into_iter()
        .chain(stage)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A Dockerfile builds the unit in `dir` (whose project file is `file`,
/// when it has one): it sits in that folder, or a folder above it names the
/// unit's folder or project file.
fn covers(dockerfile: &str, text: &str, dir: &str, file: Option<&str>) -> bool {
    let at = dir_of(dockerfile);
    if at == dir {
        return true;
    }
    let above = at == "." || dir.starts_with(&format!("{at}/"));
    if !above || dir == "." {
        return false;
    }
    text.contains(dir) || file.is_some_and(|f| text.contains(base_of(f)))
}

// ------------------------------------------------------------ names

/// A name for an image or an application: lowercase letters, digits and
/// `-`; never empty.
fn dns_name(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let mut out = out.trim_matches('-').to_owned();
    out.truncate(50);
    let out = out.trim_matches('-').to_owned();
    if out.is_empty() {
        "app".to_owned()
    } else {
        out
    }
}

/// `@acme/admin` → `admin`.
fn package_stem(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

// ------------------------------------------------------------ Node

#[derive(Debug, Clone, PartialEq, Eq)]
enum Pm {
    Pnpm,
    Npm,
    YarnClassic,
    YarnBerry,
}

impl Pm {
    fn name(&self) -> &'static str {
        match self {
            Pm::Pnpm => "pnpm",
            Pm::Npm => "npm",
            Pm::YarnClassic | Pm::YarnBerry => "yarn",
        }
    }
}

/// The package manager and its version: `packageManager` first, else the
/// lockfile.
/// The package manager of the build whose context is `dir`: its
/// `package.json`'s `packageManager` (`manifest`), else the lockfile there.
fn package_manager(
    repo: &RepoFiles,
    dir: &str,
    manifest: Option<&Json>,
) -> (Pm, Option<String>, Evidence) {
    if let Some(pm) = manifest
        .and_then(|r| r.get("packageManager"))
        .and_then(Json::as_str)
    {
        let (name, version) = pm.split_once('@').unwrap_or((pm, ""));
        let version = version.split('+').next().unwrap_or("").to_owned();
        let v = (!version.is_empty()).then_some(version.clone());
        let pm_of = match name {
            "pnpm" => Some(Pm::Pnpm),
            "npm" => Some(Pm::Npm),
            "yarn" if version.starts_with("1.") => Some(Pm::YarnClassic),
            "yarn" => Some(Pm::YarnBerry),
            _ => None,
        };
        if let Some(p) = pm_of {
            return (
                p,
                v,
                ev(join(dir, "package.json"), format!("packageManager {pm}")),
            );
        }
    }
    if repo.has(&join(dir, "pnpm-lock.yaml")) {
        (
            Pm::Pnpm,
            None,
            ev(join(dir, "pnpm-lock.yaml"), "a pnpm lockfile"),
        )
    } else if repo.has(&join(dir, "yarn.lock")) {
        let berry = repo.has(&join(dir, ".yarnrc.yml"));
        (
            if berry {
                Pm::YarnBerry
            } else {
                Pm::YarnClassic
            },
            None,
            ev(join(dir, "yarn.lock"), "a yarn lockfile"),
        )
    } else if repo.has(&join(dir, "package-lock.json")) {
        (
            Pm::Npm,
            None,
            ev(join(dir, "package-lock.json"), "an npm lockfile"),
        )
    } else {
        (
            Pm::Npm,
            None,
            ev(join(dir, "package.json"), "no lockfile: npm assumed"),
        )
    }
}

/// `v24.22.2` → `24.22.2`; `>=20.11 <23` → `20`; `lts/*` → none.
fn node_version_of(raw: &str) -> Option<String> {
    let t = raw.trim().trim_start_matches('v');
    if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Some(t.trim_end_matches('.').to_owned());
    }
    // A range: the major of its floor.
    let digits: String = raw
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    (!digits.is_empty()).then_some(digits)
}

/// The Node version: `.nvmrc` / `.node-version` (the app's folder, then the
/// root), else `engines.node`.
fn node_version(
    repo: &RepoFiles,
    dir: &str,
    pkg: &Json,
    root: Option<&Json>,
) -> Option<(String, Evidence)> {
    for d in [dir, "."] {
        for name in NODE_PINS {
            let p = join(d, name);
            if let Some(v) = repo
                .text(&p)
                .and_then(|t| node_version_of(t.lines().next().unwrap_or("")))
            {
                return Some((v.clone(), ev(p, format!("Node {v}"))));
            }
        }
    }
    for (path, j) in [
        (join(dir, "package.json"), Some(pkg)),
        ("package.json".to_owned(), root),
    ] {
        if let Some(e) = j
            .and_then(|j| j.pointer("/engines/node"))
            .and_then(Json::as_str)
            && let Some(v) = node_version_of(e)
        {
            return Some((v, ev(path, format!("engines.node {e}"))));
        }
    }
    None
}

fn deps_have(pkg: &Json, name: &str) -> bool {
    ["dependencies", "devDependencies", "peerDependencies"]
        .iter()
        .any(|k| pkg.get(k).and_then(|d| d.get(name)).is_some())
}

fn script<'a>(pkg: &'a Json, name: &str) -> Option<&'a str> {
    pkg.get("scripts")?.get(name)?.as_str()
}

/// The folder a Vite config builds into: `build.outDir` when written as a
/// literal; `dist` otherwise.
fn vite_out_dir(config: &str) -> Option<String> {
    let at = config.find("outDir")?;
    let rest = config[at + "outDir".len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let quote = rest
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let body = &rest[1..];
    let end = body.find(quote)?;
    let v = body[..end]
        .trim()
        .trim_start_matches("./")
        .trim_end_matches('/');
    (!v.is_empty() && !v.contains("${") && !v.starts_with('/') && !v.contains(".."))
        .then(|| v.to_owned())
}

/// Environment names a front end reads while it builds: the `VITE_*` /
/// `NEXT_PUBLIC_*` / `REACT_APP_*` keys of its `.env` files, and the
/// `process.env.X` a Vite config reads. Each with whether a file gives it
/// a value.
fn build_env(
    repo: &RepoFiles,
    dir: &str,
    config: Option<&str>,
) -> BTreeMap<String, (bool, String)> {
    let mut out: BTreeMap<String, (bool, String)> = BTreeMap::new();
    let public = |k: &str| {
        k.starts_with("VITE_") || k.starts_with("NEXT_PUBLIC_") || k.starts_with("REACT_APP_")
    };
    for d in [dir, "."] {
        for name in ENV_FILES {
            let p = join(d, name);
            let Some(text) = repo.text(&p) else { continue };
            for line in text.lines() {
                let l = line.trim().trim_start_matches("export ").trim();
                let Some((k, v)) = l.split_once('=') else {
                    continue;
                };
                let k = k.trim();
                if !public(k) || !is_arg_name(k) {
                    continue;
                }
                let valued = !v.trim().trim_matches('"').trim_matches('\'').is_empty()
                    && *name != ".env.example"
                    && *name != ".env.sample";
                let e = out.entry(k.to_owned()).or_insert((false, p.clone()));
                e.0 |= valued;
            }
        }
    }
    if let Some(c) = config {
        let mut from = 0;
        while let Some(at) = c[from..].find("process.env.") {
            let start = from + at + "process.env.".len();
            let name: String = c[start..]
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect();
            from = start;
            if is_arg_name(&name) && !matches!(name.as_str(), "NODE_ENV" | "CI" | "HOME" | "PATH") {
                out.entry(name).or_insert((false, "vite.config".to_owned()));
            }
        }
    }
    out
}

fn is_arg_name(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 128
        && !k.starts_with(|c: char| c.is_ascii_digit())
        && k.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// The hosts of the private registries an `.npmrc` names: the host
/// alone, never a URL's user, password, path or query, which may hold a
/// token.
fn npm_registries(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            let k = k.trim();
            (k == "registry" || k.ends_with(":registry")).then(|| registry_host(v.trim()))?
        })
        .filter(|h| h != "registry.npmjs.org")
        .collect();
    out.dedup();
    out
}

/// `https://user:pw@npm.acme.dev:4873/repo/?t=1` → `npm.acme.dev`.
fn registry_host(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    (!host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
    .then_some(host)
}

/// The corepack a Node image without one (Node 25 and later) is given.
const COREPACK_VERSION: &str = "0.34.0";

/// What a static web app's generated Dockerfile is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticWebPlan {
    /// `owner/name: folder`, for the file's header.
    pub origin: String,
    pub node: String,
    pub pm: String,
    pub pm_version: Option<String>,
    /// `pnpm install --frozen-lockfile`.
    pub install: String,
    /// `pnpm exec turbo run build --filter=@acme/admin`.
    pub build: String,
    /// The bundle's folder from the context: `apps/admin/dist`.
    pub out: String,
    /// The build args declared before the build (`VITE_API_URL`).
    pub args: Vec<String>,
    /// Read `/run/secrets/npmrc` as the npm config when the build gets it.
    pub npmrc_secret: bool,
    /// The package manager's store, as a BuildKit cache.
    pub cache: Option<(String, String)>,
}

/// The generated Dockerfile of a static web app.
pub fn static_web_dockerfile(p: &StaticWebPlan) -> String {
    let mut f = String::new();
    f.push_str(&format!(
        "# Generated by Constructor Studio (recipe static-web) from {}.\n\
         # Studio keeps this file with the project's build setup; the repository\n\
         # is not changed. Edit it in the build setup, or propose it as a pull request.\n",
        p.origin
    ));
    f.push_str(&format!("ARG NODE_VERSION={}\n\n", p.node));
    f.push_str("FROM node:${NODE_VERSION}-bookworm-slim AS build\n");
    f.push_str("ENV CI=true \\\n    HUSKY=0 \\\n    COREPACK_ENABLE_DOWNLOAD_PROMPT=0");
    if p.pm == "pnpm" {
        f.push_str(" \\\n    PNPM_HOME=/pnpm\nENV PATH=$PNPM_HOME:$PATH\n");
    } else {
        f.push('\n');
    }
    if p.pm != "npm" {
        let v = p.pm_version.clone().unwrap_or_else(|| {
            if p.pm == "pnpm" {
                "10".to_owned()
            } else {
                "stable".to_owned()
            }
        });
        // Node 25 and later no longer bundle corepack: a pinned one is
        // installed where the image has none.
        f.push_str(&format!(
            "RUN command -v corepack >/dev/null || npm install -g corepack@{COREPACK_VERSION}; \\\n    corepack enable && corepack prepare {}@{v} --activate\n",
            p.pm
        ));
    }
    f.push_str("WORKDIR /src\nCOPY . .\n");
    for a in &p.args {
        f.push_str(&format!("ARG {a}\n"));
    }
    f.push_str("RUN ");
    if let Some((id, target)) = &p.cache {
        f.push_str(&format!(
            "--mount=type=cache,id={id},target={target},sharing=locked \\\n    "
        ));
    }
    if p.npmrc_secret {
        f.push_str("--mount=type=secret,id=npmrc,required=false \\\n    ");
    }
    f.push_str("set -eu; \\\n");
    if p.npmrc_secret {
        f.push_str(
            "    if [ -s /run/secrets/npmrc ]; then export NPM_CONFIG_USERCONFIG=/run/secrets/npmrc; fi; \\\n",
        );
    }
    if p.pm == "pnpm"
        && let Some((_, target)) = &p.cache
    {
        f.push_str(&format!("    pnpm config set store-dir {target}; \\\n"));
    }
    f.push_str(&format!("    {}; \\\n", p.install));
    f.push_str(&format!("    {}; \\\n", p.build));
    f.push_str(&format!(
        "    test -f {0}/index.html || {{ echo \"the build left no {0}/index.html\" >&2; exit 1; }}\n\n",
        p.out
    ));
    f.push_str(&format!("FROM {STATIC_RUNTIME}\n"));
    f.push_str(
        "COPY <<\"EOF\" /etc/nginx/conf.d/default.conf\n\
         server {\n\
         \x20   listen 8080;\n\
         \x20   server_name _;\n\
         \x20   root /usr/share/nginx/html;\n\
         \x20   absolute_redirect off;\n\
         \x20   server_tokens off;\n\
         \x20   location = /healthz {\n\
         \x20       access_log off;\n\
         \x20       default_type text/plain;\n\
         \x20       return 200 \"ok\\n\";\n\
         \x20   }\n\
         \x20   location / {\n\
         \x20       try_files $uri $uri/ /index.html;\n\
         \x20   }\n\
         }\n\
         EOF\n",
    );
    f.push_str(&format!(
        "COPY --from=build --chown={NGINX_UID}:{NGINX_UID} /src/{} /usr/share/nginx/html\n",
        p.out
    ));
    f.push_str(&format!("EXPOSE 8080\nUSER {NGINX_UID}\n"));
    f
}

/// The ignore file beside a generated Dockerfile: what the context never
/// needs to send (`out`, the bundle's own folder, is built again).
fn static_web_ignore(out: &str) -> String {
    format!(".git\n**/node_modules\n**/.turbo\n**/.next\n{out}\n")
}

/// The static web apps (and the Node services) of a repository without a
/// Dockerfile that builds them.
fn node_parts(repo: &RepoFiles, dockerfiles: &[(String, String)]) -> Vec<Part> {
    let root: Option<Json> = repo
        .text("package.json")
        .and_then(|t| serde_json::from_str(t).ok());
    let workspace_root = repo.has("pnpm-workspace.yaml")
        || root.as_ref().is_some_and(|r| r.get("workspaces").is_some());
    let turbo = repo.has("turbo.json");
    let nx = repo.has("nx.json");
    let mut out = Vec::new();
    let mut dirs: Vec<String> = repo
        .texts
        .keys()
        .filter(|p| base_of(p) == "package.json")
        .map(|p| dir_of(p).to_owned())
        .filter(|d| !skipped(d))
        .collect();
    dirs.sort();
    for dir in dirs {
        if dir == "." && workspace_root {
            continue;
        }
        let path = join(&dir, "package.json");
        let Some(pkg) = repo
            .text(&path)
            .and_then(|t| serde_json::from_str::<Json>(t).ok())
        else {
            continue;
        };
        let vite = repo.first_in(&dir, VITE_CONFIGS);
        let next = repo.first_in(&dir, NEXT_CONFIGS);
        let webpack = repo.first_in(&dir, WEBPACK_CONFIGS);
        let has_build = script(&pkg, "build").is_some();
        // What kind of front end, and where it builds to.
        let mut evidence = vec![];
        let front: Option<(&str, String)> = if let Some(v) = &vite {
            let text = repo.text(v).unwrap_or("");
            if text.contains("lib:") || text.contains("lib :") {
                None
            } else {
                evidence.push(ev(v.clone(), "a Vite app"));
                Some((
                    "Vite",
                    vite_out_dir(text).unwrap_or_else(|| "dist".to_owned()),
                ))
            }
        } else if deps_have(&pkg, "vite") && repo.has(&join(&dir, "index.html")) {
            evidence.push(ev(path.clone(), "depends on vite, with an index.html"));
            Some(("Vite", "dist".to_owned()))
        } else if let Some(n) = &next {
            let text = repo.text(n).unwrap_or("");
            if text.contains("output: 'export'") || text.contains("output: \"export\"") {
                evidence.push(ev(n.clone(), "a Next.js static export (output: 'export')"));
                Some(("Next.js export", "out".to_owned()))
            } else {
                None
            }
        } else if deps_have(&pkg, "react-scripts") {
            evidence.push(ev(path.clone(), "Create React App (react-scripts)"));
            Some(("Create React App", "build".to_owned()))
        } else if let Some(w) = webpack
            .as_ref()
            .filter(|_| deps_have(&pkg, "html-webpack-plugin"))
        {
            evidence.push(ev(w.clone(), "a webpack app with html-webpack-plugin"));
            Some(("webpack", "dist".to_owned()))
        } else {
            None
        };
        let covered = dockerfiles.iter().find(|(p, t)| covers(p, t, &dir, None));
        let name = pkg
            .get("name")
            .and_then(Json::as_str)
            .map(package_stem)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if dir == "." {
                    image_name(&repo.full_path)
                } else {
                    base_of(&dir).to_owned()
                }
            });
        if covered.is_some() {
            continue;
        }
        let Some((tool, out_dir)) = front else {
            // A server: found, not generated yet.
            let server = ["express", "fastify", "koa", "@nestjs/core", "hono", "next"]
                .iter()
                .find(|d| deps_have(&pkg, d));
            if let Some(s) = server
                && script(&pkg, "start").is_some()
            {
                out.push(unsupported(
                    repo,
                    &dir,
                    Recipe::NodeService,
                    vec![ev(
                        path.clone(),
                        format!("a Node service ({s}) with a start script"),
                    )],
                ));
            }
            continue;
        };
        if !has_build {
            continue;
        }
        let in_workspace = workspace_root && dir != ".";
        // A workspace app builds from the root, a standalone one from its
        // own folder: the package manager is the one of that context.
        let pm_dir = if in_workspace { "." } else { dir.as_str() };
        let pm_manifest = if in_workspace {
            root.as_ref()
        } else {
            Some(&pkg)
        };
        let (pm, pm_version, pm_ev) = package_manager(repo, pm_dir, pm_manifest);
        evidence.push(pm_ev);
        let mut assumed = 0;
        let mut notes = Vec::new();
        let node = match node_version(repo, &dir, &pkg, root.as_ref()) {
            Some((v, e)) => {
                evidence.push(e);
                v
            }
            None => {
                assumed += 1;
                notes.push(format!(
                    "The repository pins no Node version (.nvmrc, .node-version, engines): Node {DEFAULT_NODE} is assumed."
                ));
                DEFAULT_NODE.to_owned()
            }
        };
        if pm != Pm::Npm && pm_version.is_none() {
            assumed += 1;
            notes.push(format!(
                "packageManager does not pin {}: the latest of its line is taken.",
                pm.name()
            ));
        }
        let pkg_name = pkg
            .get("name")
            .and_then(Json::as_str)
            .unwrap_or(&name)
            .to_owned();
        let lock = repo.has(&join(
            pm_dir,
            match pm {
                Pm::Pnpm => "pnpm-lock.yaml",
                Pm::Npm => "package-lock.json",
                _ => "yarn.lock",
            },
        ));
        let install = match (&pm, lock) {
            (Pm::Pnpm, true) => "pnpm install --frozen-lockfile",
            (Pm::Pnpm, false) => "pnpm install",
            (Pm::Npm, true) => "npm ci",
            (Pm::Npm, false) => "npm install",
            (Pm::YarnClassic, true) => "yarn install --frozen-lockfile",
            (Pm::YarnClassic, false) => "yarn install",
            (Pm::YarnBerry, true) => "yarn install --immutable",
            (Pm::YarnBerry, false) => "yarn install",
        };
        let (context, build, out_path) = if in_workspace {
            let build = if turbo {
                evidence.push(ev(
                    "turbo.json",
                    "a Turbo workspace: the app and what it depends on are built",
                ));
                match pm {
                    Pm::Npm => format!("npx turbo run build --filter={pkg_name}"),
                    _ => format!("{} exec turbo run build --filter={pkg_name}", pm.name()),
                }
            } else if nx {
                evidence.push(ev("nx.json", "an Nx workspace"));
                match pm {
                    Pm::Npm => format!("npx nx run {pkg_name}:build"),
                    _ => format!("{} exec nx run {pkg_name}:build", pm.name()),
                }
            } else {
                match pm {
                    Pm::Pnpm => {
                        evidence.push(ev(
                            "pnpm-workspace.yaml",
                            "a pnpm workspace: the app and its dependencies are built in order",
                        ));
                        format!("pnpm --filter \"{pkg_name}...\" run build")
                    }
                    Pm::Npm => format!("npm run build --workspace={dir}"),
                    _ => format!("yarn workspace {pkg_name} run build"),
                }
            };
            (".".to_owned(), build, join(&dir, &out_dir))
        } else {
            let run = match pm {
                Pm::Npm => "npm run build".to_owned(),
                _ => format!("{} run build", pm.name()),
            };
            (dir.clone(), run, out_dir.clone())
        };
        // Extra build scripts: shown, not run.
        let extra: Vec<String> = pkg
            .get("scripts")
            .and_then(Json::as_object)
            .map(|s| {
                s.keys()
                    .filter(|k| k.starts_with("build:") || k.starts_with("build-"))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if !extra.is_empty() {
            notes.push(format!(
                "{path} also has {}: the generated Dockerfile runs only `build`; add the others to it if the image needs them.",
                extra.join(", ")
            ));
        }
        let env = build_env(repo, &dir, vite.as_ref().and_then(|v| repo.text(v)));
        let mut questions = Vec::new();
        for (k, (valued, from)) in &env {
            if !valued {
                questions.push(Question {
                    key: k.clone(),
                    kind: QuestionKind::BuildArg,
                    prompt: format!(
                        "{k}, which the build reads ({from}); left empty unless given."
                    ),
                    default: None,
                    required: false,
                });
            }
        }
        let registries = repo.text(".npmrc").map(npm_registries).unwrap_or_default();
        if !registries.is_empty() {
            evidence.push(ev(
                ".npmrc",
                format!("packages from {}", registries.join(", ")),
            ));
            notes.push(
                "The packages come from a private registry (.npmrc): the build reads it anonymously; if it needs a token, give the build secret npmrc (Advanced)."
                    .to_owned(),
            );
        }
        let cache = match pm {
            Pm::Pnpm => Some(("studio-pnpm-store".to_owned(), "/pnpm/store".to_owned())),
            Pm::Npm => Some(("studio-npm-cache".to_owned(), "/root/.npm".to_owned())),
            Pm::YarnClassic => Some((
                "studio-yarn-cache".to_owned(),
                "/usr/local/share/.cache/yarn".to_owned(),
            )),
            Pm::YarnBerry => None,
        };
        let plan = StaticWebPlan {
            origin: format!(
                "{}: {}",
                repo.full_path,
                if dir == "." {
                    "the repository's root"
                } else {
                    dir.as_str()
                }
            ),
            node,
            pm: pm.name().to_owned(),
            pm_version,
            install: install.to_owned(),
            build,
            out: out_path.clone(),
            args: env.keys().cloned().collect(),
            npmrc_secret: true,
            cache,
        };
        // `out` relative to the context, for the context's ignore file.
        let ignore_out = if context == "." {
            out_path.clone()
        } else {
            out_dir.clone()
        };
        let dockerfile = static_web_dockerfile(&plan);
        evidence.insert(
            0,
            ev(
                path.clone(),
                format!(
                    "{tool} build script: {}",
                    script(&pkg, "build").unwrap_or("")
                ),
            ),
        );
        evidence.push(ev(path.clone(), format!("the bundle goes to {out_path}")));
        let confidence = match assumed {
            0 => Confidence::High,
            1 => Confidence::Medium,
            _ => Confidence::Low,
        };
        let dname = dns_name(&name);
        let pm_label = match &plan.pm_version {
            Some(v) => format!("{} {v}", plan.pm),
            None if plan.pm == "pnpm" => "pnpm 10".to_owned(),
            None => plan.pm.clone(),
        };
        let mut toolchain = vec![("Node".to_owned(), plan.node.clone())];
        toolchain.push((
            plan.pm.clone(),
            plan.pm_version
                .clone()
                .unwrap_or_else(|| "latest".to_owned()),
        ));
        let steps = vec![
            format!(
                "Take Node {} and {pm_label}{}.",
                plan.node,
                if plan.pm == "npm" { "" } else { " (corepack)" }
            ),
            format!(
                "Install the {} packages: {}.",
                if in_workspace { "workspace's" } else { "app's" },
                plan.install
            ),
            format!(
                "Build {pkg_name}{}: {}.",
                if in_workspace {
                    " and what it depends on"
                } else {
                    ""
                },
                plan.build
            ),
            format!(
                "Serve {out_path} with unprivileged nginx on port 8080 (uid {NGINX_UID}), /healthz for the probes."
            ),
        ];
        out.push(Part {
            filter: in_workspace.then(|| pkg_name.clone()),
            toolchain,
            steps,
            output: Output {
                kind: "",
                image: None,
            },
            consumers: Vec::new(),
            included: true,
            studio_dockerfile: None,
            id: format!("{}:{dir}", repo.full_path),
            source: repo.source.clone(),
            repository: repo.full_path.clone(),
            dir: dir.clone(),
            recipe: Recipe::StaticWeb,
            supported: true,
            reason: None,
            confidence,
            evidence,
            questions,
            notes,
            image: Some(OwnImage {
                app: dname.clone(),
                name: dname,
                dockerfile: join(&dir, "Dockerfile"),
                context,
                values: ValuesPaths::default(),
                build_args: BTreeMap::new(),
                target: None,
                build_secrets: BTreeMap::new(),
                generated: Some(GeneratedDockerfile {
                    recipe: Recipe::StaticWeb.as_str().to_owned(),
                    dockerfile,
                    dockerignore: Some(static_web_ignore(&ignore_out)),
                    edited: false,
                }),
            }),
            chart: None,
            web: Some(WebApp {
                port: 8080,
                health_path: "/healthz".to_owned(),
                run_as_user: Some(NGINX_UID),
                ..WebApp::default()
            }),
        });
    }
    out
}

// ------------------------------------------------------------ .NET

fn xml_value<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let at = text.find(&open)? + open.len();
    let end = text[at..].find("</")?;
    Some(text[at..at + end].trim()).filter(|v| !v.is_empty())
}

/// `net8.0` → `8.0`; `net9.0-windows` → `9.0`; `netcoreapp3.1` → none.
fn dotnet_version(tfm: &str) -> Option<String> {
    let v = tfm.trim().strip_prefix("net")?;
    let v = v.split('-').next()?;
    let major: u32 = v.split('.').next()?.parse().ok()?;
    (major >= 5).then(|| v.to_owned())
}

/// What a .NET service's generated Dockerfile is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotnetPlan {
    pub origin: String,
    /// `8.0`.
    pub version: String,
    /// The project file from the context.
    pub project: String,
    /// The assembly the runtime starts: `Acme.Api`.
    pub assembly: String,
    /// The framework to publish, for a project of several
    /// (`TargetFrameworks`): `net8.0`. None for a project of one.
    pub framework: Option<String>,
}

/// The generated Dockerfile of an ASP.NET service.
pub fn dotnet_dockerfile(p: &DotnetPlan) -> String {
    format!(
        "# Generated by Constructor Studio (recipe dotnet-service) from {origin}.\n\
         # Studio keeps this file with the project's build setup; the repository\n\
         # is not changed. Edit it in the build setup, or propose it as a pull request.\n\
         FROM mcr.microsoft.com/dotnet/sdk:{v} AS build\n\
         WORKDIR /src\n\
         COPY . .\n\
         RUN --mount=type=cache,id=studio-nuget,target=/root/.nuget/packages \\\n\
         \x20   set -eu; \\\n\
         \x20   dotnet restore \"{project}\"; \\\n\
         \x20   dotnet publish \"{project}\"{framework} -c Release -o /app/publish --no-restore /p:UseAppHost=false\n\
         \n\
         FROM mcr.microsoft.com/dotnet/aspnet:{v}\n\
         WORKDIR /app\n\
         COPY --from=build /app/publish .\n\
         ENV ASPNETCORE_URLS=http://+:8080\n\
         EXPOSE 8080\n\
         USER {uid}\n\
         ENTRYPOINT [\"dotnet\", \"{assembly}.dll\"]\n",
        origin = p.origin,
        v = p.version,
        project = p.project,
        framework = p
            .framework
            .as_ref()
            .map(|f| format!(" -f {f}"))
            .unwrap_or_default(),
        assembly = p.assembly,
        uid = DOTNET_UID,
    )
}

/// The path `MapHealthChecks("/health")` (or `MapGet("/healthz", …)`) maps.
fn dotnet_health(program: &str) -> Option<String> {
    for call in ["MapHealthChecks(\"", "MapGet(\"/health"] {
        if let Some(at) = program.find(call) {
            let start = at + call.len()
                - if call.ends_with("/health") {
                    "/health".len()
                } else {
                    0
                };
            let rest = &program[start..];
            let end = rest.find('"')?;
            let p = &rest[..end];
            if p.starts_with('/') {
                return Some(p.to_owned());
            }
        }
    }
    None
}

fn dotnet_parts(repo: &RepoFiles, dockerfiles: &[(String, String)]) -> Vec<Part> {
    let mut out = Vec::new();
    let props = repo.text("Directory.Build.props").unwrap_or("");
    for (path, text) in repo.texts.iter().filter(|(p, _)| p.ends_with(".csproj")) {
        let dir = dir_of(path).to_owned();
        if skipped(&dir) || text.contains("Microsoft.NET.Test.Sdk") {
            continue;
        }
        let stem = base_of(path).trim_end_matches(".csproj").to_owned();
        let web = text.contains("Microsoft.NET.Sdk.Web");
        let worker = text.contains("Microsoft.NET.Sdk.Worker");
        if !web && !worker {
            continue;
        }
        if dockerfiles
            .iter()
            .any(|(p, t)| covers(p, t, &dir, Some(path)))
        {
            continue;
        }
        let name = dns_name(&stem);
        if worker {
            out.push(unsupported(
                repo,
                &dir,
                Recipe::DotnetService,
                vec![ev(path.clone(), "a .NET worker (Microsoft.NET.Sdk.Worker)")],
            ));
            continue;
        }
        let mut evidence = vec![ev(
            path.clone(),
            "an ASP.NET project (Microsoft.NET.Sdk.Web)",
        )];
        let mut notes = Vec::new();
        let mut assumed = 0;
        // A project of several frameworks publishes the first one, named.
        let framework = xml_value(text, "TargetFramework")
            .is_none()
            .then(|| xml_value(text, "TargetFrameworks"))
            .flatten()
            .and_then(|t| t.split(';').map(str::trim).find(|f| !f.is_empty()))
            .map(str::to_owned);
        let tfm = xml_value(text, "TargetFramework")
            .or_else(|| {
                xml_value(text, "TargetFrameworks").map(|t| t.split(';').next().unwrap_or(t))
            })
            .map(|t| (t.to_owned(), path.clone()))
            .or_else(|| {
                xml_value(props, "TargetFramework")
                    .map(|t| (t.to_owned(), "Directory.Build.props".to_owned()))
            });
        let version = match tfm
            .as_ref()
            .and_then(|(t, p)| dotnet_version(t).map(|v| (v, t, p)))
        {
            Some((v, t, p)) => {
                evidence.push(ev(p.clone(), format!("target framework {t}")));
                v
            }
            None => {
                assumed += 1;
                notes.push(format!(
                    "No target framework Studio builds was found: .NET {DEFAULT_DOTNET} is assumed."
                ));
                DEFAULT_DOTNET.to_owned()
            }
        };
        let assembly = xml_value(text, "AssemblyName").unwrap_or(&stem).to_owned();
        let mut questions = Vec::new();
        let health = repo.text(&join(&dir, "Program.cs")).and_then(dotnet_health);
        match &health {
            Some(h) => evidence.push(ev(join(&dir, "Program.cs"), format!("health checks at {h}"))),
            None => questions.push(Question {
                key: "health_path".to_owned(),
                kind: QuestionKind::HealthPath,
                prompt: format!(
                    "The path {assembly} answers 200 on when it is up (its health check, e.g. /health): Studio's chart probes it."
                ),
                default: None,
                required: true,
            }),
        }
        if repo.has("nuget.config") || repo.has("NuGet.Config") {
            notes.push(
                "nuget.config names package feeds: a feed that needs a token takes a build secret (edit the Dockerfile and Advanced)."
                    .to_owned(),
            );
        }
        let plan = DotnetPlan {
            origin: format!("{}: {path}", repo.full_path),
            version,
            project: path.clone(),
            assembly,
            framework,
        };
        let steps = vec![
            format!("Take the .NET SDK {}.", plan.version),
            format!("Restore and publish {} (Release).", plan.project),
            format!(
                "Run {}.dll on the ASP.NET {} runtime, port 8080, as uid {DOTNET_UID}.",
                plan.assembly, plan.version
            ),
        ];
        out.push(Part {
            filter: None,
            toolchain: vec![(".NET SDK".to_owned(), plan.version.clone())],
            steps,
            output: Output {
                kind: "",
                image: None,
            },
            consumers: Vec::new(),
            included: true,
            studio_dockerfile: None,
            id: format!("{}:{dir}", repo.full_path),
            source: repo.source.clone(),
            repository: repo.full_path.clone(),
            dir: dir.clone(),
            recipe: Recipe::DotnetService,
            supported: true,
            reason: None,
            confidence: if assumed == 0 {
                Confidence::High
            } else {
                Confidence::Medium
            },
            evidence,
            questions,
            notes,
            image: Some(OwnImage {
                app: name.clone(),
                name,
                dockerfile: join(&dir, "Dockerfile"),
                context: ".".to_owned(),
                values: ValuesPaths::default(),
                build_args: BTreeMap::new(),
                target: None,
                build_secrets: BTreeMap::new(),
                generated: Some(GeneratedDockerfile {
                    recipe: Recipe::DotnetService.as_str().to_owned(),
                    dockerfile: dotnet_dockerfile(&plan),
                    dockerignore: Some(".git\n**/bin\n**/obj\n**/node_modules\n".to_owned()),
                    edited: false,
                }),
            }),
            chart: None,
            web: Some(WebApp {
                port: 8080,
                health_path: health.unwrap_or_else(|| "/".to_owned()),
                run_as_user: Some(DOTNET_UID),
                ..WebApp::default()
            }),
        });
    }
    out
}

// ------------------------------------------------------------ the rest

fn unsupported(repo: &RepoFiles, dir: &str, recipe: Recipe, evidence: Vec<Evidence>) -> Part {
    let what = match recipe {
        Recipe::NodeService => "a Node service",
        Recipe::DotnetService => "a .NET worker",
        Recipe::GoService => "a Go service",
        Recipe::RustService => "a Rust service",
        Recipe::PythonService => "a Python service",
        _ => "this part",
    };
    Part {
        id: format!("{}:{dir}", repo.full_path),
        source: repo.source.clone(),
        repository: repo.full_path.clone(),
        dir: dir.to_owned(),
        recipe,
        supported: false,
        reason: Some(format!(
            "Studio does not generate a build for {what} yet: add a Dockerfile to {}, or set the build by hand.",
            if dir == "." {
                "the repository".to_owned()
            } else {
                dir.to_owned()
            }
        )),
        confidence: Confidence::Medium,
        evidence,
        questions: Vec::new(),
        notes: Vec::new(),
        image: None,
        chart: None,
        web: None,
        filter: None,
        toolchain: Vec::new(),
        steps: Vec::new(),
        output: Output {
            kind: "none",
            image: None,
        },
        consumers: Vec::new(),
        included: false,
        studio_dockerfile: None,
    }
}

/// Go, Rust and Python services: found, not generated yet.
fn other_parts(repo: &RepoFiles, dockerfiles: &[(String, String)]) -> Vec<Part> {
    let mut out = Vec::new();
    for p in &repo.paths {
        let dir = dir_of(p);
        let name = base_of(p);
        if skipped(dir) || depth(dir) > 3 {
            continue;
        }
        let (recipe, says) = match name {
            "go.mod"
                if repo.has(&join(dir, "main.go"))
                    || repo
                        .paths
                        .iter()
                        .any(|q| q.starts_with(&join(dir, "cmd/")) && q.ends_with("/main.go")) =>
            {
                (Recipe::GoService, "a Go module with a main package")
            }
            "Cargo.toml" if repo.has(&join(dir, "src/main.rs")) => {
                (Recipe::RustService, "a Rust crate with a binary")
            }
            "pyproject.toml" | "requirements.txt"
                if ["main.py", "app.py", "manage.py", "wsgi.py", "asgi.py"]
                    .iter()
                    .any(|m| repo.has(&join(dir, m))) =>
            {
                (Recipe::PythonService, "a Python application")
            }
            _ => continue,
        };
        if dockerfiles.iter().any(|(d, t)| covers(d, t, dir, None)) {
            continue;
        }
        if out.iter().any(|x: &Part| x.dir == dir) {
            continue;
        }
        out.push(unsupported(repo, dir, recipe, vec![ev(p.clone(), says)]));
    }
    out
}

/// The repository's chart whose values name `name` (or `target`), and the
/// values key that reads its image.
fn chart_for(
    repo: &RepoFiles,
    charts: &[String],
    name: &str,
    target: Option<&str>,
) -> Option<(String, Option<String>)> {
    let wanted: Vec<String> = [Some(name), target]
        .into_iter()
        .flatten()
        .map(norm)
        .collect();
    for c in charts {
        let Some(values) = repo.text(&join(c, "values.yaml")) else {
            continue;
        };
        let Ok(serde_yaml::Value::Mapping(m)) = serde_yaml::from_str::<serde_yaml::Value>(values)
        else {
            continue;
        };
        for (k, v) in &m {
            let Some(k) = k.as_str() else { continue };
            let has_image = v.get("image").is_some();
            if has_image && wanted.iter().any(|w| *w == norm(k)) {
                return Some((c.clone(), Some(k.to_owned())));
            }
        }
        if wanted
            .iter()
            .any(|w| norm(values).contains(w.as_str()) && w.len() >= 3)
        {
            return Some((c.clone(), None));
        }
    }
    None
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The repository's own Dockerfiles: one part per Dockerfile, or one per
/// final target of a multi-target one.
fn dockerfile_parts(
    repo: &RepoFiles,
    dockerfiles: &[(String, String)],
    charts: &[String],
) -> Vec<Part> {
    let mut out = Vec::new();
    for (path, text) in dockerfiles {
        let dir = dir_of(path).to_owned();
        let targets = final_targets(text);
        let base = if dir == "." {
            image_name(&repo.full_path)
        } else {
            dns_name(base_of(&dir))
        };
        let file_suffix = base_of(path)
            .strip_prefix("Dockerfile.")
            .or_else(|| base_of(path).strip_suffix(".Dockerfile"))
            .map(dns_name);
        let one: Vec<Option<String>> = if targets.is_empty() {
            vec![None]
        } else {
            targets.iter().cloned().map(Some).collect()
        };
        for target in one {
            let parsed = match &target {
                Some(t) => build_detect::parse_dockerfile(&target_text(text, t)),
                None => build_detect::parse_dockerfile(text),
            };
            let name = match (&target, &file_suffix) {
                (Some(t), _) if targets.len() > 1 => dns_name(t),
                (Some(_), Some(s)) => format!("{base}-{s}"),
                (Some(_), None) => base.clone(),
                (None, Some(s)) => format!("{base}-{s}"),
                (None, None) => base.clone(),
            };
            let mut evidence = vec![ev(
                path.clone(),
                match &target {
                    Some(t) => format!("target {t} of a multi-target Dockerfile"),
                    None => "the repository's Dockerfile".to_owned(),
                },
            )];
            let mut notes = Vec::new();
            // The context is what every stage copies from it, the stages a
            // target builds on included, not only the target's own.
            let context = dockerfile_context(path, &build_detect::parse_dockerfile(text));
            let (chart, app) = match chart_for(repo, charts, &name, target.as_deref()) {
                Some((c, key)) => {
                    evidence.push(ev(
                        join(&c, "values.yaml"),
                        format!(
                            "the chart's values name {}",
                            key.clone().unwrap_or(name.clone())
                        ),
                    ));
                    let app = key.filter(|k| super::model::is_dns_label(k));
                    if app.is_none() {
                        notes.push(format!(
                            "{c} deploys {name}: check where its values read the image (Advanced, values paths)."
                        ));
                    }
                    (Some(c), app)
                }
                None => (None, None),
            };
            let mut questions = Vec::new();
            for a in &parsed.required_args {
                questions.push(Question {
                    key: a.name.clone(),
                    kind: QuestionKind::BuildArg,
                    prompt: a
                        .comment
                        .clone()
                        .unwrap_or_else(|| format!("{} has no default in {path}.", a.name)),
                    default: None,
                    required: a.enforced,
                });
            }
            let web = chart.is_none().then(|| {
                let d = WebApp::default();
                if parsed.port.is_none() {
                    notes.push(format!(
                        "{path} exposes no port: Studio's chart assumes {}.",
                        d.port
                    ));
                }
                WebApp {
                    port: parsed.port.unwrap_or(d.port),
                    health_path: parsed.health_path.clone().unwrap_or(d.health_path.clone()),
                    writable_paths: parsed.volumes.clone(),
                    run_as_user: parsed.run_as_user,
                    ..d
                }
            });
            let app = app.unwrap_or_else(|| name.clone());
            let toolchain: Vec<(String, String)> = parsed
                .base_image
                .iter()
                .map(|b| ("base image".to_owned(), b.clone()))
                .collect();
            let steps = vec![
                format!(
                    "Build {path}{} with BuildKit, the context {}.",
                    target
                        .as_deref()
                        .map(|t| format!(" (target {t})"))
                        .unwrap_or_default(),
                    if context == "." {
                        "the repository's root".to_owned()
                    } else {
                        context.clone()
                    }
                ),
                format!(
                    "Run it as the Dockerfile says{}.",
                    parsed
                        .port
                        .map(|p| format!(", port {p}"))
                        .unwrap_or_default()
                ),
            ];
            out.push(Part {
                id: format!(
                    "{}:{path}{}",
                    repo.full_path,
                    target
                        .as_deref()
                        .map(|t| format!("#{t}"))
                        .unwrap_or_default()
                ),
                source: repo.source.clone(),
                repository: repo.full_path.clone(),
                dir: dir.clone(),
                recipe: Recipe::Dockerfile,
                supported: true,
                reason: None,
                confidence: Confidence::High,
                evidence,
                questions,
                notes,
                image: Some(OwnImage {
                    app,
                    name,
                    dockerfile: path.clone(),
                    context,
                    values: ValuesPaths::default(),
                    build_args: BTreeMap::new(),
                    target,
                    build_secrets: BTreeMap::new(),
                    generated: None,
                }),
                chart,
                web,
                filter: None,
                toolchain,
                steps,
                output: Output {
                    kind: "",
                    image: None,
                },
                consumers: Vec::new(),
                included: true,
                studio_dockerfile: None,
            });
        }
    }
    out
}

/// The build context of a repository's Dockerfile: its folder, unless it
/// copies paths from the root or sits under `deploy/`.
fn dockerfile_context(path: &str, parsed: &build_detect::ParsedDockerfile) -> String {
    let Some((dir, _)) = path.rsplit_once('/') else {
        return ".".to_owned();
    };
    let from_root = dir == "deploy"
        || dir.starts_with("deploy/")
        || parsed
            .copied
            .iter()
            .any(|c| c.trim_start_matches("./").starts_with(&format!("{dir}/")));
    if from_root {
        ".".to_owned()
    } else {
        dir.to_owned()
    }
}

/// Every deployable part of one repository.
pub fn detect(repo: &RepoFiles) -> Vec<Part> {
    let dockerfiles: Vec<(String, String)> = repo
        .texts
        .iter()
        .filter(|(p, _)| is_dockerfile(base_of(p)) && !skipped(dir_of(p)))
        .map(|(p, t)| (p.clone(), t.clone()))
        .collect();
    let charts = build_detect::chart_candidates(&repo.paths);
    let mut parts = dockerfile_parts(repo, &dockerfiles, &charts);
    parts.extend(node_parts(repo, &dockerfiles));
    parts.extend(dotnet_parts(repo, &dockerfiles));
    parts.extend(other_parts(repo, &dockerfiles));
    // Generated parts deploy with the repository's chart when its values
    // name them.
    for p in parts.iter_mut().filter(|p| p.recipe.generated()) {
        let Some(img) = &p.image else { continue };
        if let Some((c, key)) = chart_for(repo, &charts, &img.name, None) {
            if let Some(k) = key.filter(|k| super::model::is_dns_label(k))
                && let Some(i) = p.image.as_mut()
            {
                i.app = k;
            }
            p.evidence
                .push(ev(join(&c, "values.yaml"), "the chart's values name it"));
            p.chart = Some(c);
            p.web = None;
        }
    }
    let consumer_files: Vec<(&String, &String)> = repo
        .texts
        .iter()
        .filter(|(p, _)| is_consumer_file(p))
        .collect();
    for p in parts.iter_mut() {
        p.output = output_of(p.recipe, p.image.as_ref());
        if let Some(c) = &p.chart {
            p.consumers
                .push(ev(c.clone(), "the repository's Helm chart deploys it"));
        }
        let dockerfile = p
            .image
            .as_ref()
            .filter(|i| i.generated.is_none())
            .map(|i| i.dockerfile.clone());
        let name = p.image.as_ref().map(|i| i.name.clone());
        for (path, text) in &consumer_files {
            let compose =
                base_of(path).starts_with("docker-compose") || base_of(path).starts_with("compose");
            let names_it = if p.dir == "." {
                dockerfile.as_deref().is_some_and(|d| text.contains(d))
                    || text.contains("build: .")
                    || text.contains("context: .\n")
            } else {
                text.contains(&p.dir)
            } || (compose
                && name
                    .as_deref()
                    .is_some_and(|n| n.len() >= 4 && text.contains(n)));
            if !names_it {
                continue;
            }
            let says = if compose {
                "a compose file builds or runs it"
            } else {
                "a CI pipeline names it"
            };
            p.consumers.push(ev((*path).clone(), says));
        }
    }
    parts.truncate(MAX_PARTS);
    parts
}

/// The parts of every repository of the project, each image named once
/// across them, and the own build of the supported ones.
pub fn propose(repos: &[RepoFiles]) -> Proposal {
    let mut parts: Vec<Part> = repos.iter().flat_map(detect).collect();
    let mut notes = Vec::new();
    // An image name (and application) is the project's: a second part of
    // the same name takes its repository's as a prefix.
    // A name still taken then is numbered (`web-admin-2`).
    let mut taken: BTreeSet<String> = BTreeSet::new();
    for p in parts.iter_mut() {
        let repo_name = image_name(&p.repository);
        let Some(i) = p.image.as_mut() else { continue };
        if !taken.insert(i.name.clone()) {
            let renamed = unused(&taken, &dns_name(&format!("{repo_name}-{}", i.name)));
            if i.app == i.name {
                i.app = renamed.clone();
            }
            i.name = renamed;
            taken.insert(i.name.clone());
        }
    }
    let mut apps: BTreeSet<String> = BTreeSet::new();
    for p in parts.iter_mut() {
        let Some(i) = p.image.as_mut() else { continue };
        if !apps.insert(i.app.clone()) {
            i.app = unused(&apps, &i.name);
            apps.insert(i.app.clone());
        }
    }
    // A part's id is what its choices are kept by: two parts of one
    // folder (two projects beside each other) are told apart by their
    // image, then by a number.
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for p in &parts {
        *counts.entry(p.id.clone()).or_default() += 1;
    }
    let mut ids: BTreeSet<String> = parts
        .iter()
        .filter(|p| counts[&p.id] == 1)
        .map(|p| p.id.clone())
        .collect();
    for p in parts.iter_mut().filter(|p| counts[&p.id] > 1) {
        let tag = p
            .image
            .as_ref()
            .map(|i| i.name.clone())
            .unwrap_or_else(|| p.recipe.as_str().to_owned());
        p.id = unused(&ids, &format!("{}#{tag}", p.id));
        ids.insert(p.id.clone());
    }
    if parts.is_empty() {
        notes.push(
            "Nothing deployable was found in the project's repositories: no Dockerfile, no front-end app, no web project. Set the build by hand."
                .to_owned(),
        );
    }
    let chosen: Vec<&Part> = parts.iter().filter(|p| p.supported).collect();
    let build = assemble(&chosen);
    Proposal {
        parts,
        build,
        notes,
    }
}

/// `name`, or the first of `name-2`, `name-3`, ... not in `taken`, each a
/// DNS label when `name` is one.
fn unused(taken: &BTreeSet<String>, name: &str) -> String {
    if !taken.contains(name) {
        return name.to_owned();
    }
    (2..)
        .map(|n| {
            let suffix = format!("-{n}");
            let mut stem = name.to_owned();
            stem.truncate(50 - suffix.len().min(50));
            format!("{}{suffix}", stem.trim_end_matches('-'))
        })
        .find(|c| !taken.contains(c))
        .unwrap_or_else(|| name.to_owned())
}

/// The own build of `parts`: one component per repository chart (with
/// every image it deploys), and one per image Studio's chart runs.
pub fn assemble(parts: &[&Part]) -> Option<OwnBuild> {
    let mut components: Vec<OwnComponent> = Vec::new();
    for p in parts {
        let Some(image) = p.image.clone() else {
            continue;
        };
        if let Some(chart) = &p.chart
            && let Some(c) = components
                .iter_mut()
                .find(|c| c.source == p.source && c.chart.as_ref() == Some(chart))
        {
            c.images.push(image);
            continue;
        }
        components.push(OwnComponent {
            source: p.source.clone(),
            images: vec![image],
            chart: p.chart.clone(),
            web: if p.chart.is_some() {
                None
            } else {
                p.web.clone()
            },
        });
    }
    (!components.is_empty()).then_some(OwnBuild {
        components,
        cache: None,
    })
}

/// The parts of `proposal` as the person's `overrides` leave them: a part
/// left out is not `included`, build args and a health path are laid on, an
/// edited generated Dockerfile replaces Studio's (marked `edited`). An
/// override naming a part the plan no longer has is kept in the
/// configuration and named in the answer's second half, never applied.
pub fn configured(
    proposal: &Proposal,
    overrides: &BTreeMap<String, PartOverride>,
) -> (Vec<Part>, Vec<String>) {
    let mut parts = proposal.parts.clone();
    for p in parts.iter_mut() {
        let Some(o) = overrides.get(&p.id) else {
            continue;
        };
        if o.exclude {
            p.included = false;
        }
        if let Some(i) = p.image.as_mut() {
            for (k, v) in &o.build_args {
                i.build_args.insert(k.clone(), v.clone());
            }
            if let (Some(text), Some(g)) = (&o.dockerfile, i.generated.as_mut())
                && *text != g.dockerfile
            {
                p.studio_dockerfile = Some(std::mem::replace(&mut g.dockerfile, text.clone()));
                g.edited = true;
            }
        }
        if let (Some(h), Some(w)) = (&o.health_path, p.web.as_mut()) {
            w.health_path = h.clone();
        }
    }
    let stale = overrides
        .keys()
        .filter(|id| !proposal.parts.iter().any(|p| &p.id == *id))
        .cloned()
        .collect();
    (parts, stale)
}

/// The questions of included parts nobody answered that must be.
pub fn open_questions(
    parts: &[Part],
    overrides: &BTreeMap<String, PartOverride>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for p in parts.iter().filter(|p| p.included) {
        let o = overrides.get(&p.id);
        for q in p
            .questions
            .iter()
            .filter(|q| q.required && q.default.is_none())
        {
            let answered = match q.kind {
                QuestionKind::HealthPath => o.is_some_and(|o| o.health_path.is_some()),
                QuestionKind::BuildArg => o.is_some_and(|o| o.build_args.contains_key(&q.key)),
            };
            if !answered {
                out.push((p.id.clone(), q.key.clone()));
            }
        }
    }
    out
}

/// The own build `parts` would be: every included part.
pub fn build_of(parts: &[Part]) -> Option<OwnBuild> {
    let chosen: Vec<&Part> = parts.iter().filter(|p| p.included).collect();
    assemble(&chosen)
}

/// `overrides` checked against the plan they are written for: each names a
/// part the plan has; a part Studio cannot build takes only `exclude`; a
/// Dockerfile is edited only where Studio generated it; a health path only
/// where Studio's chart probes.
pub fn check_overrides(
    proposal: &Proposal,
    overrides: &BTreeMap<String, PartOverride>,
    stored: &BTreeMap<String, PartOverride>,
) -> Result<(), String> {
    for (id, o) in overrides {
        let Some(p) = proposal.parts.iter().find(|p| &p.id == id) else {
            // A choice about a part no longer found goes back as it was
            // kept (it is stale, and the Build tab offers to drop it); a
            // new or changed one about an unknown part is refused.
            if stored.get(id) == Some(o) {
                continue;
            }
            return Err(format!(
                "'{id}' is not a part of the plan: read the plan again"
            ));
        };
        if !p.supported
            && (o.dockerfile.is_some() || o.health_path.is_some() || !o.build_args.is_empty())
        {
            return Err(format!(
                "{id}: {}",
                p.reason
                    .clone()
                    .unwrap_or_else(|| "Studio cannot build it".to_owned())
            ));
        }
        if o.dockerfile.is_some() && p.image.as_ref().is_none_or(|i| i.generated.is_none()) {
            return Err(format!(
                "{id} builds the repository's own Dockerfile: change it in the repository"
            ));
        }
        if o.health_path.is_some() && p.web.is_none() {
            return Err(format!(
                "{id}: the repository's chart probes it as it says; a health path is for Studio's chart"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "build_recipe_tests.rs"]
mod tests;
