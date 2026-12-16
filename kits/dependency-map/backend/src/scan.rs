//! What a repository's files say, parsed: which files matter to the map
//! ([`classify`]), and what each kind of file declares -- a package's name
//! and dependencies, a Dockerfile's base images, a chart's images and
//! dependencies, a pipeline's environments, a compose file's services, a
//! README's first paragraph.
//!
//! Pure functions over text the gear has already read, so every rule is
//! tested without a repository in sight. `map` puts the answers together.
//!
//! The manifests are the ones any build tool already declares, as the
//! components catalogue's `services` module reads them (`go.mod`,
//! `pyproject.toml`, `pom.xml`, `package.json`, `Cargo.toml`, a `Dockerfile`,
//! a Helm `Chart.yaml`, ...); this crate reads them again on its own, because
//! a kit names the core only through its ports.

use std::collections::BTreeMap;

use serde_json::Value as Json;
use serde_yaml::Value as Yaml;

/// Directories never searched: build output, vendored code, test fixtures.
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "vendor",
    "dist",
    "build",
    ".git",
    "testdata",
    "fixtures",
    "examples",
    "__tests__",
    ".next",
    ".venv",
    "venv",
    "third_party",
    "obj",
];

/// A text larger than this is read only this far: no manifest is longer.
pub const MAX_TEXT: usize = 512 * 1024;

/// The ecosystem a manifest belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Eco {
    Node,
    Rust,
    Go,
    Python,
    Java,
    Kotlin,
    Dotnet,
}

impl Eco {
    /// The language a person names, before the manifest says more.
    pub fn language(self) -> &'static str {
        match self {
            Eco::Node => "JavaScript",
            Eco::Rust => "Rust",
            Eco::Go => "Go",
            Eco::Python => "Python",
            Eco::Java => "Java",
            Eco::Kotlin => "Kotlin",
            Eco::Dotnet => ".NET",
        }
    }
}

/// What a file is to the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A package manifest: the directory is a unit.
    Manifest(Eco),
    /// A Dockerfile: the directory's unit is built into an image.
    Dockerfile,
    /// A Helm chart's `Chart.yaml`.
    Chart,
    /// A Helm values file (`values*.yaml`): a chart's, when it is beside one.
    Values,
    /// A CI pipeline: GitHub Actions, GitLab CI, Jenkins, Azure, CircleCI,
    /// Bitbucket.
    Pipeline(&'static str),
    /// A Docker Compose file.
    Compose,
    /// The repository's README (root, or `docs/`).
    Readme,
    /// A document that says what the system is: `ARCHITECTURE.md`,
    /// `docs/index.md`, `docs/architecture.md`.
    Doc,
    /// A gear's manifest (`gear.toml`, `gear.gdl`): the unit is a gear.
    Gear,
    /// A `tsconfig.json`: the unit is TypeScript.
    Tsconfig,
    /// A workspace's own file (`pnpm-workspace.yaml`, `turbo.json`,
    /// `nx.json`, `lerna.json`): the directory is a workspace's root.
    Workspace,
    /// A .NET solution (`*.sln`, `*.slnx`): the projects built together.
    Solution,
    /// A .NET `appsettings.json`: what a service connects to.
    Settings,
    /// An `.env` / `.env.example` file: what a compose file's `${VARS}` are.
    Env,
    /// A .NET `Properties/launchSettings.json`: the path a service is served
    /// at (its `launchUrl`).
    LaunchSettings,
    /// An OpenAPI or Swagger document: the base path a service serves.
    OpenApi,
}

/// `apps/web` of `apps/web/package.json`; `""` at the root.
pub fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// `package.json` of `apps/web/package.json`.
pub fn base_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, b)| b)
}

/// `rel` from directory `dir`, `.` and `..` resolved; `None` when it leaves
/// the repository. Backslashes (a `.csproj`'s) read as slashes.
pub fn join(dir: &str, rel: &str) -> Option<String> {
    let rel = rel.replace('\\', "/");
    let mut parts: Vec<&str> = if rel.starts_with('/') {
        Vec::new()
    } else {
        dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

fn is_yaml(name: &str) -> bool {
    name.ends_with(".yml") || name.ends_with(".yaml")
}

/// A documentation directory, at most three levels down: `docs`,
/// `doc/architecture`, `documentation/architecture/backend`.
fn is_docs_dir(dir: &str) -> bool {
    let mut segs = dir.split('/');
    matches!(
        segs.next().map(str::to_ascii_lowercase).as_deref(),
        Some("docs" | "doc" | "documentation")
    ) && dir.split('/').count() <= 3
}

/// Whether a directory holds tests: a segment such as `tests` or
/// `e2e`, or a name such as `Acme.Tests` or `api-tests`.
pub fn is_test_dir(dir: &str) -> bool {
    dir.split('/').any(|seg| {
        let l = seg.to_ascii_lowercase();
        matches!(
            l.as_str(),
            "test" | "tests" | "e2e" | "integration-tests" | "unit-tests" | "spec" | "specs"
        ) || l.ends_with(".tests")
            || l.ends_with(".test")
            || l.contains(".tests.")
            || l.ends_with("-tests")
            || l.ends_with("-e2e")
            || l.ends_with("_tests")
    })
}

/// What `path` is to the map; `None` for a file it does not read.
pub fn classify(path: &str) -> Option<Role> {
    let dir = dir_of(path);
    let base = base_of(path);
    let lower = base.to_ascii_lowercase();
    // Pipelines first: `.github` is a hidden directory, never a skipped one.
    // A root `.gitlab-ci-<part>.yml` is a part a root pipeline includes.
    if (dir == ".github/workflows" && is_yaml(&lower))
        || path == ".gitlab-ci.yml"
        || (dir.is_empty() && lower.starts_with(".gitlab-ci") && is_yaml(&lower))
        || (dir.starts_with(".gitlab/ci") && is_yaml(&lower))
    {
        return Some(Role::Pipeline(if dir.starts_with(".github") {
            "GitHub Actions"
        } else {
            "GitLab CI"
        }));
    }
    match path {
        "azure-pipelines.yml" | "azure-pipelines.yaml" => {
            return Some(Role::Pipeline("Azure Pipelines"));
        }
        ".circleci/config.yml" => return Some(Role::Pipeline("CircleCI")),
        "bitbucket-pipelines.yml" => return Some(Role::Pipeline("Bitbucket Pipelines")),
        _ => {}
    }
    if dir.split('/').any(|seg| SKIP_DIRS.contains(&seg)) {
        return None;
    }
    if base == "Jenkinsfile" {
        return Some(Role::Pipeline("Jenkins"));
    }
    let role = match lower.as_str() {
        "package.json" => Role::Manifest(Eco::Node),
        "cargo.toml" => Role::Manifest(Eco::Rust),
        "go.mod" => Role::Manifest(Eco::Go),
        "pyproject.toml" | "setup.py" | "requirements.txt" => Role::Manifest(Eco::Python),
        "pom.xml" | "build.gradle" => Role::Manifest(Eco::Java),
        "build.gradle.kts" => Role::Manifest(Eco::Kotlin),
        "chart.yaml" => Role::Chart,
        "gear.toml" | "gear.gdl" => Role::Gear,
        "tsconfig.json" => Role::Tsconfig,
        "pnpm-workspace.yaml" | "pnpm-workspace.yml" | "turbo.json" | "nx.json" | "lerna.json" => {
            Role::Workspace
        }
        "appsettings.json" => Role::Settings,
        "launchsettings.json" => Role::LaunchSettings,
        "openapi.yaml" | "openapi.yml" | "openapi.json" | "swagger.yaml" | "swagger.yml"
        | "swagger.json" => Role::OpenApi,
        ".env" | ".env.example" | ".env.sample" => Role::Env,
        _ if lower.ends_with(".sln") || lower.ends_with(".slnx") => Role::Solution,
        _ if lower.ends_with(".csproj") || lower.ends_with(".fsproj") => {
            Role::Manifest(Eco::Dotnet)
        }
        _ if lower == "dockerfile"
            || lower.starts_with("dockerfile.")
            || lower.ends_with(".dockerfile") =>
        {
            Role::Dockerfile
        }
        _ if (lower.starts_with("docker-compose") || lower.starts_with("compose"))
            && is_yaml(&lower) =>
        {
            Role::Compose
        }
        _ if lower.starts_with("values") && is_yaml(&lower) => Role::Values,
        // A README anywhere: the repository's (root, `docs/`) or a unit's.
        _ if lower.starts_with("readme") && (lower.len() == 6 || lower[6..].starts_with('.')) => {
            Role::Readme
        }
        "architecture.md" if dir.is_empty() => Role::Doc,
        "architecture.md" | "index.md" | "design.md" | "overview.md" if is_docs_dir(dir) => {
            Role::Doc
        }
        _ => return None,
    };
    Some(role)
}

// ── Packages ────────────────────────────────────────────────────────────────

/// A dependency a manifest declares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dep {
    /// The package's name as its registry has it.
    pub name: String,
    /// A path to another package of the repository, from the manifest's
    /// directory, when the manifest names one.
    pub path: Option<String>,
    /// Only another dependency's (`// indirect` of a `go.mod`).
    pub indirect: bool,
}

impl Dep {
    fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }
}

/// What one manifest says about its package.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Package {
    /// Its name; `None` when it gives none.
    pub name: Option<String>,
    pub deps: Vec<Dep>,
    /// A workspace root: the members it names (`workspaces`, `[workspace]
    /// members`, `<modules>`), and nothing of its own.
    pub workspace: Option<Vec<String>>,
    /// It runs on its own: a binary, a web app, a start script.
    pub runnable: bool,
    /// Its build command (`scripts.build`), when it names one.
    pub build_script: Option<String>,
    /// What it says it is (`description`), when it says.
    pub description: Option<String>,
    /// Never published: `"private": true` of a `package.json`.
    pub private: bool,
    /// A test project (`Microsoft.NET.Test.Sdk`, `<IsTestProject>`).
    pub test: bool,
    /// What kind of program a .NET SDK makes: `ASP.NET Core` of
    /// `Microsoft.NET.Sdk.Web`, `Worker` of `Microsoft.NET.Sdk.Worker`.
    pub sdk: Option<&'static str>,
}

/// A text field, trimmed, when it says something.
fn said(v: Option<&str>) -> Option<String> {
    v.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| cut(s, SUMMARY_CHARS))
}

fn json_keys(v: Option<&Json>) -> impl Iterator<Item = String> + '_ {
    v.and_then(Json::as_object)
        .into_iter()
        .flat_map(|m| m.keys().cloned())
}

/// A `package.json`.
pub fn package_json(text: &str) -> Option<Package> {
    let v: Json = serde_json::from_str(text).ok()?;
    let mut deps: Vec<Dep> = Vec::new();
    for key in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        deps.extend(json_keys(v.get(key)).map(Dep::named));
    }
    let workspace = match v.get("workspaces") {
        Some(Json::Array(a)) => Some(
            a.iter()
                .filter_map(Json::as_str)
                .map(str::to_owned)
                .collect(),
        ),
        Some(Json::Object(o)) => Some(
            o.get("packages")
                .and_then(Json::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Json::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        ),
        _ => None,
    };
    let script = |k: &str| {
        v.pointer(&format!("/scripts/{k}"))
            .and_then(Json::as_str)
            .map(str::to_owned)
    };
    Some(Package {
        name: v.get("name").and_then(Json::as_str).map(str::to_owned),
        runnable: script("start").is_some() || script("dev").is_some() || v.get("bin").is_some(),
        build_script: script("build"),
        description: said(v.get("description").and_then(Json::as_str)),
        private: v.get("private").and_then(Json::as_bool) == Some(true),
        deps,
        workspace,
        ..Package::default()
    })
}

fn toml_dep_tables<'a>(t: &'a toml_edit::Table, out: &mut Vec<&'a dyn toml_edit::TableLike>) {
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(deps) = t.get(key).and_then(toml_edit::Item::as_table_like) {
            out.push(deps);
        }
    }
}

fn cargo_dep(name: &str, item: &toml_edit::Item) -> Dep {
    let table = item.as_table_like();
    let get = |k: &str| {
        table
            .and_then(|t| t.get(k))
            .and_then(toml_edit::Item::as_str)
            .map(str::to_owned)
    };
    Dep {
        name: get("package").unwrap_or_else(|| name.to_owned()),
        path: get("path"),
        indirect: false,
    }
}

/// A `Cargo.toml`. `has_main` says whether `src/main.rs` is beside it.
pub fn cargo_toml(text: &str, has_main: bool) -> Option<Package> {
    let doc: toml_edit::DocumentMut = text.parse().ok()?;
    let root = doc.as_table();
    let name = root
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml_edit::Item::as_str)
        .map(str::to_owned);
    let mut tables = Vec::new();
    toml_dep_tables(root, &mut tables);
    if let Some(targets) = root.get("target").and_then(toml_edit::Item::as_table) {
        for (_, t) in targets.iter() {
            if let Some(t) = t.as_table() {
                toml_dep_tables(t, &mut tables);
            }
        }
    }
    let workspace = root.get("workspace").and_then(toml_edit::Item::as_table);
    if let Some(ws) = workspace
        && let Some(t) = ws
            .get("dependencies")
            .and_then(toml_edit::Item::as_table_like)
    {
        tables.push(t);
    }
    let deps = tables
        .iter()
        .flat_map(|t| t.iter().map(|(k, v)| cargo_dep(k, v)))
        .collect();
    let members = workspace.map(|ws| {
        ws.get("members")
            .and_then(toml_edit::Item::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    });
    let description = said(
        root.get("package")
            .and_then(|p| p.get("description"))
            .and_then(toml_edit::Item::as_str),
    );
    Some(Package {
        runnable: has_main || root.get("bin").is_some(),
        // A virtual manifest is a workspace; one with a package is that package.
        workspace: if name.is_none() { members } else { None },
        name,
        deps,
        description,
        ..Package::default()
    })
}

/// A `go.mod`. `has_main` says whether a `main.go` or `cmd/` is beside it.
pub fn go_mod(text: &str, has_main: bool) -> Option<Package> {
    let mut name = None;
    let mut deps = Vec::new();
    let mut replaces: BTreeMap<String, String> = BTreeMap::new();
    let mut block: Option<&str> = None;
    for raw in text.lines() {
        let indirect = raw.contains("// indirect");
        let line = raw.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line == ")" {
            block = None;
            continue;
        }
        let (word, rest) = match block {
            Some(b) => (b, line),
            None => {
                let (w, r) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
                let r = r.trim();
                if r == "(" {
                    block = Some(match w {
                        "require" => "require",
                        "replace" => "replace",
                        _ => "other",
                    });
                    continue;
                }
                (w, r)
            }
        };
        match word {
            "module" => name = Some(rest.trim_matches('"').to_owned()),
            "require" => {
                if let Some(m) = rest.split_whitespace().next() {
                    deps.push(Dep {
                        indirect,
                        ..Dep::named(m)
                    });
                }
            }
            "replace" => {
                if let Some((from, to)) = rest.split_once("=>") {
                    let from = from.split_whitespace().next().unwrap_or("").to_owned();
                    let to = to.split_whitespace().next().unwrap_or("");
                    if to.starts_with('.') {
                        replaces.insert(from, to.to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    for d in &mut deps {
        d.path = replaces.get(&d.name).cloned();
    }
    Some(Package {
        name: Some(name?),
        deps,
        runnable: has_main,
        ..Package::default()
    })
}

/// A requirement's package name: `fastapi` of `fastapi[all]>=0.110`.
fn requirement_name(spec: &str) -> Option<String> {
    let name: String = spec
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    (!name.is_empty()).then_some(name)
}

/// A `pyproject.toml`.
pub fn pyproject(text: &str) -> Option<Package> {
    let doc: toml_edit::DocumentMut = text.parse().ok()?;
    let project = doc.get("project");
    let poetry = doc.get("tool").and_then(|t| t.get("poetry"));
    let name = project
        .and_then(|p| p.get("name"))
        .or_else(|| poetry.and_then(|p| p.get("name")))
        .and_then(toml_edit::Item::as_str)
        .map(str::to_owned);
    let mut deps: Vec<Dep> = project
        .and_then(|p| p.get("dependencies"))
        .and_then(toml_edit::Item::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .filter_map(requirement_name)
                .map(Dep::named)
                .collect()
        })
        .unwrap_or_default();
    if let Some(t) = poetry
        .and_then(|p| p.get("dependencies"))
        .and_then(toml_edit::Item::as_table_like)
    {
        for (k, v) in t.iter() {
            if k == "python" {
                continue;
            }
            let path = v
                .as_table_like()
                .and_then(|t| t.get("path"))
                .and_then(toml_edit::Item::as_str)
                .map(str::to_owned);
            deps.push(Dep {
                name: k.to_owned(),
                path,
                indirect: false,
            });
        }
    }
    let runnable = project.and_then(|p| p.get("scripts")).is_some()
        || poetry.and_then(|p| p.get("scripts")).is_some();
    let description = said(
        project
            .and_then(|p| p.get("description"))
            .or_else(|| poetry.and_then(|p| p.get("description")))
            .and_then(toml_edit::Item::as_str),
    );
    Some(Package {
        name,
        deps,
        runnable,
        description,
        ..Package::default()
    })
}

/// A `requirements.txt`: dependencies only.
pub fn requirements(text: &str) -> Package {
    Package {
        deps: text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('-'))
            .filter_map(requirement_name)
            .map(Dep::named)
            .collect(),
        ..Package::default()
    }
}

/// A `setup.py`: the name it passes to `setup(name=...)`.
pub fn setup_py(text: &str) -> Package {
    let name = text.find("name=").and_then(|at| {
        let rest = text[at + 5..].trim_start();
        let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let rest = &rest[1..];
        rest.find(quote).map(|end| rest[..end].to_owned())
    });
    Package {
        name,
        ..Package::default()
    }
}

/// Every `<tag>…</tag>` in `text`, as the text between.
fn xml_all<'a>(text: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(&open) {
        let after = &rest[at + open.len()..];
        let Some(end) = after.find(&close) else { break };
        out.push(after[..end].trim());
        rest = &after[end + close.len()..];
    }
    out
}

/// `text` without each `<tag>…</tag>`.
fn xml_without(text: &str, tag: &str) -> String {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(&open) {
        out.push_str(&rest[..at]);
        match rest[at..].find(&close) {
            Some(end) => rest = &rest[at + end + close.len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A Maven `pom.xml`.
pub fn pom_xml(text: &str) -> Package {
    let deps = xml_all(text, "dependency")
        .into_iter()
        .filter_map(|d| xml_all(d, "artifactId").first().map(|a| Dep::named(*a)))
        .collect();
    let mut own = xml_without(text, "parent");
    for tag in ["dependencies", "dependencyManagement", "build", "profiles"] {
        own = xml_without(&own, tag);
    }
    let modules = xml_all(text, "module");
    let packaging = xml_all(&own, "packaging").first().map(|p| p.to_string());
    Package {
        name: xml_all(&own, "artifactId").first().map(|a| (*a).to_owned()),
        description: said(xml_all(&own, "description").first().copied()),
        deps,
        workspace: (!modules.is_empty()).then(|| modules.iter().map(|m| (*m).to_owned()).collect()),
        runnable: text.contains("spring-boot-maven-plugin") || packaging.as_deref() == Some("war"),
        ..Package::default()
    }
}

/// A Gradle build (`build.gradle`, `build.gradle.kts`): the projects it
/// depends on (`project(':core')`), as paths from the build's root.
pub fn gradle(text: &str) -> Package {
    let mut deps = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("project(") {
        let after = rest[at + 8..].trim_start();
        let quote = after.chars().next();
        if let Some(q) = quote.filter(|c| *c == '"' || *c == '\'') {
            let inner = &after[1..];
            if let Some(end) = inner.find(q) {
                let id = inner[..end].trim_start_matches(':').replace(':', "/");
                if !id.is_empty() {
                    deps.push(Dep {
                        name: id.rsplit('/').next().unwrap_or(&id).to_owned(),
                        path: Some(format!("/{id}")),
                        indirect: false,
                    });
                }
            }
        }
        rest = &rest[at + 8..];
    }
    Package {
        runnable: text.contains("application") || text.contains("org.springframework.boot"),
        deps,
        ..Package::default()
    }
}

/// A `<Tag Include="…"` attribute value of every such element.
fn xml_includes<'a>(text: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}");
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(&open) {
        let after = &rest[at + open.len()..];
        let end = after.find('>').unwrap_or(after.len());
        let attrs = &after[..end];
        if let Some(i) = attrs.find("Include=\"") {
            let v = &attrs[i + 9..];
            if let Some(q) = v.find('"') {
                out.push(&v[..q]);
            }
        }
        rest = &after[end..];
    }
    out
}

/// A `.csproj` / `.fsproj`, named by its file.
pub fn dotnet_project(text: &str, file_stem: &str) -> Package {
    let mut deps: Vec<Dep> = xml_includes(text, "PackageReference")
        .into_iter()
        .map(Dep::named)
        .collect();
    for p in xml_includes(text, "ProjectReference") {
        let p = p.replace('\\', "/");
        let stem = base_of(&p).rsplit_once('.').map_or(base_of(&p), |(s, _)| s);
        deps.push(Dep {
            name: stem.to_owned(),
            path: Some(dir_of(&p).to_owned()),
            indirect: false,
        });
    }
    let sdk = if text.contains("Microsoft.NET.Sdk.Web") {
        Some("ASP.NET Core")
    } else if text.contains("Microsoft.NET.Sdk.Worker") {
        Some("Worker")
    } else {
        None
    };
    let test = deps.iter().any(|d| {
        matches!(
            d.name.as_str(),
            "Microsoft.NET.Test.Sdk" | "xunit" | "NUnit" | "MSTest.TestFramework"
        )
    }) || text.contains("<IsTestProject>true</IsTestProject>");
    Package {
        name: Some(file_stem.to_owned()),
        description: said(xml_all(text, "Description").first().copied()),
        runnable: sdk.is_some() || text.contains("<OutputType>Exe</OutputType>"),
        deps,
        sdk,
        test,
        ..Package::default()
    }
}

/// The frameworks a person would name from a package's dependencies.
pub fn stack_of(deps: &[Dep]) -> Vec<&'static str> {
    const KNOWN: &[(&str, &str)] = &[
        ("react", "React"),
        ("next", "Next.js"),
        ("vue", "Vue"),
        ("@angular/core", "Angular"),
        ("svelte", "Svelte"),
        ("vite", "Vite"),
        ("express", "Express"),
        ("@nestjs/core", "NestJS"),
        ("fastify", "Fastify"),
        ("axum", "axum"),
        ("actix-web", "Actix Web"),
        ("rocket", "Rocket"),
        ("cf-gears-toolkit", "Gears"),
        ("django", "Django"),
        ("flask", "Flask"),
        ("fastapi", "FastAPI"),
        ("spring-boot-starter-web", "Spring Boot"),
        ("spring-boot-starter", "Spring Boot"),
        ("github.com/gin-gonic/gin", "Gin"),
        ("github.com/labstack/echo/v4", "Echo"),
        ("github.com/gofiber/fiber/v2", "Fiber"),
    ];
    let mut out: Vec<&'static str> = Vec::new();
    for (dep, label) in KNOWN {
        if deps.iter().any(|d| d.name.eq_ignore_ascii_case(dep)) && !out.contains(label) {
            out.push(label);
        }
    }
    out
}

/// The frameworks that make a package a web front end.
pub const FRONTEND: &[&str] = &["React", "Next.js", "Vue", "Angular", "Svelte", "Vite"];

// ── Images ──────────────────────────────────────────────────────────────────

/// What a Dockerfile builds from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dockerfile {
    /// Every `FROM` image that is not an earlier stage, in order.
    pub bases: Vec<String>,
    /// `EXPOSE`d ports.
    pub ports: Vec<String>,
    /// The images a multi-target Dockerfile builds (`docker build --target
    /// <name>`): each final stage, and the directory it is built from. Empty
    /// for a Dockerfile with one final stage.
    pub targets: Vec<DockerTarget>,
}

/// One final stage of a multi-target Dockerfile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DockerTarget {
    /// The stage's name: the image's name, as `--target` names it.
    pub name: String,
    /// The directory it is built in (`WORKDIR`, its own or that of a stage
    /// it copies from), as written: `/src/services/orders`.
    pub workdir: Option<String>,
}

#[derive(Default)]
struct Stage {
    name: Option<String>,
    from: String,
    workdirs: Vec<String>,
    copies_from: Vec<String>,
    builds: bool,
}

/// A Dockerfile's base images, ports and targets.
pub fn dockerfile(text: &str) -> Dockerfile {
    let mut out = Dockerfile::default();
    let mut stages: Vec<Stage> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        let mut words = line.split_whitespace();
        let Some(first) = words.next() else { continue };
        if first.eq_ignore_ascii_case("FROM") {
            let rest: Vec<&str> = words.filter(|w| !w.starts_with("--")).collect();
            let Some(image) = rest.first() else { continue };
            let lower = image.to_ascii_lowercase();
            let is_stage = stages
                .iter()
                .any(|s| s.name.as_deref() == Some(lower.as_str()));
            if !image.contains('$')
                && lower != "scratch"
                && !is_stage
                && !out.bases.iter().any(|b| b == image)
            {
                out.bases.push((*image).to_owned());
            }
            stages.push(Stage {
                name: (rest.len() >= 3 && rest[1].eq_ignore_ascii_case("AS"))
                    .then(|| rest[2].to_ascii_lowercase()),
                from: lower,
                ..Stage::default()
            });
        } else if first.eq_ignore_ascii_case("EXPOSE") {
            out.ports
                .extend(words.filter(|w| !w.contains('$')).map(str::to_owned));
        } else if let Some(stage) = stages.last_mut() {
            if first.eq_ignore_ascii_case("WORKDIR") {
                if let Some(w) = words.next().filter(|w| !w.contains('$')) {
                    stage.workdirs.push(w.trim_end_matches('/').to_owned());
                }
            } else if first.eq_ignore_ascii_case("COPY") {
                for w in words {
                    if let Some(from) = w.strip_prefix("--from=") {
                        stage.copies_from.push(from.to_ascii_lowercase());
                    }
                }
            } else if first.eq_ignore_ascii_case("RUN") {
                stage.builds = true;
            }
        }
    }
    // Final stages: those no other stage builds FROM or copies from.
    let used = |name: &str| {
        stages
            .iter()
            .any(|s| s.from == name || s.copies_from.iter().any(|c| c == name))
    };
    let finals: Vec<(&String, &Stage)> = stages
        .iter()
        .filter_map(|s| s.name.as_ref().map(|n| (n, s)))
        .filter(|(n, _)| !used(n))
        .collect();
    if finals.len() >= 2 {
        let by_name = |n: &str| stages.iter().find(|s| s.name.as_deref() == Some(n));
        for (name, f) in finals {
            // The directory of the stage that built what it copies, else its own.
            let workdir = f
                .copies_from
                .iter()
                .filter_map(|c| by_name(c))
                .filter(|s| s.builds)
                .find_map(|s| s.workdirs.last().cloned())
                .or_else(|| f.workdirs.last().cloned());
            out.targets.push(DockerTarget {
                name: name.clone(),
                workdir,
            });
        }
    }
    out
}

/// An image's short name: `web` of `ghcr.io/acme/web:1.2@sha256:…`.
pub fn image_name(image: &str) -> String {
    let image = image.split('@').next().unwrap_or(image);
    let last = image.rsplit('/').next().unwrap_or(image);
    last.split(':').next().unwrap_or(last).to_ascii_lowercase()
}

// ── Helm ────────────────────────────────────────────────────────────────────

/// What a `Chart.yaml` says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chart {
    pub name: Option<String>,
    pub description: Option<String>,
    /// `(name, repository)` of each dependency.
    pub dependencies: Vec<(String, String)>,
}

fn ystr(v: &Yaml, key: &str) -> Option<String> {
    v.get(key).and_then(Yaml::as_str).map(str::to_owned)
}

/// A `Chart.yaml`.
pub fn chart(text: &str) -> Chart {
    let Ok(v) = serde_yaml::from_str::<Yaml>(text) else {
        return Chart::default();
    };
    Chart {
        name: ystr(&v, "name"),
        description: ystr(&v, "description"),
        dependencies: v
            .get("dependencies")
            .and_then(Yaml::as_sequence)
            .map(|s| {
                s.iter()
                    .filter_map(|d| {
                        Some((ystr(d, "name")?, ystr(d, "repository").unwrap_or_default()))
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// The images a values file names: every `image: <ref>`, and every
/// `image: {repository: …}` (with its `registry` when it names one).
pub fn values_images(text: &str) -> Vec<String> {
    fn walk(v: &Yaml, depth: usize, out: &mut Vec<String>) {
        if depth > 12 {
            return;
        }
        match v {
            Yaml::Mapping(m) => {
                for (k, val) in m {
                    if k.as_str() == Some("image") {
                        match val {
                            Yaml::String(s) if !s.trim().is_empty() => {
                                out.push(s.trim().to_owned())
                            }
                            Yaml::Mapping(_) => {
                                if let Some(repo) =
                                    ystr(val, "repository").filter(|r| !r.trim().is_empty())
                                {
                                    out.push(match ystr(val, "registry") {
                                        Some(reg) if !reg.is_empty() => format!("{reg}/{repo}"),
                                        _ => repo,
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                    walk(val, depth + 1, out);
                }
            }
            Yaml::Sequence(s) => s.iter().for_each(|x| walk(x, depth + 1, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Ok(v) = serde_yaml::from_str::<Yaml>(text) {
        walk(&v, 0, &mut out);
    }
    out.dedup();
    out
}

/// The environment a values file is for: `prod` of `values-prod.yaml` or
/// `values.prod.yaml`; `None` for `values.yaml` itself.
pub fn values_environment(file: &str) -> Option<String> {
    let lower = file.to_ascii_lowercase();
    let stem = lower
        .strip_suffix(".yaml")
        .or_else(|| lower.strip_suffix(".yml"))?;
    let env = stem
        .strip_prefix("values")?
        .trim_start_matches(['-', '.', '_']);
    // `values.example` and `values.schema` are not environments.
    let env = env
        .strip_suffix(".example")
        .or_else(|| env.strip_suffix("-example"))
        .unwrap_or(env);
    (!env.is_empty() && env != "schema" && env != "example").then(|| env.to_owned())
}

// ── Pipelines and compose ───────────────────────────────────────────────────

/// What a pipeline file says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pipeline {
    pub name: Option<String>,
    /// The environments its jobs deploy to, as named: a job's
    /// `environment`, a stage such as `deploy-prod`, an included
    /// definition's `environment` input.
    pub environments: Vec<String>,
    /// Those of them a job reaches only when someone runs it
    /// (`when: manual`): the manual gates.
    pub manual: Vec<String>,
    /// Its stages, in order (GitLab `stages:`).
    pub stages: Vec<String>,
    /// How many jobs it defines (hidden templates not counted).
    pub jobs: usize,
    /// What it takes from elsewhere: GitLab `include:` (local files, CI
    /// components, other projects' files, templates, remote files) and
    /// GitHub reusable workflows (`jobs.<id>.uses`).
    pub includes: Vec<CiInclude>,
    /// The projects whose pipelines its jobs start (`trigger: project:`).
    pub triggers: Vec<String>,
}

/// One definition a pipeline takes from elsewhere.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CiInclude {
    /// `local` | `component` | `project` | `template` | `remote` | `workflow`.
    pub kind: &'static str,
    /// What it names: a local file (from the repository's root), a
    /// component (`group/project/name`), another project's file
    /// (`group/project:file`), a template's name, a remote URL, a reusable
    /// workflow (`owner/repo/.github/workflows/file.yml`).
    pub target: String,
    /// The version it is pinned to (`@1`, `ref:`), when it is.
    pub version: Option<String>,
    /// Its inputs (`inputs:`, `with:`), as `(key, value)`; a list's items
    /// joined with `, `.
    pub inputs: Vec<(String, String)>,
}

impl CiInclude {
    /// `target@version`, or the target alone.
    pub fn label(&self) -> String {
        match &self.version {
            Some(v) => format!("{}@{v}", self.target),
            None => self.target.clone(),
        }
    }
}

fn env_name(v: &Yaml) -> Option<String> {
    let name = match v {
        Yaml::String(s) => s.clone(),
        Yaml::Mapping(_) => ystr(v, "name")?,
        _ => return None,
    };
    let name = name.trim().to_owned();
    (!name.is_empty() && !name.contains('$')).then_some(name)
}

/// The names environments go by, for reading one out of a stage's or an
/// input's name.
const ENVIRONMENTS: &[&str] = &[
    "dev",
    "develop",
    "development",
    "test",
    "testing",
    "qa",
    "uat",
    "stage",
    "staging",
    "preprod",
    "pre-prod",
    "demo",
    "sandbox",
    "prod",
    "production",
    "live",
    "preview",
    "canary",
];

/// The environment a stage deploys to: `prod` of `deploy-prod` or
/// `promote_prod`; `None` for `deploy` or `deploy-docs`.
pub fn stage_environment(stage: &str) -> Option<String> {
    let lower = stage.trim().to_ascii_lowercase();
    let rest = ["deploy", "promote", "release", "rollout"]
        .iter()
        .find_map(|p| lower.strip_prefix(p))?;
    let rest = rest.strip_prefix(['-', '_', ':', ' '])?;
    ENVIRONMENTS.contains(&rest).then(|| rest.to_owned())
}

/// A YAML scalar or list as one line.
fn yaml_text(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.trim().to_owned()),
        Yaml::Bool(b) => Some(b.to_string()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Sequence(seq) => {
            let items: Vec<String> = seq.iter().filter_map(yaml_text).collect();
            (!items.is_empty()).then(|| items.join(", "))
        }
        Yaml::Tagged(t) => yaml_text(&t.value),
        _ => None,
    }
}

fn inputs_of(v: Option<&Yaml>) -> Vec<(String, String)> {
    v.and_then(Yaml::as_mapping)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.as_str()?.to_owned(), yaml_text(v)?)))
        .collect()
}

/// `frontend/ci/build@1` of `$CI_SERVER_FQDN/frontend/ci/build@1`: the
/// server taken out, the version split off.
fn component_ref(raw: &str) -> (String, Option<String>) {
    let raw = raw.trim();
    let mut path = raw;
    if let Some((first, rest)) = raw.split_once('/')
        && (first.starts_with('$') || first.contains('.'))
    {
        path = rest;
    }
    match path.rsplit_once('@') {
        Some((p, v)) if !v.is_empty() => (p.to_owned(), Some(v.to_owned())),
        _ => (path.to_owned(), None),
    }
}

/// GitLab's `include:`, each entry as a [`CiInclude`].
fn gitlab_includes(v: &Yaml, out: &mut Vec<CiInclude>) {
    match v {
        Yaml::Sequence(seq) => seq.iter().for_each(|x| gitlab_includes(x, out)),
        Yaml::String(s) => {
            let s = s.trim();
            out.push(CiInclude {
                kind: if s.starts_with("http://") || s.starts_with("https://") {
                    "remote"
                } else {
                    "local"
                },
                target: s.trim_start_matches('/').to_owned(),
                ..CiInclude::default()
            });
        }
        Yaml::Mapping(_) => {
            let inputs = inputs_of(v.get("inputs"));
            if let Some(local) = ystr(v, "local") {
                out.push(CiInclude {
                    kind: "local",
                    target: local.trim().trim_start_matches('/').to_owned(),
                    version: None,
                    inputs,
                });
            } else if let Some(c) = ystr(v, "component") {
                let (target, version) = component_ref(&c);
                out.push(CiInclude {
                    kind: "component",
                    target,
                    version,
                    inputs,
                });
            } else if let Some(project) = ystr(v, "project") {
                let files: Vec<String> = match v.get("file") {
                    Some(Yaml::String(f)) => vec![f.clone()],
                    Some(Yaml::Sequence(seq)) => seq
                        .iter()
                        .filter_map(Yaml::as_str)
                        .map(str::to_owned)
                        .collect(),
                    _ => vec![String::new()],
                };
                for f in files {
                    let f = f.trim().trim_start_matches('/');
                    out.push(CiInclude {
                        kind: "project",
                        target: if f.is_empty() {
                            project.trim().to_owned()
                        } else {
                            format!("{}:{f}", project.trim())
                        },
                        version: ystr(v, "ref"),
                        inputs: inputs.clone(),
                    });
                }
            } else if let Some(t) = ystr(v, "template") {
                out.push(CiInclude {
                    kind: "template",
                    target: t.trim().to_owned(),
                    version: None,
                    inputs,
                });
            } else if let Some(r) = ystr(v, "remote") {
                out.push(CiInclude {
                    kind: "remote",
                    target: r.trim().to_owned(),
                    version: None,
                    inputs,
                });
            }
        }
        _ => {}
    }
}

/// Keys of a GitLab CI file that are not jobs.
const GITLAB_RESERVED: &[&str] = &[
    "stages",
    "variables",
    "include",
    "default",
    "workflow",
    "image",
    "services",
    "before_script",
    "after_script",
    "cache",
    "spec",
    "on",
    "name",
    "env",
    "permissions",
    "concurrency",
    "defaults",
    "run-name",
];

/// Whether a job runs only when someone presses it.
fn is_manual(job: &Yaml) -> bool {
    let manual = |v: &Yaml| v.get("when").and_then(Yaml::as_str) == Some("manual");
    manual(job)
        || job
            .get("rules")
            .and_then(Yaml::as_sequence)
            .is_some_and(|rules| rules.iter().any(manual))
}

/// A YAML file's documents: a GitLab file with a `spec:` header has two.
fn yaml_docs(text: &str) -> Vec<Yaml> {
    use serde::Deserialize as _;
    serde_yaml::Deserializer::from_str(text)
        .map_while(|d| Yaml::deserialize(d).ok())
        .map(|mut v| {
            // `<<: *anchor`, as GitLab files share a job's settings.
            let _ = v.apply_merge();
            v
        })
        .collect()
}

/// A GitHub Actions workflow or a GitLab CI file (other systems give only
/// their file).
pub fn pipeline(text: &str) -> Pipeline {
    fn push_env(list: &mut Vec<String>, x: String) {
        if !list.contains(&x) {
            list.push(x);
        }
    }
    let mut out = Pipeline::default();
    for doc in yaml_docs(text) {
        let Some(top) = doc.as_mapping() else {
            continue;
        };
        if out.name.is_none() {
            out.name = ystr(&doc, "name");
        }
        if let Some(inc) = doc.get("include") {
            gitlab_includes(inc, &mut out.includes);
        }
        if let Some(stages) = doc.get("stages").and_then(Yaml::as_sequence) {
            out.stages
                .extend(stages.iter().filter_map(Yaml::as_str).map(str::to_owned));
        }
        // GitHub: `jobs.<id>`; GitLab: every other top-level key.
        let github = doc.get("jobs").and_then(Yaml::as_mapping);
        let jobs: Vec<(&str, &Yaml)> = match github {
            Some(m) => m
                .iter()
                .filter_map(|(k, v)| Some((k.as_str()?, v)))
                .collect(),
            None => top
                .iter()
                .filter_map(|(k, v)| Some((k.as_str()?, v)))
                .filter(|(k, _)| !GITLAB_RESERVED.contains(k))
                .collect(),
        };
        for (key, job) in jobs {
            if !job.is_mapping() {
                continue;
            }
            if !key.starts_with('.') {
                out.jobs += 1;
            }
            let env = job.get("environment").and_then(env_name).or_else(|| {
                job.get("stage")
                    .and_then(Yaml::as_str)
                    .and_then(stage_environment)
            });
            if let Some(env) = env {
                if is_manual(job) {
                    push_env(&mut out.manual, env.clone());
                }
                push_env(&mut out.environments, env);
            }
            match job.get("trigger") {
                Some(Yaml::String(p)) => push_env(&mut out.triggers, p.trim().to_owned()),
                Some(t @ Yaml::Mapping(_)) => {
                    if let Some(p) = ystr(t, "project") {
                        push_env(&mut out.triggers, p.trim().to_owned());
                    }
                    if let Some(inc) = t.get("include") {
                        gitlab_includes(inc, &mut out.includes);
                    }
                }
                _ => {}
            }
            // GitHub: a reusable workflow.
            if github.is_some()
                && let Some(uses) = job.get("uses").and_then(Yaml::as_str)
            {
                let (target, version) = match uses.rsplit_once('@') {
                    Some((t, v)) => (t.to_owned(), Some(v.to_owned())),
                    None => (uses.to_owned(), None),
                };
                out.includes.push(CiInclude {
                    kind: if target.starts_with("./") {
                        "local"
                    } else {
                        "workflow"
                    },
                    target: target.trim_start_matches("./").to_owned(),
                    version,
                    inputs: inputs_of(job.get("with")),
                });
            }
        }
    }
    for st in out.stages.clone() {
        if let Some(env) = stage_environment(&st) {
            push_env(&mut out.environments, env);
        }
    }
    // An included definition told which environment it deploys to.
    for inc in &out.includes {
        for (k, v) in &inc.inputs {
            let k = k.to_ascii_lowercase();
            if matches!(
                k.as_str(),
                "environment" | "env" | "target_env" | "environment_name" | "deploy_env"
            ) && !v.contains('$')
                && !v.contains(',')
                && !v.is_empty()
            {
                push_env(&mut out.environments, v.clone());
            }
        }
    }
    out
}

/// Whether a CI definition's name says it builds, releases or deploys:
/// `build-deploy-web`, `helm-publish`, `create-release-tag`.
pub fn ci_delivers(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    let name = lower.rsplit(['/', ':']).next().unwrap_or(&lower);
    let checks = [
        "validate", "lint", "test", "scan", "check", "review", "sbom", "analysis",
    ];
    if checks.iter().any(|w| name.contains(w)) {
        return false;
    }
    [
        "build", "deploy", "release", "publish", "promote", "docker", "image", "helm", "kaniko",
        "rollout", "ship", "gitops",
    ]
    .iter()
    .any(|w| name.contains(w))
}

/// One service of a compose file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposeService {
    pub name: String,
    /// The build context, from the compose file's directory.
    pub context: Option<String>,
    /// The build's `target`: a stage of a multi-target Dockerfile.
    pub target: Option<String>,
    pub image: Option<String>,
    pub depends_on: Vec<String>,
}

/// A compose file's services.
pub fn compose(text: &str) -> Vec<ComposeService> {
    let Ok(mut v) = serde_yaml::from_str::<Yaml>(text) else {
        return Vec::new();
    };
    // `<<: *anchor`, as compose files share a build's settings.
    let _ = v.apply_merge();
    let Some(services) = v.get("services").and_then(Yaml::as_mapping) else {
        return Vec::new();
    };
    services
        .iter()
        .filter_map(|(k, s)| {
            let name = k.as_str()?.to_owned();
            let context = match s.get("build") {
                Some(Yaml::String(c)) => Some(c.clone()),
                Some(b @ Yaml::Mapping(_)) => {
                    Some(ystr(b, "context").unwrap_or_else(|| ".".into()))
                }
                _ => None,
            };
            let depends_on = match s.get("depends_on") {
                Some(Yaml::Sequence(seq)) => seq
                    .iter()
                    .filter_map(Yaml::as_str)
                    .map(str::to_owned)
                    .collect(),
                Some(Yaml::Mapping(m)) => m
                    .keys()
                    .filter_map(Yaml::as_str)
                    .map(str::to_owned)
                    .collect(),
                _ => Vec::new(),
            };
            Some(ComposeService {
                name,
                context,
                target: s.get("build").and_then(|b| ystr(b, "target")),
                image: ystr(s, "image"),
                depends_on,
            })
        })
        .collect()
}

/// Whether `text` names `path` as a path of its own: `apps/web` in
/// `context: ./apps/web` or `-f apps/web/Dockerfile`, not in
/// `other/apps/web` or `apps/webhooks`.
pub fn mentions(text: &str, path: &str) -> bool {
    if path.len() < 2 || path == "." {
        return false;
    }
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(i) = text[from..].find(path) {
        let at = from + i;
        let end = at + path.len();
        let before_ok = at == 0 || {
            let b = bytes[at - 1] as char;
            if b == '/' {
                // `./apps/web`: the slash of a `./` prefix.
                at >= 2 && bytes[at - 2] == b'.' && (at == 2 || !word(bytes[at - 3] as char))
            } else {
                !word(b)
            }
        };
        let after_ok = end == text.len() || {
            let a = bytes[end] as char;
            !(a.is_ascii_alphanumeric() || a == '_' || a == '-')
        };
        if before_ok && after_ok {
            return true;
        }
        from = at + 1;
        while !text.is_char_boundary(from) {
            from += 1;
        }
    }
    false
}

/// Whether a pipeline builds an image (any of the usual builders).
pub fn builds_image(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "docker build",
        "docker buildx",
        "docker/build-push-action",
        "kaniko",
        "buildah",
        "docker compose build",
        "docker-compose build",
    ]
    .iter()
    .any(|m| lower.contains(m))
}

// ── Infrastructure ──────────────────────────────────────────────────────────

/// The infrastructure a program can need, `(id, as a person names it)`.
pub const INFRA: &[(&str, &str)] = &[
    ("postgresql", "PostgreSQL"),
    ("mysql", "MySQL"),
    ("sqlserver", "SQL Server"),
    ("mongodb", "MongoDB"),
    ("redis", "Redis"),
    ("kafka", "Kafka"),
    ("rabbitmq", "RabbitMQ"),
    ("nats", "NATS"),
    ("s3", "S3 / MinIO"),
    ("elasticsearch", "Elasticsearch"),
    ("clickhouse", "ClickHouse"),
    ("keycloak", "Keycloak"),
    ("memcached", "Memcached"),
    ("zookeeper", "ZooKeeper"),
    ("smtp", "SMTP"),
];

/// How a person names infrastructure `id`.
pub fn infra_label(id: &str) -> &'static str {
    INFRA
        .iter()
        .find(|(i, _)| *i == id)
        .map_or("infrastructure", |(_, l)| l)
}

/// The infrastructure a package dependency is the client of: `postgresql`
/// of `Npgsql` or `github.com/jackc/pgx/v5`, `kafka` of `Confluent.Kafka`.
pub fn infra_of_dependency(name: &str) -> Option<&'static str> {
    let l = name.trim().to_ascii_lowercase();
    // A log formatter that names a store does not talk to it.
    if l.contains(".formatting.") {
        return None;
    }
    let id = if l.contains("npgsql")
        || l.contains("postgres")
        || l.starts_with("github.com/jackc/pgx")
        || matches!(
            l.as_str(),
            "pg" | "pg-promise"
                | "github.com/lib/pq"
                | "psycopg"
                | "psycopg2"
                | "psycopg2-binary"
                | "asyncpg"
        ) {
        "postgresql"
    } else if l.contains("mysql") || l == "mariadb" {
        "mysql"
    } else if l.contains("sqlclient")
        || l.contains("entityframeworkcore.sqlserver")
        || l.contains("mssql")
        || l == "tedious"
    {
        "sqlserver"
    } else if l.contains("mongo") {
        "mongodb"
    } else if l.contains("redis") || l.contains("valkey") {
        "redis"
    } else if l.contains("kafka") || l.contains("sarama") || l.contains("franz-go") {
        "kafka"
    } else if l.contains("rabbitmq")
        || l.contains("amqp")
        || matches!(l.as_str(), "lapin" | "pika" | "aio-pika")
    {
        "rabbitmq"
    } else if matches!(
        l.as_str(),
        "nats" | "nats.client" | "nats.net" | "async-nats" | "nats-py"
    ) || l.starts_with("github.com/nats-io/nats")
    {
        "nats"
    } else if l.contains("minio")
        || l.contains("client-s3")
        || l.ends_with(".s3")
        || l.ends_with("/s3")
        || l.ends_with("-s3")
        || matches!(l.as_str(), "boto3" | "aws-sdk" | "s3")
    {
        "s3"
    } else if l.contains("elasticsearch")
        || l.contains("opensearch")
        || l.contains("elastic.clients")
    {
        "elasticsearch"
    } else if l.contains("clickhouse") {
        "clickhouse"
    } else if l.contains("keycloak") {
        "keycloak"
    } else if l.contains("memcache") {
        "memcached"
    } else if matches!(l.as_str(), "mailkit" | "nodemailer" | "lettre") {
        "smtp"
    } else {
        return None;
    };
    Some(id)
}

/// The infrastructure an image runs: `postgresql` of `postgres:16`,
/// `kafka` of `bitnami/kafka:3`; `None` for anything else, a UI for one
/// (`kafka-ui`) included.
pub fn infra_of_image(image: &str) -> Option<&'static str> {
    let short = image_name(image);
    let id = match short.as_str() {
        "postgres" | "postgresql" | "postgis" | "timescaledb" => "postgresql",
        "mysql" | "mariadb" => "mysql",
        "mongo" | "mongodb" | "mongodb-community-server" => "mongodb",
        "redis" | "redis-stack" | "redis-stack-server" | "valkey" => "redis",
        "kafka" | "cp-kafka" | "redpanda" => "kafka",
        "rabbitmq" => "rabbitmq",
        "nats" => "nats",
        "minio" | "localstack" | "seaweedfs" => "s3",
        "elasticsearch" | "opensearch" => "elasticsearch",
        "clickhouse-server" | "clickhouse" => "clickhouse",
        "keycloak" => "keycloak",
        "memcached" => "memcached",
        "zookeeper" | "cp-zookeeper" => "zookeeper",
        "mailpit" | "mailhog" | "mailcrab" => "smtp",
        "server" if image.to_ascii_lowercase().contains("/mssql/") => "sqlserver",
        _ => return None,
    };
    Some(id)
}

/// The infrastructure a setting's key or value names: a key such as
/// `Redis` or `KAFKA_BROKERS`, a value such as `postgres://…` or an Npgsql
/// connection string.
fn infra_of_setting(key: &str, value: &str) -> Option<&'static str> {
    let k = key.to_ascii_lowercase();
    let v = value.trim().to_ascii_lowercase();
    let by_value = if v.starts_with("postgres://") || v.starts_with("postgresql://") {
        Some("postgresql")
    } else if v.starts_with("redis://") || v.starts_with("rediss://") {
        Some("redis")
    } else if v.starts_with("amqp://") || v.starts_with("amqps://") {
        Some("rabbitmq")
    } else if v.starts_with("mongodb://") || v.starts_with("mongodb+srv://") {
        Some("mongodb")
    } else if v.starts_with("nats://") {
        Some("nats")
    } else if v.contains("host=") && v.contains("database=") {
        Some("postgresql")
    } else {
        None
    };
    by_value.or_else(|| {
        let id = if k.contains("postgres") || k.contains("npgsql") || k.starts_with("pg_") {
            "postgresql"
        } else if k.contains("redis") {
            "redis"
        } else if k.contains("kafka") {
            "kafka"
        } else if k.contains("rabbit") {
            "rabbitmq"
        } else if k.contains("mongo") {
            "mongodb"
        } else if k.contains("minio") || k == "s3" || k.starts_with("s3_") || k.starts_with("s3.") {
            "s3"
        } else if k.contains("elasticsearch") || k.contains("opensearch") {
            "elasticsearch"
        } else if k.contains("clickhouse") {
            "clickhouse"
        } else if k.contains("keycloak") {
            "keycloak"
        } else if k.starts_with("nats") {
            "nats"
        } else {
            return None;
        };
        Some(id)
    })
}

/// The infrastructure a .NET `appsettings.json` connects to, from its keys
/// (three levels down) and values.
pub fn settings_infra(text: &str) -> Vec<&'static str> {
    fn walk(v: &Json, key: &str, depth: usize, out: &mut Vec<&'static str>) {
        if depth > 3 {
            return;
        }
        match v {
            Json::Object(m) => {
                for (k, x) in m {
                    if let Some(id) = infra_of_setting(k, x.as_str().unwrap_or_default())
                        && !out.contains(&id)
                    {
                        out.push(id);
                    }
                    walk(x, k, depth + 1, out);
                }
            }
            Json::String(s) => {
                if let Some(id) = infra_of_setting(key, s)
                    && !out.contains(&id)
                {
                    out.push(id);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    // appsettings files may carry comments: read what parses.
    if let Ok(v) = serde_json::from_str::<Json>(text) {
        walk(&v, "", 0, &mut out);
    }
    out
}

/// An `.env` file's variables, in order (`KEY=value`, `export KEY=value`,
/// quotes taken off).
pub fn env_file(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let l = l.strip_prefix("export ").unwrap_or(l);
            let (k, v) = l.split_once('=')?;
            let k = k.trim();
            if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return None;
            }
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
                .unwrap_or(v);
            // `KEY=${KEY:-default}`: the default, unless the shell sets it.
            let v = [format!("${{{k}:-"), format!("${{{k}-")]
                .iter()
                .find_map(|p| v.strip_prefix(p.as_str()).and_then(|d| d.strip_suffix('}')))
                .unwrap_or(v);
            Some((k.to_owned(), v.to_owned()))
        })
        .collect()
}

/// The infrastructure an `.env` file's variables name (image variables
/// left out: what runs is the compose file's).
pub fn env_infra(vars: &BTreeMap<String, String>) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (k, v) in vars {
        if k.to_ascii_lowercase().contains("image") {
            continue;
        }
        if let Some(id) = infra_of_setting(k, v)
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    out
}

/// `text` with its `${VAR}`, `${VAR:-default}`, `${VAR-default}` and `$VAR`
/// filled from `vars`, a few levels deep; a variable `vars` lacks stays.
pub fn expand(text: &str, vars: &BTreeMap<String, String>) -> String {
    fn once(text: &str, vars: &BTreeMap<String, String>) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            if let Some(inner) = after.strip_prefix('{')
                && let Some(end) = inner.find('}')
            {
                let body = &inner[..end];
                let (name, default) = match body.split_once(":-").or_else(|| body.split_once('-')) {
                    Some((n, d)) => (n, Some(d)),
                    None => (body, None),
                };
                match vars
                    .get(name)
                    .filter(|v| !v.is_empty())
                    .map(String::as_str)
                    .or(default)
                {
                    Some(v) => out.push_str(v),
                    None => {
                        out.push_str("${");
                        out.push_str(body);
                        out.push('}');
                    }
                }
                rest = &inner[end + 1..];
                continue;
            }
            let name: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            match vars.get(&name) {
                Some(v) if !name.is_empty() => out.push_str(v),
                _ => {
                    out.push('$');
                    out.push_str(&name);
                }
            }
            rest = &after[name.len()..];
        }
        out.push_str(rest);
        out
    }
    let mut cur = text.to_owned();
    for _ in 0..5 {
        if !cur.contains('$') {
            break;
        }
        let next = once(&cur, vars);
        if next == cur {
            break;
        }
        cur = next;
    }
    cur
}

// ── Documents ───────────────────────────────────────────────────────────────

/// How long a summary may be.
pub const SUMMARY_CHARS: usize = 600;

/// A README's title and first paragraph, Markdown taken out.
pub fn readme(text: &str) -> (Option<String>, Option<String>) {
    let mut title = None;
    let mut para: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut in_comment = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            in_code = !in_code;
            if !para.is_empty() {
                break;
            }
            continue;
        }
        if in_code {
            continue;
        }
        if in_comment || line.starts_with("<!--") {
            in_comment = !line.contains("-->");
            continue;
        }
        if line.is_empty() {
            if !para.is_empty() {
                break;
            }
            continue;
        }
        if let Some(h) = line.strip_prefix('#') {
            if !para.is_empty() {
                break;
            }
            if title.is_none() {
                title = Some(plain(h.trim_start_matches('#').trim()));
            }
            continue;
        }
        // An RST title's underline, a badge, an HTML line, a rule.
        let rule = line
            .chars()
            .all(|c| matches!(c, '=' | '-' | '~' | '*' | '_' | '#'));
        if rule || line.starts_with("[![") || line.starts_with("![") || line.starts_with('<') {
            if rule && title.is_none() && para.len() == 1 {
                title = para.pop();
            }
            continue;
        }
        if line.starts_with('|') || (line.starts_with('>') && para.is_empty()) {
            continue;
        }
        para.push(plain(line));
    }
    let text = para.join(" ");
    (
        title.filter(|t| !t.is_empty()),
        (!text.is_empty()).then(|| cut(&text, SUMMARY_CHARS)),
    )
}

/// A document's first paragraph of prose: headings, lists, tables, quotes,
/// code, front matter and lines too short to say much skipped.
pub fn prose(text: &str) -> Option<String> {
    let mut para: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut in_comment = false;
    let list_item = |l: &str| {
        l.starts_with("- ")
            || l.starts_with("* ")
            || l.starts_with("+ ")
            || l.split_once(". ")
                .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    };
    for raw in text.lines().chain(std::iter::once("")) {
        let line = raw.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            in_code = !in_code;
            para.clear();
            continue;
        }
        if in_code {
            continue;
        }
        if in_comment || line.starts_with("<!--") {
            in_comment = !line.contains("-->");
            continue;
        }
        let rule = !line.is_empty()
            && line
                .chars()
                .all(|c| matches!(c, '=' | '-' | '~' | '*' | '_' | '#'));
        let skip = line.is_empty()
            || rule
            || line.starts_with('#')
            || line.starts_with('|')
            || line.starts_with('>')
            || line.starts_with('<')
            || line.starts_with("![")
            || line.starts_with("[![")
            || list_item(line);
        if skip {
            let joined = para.join(" ");
            if joined.chars().count() >= 60 {
                return Some(cut(&joined, SUMMARY_CHARS));
            }
            para.clear();
            continue;
        }
        para.push(plain(line));
    }
    None
}

/// Markdown's inline marks taken out: `[text](url)` is `text`.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find("](") {
            Some(close) if !after[..close].contains('[') => {
                out.push_str(&after[..close]);
                let tail = &after[close + 2..];
                rest = tail.find(')').map_or("", |p| &tail[p + 1..]);
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "").trim().to_owned()
}

/// `text` cut to at most `max` characters, at a word, with `…`.
pub fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut end: String = text.chars().take(max).collect();
    if let Some(sp) = end.rfind(' ') {
        end.truncate(sp);
    }
    format!("{}…", end.trim_end_matches([',', ';', ':', ' ']))
}

// ── Calls and routes ────────────────────────────────────────────────────────

/// The path segments that mark an API: `/api/<name>`, `/<name>/api`.
const API_MARKERS: &[&str] = &["api", "apis", "rest", "gateway"];

fn is_version(seg: &str) -> bool {
    seg.strip_prefix('v')
        .is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// A segment that names something: not a version, a marker or a placeholder.
fn names_something(seg: &str) -> bool {
    !seg.is_empty()
        && seg.len() <= 40
        && !is_version(seg)
        && !API_MARKERS.contains(&seg)
        && seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && seg.chars().any(|c| c.is_ascii_alphabetic())
}

/// The API a path or URL is under: `/api/orders` of `/api/orders/v1/items`
/// or of `https://host/api/orders/`, `/orders/api` of `/orders/api/v1`;
/// `None` when it names no API (`/api/v1`, `/static/app.js`). A path without
/// a leading slash (`api/orders/swagger`) is read as one.
pub fn api_prefix(raw: &str) -> Option<String> {
    let s = raw.trim();
    let path = if let Some(i) = s.find("://") {
        let rest = &s[i + 3..];
        rest.find('/').map_or("", |j| &rest[j..])
    } else {
        let i = s.find('/')?;
        let head = &s[..i];
        // `${BASE}/api/orders`, `{Host}/api/orders`: what follows the placeholder.
        if head.contains('$') || head.contains('{') {
            &s[i..]
        } else {
            s
        }
    };
    let path = path.split(['?', '#']).next().unwrap_or("");
    let segs: Vec<String> = path
        .split('/')
        .filter(|x| !x.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    match segs.as_slice() {
        [m, n, ..] if API_MARKERS.contains(&m.as_str()) && names_something(n) => {
            Some(format!("/{m}/{n}"))
        }
        [n, m, ..] if API_MARKERS.contains(&m.as_str()) && names_something(n) => {
            Some(format!("/{n}/{m}"))
        }
        _ => None,
    }
}

/// What an API prefix names: `orders` of `/api/orders` and of `/orders/api`.
pub fn api_name(prefix: &str) -> &str {
    let mut segs = prefix.split('/').filter(|s| !s.is_empty());
    match (segs.next(), segs.next()) {
        (Some(a), Some(b)) if API_MARKERS.contains(&a) => b,
        (Some(a), _) => a,
        _ => "",
    }
}

/// The API a string literal of code or config names, when it reads as a
/// path or URL (`/api/...`, `https://...`, `${BASE}/api/...`).
fn literal_prefix(lit: &str) -> Option<String> {
    let t = lit.trim();
    if t.starts_with('/') || t.contains("://") || t.starts_with("${") || t.starts_with('{') {
        api_prefix(t)
    } else {
        None
    }
}

/// The APIs a source file's string literals call (`'/api/orders/v1'`,
/// `` `${base}/api/orders/${id}` ``, `"https://host/api/orders"`), each once,
/// in the order they come.
pub fn called_prefixes(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let q = b[i];
        if matches!(q, b'\'' | b'"' | b'`') {
            let start = i + 1;
            let mut j = start;
            while j < b.len() && j - start < 300 && b[j] != q && (q == b'`' || b[j] != b'\n') {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            if j < b.len() && b[j] == q {
                if let Some(p) = text.get(start..j).and_then(literal_prefix)
                    && !out.contains(&p)
                {
                    out.push(p);
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// The APIs an `.env` file's values call (`VITE_API_URL=https://host/api/orders`).
pub fn env_called_prefixes(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in env_file(text).values() {
        if let Some(p) = literal_prefix(v)
            && !out.contains(&p)
        {
            out.push(p);
        }
    }
    out
}

/// The paths a .NET `launchSettings.json` says its service is served at:
/// each profile's `launchUrl` (`api/orders/swagger`).
pub fn launch_prefixes(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Ok(v) = serde_json::from_str::<Json>(text) else {
        return out;
    };
    if let Some(profiles) = v.get("profiles").and_then(Json::as_object) {
        for p in profiles.values() {
            if let Some(url) = p.get("launchUrl").and_then(Json::as_str)
                && let Some(prefix) = api_prefix(url)
                && !out.contains(&prefix)
            {
                out.push(prefix);
            }
        }
    }
    out
}

/// The base paths an OpenAPI or Swagger document serves: its `servers`'
/// URLs, its `basePath`. Read line by line, so a document cut at the read
/// limit still answers.
pub fn openapi_prefixes(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |v: &str| {
        let v = v.trim().trim_matches(|c| c == '"' || c == '\'' || c == ',');
        if let Some(p) = api_prefix(v)
            && !out.contains(&p)
        {
            out.push(p);
        }
    };
    let mut in_servers = false;
    for line in text.lines().take(2000) {
        let t = line.trim();
        let key = |k: &str| {
            t.strip_prefix(k)
                .or_else(|| t.strip_prefix(&format!("\"{k}\"")))
                .and_then(|r| r.trim_start().strip_prefix(':'))
        };
        if let Some(v) = key("basePath") {
            push(v);
        }
        if key("servers").is_some() {
            in_servers = true;
            continue;
        }
        if in_servers {
            let item = t
                .strip_prefix("- ")
                .unwrap_or(t)
                .trim_start_matches('{')
                .trim();
            let url = item
                .strip_prefix("url")
                .or_else(|| item.strip_prefix("\"url\""))
                .and_then(|r| r.trim_start().strip_prefix(':'));
            if let Some(v) = url {
                push(v);
            } else if !line.starts_with(' ')
                && !line.starts_with('\t')
                && !t.is_empty()
                && !t.starts_with('-')
            {
                in_servers = false;
            }
        }
    }
    out
}

/// The paths a chart's values route to through an ingress, by the image of
/// the section that names them: `(image, path)`, the image `None` in a
/// section with none. Health and metrics paths are not routes.
pub fn values_routes(text: &str) -> Vec<(Option<String>, String)> {
    fn image_of(m: &serde_yaml::Mapping) -> Option<String> {
        match m.get("image")? {
            Yaml::String(s) => Some(s.clone()),
            Yaml::Mapping(i) => i
                .get("repository")
                .and_then(Yaml::as_str)
                .map(str::to_owned),
            _ => None,
        }
    }
    fn walk(
        v: &Yaml,
        image: Option<&String>,
        ingress: bool,
        out: &mut Vec<(Option<String>, String)>,
    ) {
        match v {
            Yaml::Mapping(m) => {
                let own = image_of(m);
                let scope = own.as_ref().or(image);
                for (k, val) in m {
                    let k = k.as_str().unwrap_or_default();
                    if ingress
                        && k == "path"
                        && let Some(p) = val.as_str()
                    {
                        let l = p.to_ascii_lowercase();
                        if p.starts_with('/')
                            && !["live", "ready", "health", "metrics"]
                                .iter()
                                .any(|w| l.contains(w))
                        {
                            out.push((scope.cloned(), p.to_owned()));
                        }
                        continue;
                    }
                    walk(val, scope, ingress || k == "ingress", out);
                }
            }
            Yaml::Sequence(s) => s.iter().for_each(|x| walk(x, image, ingress, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for doc in yaml_docs(text) {
        walk(&doc, None, false, &mut out);
    }
    out
}

/// The words every service's name has, that say nothing of what it serves.
const GENERIC_NAMES: &[&str] = &[
    "api", "apis", "service", "services", "svc", "server", "backend", "app", "web", "http", "rest",
];

/// What a name says a service serves, without the words every service's
/// name has: `orders` of `orders-api`, `OrdersApi`, `acme/orders-service`.
pub fn name_stem(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    let mut s: String = last
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty() && !GENERIC_NAMES.contains(t))
        .collect();
    for suffix in ["api", "service", "svc", "server"] {
        if s.len() > suffix.len() + 1 && s.ends_with(suffix) {
            s.truncate(s.len() - suffix.len());
            break;
        }
    }
    s
}

/// A source file that may say which APIs its front end calls, ranked: an
/// endpoints or URL file first, then an API file, then clients and config,
/// then routes and services. `None` for the rest, tests and stories included.
pub fn call_source_rank(path: &str) -> Option<u8> {
    let lower = path.to_ascii_lowercase();
    let (stem, ext) = base_of(&lower).rsplit_once('.')?;
    if !matches!(ext, "ts" | "js" | "tsx" | "jsx" | "mjs" | "cjs" | "vue") {
        return None;
    }
    let dir = dir_of(&lower);
    if dir.split('/').any(|seg| {
        SKIP_DIRS.contains(&seg)
            || matches!(
                seg,
                "__tests__"
                    | "__mocks__"
                    | "test"
                    | "tests"
                    | "e2e"
                    | "cypress"
                    | "playwright"
                    | "stories"
                    | "fixtures"
                    | "mocks"
                    | "playground"
            )
    }) {
        return None;
    }
    if [
        ".test",
        ".spec",
        ".d",
        ".stories",
        ".fixture",
        ".fixtures",
        ".mock",
        ".mocks",
    ]
    .iter()
    .any(|x| stem.ends_with(x) || stem.contains(&format!("{x}.")))
    {
        return None;
    }
    let has = |words: &[&str]| words.iter().any(|w| stem.contains(w));
    if has(&["endpoint", "url"]) {
        Some(0)
    } else if has(&["api"]) {
        Some(1)
    } else if has(&["client", "http", "env", "config", "constant"]) {
        Some(2)
    } else if has(&["route", "service"]) {
        Some(3)
    } else {
        None
    }
}
