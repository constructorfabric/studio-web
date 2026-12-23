//! Repository enrichment — the primary data source for the catalogue.
//!
//! crates.io tells us a gear's published *versions*; the gears' repository tells
//! us what the gear actually *is* — its spec state, ADRs, tests, ownership. This
//! module reads that engineering metadata straight from the gears' GitHub
//! repository (for example `constructorfabric/gears-rust`) and maps it onto the
//! same field model the catalogue UI renders, so each Gear opens a real
//! component page instead of a crates.io stub.
//!
//! Auth reuses an existing Studio **GitHub connection** — the connector already
//! holds the token in credstore, so nothing new is wired here. It is entirely
//! best-effort: no connection, no repo access, or a truncated tree degrades to
//! "crates.io only", never a failed sync.
//!
//! There is no process configuration. Which repositories to read comes with
//! each sync, in the `repositories` of the `POST /studio-components-catalog/v1/sync`
//! body: per source, the tenant that owns the GitHub connection, the connection
//! (else the first GitHub one), `owner/name`, the git ref (default `HEAD`) and
//! the discovery mode.

use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use tracing::{info, warn};
use uuid::Uuid;

use super::frontx_gdl::{self, FrontxDescription};
use super::project_gears;
use super::repo_facts::{self, CommitFacts, SpecStats, Version};
use studio_kit_ports::git_host::RemoteFileList;
use studio_kit_ports::reach::Reached;
use studio_kit_ports::repositories::{Repositories, RepositoryAccess};

/// One gear discovered in the repository: the directory that carries its
/// `gear.toml`, the crate name it maps to, and the field map the UI renders.
pub struct RepoGear {
    /// Primary crate name for this Gear (`cf-gears-<slug>`), the key the
    /// crates.io side also uses, so the two sources merge by name.
    pub crate_name: String,
    pub description: Option<String>,
    /// `fieldKey -> { v, b, n, s, l, u }`, written to the profile's `auto` map.
    pub fields: Value,
    /// UML blocks lifted from `docs/DESIGN.md`, for the profile's `uml` array.
    pub uml: Vec<Value>,
    /// Component kind override (`frontx` for micro-frontends); `None` lets the
    /// service classify a gear crate by name.
    pub kind: Option<String>,
    /// Category / domain, surfaced on the component node for filtering.
    pub category: Option<String>,
    /// The repository this was scanned out of, `owner/name`.
    ///
    /// Written onto the node as `synced_from`, which is what makes pruning
    /// possible: a component that a scan stops producing can only be deleted
    /// safely if the catalogue knows the scan produced it in the first place.
    /// The `repository` field cannot answer that — on this stand fifty-nine of
    /// the hundred and eighteen gear nodes come from crates.io alone and still
    /// name `gears-rust` as their repository, so pruning on it would delete
    /// them.
    pub source_repo: String,
    /// The node payload, when this kind of component has a model of its own.
    ///
    /// A gear's payload is assembled by the service from crates.io and the
    /// repository together, so gears leave this `None`. A kit has neither a
    /// crate nor versions: its model is a repository, a ref and a manifest
    /// path, and it carries that itself rather than being flattened into a
    /// shape built for something else.
    pub payload: Option<Value>,
    /// The directory the component was read from, relative to the repository
    /// root (`gears/bss/ledger`, `packages/ui-kit`). Written onto the node as
    /// `path`, so the activity plan can name the directory instead of guessing
    /// it from the crate name, and so the components reference can join a
    /// component to the Gearbox descriptor that lives under the same tree.
    /// `None` for a component that is not a directory of its own (a kit read
    /// from a manifest at the root).
    pub dir: Option<String>,
    /// Every crate a gear directory declares (`[package] name` of each
    /// `Cargo.toml` in it, not counting nested gears), the gear's own first.
    /// This is how a gear's SDK and helper crates are named without deriving
    /// them from a naming convention. Empty for a component that is not a
    /// Rust gear.
    pub crates: Vec<String>,
}

/// What a repository source contributes: platform gears, FrontX
/// micro-frontends, or kits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoMode {
    Gears,
    Frontx,
    Kits,
}

impl RepoMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "frontx" | "micro-frontend" | "microfrontend" | "mf" => RepoMode::Frontx,
            "kit" | "kits" => RepoMode::Kits,
            _ => RepoMode::Gears,
        }
    }
}

/// The file that marks a kit, and the field the registry keys one on.
///
/// The same name the kit registry records as `manifest_path`, so a kit found by
/// scanning a repository and a kit installed into a project are the same thing
/// under the same slug rather than two records that happen to look alike.
const KIT_MANIFEST: &str = ".cf-studio-kit.toml";

/// What [`RepoEnricher::project_gears_unless`] found.
pub enum ProjectGearsRead {
    /// The files discovery reads still have this fingerprint: nothing was read.
    Unchanged,
    /// Read (or served from the in-memory cache) under this fingerprint.
    Read {
        fingerprint: String,
        gears: Arc<Vec<project_gears::LocalGear>>,
        /// What looks like a gear and is not declared one, before the copy
        /// signal (`candidates::detect`). Empty unless asked for.
        candidates: Arc<Vec<super::candidates::Candidate>>,
    },
}

/// The Cargo dependencies read per repository, kept while its manifests'
/// blob shas hold. Reading them costs one GitHub request per `Cargo.toml`
/// (up to 300), which made the spec-mapping findings and the conformance
/// check seconds slow and spent the organisation's rate limit on files that
/// had not changed.
static CARGO_DEPS: std::sync::LazyLock<CargoDepsCache> =
    std::sync::LazyLock::new(CargoDepsCache::default);

/// The Cargo dependencies one read found.
type CargoDeps = Arc<std::collections::BTreeSet<String>>;

/// One repository's Cargo dependencies under the fingerprint of the
/// manifests they were read from. The key is [`RepoEnricher::repo_key`],
/// which starts with the tenant, so no tenant is answered from another's
/// read; and the caller has opened the repository and listed its tree with
/// its own credentials before the cache is asked.
#[derive(Default)]
struct CargoDepsCache(std::sync::Mutex<std::collections::HashMap<String, (String, CargoDeps)>>);

impl CargoDepsCache {
    /// Repositories remembered at most; past it, the cache starts over, as
    /// `project_gears::Cache` does.
    const CAPACITY: usize = 64;

    fn get(&self, key: &str, print: &str) -> Option<CargoDeps> {
        let map = self.0.lock().ok()?;
        map.get(key)
            .filter(|(p, _)| p == print)
            .map(|(_, deps)| Arc::clone(deps))
    }

    fn put(&self, key: String, print: String, deps: CargoDeps) {
        if let Ok(mut map) = self.0.lock() {
            if map.len() >= Self::CAPACITY && !map.contains_key(&key) {
                map.clear();
            }
            map.insert(key, (print, deps));
        }
    }
}

/// The manifests' `(path, blob sha)` pairs as one value: equal while none of
/// them was added, removed or edited.
fn cargo_fingerprint(manifests: &[(String, String)]) -> String {
    let mut text = String::from("cargo-deps/1");
    for (path, sha) in manifests {
        text.push('\n');
        text.push_str(path);
        text.push('\0');
        text.push_str(sha);
    }
    Uuid::new_v5(&Uuid::NAMESPACE_OID, text.as_bytes()).to_string()
}

/// A catalogue source's repository: through the connection it names, else
/// the tenant's first usable one -- or, for a source that names none in a
/// tenant that has none, read anonymously as a public repository. The
/// platform's catalogue of the public `gears-rust` failed every night on Dev
/// with "no github connection in this tenant" (31 runs to 2026-12-01), so
/// its tier stayed months behind the organizations' copies.
///
/// Read on the core's proof `reached` (ADR-0079 Amendment 3), the
/// connection found from `tenant`.
pub(super) async fn open_or_public(
    repositories: &dyn Repositories,
    reached: &Reached,
    tenant: Uuid,
    connection_id: Option<Uuid>,
    repo: &str,
    git_ref: Option<&str>,
) -> Result<Arc<dyn RepositoryAccess>> {
    match repositories
        .open(reached, tenant, connection_id, "github", repo, git_ref)
        .await
    {
        Ok(r) => Ok(r),
        Err(e) if connection_id.is_none() => {
            warn!(repo, error = %format!("{e:#}"), "studio-gears-catalog: no usable connection; reading the repository as a public one");
            repositories.public("github", repo, git_ref)
        }
        Err(e) => Err(e),
    }
}

/// Reads gear metadata from a repository, using a Studio GitHub connection for
/// auth. Constructed per sync from the source the caller chose on the Gears page.
pub struct RepoEnricher {
    repositories: Arc<dyn Repositories>,
    tenant: Uuid,
    connection_id: Option<Uuid>,
    repo: String,
    git_ref: String,
    mode: RepoMode,
    /// A local checkout of `repo` at `git_ref`, when the sync has one: every
    /// file is then read from disk, and the source-code fields -- which need
    /// every file -- are filled too.
    checkout: Option<std::path::PathBuf>,
    /// Whether this reader may ask the provider when it has no checkout.
    /// A project's repository is read on a request path only from the
    /// server's checkout ([`Self::offline`]); the catalogue's own background
    /// sync of a gear repository still may.
    provider_reads: bool,
}

impl RepoEnricher {
    /// Build from an explicit source selection (a connection + repo picked in
    /// the UI). `git_ref` empty falls back to `HEAD`.
    pub fn new(
        repositories: Arc<dyn Repositories>,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        repo: String,
        git_ref: String,
        mode: RepoMode,
    ) -> Option<Self> {
        let repo = repo.trim().trim_start_matches('/').to_string();
        if repo.is_empty() {
            return None;
        }
        let git_ref = normalize_ref(&git_ref);
        Some(Self {
            repositories,
            tenant,
            connection_id,
            repo,
            git_ref,
            mode,
            checkout: None,
            provider_reads: true,
        })
    }

    /// Read files from this checkout instead of the API. The tree listing
    /// comes from it too, so every number is one commit's.
    pub fn with_checkout(mut self, dir: std::path::PathBuf) -> Self {
        self.checkout = Some(dir);
        self
    }

    /// Never ask the provider: without a checkout every read fails with
    /// "not synced yet" instead. What a request reading a project's
    /// repository uses -- the sync is the only thing that fetches it.
    pub fn offline(mut self) -> Self {
        self.provider_reads = false;
        self
    }

    /// How many files of one kind a gear may cost. Over the API every file is
    /// a request, so a gear with a hundred documents is capped; on disk it is
    /// not.
    fn cap(&self, api: usize) -> usize {
        if self.checkout.is_some() {
            usize::MAX
        } else {
            api
        }
    }

    /// Read the repository and return one [`RepoGear`] per component. What counts
    /// as a component depends on the mode: a gear directory, described by a
    /// `gear.gdl` or a `gear.toml` (Gears), or a `packages/*/package.json`
    /// package (FrontX micro-frontends).
    pub async fn enrich(&self, reached: &Reached) -> Result<Vec<RepoGear>> {
        let src = self.open(reached).await?;
        let listing: Vec<String> = match &self.checkout {
            Some(dir) => {
                let dir = dir.clone();
                tokio::task::spawn_blocking(move || local_tree(&dir))
                    .await
                    .context("listing the checkout")?
            }
            None => {
                let tree = self.tree(src.as_ref()).await?;
                if tree.truncated {
                    warn!(
                        repo = %self.repo,
                        "studio-gears-catalog: repository tree was truncated — some counts may be low"
                    );
                }
                tree.files.into_iter().map(|e| e.path).collect()
            }
        };
        let paths: Vec<&str> = listing.iter().map(String::as_str).collect();
        let mut found = match self.mode {
            RepoMode::Gears => self.discover_gears(src.as_ref(), &paths).await,
            RepoMode::Frontx => self.discover_frontx(src.as_ref(), &paths).await,
            RepoMode::Kits => self.discover_kits(src.as_ref(), &paths).await,
        }?;
        // Whatever the mode, a repository's own services and kits are found
        // by their passports (ADR-0061): a `service.gdl` or `kit.gdl` is one
        // component wherever it sits. A kit both a manifest and a passport
        // describe is one kit, the passport's.
        let passports = self.discover_passports(src.as_ref(), &paths).await;
        found.retain(|c| {
            c.payload.is_none()
                || !passports
                    .iter()
                    .any(|p| p.crate_name == c.crate_name && p.kind == c.kind)
        });
        found.extend(passports);
        Ok(found)
    }

    /// Own services and kits, one per `service.gdl` or `kit.gdl` (ADR-0061).
    /// A passport that does not read is skipped with its reason in the log:
    /// one bad file must not cost the catalogue the rest.
    async fn discover_passports(
        &self,
        src: &dyn RepositoryAccess,
        paths: &[&str],
    ) -> Vec<RepoGear> {
        let mut out: Vec<RepoGear> = Vec::new();
        for path in passport_paths(paths) {
            let Some(body) = self.read_file(src, path).await else {
                warn!(repo = %self.repo, path, "studio-gears-catalog: a passport is listed but unreadable, skipped");
                continue;
            };
            let dir = parent_dir(path);
            match passport_component(&self.repo, &self.git_ref, path, &dir, &body, paths) {
                Ok(gear) => {
                    if !out
                        .iter()
                        .any(|g| g.crate_name == gear.crate_name && g.kind == gear.kind)
                    {
                        out.push(gear);
                    }
                }
                Err(e) => {
                    warn!(repo = %self.repo, path, error = %e, "studio-gears-catalog: a passport does not read, skipped");
                }
            }
        }
        if !out.is_empty() {
            info!(components = out.len(), repo = %self.repo, git_ref = %self.git_ref, "studio-gears-catalog: services and kits found by their passports");
        }
        out
    }

    /// Kits: one component per `.cf-studio-kit.toml`.
    ///
    /// A repository may hold one kit at its root or several in subdirectories,
    /// and both shapes appear in the wild, so the scan takes every manifest
    /// rather than assuming either. Unlike the FrontX scan there is no
    /// container case to skip: a kit manifest is never a workspace file that
    /// merely lists its members.
    ///
    /// The slug comes from the manifest when it names one and from the
    /// directory otherwise, because that is what a person reading the
    /// repository would call it. A manifest that cannot be read is skipped with
    /// a warning rather than failing the sync — one bad kit must not cost the
    /// catalogue the others.
    async fn discover_kits(
        &self,
        src: &dyn RepositoryAccess,
        paths: &[&str],
    ) -> Result<Vec<RepoGear>> {
        let manifests: Vec<&str> = paths
            .iter()
            .copied()
            .filter(|p| *p == KIT_MANIFEST || p.ends_with(&format!("/{KIT_MANIFEST}")))
            .collect();

        let mut out: Vec<RepoGear> = Vec::new();
        for path in manifests {
            let Some(body) = self.read_file(src, path).await else {
                warn!(
                    repo = %self.repo, path,
                    "studio-gears-catalog: kit manifest unreadable, skipped"
                );
                continue;
            };
            let dir = parent_dir(path);
            let fallback = if dir.is_empty() {
                self.repo.rsplit('/').next().unwrap_or(&self.repo)
            } else {
                dir.rsplit('/').next().unwrap_or(dir.as_str())
            };
            for kit in manifest_kits(&body, fallback) {
                let payload = json!({
                    "title": kit.name,
                    "name": kit.slug,
                    "slug": kit.slug,
                    "kind": "kit",
                    "description": kit.description,
                    "publisher": kit.publisher,
                    "version": kit.version,
                    "source": "github",
                    "repository": format!("https://github.com/{}", self.repo),
                    "git_ref": self.git_ref,
                    "manifest_path": path,
                });
                out.push(RepoGear {
                    crate_name: kit.slug,
                    description: kit.description,
                    source_repo: self.repo.clone(),
                    fields: Value::Null,
                    uml: Vec::new(),
                    kind: Some("kit".to_string()),
                    category: Some("kit".to_string()),
                    payload: Some(payload),
                    dir: (!dir.is_empty()).then(|| dir.clone()),
                    crates: Vec::new(),
                });
            }
        }

        info!(
            components = out.len(), repo = %self.repo, git_ref = %self.git_ref,
            "studio-gears-catalog: kits discovered"
        );
        Ok(out)
    }

    /// Gears: one component per gear directory, as [`gear_dirs`] finds them.
    async fn discover_gears(
        &self,
        src: &dyn RepositoryAccess,
        paths: &[&str],
    ) -> Result<Vec<RepoGear>> {
        let gear_dirs = gear_dirs(paths);
        let codeowners = self.read_codeowners(src).await;
        let wide = self.repo_wide(src).await;
        let mut out: Vec<RepoGear> = Vec::with_capacity(gear_dirs.len());
        // Each gear's own crate names, for the reverse walk below.
        let mut own: Vec<std::collections::BTreeSet<String>> = Vec::with_capacity(gear_dirs.len());
        for dir in &gear_dirs {
            let slug = dir.rsplit('/').next().unwrap_or(dir).to_string();
            // The crates this gear directory declares, read from their own
            // manifests. The component is keyed by the gear's REAL crate name,
            // because that is the key crates.io and the Gearbox engine both
            // use; `cf-gears-<directory>` was a guess, and it was wrong for
            // every gear whose crate is named otherwise (`gears/bss/ledger` is
            // `cf-gears-bss-ledger`, `gears/chat-engine` is `cf-chat-engine`),
            // which catalogued each of them twice under two names.
            let mut manifests: Vec<(String, String)> = Vec::new();
            for rel in gear_manifests(dir, &gear_dirs, paths)
                .into_iter()
                .take(self.cap(MAX_GEAR_MANIFESTS))
            {
                if let Some(body) = self.read_file(src, &format!("{dir}/{rel}")).await {
                    manifests.push((rel, body));
                }
            }
            let named: Vec<(String, String)> = manifests
                .iter()
                .filter_map(|(rel, body)| cargo_package_name(body).map(|n| (rel.clone(), n)))
                .collect();
            let crate_name =
                primary_crate(&slug, &named).unwrap_or_else(|| format!("cf-gears-{slug}"));
            let mut crates: Vec<String> = vec![crate_name.clone()];
            for (_, name) in &named {
                if !crates.contains(name) {
                    crates.push(name.clone());
                }
            }
            let (fields, uml) = self
                .gear_fields(
                    src,
                    dir,
                    &slug,
                    &crate_name,
                    &manifests,
                    paths,
                    codeowners.as_deref(),
                    &wide,
                )
                .await;
            own.push(
                named
                    .iter()
                    .map(|(_, n)| n.strip_suffix("-sdk").unwrap_or(n).to_string())
                    .chain(std::iter::once(crate_name.clone()))
                    .collect(),
            );
            let description = brief_of(&fields, "description");
            let category = brief_of(&fields, "category");
            // A gear that declares `is_plugin = true` IS a plugin, whatever it
            // is called. The service otherwise reads the crate name for
            // `-plugin`, which agrees with every declaration in `gears-rust`
            // today -- so this decides nothing yet and is here because a name
            // is a convention and a declaration is not. `None` keeps the name
            // fallback for a manifest that says nothing, rather than asserting
            // `gear` on its behalf.
            let kind = match brief_of(&fields, "is_plugin").as_deref() {
                Some("yes") => Some("plugin".to_string()),
                _ => None,
            };
            let mut fields = fields;
            let docs = docs_of(dir, &[], paths);
            if !docs.is_empty()
                && let Some(o) = fields.as_object_mut()
            {
                o.insert("docs".into(), json!(docs));
            }
            out.push(RepoGear {
                crate_name,
                description,
                source_repo: self.repo.clone(),
                fields,
                uml,
                kind,
                category,
                payload: None,
                dir: Some(dir.clone()),
                crates: if named.is_empty() { Vec::new() } else { crates },
            });
        }
        attach_consumers(&mut out, &own);
        // A plugin compiled into its host's crate is not a component, but it
        // is still an implementation of the host's point.
        let mut in_crate: Vec<String> = Vec::new();
        for p in in_crate_plugin_gdls(paths) {
            if let Some(spec) = self
                .read_file(src, p)
                .await
                .and_then(|b| parse_gear_gdl(&b).implements)
            {
                in_crate.push(spec);
            }
        }
        attach_plugins(&mut out, &in_crate);
        info!(gears = out.len(), "studio-gears-catalog: gears discovered");
        Ok(out)
    }

    /// What the repository says once for every gear in it: its release tags
    /// and the version and licence its workspace hands down.
    ///
    /// Tags are listed rather than searched: gears-rust carries over two
    /// thousand of them, which is two dozen pages read once, against a search
    /// per gear that GitHub rate-limits to thirty a minute.
    async fn repo_wide(&self, src: &dyn RepositoryAccess) -> RepoWide {
        const MAX_PAGES: usize = 40;
        let mut tags: Vec<String> = Vec::new();
        // The checkout holds the tags it was cloned with: no request at all.
        let local_tags = match self.checkout.clone() {
            Some(dir) => {
                tokio::task::spawn_blocking(move || studio_kit_ports::git_checkout::tags(&dir))
                    .await
                    .ok()
                    .flatten()
            }
            None => None,
        };
        let pages = if local_tags.is_some() { 0 } else { MAX_PAGES };
        tags.extend(local_tags.unwrap_or_default());
        for page in 1..=pages {
            let Ok(batch) = src.tags(page as u32, 100).await else {
                break;
            };
            let n = batch.len();
            tags.extend(batch);
            if n < 100 {
                break;
            }
        }
        let root = self.read_file(src, "Cargo.toml").await.unwrap_or_default();
        let changelog = self
            .read_file(src, "CHANGELOG.md")
            .await
            .map(|b| repo_facts::changelog_releases(&b))
            .unwrap_or_default();
        RepoWide {
            tags: repo_facts::tag_index(tags.iter().map(String::as_str)),
            version: repo_facts::workspace_package(&root, "version"),
            license: repo_facts::workspace_package(&root, "license"),
            changelog,
        }
    }

    /// FrontX: one component per package in the monorepo.
    ///
    /// The layout is not `packages/*` alone — on `develop` the repository also
    /// carries its scaffolding templates at the root (`template-shell`,
    /// `template-mfe`, consumed as `github:constructorfabric/gears-frontx//template-shell@develop`),
    /// and grouping directories come and go. So rather than hard-coding a
    /// directory, this walks every `package.json` in the tree and keeps the
    /// OUTERMOST ones:
    ///
    ///   * the repository root manifest is the workspace container, never a
    ///     component;
    ///   * a manifest declaring npm `workspaces` is likewise a container — it
    ///     is skipped and its children stay eligible;
    ///   * anything else is a component, and manifests nested inside it are
    ///     skipped.
    ///
    /// That last rule does not, on its own, exclude a template's generated
    /// body: both root templates declare their `src-app/**` packages as npm
    /// workspaces, which makes those bodies siblings of the container rather
    /// than nested under a component. `src-app` is in [`SKIP_SEGMENTS`] for
    /// exactly that reason — except its `mfe_packages/*`, the micro-frontends
    /// themselves; see the note there.
    async fn discover_frontx(
        &self,
        src: &dyn RepositoryAccess,
        paths: &[&str],
    ) -> Result<Vec<RepoGear>> {
        // Every manifest in the tree, shallowest first, so a container is
        // always seen before the packages it contains.
        let manifests = frontx_manifest_paths(paths);

        // Component directories claimed so far — a manifest under one of these
        // belongs to that component, not to a new one.
        let mut claimed: Vec<String> = Vec::new();
        let mut out: Vec<RepoGear> = Vec::new();
        let mut containers = 0usize;
        let mut templates = 0usize;

        for p in manifests {
            let dir = parent_dir(p);
            // Nested inside a component we already took — part of it, not a
            // component of its own.
            if claimed.iter().any(|c| {
                dir.strip_prefix(c.as_str())
                    .is_some_and(|r| r.starts_with('/'))
            }) {
                continue;
            }
            let body = self.read_file(src, p).await;
            // An unreadable manifest tells us nothing — treat it as a
            // container so its children still get their chance.
            let Some(body) = body else {
                containers += 1;
                continue;
            };
            if dir.is_empty() || is_workspace_container(&body) {
                containers += 1;
                // A workspace container that describes itself as a shell
                // (`shell(...)` in its frontx.gdl) is a shell all the same:
                // catalogued under where it is, since a fork of a FrontX
                // template keeps the template's npm name (Studio's portal is
                // `@gears-frontx/frontx-template-shell`), and two shells under
                // one name would overwrite each other. Not claimed: its
                // micro-frontends and libraries stay components of their own.
                if !dir.is_empty() && paths.contains(&format!("{dir}/{FRONTX_GDL}").as_str()) {
                    let described = self.read_file(src, &format!("{dir}/{FRONTX_GDL}")).await;
                    if described.as_deref().is_some_and(|b| {
                        matches!(frontx_gdl::read(b), Ok(FrontxDescription::Shell(_)))
                    }) {
                        let mut shell = self.frontx_component(src, &dir, &body, paths).await;
                        shell.crate_name = shell_key(&self.repo, &dir);
                        out.push(shell);
                    }
                }
                continue;
            }
            // A template's manifest is not a package: `template-mfe` ships a
            // `package.json` named `@gears-frontx/{{mfeName}}-mfe`, filled in
            // when somebody scaffolds from it. Catalogued as-is it became a
            // component literally called `{{mfeName}}`. Skipped without being
            // claimed, so a real package nested under it still counts.
            if is_template_manifest(&body) {
                templates += 1;
                continue;
            }
            claimed.push(dir.clone());
            out.push(self.frontx_component(src, &dir, &body, paths).await);
        }

        info!(
            components = out.len(),
            containers, templates, repo = %self.repo, git_ref = %self.git_ref,
            "studio-gears-catalog: frontx components discovered"
        );
        Ok(out)
    }

    /// Build one FrontX component from its directory and its package.json.
    async fn frontx_component(
        &self,
        src: &dyn RepositoryAccess,
        dir: &str,
        pkg: &str,
        paths: &[&str],
    ) -> RepoGear {
        let prefix = format!("{dir}/");
        let rel: Vec<&str> = paths
            .iter()
            .filter_map(|q| q.strip_prefix(&prefix))
            .filter(|q| !q.is_empty() && !skip_path(q))
            .collect();
        let repo_url = format!(
            "https://github.com/{}/tree/{}/{dir}",
            self.repo, self.git_ref
        );

        let mut f = serde_json::Map::new();
        f.insert("path".into(), text(dir, Some(&repo_url), None));

        let (name, desc, version, category) = parse_package_json(pkg);
        // The package's own name is the catalogue key (`@gears-frontx/ui-kit`);
        // an unnamed package falls back to its directory.
        let comp = name.unwrap_or_else(|| dir.rsplit('/').next().unwrap_or(dir).to_string());

        if let Some(v) = &version {
            f.insert("version".into(), text(v, None, None));
        }
        if let Some(d) = &desc {
            f.insert("description".into(), text(d, None, None));
        }
        if let Some(c) = &category {
            f.insert("category".into(), text(c, None, None));
        }
        // The package's own description, when it has one: what it says
        // replaces the guesses below (`apply_frontx_description`).
        let described: Option<Result<FrontxDescription, String>> = if rel.contains(&FRONTX_GDL) {
            Some(
                match self.read_file(src, &format!("{dir}/{FRONTX_GDL}")).await {
                    Some(body) => frontx_gdl::read(&body),
                    None => Err(format!("{FRONTX_GDL} is listed but could not be read")),
                },
            )
        } else {
            None
        };
        let declared = described.as_ref().and_then(|d| d.as_ref().ok());
        let dep_keys = package_json_dep_keys(pkg);
        if !dep_keys.is_empty() {
            f.insert("deps".into(), metric(dep_keys.len(), None));
            f.insert(
                "deps_names".into(),
                Value::Array(dep_keys.into_iter().map(Value::String).collect()),
            );
        }
        // The versions it asks for: the frontend constructor holds a
        // micro-frontend's FrontX pins against what the shell carries.
        let wants = package_json_dep_versions(pkg);
        if !wants.is_empty() {
            f.insert("deps_versions".into(), Value::Object(wants));
        }
        // A shell is a workspace that carries FrontX packages of its own
        // (`template-shell/packages/framework`, …): their versions are what a
        // micro-frontend mounted in it gets, whatever it pinned.
        let carried: Vec<&str> = rel
            .iter()
            .copied()
            .filter(|q| is_carried_package(q))
            .collect();
        let declared_shell = matches!(declared, Some(FrontxDescription::Shell(_)));
        if !carried.is_empty() || declared_shell {
            let mut carries = serde_json::Map::new();
            for q in carried {
                if let Some(body) = self.read_file(src, &format!("{dir}/{q}")).await
                    && let (Some(n), _, Some(v), _) = parse_package_json(&body)
                {
                    carries.insert(n, Value::String(v));
                }
            }
            if !carries.is_empty() {
                f.insert("carries".into(), Value::Object(carries));
            }
            // What the shell does for a running product beyond mounting
            // screens: sign its users in, and read where the product is at
            // start (`/env.js`) rather than at build.
            f.insert("shell_signin".into(), Value::Bool(shell_signs_in(&rel)));
            f.insert(
                "shell_runtime_env".into(),
                Value::Bool(rel.contains(&"public/env.js")),
            );
        }
        let tests = rel
            .iter()
            .filter(|q| {
                q.ends_with(".test.ts")
                    || q.ends_with(".test.tsx")
                    || q.ends_with(".spec.ts")
                    || q.ends_with(".spec.tsx")
            })
            .count();
        f.insert("unitmods".into(), metric(tests, None));
        f.insert(
            "e2e".into(),
            boolean(
                rel.iter().any(|q| {
                    q.contains("e2e") || q.contains("cypress") || q.contains("playwright")
                }),
            ),
        );
        f.insert(
            "openapi".into(),
            boolean(rel.iter().any(|q| q.to_lowercase().contains("openapi"))),
        );
        // Two more schema fields a package.json monorepo can actually answer:
        // the declared licence, and whether the package documents itself.
        if let Some(lic) = package_json_str(pkg, "license") {
            f.insert("licence".into(), text(&lic, None, None));
        }
        // What the package IS, for the kind taxonomy (`taxonomy::classify`):
        // a `bin` makes it a tool, module federation a micro-frontend.
        let facts = package_json_facts(pkg, &rel);
        f.insert("npm_bin".into(), boolean(facts.bin));
        f.insert("npm_mfe".into(), boolean(facts.mfe));
        f.insert("npm_private".into(), boolean(facts.private));
        f.insert(
            "guideline".into(),
            boolean(rel.iter().any(|q| {
                q.starts_with("guidelines/")
                    || q.starts_with("docs/")
                    || q.eq_ignore_ascii_case("README.md")
            })),
        );
        if let Some(date) = self.last_change(src, dir).await {
            let day = date.get(0..10).unwrap_or(&date).to_string();
            let mut v = text(&day, None, None);
            if let Some(o) = v.as_object_mut() {
                o.insert("u".into(), Value::String(day.clone()));
            }
            f.insert("lastchange".into(), v);
        }

        // A micro-frontend says where it shows in the shell (`mfe.json`
        // extensions) and its API services name the gears it calls. Both feed
        // the frontend constructor (ADR-0050): which screens a package brings,
        // and whether the product has the gears they need.
        // A library is read for its calls too: a micro-frontend that reaches
        // the backend through a shared package (`@constructor-studio/mfe-shared`)
        // calls what that package calls, and the constructor adds them up
        // through `deps_names`.
        if facts.mfe
            && rel.contains(&"mfe.json")
            && let Some(body) = self.read_file(src, &format!("{dir}/mfe.json")).await
        {
            let extensions = mfe_extensions(&body);
            if !extensions.is_empty() {
                f.insert("mfe_extensions".into(), Value::Array(extensions));
            }
        }
        // A micro-frontend that declares what it requires is not searched for
        // `/cf/<gear>` spellings: the declaration replaces them.
        let declared_mfe = matches!(declared, Some(FrontxDescription::Mfe(_)));
        let mut called = BTreeSet::new();
        for q in rel
            .iter()
            .filter(|q| !declared_mfe && is_api_source(q))
            .take(MAX_API_SOURCES)
        {
            if let Some(body) = self.read_file(src, &format!("{dir}/{q}")).await {
                called.extend(gears_called(&body));
            }
        }
        if !called.is_empty() {
            f.insert(
                "mfe_calls".into(),
                Value::Array(called.into_iter().map(Value::String).collect()),
            );
        }
        apply_frontx_description(&mut f, described.as_ref(), rel.contains(&"mfe.json"), pkg);
        let docs = docs_of(
            dir,
            declared
                .map(|d| d.identity().docs.as_slice())
                .unwrap_or(&[]),
            paths,
        );
        if !docs.is_empty() {
            f.insert("docs".into(), json!(docs));
        }

        RepoGear {
            crate_name: comp,
            description: desc,
            source_repo: self.repo.clone(),
            fields: Value::Object(f),
            uml: Vec::new(),
            kind: Some("frontx".to_string()),
            category,
            payload: None,
            dir: Some(dir.to_string()),
            crates: Vec::new(),
        }
    }

    /// The repository through the chosen GitHub connection -- the token stays
    /// in credstore; the connection's driver speaks to the provider.
    async fn open(&self, reached: &Reached) -> Result<Arc<dyn RepositoryAccess>> {
        if !self.provider_reads && self.checkout.is_none() {
            anyhow::bail!(
                "{} has not been synced to the server yet: Re-sync the project to clone it",
                self.repo
            );
        }
        open_or_public(
            self.repositories.as_ref(),
            reached,
            self.tenant,
            self.connection_id,
            &self.repo,
            Some(&self.git_ref),
        )
        .await
    }

    /// Every blob and tree path at the ref, and whether GitHub cut it short.
    ///
    /// With a checkout, `git ls-tree` of it: the server's own clone answers,
    /// never the provider, and the blob shas key the caches as the API's did.
    async fn tree(&self, src: &dyn RepositoryAccess) -> Result<RemoteFileList> {
        if let Some(dir) = &self.checkout {
            let dir = dir.clone();
            let listed =
                tokio::task::spawn_blocking(move || studio_kit_ports::git_checkout::ls_tree(&dir))
                    .await
                    .context("listing the checkout")?;
            if let Some(files) = listed {
                return Ok(RemoteFileList {
                    files: files
                        .into_iter()
                        .map(|(path, sha, size)| studio_kit_ports::git_host::RemoteFile {
                            path,
                            sha,
                            is_dir: false,
                            size,
                        })
                        .collect(),
                    truncated: false,
                });
            }
        }
        src.tree()
            .await
            .map_err(|e| anyhow!("git tree {}: {e:#}", self.repo))
    }

    /// The crate names every `Cargo.toml` in the repository depends on at run
    /// time: `[dependencies]`, `[workspace.dependencies]` and target-specific
    /// dependency tables, a `package = "..."` rename resolved to the real name.
    /// Dev- and build-dependencies are left out -- a test harness is not what
    /// the product is made of. Vendored and built trees are skipped.
    pub async fn cargo_dependencies(
        &self,
        reached: &Reached,
    ) -> Result<std::collections::BTreeSet<String>> {
        use futures_util::{StreamExt, stream};
        const MAX_MANIFESTS: usize = 300;
        // Manifests read at once: enough to hide the round trip, few enough
        // not to look like a burst to the provider's abuse limits.
        const PARALLEL_READS: usize = 8;
        let src = self.open(reached).await?;
        let tree = self.tree(src.as_ref()).await?;
        let manifests: Vec<(String, String)> = tree
            .files
            .iter()
            .filter(|e| !e.is_dir)
            .filter(|e| e.path == "Cargo.toml" || e.path.ends_with("/Cargo.toml"))
            .filter(|e| {
                !e.path.split('/').any(|seg| {
                    matches!(
                        seg,
                        "target" | "node_modules" | "vendor" | ".git" | "fixtures"
                    )
                })
            })
            .take(MAX_MANIFESTS)
            .map(|e| (e.path.clone(), e.sha.clone()))
            .collect();
        // The tree listing is paid for anyway, and the manifests' blob shas
        // in it say whether any of them changed since the last read. A
        // checkout is read from disk and costs no requests, so it is read as
        // it is rather than trusted to match the API's tree.
        let key = self.cache_key();
        let print = cargo_fingerprint(&manifests);
        if self.checkout.is_none()
            && let Some(found) = CARGO_DEPS.get(&key, &print)
        {
            return Ok(found.as_ref().clone());
        }
        // The reads are made in a loop, not in a closure over the manifests:
        // a closure borrowing each one is not general enough for the `Send`
        // the catalogue's tasks ask of this future. They start only when
        // polled, so no more than PARALLEL_READS are in flight.
        let mut reads = Vec::with_capacity(manifests.len());
        for (path, _) in &manifests {
            reads.push(self.read_file(src.as_ref(), path));
        }
        let mut bodies = stream::iter(reads).buffer_unordered(PARALLEL_READS);
        let mut out = std::collections::BTreeSet::new();
        while let Some(body) = bodies.next().await {
            if let Some(body) = body {
                out.extend(cargo_dependency_names(&body));
            }
        }
        if self.checkout.is_none() {
            CARGO_DEPS.put(key, print, Arc::new(out.clone()));
        }
        Ok(out)
    }

    /// Every file at the ref with its size when the host reports it: one
    /// tree listing. What publishing bounds a gear's directory by.
    pub async fn file_listing(&self, reached: &Reached) -> Result<Vec<(String, Option<i64>)>> {
        let src = self.open(reached).await?;
        let tree = self.tree(src.as_ref()).await?;
        if tree.truncated {
            anyhow::bail!(
                "the repository {} is too large to list in one read",
                self.repo
            );
        }
        Ok(tree
            .files
            .into_iter()
            .filter(|e| !e.is_dir)
            .map(|e| (e.path, e.size))
            .collect())
    }

    /// The text of each of `paths` at the ref, through one opened
    /// repository; `None` for a file that is gone or not text.
    pub async fn read_texts(
        &self,
        reached: &Reached,
        paths: &[String],
    ) -> Result<Vec<(String, Option<String>)>> {
        let src = self.open(reached).await?;
        let mut out = Vec::with_capacity(paths.len());
        for path in paths {
            out.push((path.clone(), self.read_file(src.as_ref(), path).await));
        }
        Ok(out)
    }

    /// The gears this repository declares itself: by a `gear.toml` or
    /// `gear.gdl` directory, and by `#[toolkit::gear(name = …)]` in Rust
    /// source (`project_gears` holds the rules and the bounds). Read again
    /// only when one of the files it was read from changed: the tree listing
    /// is the one request a repeated call costs.
    pub async fn project_gears(
        &self,
        reached: &Reached,
        cache: &project_gears::Cache,
    ) -> Result<Arc<Vec<project_gears::LocalGear>>> {
        match self
            .project_gears_unless(reached, cache, None, false)
            .await?
        {
            ProjectGearsRead::Read { gears, .. } => Ok(gears),
            // Asked with no fingerprint to compare with, so never answered.
            ProjectGearsRead::Unchanged => Ok(Arc::new(Vec::new())),
        }
    }

    /// What this reader reads, by address: the repository and the ref, as one
    /// key (issue 11). Not the connection: re-pointing a source to another
    /// connection is the same repository, and keying a registry read on the
    /// connection made such a move drop every component found there.
    pub fn repo_key(&self) -> String {
        address_key(&self.repo, &self.git_ref)
    }

    /// [`Self::repo_key`] scoped to the tenant that reads it, for the
    /// in-memory caches: no tenant is answered from another's read.
    fn cache_key(&self) -> String {
        format!("{}/{}", self.tenant, self.repo_key())
    }

    /// The ref this reader reads.
    pub fn git_ref(&self) -> &str {
        &self.git_ref
    }

    /// The newest commit on the ref, best effort: one request, and `None`
    /// when the host does not say.
    pub async fn head_commit(&self, reached: &Reached) -> Option<String> {
        if let Some(dir) = self.checkout.clone() {
            return tokio::task::spawn_blocking(move || {
                studio_kit_ports::git_checkout::head_commit(&dir)
            })
            .await
            .ok()
            .flatten();
        }
        let src = self.open(reached).await.ok()?;
        src.history("", 1)
            .await
            .ok()?
            .into_iter()
            .next()
            .map(|c| c.sha)
    }

    /// [`Self::project_gears`], unless the files it reads still have the
    /// fingerprint `known`: then only the tree listing is paid for, and the
    /// answer is [`ProjectGearsRead::Unchanged`]. What the registry walk asks,
    /// with the fingerprint it stored the last time.
    ///
    /// With `with_candidates`, also what looks like a gear and is not
    /// declared one (`candidates::detect`): from the tree listing and the
    /// files already read, plus at most `candidates::MAX_MANIFEST_READS`
    /// `Cargo.toml` files.
    pub async fn project_gears_unless(
        &self,
        reached: &Reached,
        cache: &project_gears::Cache,
        known: Option<&str>,
        with_candidates: bool,
    ) -> Result<ProjectGearsRead> {
        use project_gears::{LocalGear, MAX_FILE_BYTES, MAX_PROJECT_GEARS};

        let src = self.open(reached).await?;
        let tree = self.tree(src.as_ref()).await?;
        if tree.truncated {
            warn!(repo = %self.repo, "studio-components-catalog: repository tree truncated — some of the project's gears may be missing");
        }
        let files: Vec<(String, String)> = tree
            .files
            .into_iter()
            .filter(|e| !e.is_dir && e.size.is_none_or(|s| s <= MAX_FILE_BYTES))
            .map(|e| (e.path, e.sha))
            .collect();
        let print = project_gears::fingerprint(&files);
        if project_gears::unchanged(known, &print) {
            return Ok(ProjectGearsRead::Unchanged);
        }
        let key = self.cache_key();
        if let Some((gears, candidates)) = cache.get_found(&key, &print, with_candidates) {
            return Ok(ProjectGearsRead::Read {
                fingerprint: print,
                gears,
                candidates,
            });
        }
        let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        let has = |p: &str| paths.contains(&p);
        let joined = |dir: &str, rel: &str| {
            if dir.is_empty() {
                rel.to_string()
            } else {
                format!("{dir}/{rel}")
            }
        };

        // Every file the rules below read whatever the others say, read
        // together, a few at a time: the gear directories' manifests and the
        // Rust files that may declare a gear. One at a time, through the
        // provider's API, this was 15.7 s of a `/plan` on Dev.
        let dirs: Vec<String> = gear_dirs(&paths)
            .into_iter()
            .take(MAX_PROJECT_GEARS)
            .collect();
        let slug_of = |dir: &str| {
            dir.rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| self.repo.rsplit('/').next().unwrap_or(&self.repo))
                .to_string()
        };
        let mut first: Vec<String> = Vec::new();
        for dir in &dirs {
            let slug = slug_of(dir);
            for rel in [
                "gear.toml".to_string(),
                "gear.gdl".to_string(),
                format!("{slug}/gear.gdl"),
                "Cargo.toml".to_string(),
                format!("{slug}/Cargo.toml"),
            ] {
                let path = joined(dir, &rel);
                if has(&path) {
                    first.push(path);
                }
            }
        }
        let rust_files = project_gears::rust_candidates(&paths);
        first.extend(rust_files.iter().map(|p| (*p).to_string()));
        let mut read = self.read_many(src.as_ref(), first).await;

        // Described by a manifest: the catalogue's own rule for a gear directory.
        let mut gears: Vec<LocalGear> = Vec::new();
        let mut crate_dirs = std::collections::HashSet::new();
        for dir in dirs {
            let slug = slug_of(&dir);
            let toml_path = joined(&dir, "gear.toml");
            let gdl_path = [
                joined(&dir, "gear.gdl"),
                joined(&dir, &format!("{slug}/gear.gdl")),
            ]
            .into_iter()
            .find(|p| has(p));
            let toml = if has(&toml_path) {
                text_of(&read, &toml_path).map(|b| parse_gear_toml(&b))
            } else {
                None
            };
            let gdl = match &gdl_path {
                Some(p) => text_of(&read, p).map(|b| parse_gear_gdl(&b)),
                None => None,
            };
            let declared = match (gdl, toml) {
                (Some(g), Some(t)) => g.or(t),
                (Some(one), None) | (None, Some(one)) => one,
                (None, None) => DeclaredGear::empty(),
            };
            let mut named: Vec<(String, String)> = Vec::new();
            for rel in ["Cargo.toml".to_string(), format!("{slug}/Cargo.toml")] {
                let path = joined(&dir, &rel);
                if has(&path)
                    && let Some(name) = text_of(&read, &path).and_then(|b| cargo_package_name(&b))
                {
                    named.push((rel, name));
                }
            }
            let prefix = joined(&dir, "");
            let plugin = declared.is_plugin == Some(true);
            let crate_name = primary_crate(&slug, &named);
            if crate_name.is_some() {
                crate_dirs.insert(dir.clone());
            }
            gears.push(LocalGear {
                name: crate_name.unwrap_or(slug),
                kind: if plugin { "plugin" } else { "gear" }.to_string(),
                description: declared.description,
                category: declared.category,
                declared_in: gdl_path.unwrap_or(toml_path),
                path: dir,
                repo: self.repo.clone(),
                capabilities: declared.capabilities.unwrap_or_default(),
                runtime: Vec::new(),
                built: paths
                    .iter()
                    .any(|p| p.starts_with(&prefix) && p.ends_with(".rs")),
                doc: None,
            });
        }

        // Declared in code, by the toolkit's attribute.
        let mut bodies: std::collections::HashMap<&str, Option<String>> =
            std::collections::HashMap::new();
        let mut declaring = Vec::new();
        for file in rust_files {
            let body = read.remove(file).flatten();
            let found = body
                .as_deref()
                .map(project_gears::code_declarations)
                .unwrap_or_default();
            bodies.insert(file, body);
            if !found.is_empty() {
                declaring.push((file, found));
            }
        }
        // The module docs of the files that declare one, those not read yet
        // read together.
        let docs: Vec<String> = declaring
            .iter()
            .map(|(file, _)| project_gears::doc_file(file, &paths))
            .filter(|doc| !bodies.contains_key(doc))
            .map(str::to_string)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut doc_bodies = self.read_many(src.as_ref(), docs).await;
        for doc in declaring
            .iter()
            .map(|(file, _)| project_gears::doc_file(file, &paths))
        {
            if !bodies.contains_key(doc) {
                bodies.insert(doc, doc_bodies.remove(doc).flatten());
            }
        }
        for (file, found) in declaring {
            let doc_file = project_gears::doc_file(file, &paths);
            let description = bodies
                .get(doc_file)
                .and_then(|b| b.as_deref())
                .and_then(project_gears::module_doc);
            let home = project_gears::rust_home(file);
            for gear in found {
                project_gears::absorb(
                    &mut gears,
                    LocalGear {
                        kind: if gear.name.ends_with("-plugin") {
                            "plugin"
                        } else {
                            "gear"
                        }
                        .to_string(),
                        name: gear.name,
                        description: description.clone(),
                        category: None,
                        path: home.clone(),
                        declared_in: file.to_string(),
                        repo: self.repo.clone(),
                        capabilities: Vec::new(),
                        runtime: gear.runtime,
                        built: true,
                        doc: None,
                    },
                    &crate_dirs,
                );
            }
        }
        gears.truncate(MAX_PROJECT_GEARS);

        // Each gear's README, as a document the matching may quote, read
        // together.
        let readmes: Vec<String> = gears
            .iter()
            .filter_map(|g| project_gears::readme(&g.path, &paths))
            .map(str::to_string)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let readmes = self.read_many(src.as_ref(), readmes).await;
        for gear in &mut gears {
            let Some(path) = project_gears::readme(&gear.path, &paths) else {
                continue;
            };
            if let Some(body) = text_of(&readmes, path) {
                let text = doc_excerpt(&body, DOC_EXCERPT_CHARS);
                if !text.is_empty() {
                    gear.doc = Some((path.to_string(), text));
                }
            }
        }
        // What looks like a gear and is not declared one: from the tree, the
        // Rust files read above, and the manifests (bounded).
        let candidates = if with_candidates {
            let mut texts: std::collections::HashMap<String, String> = bodies
                .into_iter()
                .filter_map(|(path, body)| body.map(|b| (path.to_string(), b)))
                .collect();
            let manifests: Vec<String> = super::candidates::manifests_to_read(&paths)
                .into_iter()
                .filter(|m| !texts.contains_key(*m))
                .map(str::to_string)
                .collect();
            for (manifest, body) in self.read_many(src.as_ref(), manifests).await {
                if let Some(body) = body {
                    texts.insert(manifest, body);
                }
            }
            Some(Arc::new(super::candidates::detect(&files, &texts, &gears)))
        } else {
            None
        };
        info!(
            repo = %self.repo, gears = gears.len(),
            candidates = candidates.as_ref().map_or(0, |c| c.len()),
            "studio-components-catalog: project gears discovered"
        );
        let gears = Arc::new(gears);
        cache.put_found(key, print.clone(), Arc::clone(&gears), candidates.clone());
        Ok(ProjectGearsRead::Read {
            fingerprint: print,
            gears,
            candidates: candidates.unwrap_or_default(),
        })
    }

    /// The text of each of `paths`, [`PLAN_READS`] at a time; `None` for
    /// one that is absent. The reads are built in a loop, not a closure over
    /// the paths: a closure borrowing each one is not general enough for the
    /// `Send` the callers' tasks ask of this future.
    async fn read_many(
        &self,
        src: &dyn RepositoryAccess,
        paths: Vec<String>,
    ) -> std::collections::HashMap<String, Option<String>> {
        use futures_util::{StreamExt, stream};
        let mut reads = Vec::with_capacity(paths.len());
        for path in paths {
            reads.push(async move {
                let body = self.read_file(src, &path).await;
                (path, body)
            });
        }
        stream::iter(reads)
            .buffer_unordered(PLAN_READS)
            .collect()
            .await
    }

    /// Fetch one text file's raw content, or `None` when it is absent.
    async fn read_file(&self, src: &dyn RepositoryAccess, path: &str) -> Option<String> {
        if let Some(dir) = &self.checkout {
            return tokio::fs::read_to_string(dir.join(path)).await.ok();
        }
        src.read_file(path).await.ok().flatten().map(|f| f.text)
    }

    async fn read_codeowners(&self, src: &dyn RepositoryAccess) -> Option<String> {
        for path in [".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"] {
            if let Some(text) = self.read_file(src, path).await {
                return Some(text);
            }
        }
        None
    }

    /// The checkout's own history of `dir`, newest first: `git log`, never
    /// the provider. Empty without a checkout or when git cannot read it.
    async fn local_history(
        &self,
        dir: &str,
        max: usize,
    ) -> Vec<studio_kit_ports::git_host::RemoteCommit> {
        let Some(checkout) = self.checkout.clone() else {
            return Vec::new();
        };
        let dir = dir.to_owned();
        tokio::task::spawn_blocking(move || {
            studio_kit_ports::git_checkout::history_at(&checkout, "HEAD", Some(dir.as_str()), max)
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
    }

    /// The last commit ISO date that touched a directory.
    async fn last_change(&self, src: &dyn RepositoryAccess, dir: &str) -> Option<String> {
        if self.checkout.is_some() {
            return self
                .local_history(dir, 1)
                .await
                .into_iter()
                .next()
                .and_then(|c| c.committed_at);
        }
        src.history(dir, 1)
            .await
            .ok()?
            .into_iter()
            .next()
            .and_then(|c| c.committed_at)
    }

    /// A directory's recent history: the last change, and up to a hundred
    /// commits' authors and messages -- enough to name who works on it and
    /// how much of it is signed off, in the one call the last-change date
    /// already cost.
    async fn history(
        &self,
        src: &dyn RepositoryAccess,
        dir: &str,
    ) -> (Option<String>, Vec<CommitFacts>) {
        let commits = if self.checkout.is_some() {
            self.local_history(dir, 100).await
        } else {
            let Ok(commits) = src.history(dir, 100).await else {
                return (None, Vec::new());
            };
            commits
        };
        let last = commits.first().and_then(|c| c.committed_at.clone());
        let facts = commits
            .into_iter()
            .map(|c| CommitFacts {
                author: c.author.or(c.author_name).unwrap_or_default(),
                message: c.message.unwrap_or_default(),
            })
            .collect();
        (last, facts)
    }

    // ── field extraction ─────────────────────────────────────────────────────

    #[allow(clippy::too_many_arguments)]
    async fn gear_fields(
        &self,
        src: &dyn RepositoryAccess,
        dir: &str,
        slug: &str,
        self_crate: &str,
        manifests: &[(String, String)],
        paths: &[&str],
        codeowners: Option<&str>,
        wide: &RepoWide,
    ) -> (Value, Vec<Value>) {
        let mut uml: Vec<Value> = Vec::new();
        let prefix = format!("{dir}/");
        // paths under this Gear directory, relative to it
        let rel: Vec<&str> = paths
            .iter()
            .filter_map(|p| p.strip_prefix(&prefix))
            .filter(|p| !p.is_empty())
            .collect();

        let repo_url = format!(
            "https://github.com/{}/tree/{}/{dir}",
            self.repo, self.git_ref
        );
        let mut f = serde_json::Map::new();

        f.insert("path".into(), text(dir, Some(&repo_url), None));

        // runtime form: a service has migrations or an integration tests dir
        let has_migrations = rel.iter().any(|p| p.contains("migrations/"));
        let has_tests_dir = rel
            .iter()
            .any(|p| p.starts_with("tests/") || p.contains("/tests/"));
        let runtime = if has_migrations || has_tests_dir {
            "service"
        } else {
            "library"
        };
        f.insert("runtime".into(), text(runtime, None, None));

        // counts from the tree
        let adr = rel
            .iter()
            .filter(|p| {
                p.starts_with("docs/ADR/") && p.ends_with(".md") && !p.ends_with("README.md")
            })
            .count();
        f.insert(
            "adr".into(),
            metric(adr, Some(&format!("{repo_url}/docs/ADR"))),
        );

        let features = rel
            .iter()
            .filter(|p| p.starts_with("docs/features/") && p.ends_with(".md"))
            .count();
        f.insert("features".into(), metric(features, None));

        let migrations = rel
            .iter()
            .filter(|p| p.contains("migrations/") && p.ends_with(".rs"))
            .count();
        f.insert("migrations".into(), metric(migrations, None));

        let unitmods = rel.iter().filter(|p| p.ends_with("_tests.rs")).count();
        f.insert("unitmods".into(), metric(unitmods, None));

        let integfiles = rel
            .iter()
            .filter(|p| (p.starts_with("tests/") || p.contains("/tests/")) && p.ends_with(".rs"))
            .count();
        f.insert("integfiles".into(), metric(integfiles, None));

        let crates = rel.iter().filter(|p| p.ends_with("Cargo.toml")).count();
        f.insert("crates".into(), metric(crates, None));

        // cheap presence proxies from the tree, to fill more of the page
        let has_sdk = rel
            .iter()
            .any(|p| p.starts_with(&format!("{slug}-sdk/")) || p.contains("-sdk/"));
        f.insert(
            "sdk".into(),
            text(
                if has_sdk {
                    "SDK crate present"
                } else {
                    "no SDK crate"
                },
                None,
                None,
            ),
        );
        f.insert(
            "events".into(),
            boolean(
                rel.iter()
                    .any(|p| p.contains("events/") || p.ends_with("events.rs")),
            ),
        );
        f.insert(
            "fuzz".into(),
            boolean(
                rel.iter()
                    .any(|p| p.starts_with("fuzz/") || p.contains("/fuzz/")),
            ),
        );
        f.insert(
            "guideline".into(),
            boolean(rel.contains(&"docs/operations.md")),
        );
        f.insert(
            "metrics".into(),
            boolean(
                rel.iter()
                    .any(|p| p.ends_with("metrics.rs") || p.contains("telemetry")),
            ),
        );
        f.insert(
            "openapi".into(),
            boolean(rel.iter().any(|p| p.to_lowercase().contains("openapi"))),
        );

        // The Cargo manifests (already read by the caller): dependencies on
        // other gears, this gear's own crates, its version, features and
        // databases.
        let mut deps: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut features: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut crates: Vec<(String, String, Option<String>, Option<String>)> = Vec::new();
        let mut bodies: Vec<&str> = Vec::new();
        for (pth, body) in manifests {
            if let Some((name, version)) = repo_facts::cargo_package(body) {
                crates.push((
                    pth.clone(),
                    name,
                    version,
                    repo_facts::package_license(body),
                ));
            }
            features.extend(repo_facts::feature_names(body));
            deps.extend(cargo_gear_deps(body));
            bodies.push(body);
        }
        let packages: Vec<String> = crates.iter().map(|c| c.1.clone()).collect();
        // Its own crates are not dependencies, under either name.
        for p in &packages {
            deps.remove(p.strip_suffix("-sdk").unwrap_or(p));
        }
        deps.remove(self_crate);
        // The gear's crate: the one the caller keyed the component on.
        let main = crates
            .iter()
            .find(|c| c.1 == self_crate)
            .or_else(|| crates.iter().find(|c| !c.1.ends_with("-sdk")));
        if !features.is_empty() {
            f.insert("flags".into(), metric(features.len(), None));
        }
        let dbs = repo_facts::db_engines(bodies.iter().copied());
        if !dbs.is_empty() {
            f.insert("dbs".into(), text(&dbs.join(", "), None, None));
        }
        if let Some(licence) = main
            .and_then(|c| c.3.clone())
            .or_else(|| wide.license.clone())
        {
            f.insert("licence".into(), text(&licence, None, None));
        }
        if !deps.is_empty() {
            f.insert("deps".into(), metric(deps.len(), None));
            f.insert(
                "deps_names".into(),
                Value::Array(deps.iter().map(|d| Value::String(d.clone())).collect()),
            );
        }

        // E2E suite: repo-level testing/e2e/suites/<slug>
        let e2e = paths
            .iter()
            .any(|p| p.contains(&format!("testing/e2e/suites/{}", slug.replace('-', "_"))));
        f.insert("e2e".into(), boolean(e2e));

        // Version, release and lifecycle. The version is the crate's own, or
        // the workspace's when the crate inherits it.
        if let Some((_, name, own_version, _)) = main {
            let version = own_version.clone().or_else(|| wide.version.clone());
            if let Some(v) = &version {
                f.insert("version".into(), text(v, None, None));
            }
            let released = repo_facts::latest_release(&wide.tags, name);
            let sdk_released = packages
                .iter()
                .filter(|p| p.ends_with("-sdk"))
                .any(|p| repo_facts::latest_release(&wide.tags, p).is_some());
            match &released {
                Some(r) => {
                    let tag = format!("{name}-v{r}");
                    let link = format!("https://github.com/{}/releases/tag/{tag}", self.repo);
                    let released_on = wide
                        .changelog
                        .iter()
                        .find(|e| {
                            repo_facts::release_names(name).contains(&e.crate_name)
                                && e.version == r.to_string()
                        })
                        .and_then(|e| e.date.clone());
                    f.insert(
                        "lastrelease".into(),
                        text(&format!("v{r}"), Some(&link), released_on.as_deref()),
                    );
                    let mut v = status("yes", "good");
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("v".into(), Value::String(format!("released as {name}")));
                    }
                    f.insert("published".into(), v);
                }
                None if sdk_released => {
                    f.insert("published".into(), status("sdk only", "watch"));
                }
                None => {
                    f.insert("published".into(), status("no", "none"));
                }
            }
            let judged = released
                .clone()
                .or_else(|| version.as_deref().and_then(Version::parse));
            f.insert(
                "lifecycle".into(),
                text(
                    repo_facts::lifecycle(judged.as_ref(), released.is_some(), e2e),
                    None,
                    None,
                ),
            );
        } else if !packages.is_empty() {
            let sdk_released = packages
                .iter()
                .any(|p| repo_facts::latest_release(&wide.tags, p).is_some());
            if sdk_released {
                f.insert("published".into(), status("sdk only", "watch"));
            }
            f.insert("lifecycle".into(), text("in development", None, None));
        }

        // Whether the gear registers GTS types, by the presence of a `gts.rs`
        // module.
        //
        // This was labelled "Extension points (GTS)" and read as a proxy for
        // the question `has_extension_point` now answers outright. They are not
        // the same question and the data says so: across the forty-two gears in
        // `gears-rust` the two disagree eighteen times, in both directions —
        // `bss/ledger` has a `gts.rs` and declares no extension point,
        // `chat-engine` declares one and has no `gts.rs`. Registering types is
        // not offering somebody else a place to put an implementation, and two
        // fields on one page claiming to answer the same thing while
        // disagreeing on nearly half of them is worse than either alone.
        let gts = rel
            .iter()
            .any(|p| p.ends_with("/gts.rs") || p == &"src/gts.rs");
        f.insert("gts".into(), boolean(gts));

        // config / migrations / health as presence proxies
        f.insert(
            "config".into(),
            boolean(rel.iter().any(|p| p.ends_with("config.rs"))),
        );
        f.insert("migrations_present".into(), boolean(has_migrations));

        // The specification documents, each read once: size, traceability,
        // requirement progress, and -- below -- the per-document state and
        // the diagrams. Capped, so one gear with a hundred documents costs a
        // hundred reads and not the sync.
        let mut docs: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let mut spec = SpecStats::default();
        for p in rel
            .iter()
            .filter(|p| p.starts_with("docs/") && p.ends_with(".md"))
            .take(self.cap(80))
        {
            if let Some(body) = self.read_file(src, &format!("{dir}/{p}")).await {
                spec.add(&body);
                docs.insert(p.to_string(), body);
            }
        }
        if spec.lines > 0 {
            f.insert("specloc".into(), metric(spec.lines, None));
        }
        if !spec.ids.is_empty() {
            f.insert("cpt".into(), metric(spec.ids.len(), None));
        }
        if let Some(pct) = (spec.ticked * 100).checked_div(spec.markers) {
            let mut v = text(
                &format!("{} / {} ticked", spec.ticked, spec.markers),
                None,
                None,
            );
            if let Some(obj) = v.as_object_mut() {
                obj.insert("n".into(), json!(pct));
            }
            f.insert("progress".into(), v);
        }

        // Source code: size by kind, health probes, GTS types. Every `.rs` of
        // the gear is read, which only a checkout makes affordable.
        if self.checkout.is_some() {
            let mut code = repo_facts::CodeStats::default();
            for p in rel
                .iter()
                .filter(|p| p.ends_with(".rs") && !p.starts_with("plugins/"))
            {
                if let Some(body) = self.read_file(src, &format!("{dir}/{p}")).await {
                    code.add(p, &body);
                }
            }
            let suite = format!("testing/e2e/suites/{}/", slug.replace('-', "_"));
            let mut e2e_lines = 0usize;
            for p in paths.iter().filter(|p| p.starts_with(&suite)) {
                if let Some(body) = self.read_file(src, p).await {
                    e2e_lines += body.lines().count();
                }
            }
            if code.code > 0 {
                f.insert("codeloc".into(), metric(code.code, None));
            }
            if code.unit > 0 {
                f.insert("unitloc".into(), metric(code.unit, None));
            }
            if code.integration > 0 {
                f.insert("integloc".into(), metric(code.integration, None));
            }
            if e2e_lines > 0 {
                f.insert("e2eloc".into(), metric(e2e_lines, None));
            }
            if let Some(r) = repo_facts::spec_to_code(spec.lines, code.code) {
                f.insert("ratio".into(), text(&r, None, None));
            }
            if code.code > 0 {
                f.insert("health".into(), boolean(code.health));
            }
            // IMPL of build readiness: the requirements the specs declare that
            // the code says it implements. Only a checkout reads every file.
            if let Some((cited, declared)) =
                repo_facts::requirements_in_code(&spec.ids, &code.cpt_ids)
            {
                let mut v = text(
                    &format!("{cited} of {declared} requirement IDs in code"),
                    None,
                    None,
                );
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("n".into(), json!(cited * 100 / declared));
                }
                f.insert("impl_trace".into(), v);
            }
            if !code.gts_types.is_empty() {
                let names: Vec<String> = code.gts_types.into_iter().collect();
                let mut v = text(&format!("{} types", names.len()), None, None);
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("v".into(), Value::String(names.join(", ")));
                    obj.insert("n".into(), json!(names.len()));
                }
                f.insert("gtstypes".into(), v);
            }
        }

        // The gear's principal document of each kind, by name rather than at
        // one fixed path: `docs/PRD.md`, but also `docs/PERMISSION_PRD.md` or
        // `docs/prd/overview.md` (`principal_doc`).
        let prd = principal_doc(&rel, "PRD");
        let design = principal_doc(&rel, "DESIGN");

        // spec docstates (presence + TBD/TODO scan)
        for (key, found) in [
            ("prd", prd),
            ("design", design),
            ("decomp", principal_doc(&rel, "DECOMPOSITION")),
            ("upstream", principal_doc(&rel, "UPSTREAM_REQS")),
        ] {
            let value = if let Some(file) = found {
                let full = format!("{dir}/{file}");
                let link = format!(
                    "https://github.com/{}/blob/{}/{full}",
                    self.repo, self.git_ref
                );
                let content = docs.get(file).cloned().unwrap_or_default();
                let state = if content.contains("TBD") || content.contains("TODO") {
                    "in progress"
                } else {
                    "done"
                };
                docstate(state, Some(&link))
            } else {
                docstate("N/A", None)
            };
            f.insert(key.into(), value);
        }

        // What the gear's own documents say it is for, kept for the composer's
        // evidence step (`cpt-studio-fr-spec-gear-mapping`). Each document
        // contributes only its opening, the part that states the purpose,
        // because a full PRD mentions nearly every capability somewhere and
        // would match everything.
        let doc_text: Vec<Value> = [prd, design]
            .into_iter()
            .flatten()
            .filter_map(|file| {
                let excerpt = doc_excerpt(docs.get(file)?, DOC_EXCERPT_CHARS);
                (!excerpt.is_empty()).then(|| {
                    json!({
                        "path": format!("{dir}/{file}"),
                        "l": format!("https://github.com/{}/blob/{}/{dir}/{file}", self.repo, self.git_ref),
                        "t": excerpt,
                    })
                })
            })
            .collect();
        if !doc_text.is_empty() {
            f.insert("doc_text".into(), Value::Array(doc_text));
        }

        // No crate yet: the stage is the furthest document written. The rule's
        // enum starts before code, and a gear that is only a design is in
        // design, not "unknown".
        if !f.contains_key("lifecycle") {
            let stage = if design.is_some() {
                Some("in design")
            } else if prd.is_some() {
                Some("in requirements")
            } else {
                None
            };
            if let Some(stage) = stage {
                f.insert("lifecycle".into(), text(stage, None, None));
            }
        }

        // diagrams + UML: read the DESIGN once, count mermaid fences and lift them.
        if let Some(file) = design {
            let full = format!("{dir}/{file}");
            let link = format!(
                "https://github.com/{}/blob/{}/{full}",
                self.repo, self.git_ref
            );
            if let Some(content) = docs.get(file) {
                let n = content.matches("```mermaid").count();
                if n > 0 {
                    f.insert("diagrams".into(), metric(n, Some(&link)));
                }
                uml = extract_uml(content, &link);
            }
        }

        // gear.gdl, then gear.toml: description, category, plugins. Both parsed
        // by hand, the toml to avoid a toml dependency in a --locked build and
        // the gdl because the engine is a separate binary the sync may not have.
        //
        // The gdl is the description now: gears-rust retired its gear.toml
        // files into it (constructorfabric/gears-rust#4793). A gear.toml still
        // fills what the gdl leaves out, because Studio's own skeleton writes
        // both and the engine's scaffolded gdl carries no description.
        let gdl_path = [format!("{dir}/gear.gdl"), format!("{dir}/{slug}/gear.gdl")]
            .into_iter()
            .find(|p| paths.contains(&p.as_str()));
        let gdl = match &gdl_path {
            Some(p) => self.read_file(src, p).await.map(|b| parse_gear_gdl(&b)),
            None => None,
        };
        let toml = self
            .read_file(src, &format!("{dir}/gear.toml"))
            .await
            .map(|b| parse_gear_toml(&b));
        let manifest = match (&gdl, &toml) {
            (Some(_), _) => Some("gear.gdl"),
            (None, Some(_)) => Some("gear.toml"),
            (None, None) => None,
        };
        let declared = match (gdl, toml) {
            (Some(gdl), Some(toml)) => Some(gdl.or(toml)),
            (gdl, toml) => gdl.or(toml),
        };
        if let Some(manifest) = manifest {
            // Which file described it, for the reason line the taxonomy
            // writes ("a gear.gdl at ...").
            f.insert("manifest".into(), text(manifest, None, None));
        }
        if let Some(parsed) = declared {
            if let Some(desc) = parsed.description {
                f.insert("description".into(), text(&desc, None, None));
            }
            if let Some(cat) = parsed.category {
                f.insert("category".into(), text(&cat, None, None));
            }
            if let Some(caps) = parsed.capabilities {
                f.insert("capabilities".into(), text(&caps.join(", "), None, None));
            }
            if let Some(declared) = parsed.plugins {
                f.insert("plugins".into(), plugins_status(declared));
            }
            if let Some(declared) = parsed.extension_point {
                f.insert("extpoint".into(), boolean(declared));
            }
            // What the manifest calls this component. Kept as a field of its
            // own rather than only as the node's `kind`, so a page can show
            // that the answer was read and not inferred.
            if let Some(is_plugin) = parsed.is_plugin {
                f.insert("is_plugin".into(), boolean(is_plugin));
            }
            if let Some(maturity) = parsed.maturity {
                f.insert("maturity".into(), text(&maturity, None, None));
            }
            // The specs behind `plugins`, which only the whole repository can
            // answer for a gdl: see `attach_plugins`.
            if !parsed.extension_points.is_empty() {
                f.insert(
                    "extpoint_specs".into(),
                    Value::Array(
                        parsed
                            .extension_points
                            .into_iter()
                            .map(Value::String)
                            .collect(),
                    ),
                );
            }
            if let Some(spec) = parsed.implements {
                f.insert("implements".into(), Value::String(spec));
            }
        }

        // owner from CODEOWNERS: the last matching pattern wins in CODEOWNERS,
        // so scan for the most specific line that prefixes this Gear's path.
        if let Some(text_body) = codeowners
            && let Some(owner) = codeowners_match(text_body, dir)
        {
            let link = owner
                .strip_prefix('@')
                .map(|h| format!("https://github.com/{h}"));
            let mut v = status(&owner, "good");
            if let Some(obj) = v.as_object_mut()
                && let Some(l) = link
            {
                obj.insert("l".into(), Value::String(l));
            }
            f.insert("owner".into(), v);
        }

        // History: the last change, who writes this gear, and how much of it
        // carries a sign-off.
        let (last, commits) = self.history(src, dir).await;
        if let Some(date) = last {
            let day = date.get(0..10).unwrap_or(&date).to_string();
            let mut v = text(&day, None, None);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("u".into(), Value::String(day.clone()));
            }
            f.insert("lastchange".into(), v);
        }
        let experts = repo_facts::experts(&commits, 3);
        if !experts.is_empty() {
            f.insert("experts".into(), text(&experts.join(", "), None, None));
        }
        let (signed, human) = repo_facts::sign_off(&commits);
        if human > 0 {
            let lamp = if signed == human {
                "good"
            } else if signed * 5 >= human * 4 {
                "watch"
            } else {
                "bad"
            };
            let mut v = status(&format!("{signed}/{human}"), lamp);
            if let Some(obj) = v.as_object_mut() {
                obj.insert(
                    "v".into(),
                    Value::String(format!(
                        "{signed} of the last {human} human commits signed off"
                    )),
                );
            }
            f.insert("dco".into(), v);
        }

        // Changelog: this gear's crates' releases in the repository's one
        // changelog, under their current or former names.
        let names: Vec<String> = packages
            .iter()
            .flat_map(|p| repo_facts::release_names(p))
            .collect();
        let entries = wide
            .changelog
            .iter()
            .filter(|e| names.contains(&e.crate_name))
            .count();
        if entries > 0 {
            let link = format!(
                "https://github.com/{}/blob/{}/CHANGELOG.md",
                self.repo, self.git_ref
            );
            f.insert("changelog".into(), metric(entries, Some(&link)));
        }

        (Value::Object(f), uml)
    }
}

/// Every file and directory under a checkout, relative and with `/`, the way
/// the Git tree API lists them. `.git` and symlinks are not followed.
fn local_tree(root: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() || entry.file_name() == ".git" {
                continue;
            }
            let path = entry.path();
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let rel = rel.to_string_lossy().replace('\\', "/");
            if kind.is_dir() {
                stack.push(path);
            }
            out.push(rel);
        }
    }
    out.sort();
    out
}

/// Repository-wide facts read once per scan.
#[derive(Default)]
struct RepoWide {
    tags: std::collections::BTreeMap<String, Vec<Version>>,
    version: Option<String>,
    license: Option<String>,
    /// The repository's one changelog, every crate's releases in it.
    changelog: Vec<repo_facts::ChangelogEntry>,
}

/// Every gear's dependents, read backwards off every gear's dependencies.
///
/// `own[i]` is gear `i`'s crate names with any `-sdk` dropped, the same way
/// `deps_names` records them, so a gear consumed through its SDK counts.
fn attach_consumers(gears: &mut [RepoGear], own: &[std::collections::BTreeSet<String>]) {
    let deps: Vec<Vec<String>> = gears
        .iter()
        .map(|g| {
            g.fields
                .get("deps_names")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    let names: Vec<String> = gears.iter().map(|g| g.crate_name.clone()).collect();
    for (i, gear) in gears.iter_mut().enumerate() {
        let users: Vec<String> = deps
            .iter()
            .enumerate()
            .filter(|(j, d)| *j != i && d.iter().any(|x| own[i].contains(x)))
            .map(|(j, _)| names[j].clone())
            .collect();
        if let Some(obj) = gear.fields.as_object_mut() {
            obj.insert("consumers".into(), metric(users.len(), None));
            obj.insert(
                "consumers_names".into(),
                Value::Array(users.into_iter().map(Value::String).collect()),
            );
        }
    }
}

/// `plugins` for every gear whose description declares an extension point:
/// yes when another gear in the repository implements one of its specs.
///
/// A gear.toml said so itself (`has_plugins`); a gear.gdl does not, because
/// whether a point has implementations is a fact about the other gears, so it
/// is read off them here, and off `in_crate`, the specs implemented by
/// plugins compiled into a host's crate. A value the gear.toml already set is
/// left alone.
fn attach_plugins(gears: &mut [RepoGear], in_crate: &[String]) {
    let implemented: std::collections::BTreeSet<String> = gears
        .iter()
        .filter_map(|g| g.fields.get("implements").and_then(Value::as_str))
        .map(str::to_string)
        .chain(in_crate.iter().cloned())
        .collect();
    for gear in gears.iter_mut() {
        let Some(obj) = gear.fields.as_object_mut() else {
            continue;
        };
        if obj.contains_key("plugins") {
            continue;
        }
        let Some(specs) = obj.get("extpoint_specs").and_then(Value::as_array) else {
            continue;
        };
        let declared = specs
            .iter()
            .filter_map(Value::as_str)
            .any(|s| implemented.contains(s));
        obj.insert("plugins".into(), plugins_status(declared));
    }
}

/// The `plugins` cell: whether the gear has plugins.
fn plugins_status(declared: bool) -> Value {
    let mut v = status(
        if declared { "yes" } else { "no" },
        if declared { "good" } else { "grey" },
    );
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "v".into(),
            Value::String(format!(
                "plugins: {}",
                if declared { "declared" } else { "none" }
            )),
        );
    }
    v
}

// ── value builders (the { v, b, n, s, l, u } shape the UI renders) ───────────

/// How much of a document's opening the profile keeps for the composer.
const DOC_EXCERPT_CHARS: usize = 3000;

/// Files a project-gears read fetches at once: enough to hide the round
/// trip, few enough not to look like a burst to the provider's abuse limits.
const PLAN_READS: usize = 8;

/// A file [`RepoEnricher::read_many`] read, as text; `None` when it was absent
/// or not asked for.
fn text_of(read: &std::collections::HashMap<String, Option<String>>, path: &str) -> Option<String> {
    read.get(path).cloned().flatten()
}

/// A gear's principal document of one `kind` (`PRD`, `DESIGN`,
/// `DECOMPOSITION`, `UPSTREAM_REQS`) among its paths, relative to the gear.
///
/// A document is of the kind when it is a `.md` under `docs/` and its name is
/// the kind (`PRD.md`, `prd.md`), ends with it (`PERMISSION_PRD.md`,
/// `permission-prd.md`), or it sits in a directory named for it
/// (`docs/prd/overview.md`). Of several, the one nearest `docs/` wins, then
/// the one named exactly for the kind, then the first by path: a gear's own
/// `docs/PRD.md` is chosen over a feature's `docs/specs/alerts/PRD.md`.
fn principal_doc<'a>(rel: &[&'a str], kind: &str) -> Option<&'a str> {
    let norm = |s: &str| s.to_ascii_uppercase().replace('-', "_");
    rel.iter()
        .copied()
        .filter(|p| p.starts_with("docs/"))
        .filter_map(|p| {
            let stem = norm(p.strip_suffix(".md")?.rsplit('/').next()?);
            let parent = p.rsplit('/').nth(1).map(norm);
            let exact = stem == kind;
            let named = exact || stem.ends_with(&format!("_{kind}"));
            (named || parent.as_deref() == Some(kind)).then(|| (p.matches('/').count(), !exact, p))
        })
        .min()
        .map(|(_, _, p)| p)
}

/// The opening of a markdown document as plain prose, at most `max` chars.
///
/// What is dropped is what is not the author's statement of purpose:
/// - HTML comments, which is where the spec templates keep their instructions;
/// - fenced code and diagrams;
/// - table rows, link-only lines, `- [ ]` ID markers and `<!-- toc -->` output.
///
/// Whitespace is collapsed, so offsets in the result are offsets in prose.
fn doc_excerpt(body: &str, max: usize) -> String {
    let mut out = String::new();
    let mut rest = body;
    // Comments first: one can span many lines and contain fences.
    let mut uncommented = String::with_capacity(body.len());
    while let Some(start) = rest.find("<!--") {
        uncommented.push_str(&rest[..start]);
        rest = match rest[start..].find("-->") {
            Some(end) => &rest[start + end + 3..],
            None => "",
        };
    }
    uncommented.push_str(rest);
    let mut in_fence = false;
    for line in uncommented.lines() {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence
            || line.is_empty()
            || line.starts_with('|')
            || line.starts_with("- [ ]")
            || line.starts_with("- [x]")
            || is_link_only(line)
        {
            continue;
        }
        let line = line.trim_start_matches('#').trim();
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
        if out.chars().count() >= max {
            break;
        }
    }
    let collapsed: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(max).collect()
}

/// A line that is only a link, as a table of contents is made of:
/// `[Design](DESIGN.md)`, `- [1. Overview](#1-overview)`, `2. [Scope](#scope)`.
fn is_link_only(line: &str) -> bool {
    let bare = line
        .trim_start_matches(['-', '*', '+'])
        .trim_start()
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_start_matches('.')
        .trim();
    bare.starts_with('[') && bare.ends_with(')') && bare.contains("](")
}

fn text(v: &str, link: Option<&str>, updated: Option<&str>) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("v".into(), Value::String(v.to_string()));
    m.insert("b".into(), Value::String(v.to_string()));
    if let Some(l) = link {
        m.insert("l".into(), Value::String(l.to_string()));
    }
    if let Some(u) = updated {
        m.insert("u".into(), Value::String(u.to_string()));
    }
    Value::Object(m)
}

fn metric(n: usize, link: Option<&str>) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("v".into(), Value::String(n.to_string()));
    m.insert("b".into(), Value::String(n.to_string()));
    m.insert("n".into(), json!(n));
    if let Some(l) = link {
        m.insert("l".into(), Value::String(l.to_string()));
    }
    Value::Object(m)
}

fn boolean(yes: bool) -> Value {
    json!({ "v": if yes { "yes" } else { "no" }, "b": if yes { "yes" } else { "no" }, "s": if yes { "good" } else { "none" } })
}

fn status(brief: &str, lamp: &str) -> Value {
    json!({ "v": brief, "b": brief, "s": lamp })
}

fn docstate(state: &str, link: Option<&str>) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("v".into(), Value::String(state.to_string()));
    m.insert("b".into(), Value::String(state.to_string()));
    if let Some(l) = link {
        m.insert("l".into(), Value::String(l.to_string()));
    }
    Value::Object(m)
}

// ── helpers ──────────────────────────────────────────────────────────────────

/// Directory names that never hold a component of their own — build output,
/// vendored dependencies, and the fixture trees that exist to be compiled
/// against rather than shipped. A `package.json` under one of these is noise.
///
/// `src-app` is the FrontX convention for the application skeleton a template
/// *generates*. It earns its place here because the outermost-manifest rule
/// alone does not exclude it: `template-mfe` and `template-shell` declare their
/// `src-app/mfe_packages/*` and `src-app/verify_packages/*` as npm workspaces,
/// which makes those bodies siblings of the container rather than nested under
/// a component — so they were catalogued as components in their own right. A
/// template's real packages live in its `packages/`, and those still are.
///
/// One part of `src-app` is not skeleton: `src-app/mfe_packages/<name>/` is
/// where a FrontX app keeps its micro-frontends, each with the `mfe.json`
/// the frontend constructor (ADR-0050) reads its screens from. Skipping it
/// left the constructor with nothing to offer: every micro-frontend there is
/// (`gears-frontx-templates`' `template-mfe`, this repository's own
/// `studio-frontend`) lives under it. So that one directory is let through
/// ([`MFE_PACKAGES`]); `verify_packages` and the rest of `src-app` are not.
const SKIP_SEGMENTS: [&str; 10] = [
    "node_modules",
    "dist",
    "build",
    "coverage",
    ".turbo",
    ".yalc",
    "fixtures",
    "__fixtures__",
    "__mocks__",
    "src-app",
];

/// The directory under `src-app` that holds a FrontX app's micro-frontends,
/// one package each: the exception to skipping `src-app`.
const MFE_PACKAGES: &str = "mfe_packages";

/// True when a repository path lies inside a directory we never catalogue.
///
/// `src-app` is skipped unless the next segment is [`MFE_PACKAGES`]; every
/// other skipped segment still applies inside it, so a micro-frontend's own
/// `node_modules` or `dist` stays out.
fn skip_path(path: &str) -> bool {
    let segs: Vec<&str> = path.split('/').collect();
    segs.iter().enumerate().any(|(i, seg)| {
        SKIP_SEGMENTS.contains(seg)
            && !(*seg == "src-app" && segs.get(i + 1) == Some(&MFE_PACKAGES))
    })
}

/// The catalogue key of a shell that is a workspace container: where it is,
/// `owner/repo//dir`, the form the frontend constructor names shells in
/// (`github:owner/repo//dir@ref`).
fn shell_key(repo: &str, dir: &str) -> String {
    format!("{repo}//{dir}")
}

/// True when a `package.json` is an npm/pnpm/yarn **workspace container** — it
/// groups packages rather than being one. Its children are the components.
fn is_workspace_container(body: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return false;
    };
    // `workspaces` is either an array of globs or `{ packages: [...] }`.
    v.get("workspaces").is_some_and(|w| !w.is_null())
}

/// Every `package.json` worth considering, shallowest first — the order the
/// container-before-child rule in [`RepoEnricher::discover_frontx`] depends on.
fn frontx_manifest_paths<'a>(paths: &[&'a str]) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = paths
        .iter()
        .copied()
        .filter(|p| (p.ends_with("/package.json") || *p == "package.json") && !skip_path(p))
        .collect();
    out.sort_by_key(|p| (p.matches('/').count(), *p));
    out
}

/// Normalise a git ref the way a person types it into the ref the GitHub API
/// understands: `origin/develop` and `refs/heads/develop` are how git names a
/// branch locally, but `/repos/…/git/trees/origin%2Fdevelop` is a 404. Empty
/// means "whatever the repository's default branch is".
fn normalize_ref(git_ref: &str) -> String {
    let r = git_ref.trim().trim_matches('/');
    if r.is_empty() {
        return "HEAD".to_string();
    }
    for prefix in [
        "refs/heads/",
        "refs/remotes/origin/",
        "origin/",
        "remotes/origin/",
    ] {
        if let Some(rest) = r.strip_prefix(prefix)
            && !rest.is_empty()
        {
            return rest.to_string();
        }
    }
    r.to_string()
}

fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(i) => path[..i].to_string(),
        None => String::new(),
    }
}

/// At most this many `Cargo.toml` files are read per gear directory. A gear is
/// its crate, its SDK and a helper or two; more than this is a tree the scan
/// should not be walking file by file.
const MAX_GEAR_MANIFESTS: usize = 8;

/// The `Cargo.toml` files that belong to the gear in `dir`, relative to it,
/// shallowest first: every manifest under the directory except those inside a
/// NESTED gear directory (a plugin with its own `gear.toml` is a component of
/// its own and names its own crate) or a tree that never holds a published
/// crate (build output, fixtures, examples, fuzz targets).
fn gear_manifests(dir: &str, gear_dirs: &[String], paths: &[&str]) -> Vec<String> {
    let prefix = format!("{dir}/");
    let nested: Vec<String> = gear_dirs
        .iter()
        .filter(|g| g.as_str() != dir && g.starts_with(&prefix))
        .map(|g| format!("{g}/"))
        .collect();
    let mut out: Vec<String> = paths
        .iter()
        .filter(|p| p.ends_with("/Cargo.toml"))
        .filter(|p| p.starts_with(&prefix))
        .filter(|p| !nested.iter().any(|n| p.starts_with(n.as_str())))
        .filter_map(|p| p.strip_prefix(&prefix))
        .filter(|rel| {
            !rel.split('/').any(|seg| {
                SKIP_SEGMENTS.contains(&seg)
                    || matches!(seg, "target" | "examples" | "fuzz" | "benches" | "tests")
            })
        })
        .map(str::to_string)
        .collect();
    out.sort_by_key(|p| (p.matches('/').count(), p.clone()));
    out
}

/// `[package] name` of one `Cargo.toml`, or `None` for a virtual workspace
/// manifest (which names no package).
pub(crate) fn cargo_package_name(body: &str) -> Option<String> {
    let mut in_package = false;
    for raw in body.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_package = line.trim_matches(|c| c == '[' || c == ']').trim() == "package";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "name" {
            return unquote(value);
        }
    }
    None
}

/// Which of a gear directory's crates IS the gear, out of `(relative manifest
/// path, package name)` pairs. In order: a package at the directory itself
/// (`gears/system/api-gateway/Cargo.toml`); a package in the subdirectory named
/// like the gear (`gears/bss/ledger/ledger/`), which is how `gears-rust` lays
/// out a gear beside its SDK; the only direct child that is not an SDK.
/// `None` when none of those decides, and the caller falls back to the name
/// the directory suggests.
fn primary_crate(slug: &str, named: &[(String, String)]) -> Option<String> {
    if let Some((_, name)) = named.iter().find(|(rel, _)| rel == "Cargo.toml") {
        return Some(name.clone());
    }
    let own = format!("{slug}/Cargo.toml");
    if let Some((_, name)) = named.iter().find(|(rel, _)| *rel == own) {
        return Some(name.clone());
    }
    let children: Vec<&String> = named
        .iter()
        .filter(|(rel, name)| rel.matches('/').count() == 1 && !name.ends_with("-sdk"))
        .map(|(_, name)| name)
        .collect();
    match children.as_slice() {
        [only] => Some((*only).clone()),
        _ => None,
    }
}

/// Whether a `package.json` is a scaffolding template rather than a package:
/// its name still carries an unfilled `{{placeholder}}`.
fn is_template_manifest(body: &str) -> bool {
    parse_package_json(body)
        .0
        .is_some_and(|name| name.contains("{{") || name.contains("}}"))
}

/// The owner of the most specific CODEOWNERS rule matching `dir`.
fn codeowners_match(codeowners: &str, dir: &str) -> Option<String> {
    let target = format!("/{dir}");
    let mut best: Option<(usize, String)> = None;
    for line in codeowners.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let pattern = parts.next()?;
        let owner = parts.next().unwrap_or("").to_string();
        if owner.is_empty() {
            continue;
        }
        let pat = pattern.trim_end_matches('/');
        // a prefix match (CODEOWNERS is path-prefix oriented for directories)
        if target.starts_with(pat) || format!("{target}/").starts_with(&format!("{pat}/")) {
            let score = pat.len();
            if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, owner));
            }
        }
    }
    best.map(|(_, o)| o)
}

/// The directories that are gears.
///
/// One for every `gear.toml`, its own directory, and one for every
/// `gear.gdl`, which is not always its own directory. gears-rust lays a gear
/// out beside its SDK (`gears/bss/ledger/{ledger,ledger-sdk,docs}`), and the
/// gear.toml sat at `gears/bss/ledger` while the gear.gdl sits in the crate,
/// `gears/bss/ledger/ledger`. The gear is still the outer directory: that is
/// where its documents and its SDK are. So a gdl in a directory named like
/// its parent makes the parent the gear.
///
/// A gear.gdl under `src/` describes a plugin compiled into its host's crate
/// (mini-chat's `src/infra/plugins/static_audit`). It has no crate or
/// directory of its own, so it would be catalogued under the host's crate
/// name, twice. A gear.gdl under `examples/` describes a toolkit example, and
/// the catalogue never listed those. Both are skipped.
fn gear_dirs(paths: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for &p in paths {
        let dir = if p == "gear.toml" || p.ends_with("/gear.toml") {
            parent_dir(p)
        } else if p == "gear.gdl" || p.ends_with("/gear.gdl") {
            let dir = parent_dir(p);
            if dir
                .split('/')
                .any(|seg| matches!(seg, "src" | "examples") || SKIP_SEGMENTS.contains(&seg))
            {
                continue;
            }
            let parent = parent_dir(&dir);
            let own = dir.rsplit('/').next().unwrap_or(&dir);
            if !parent.is_empty() && parent.rsplit('/').next() == Some(own) {
                parent
            } else {
                dir
            }
        } else {
            continue;
        };
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// The gear.gdl files [`gear_dirs`] skips for being under `src/`: plugins
/// compiled into their host's crate.
fn in_crate_plugin_gdls<'p>(paths: &[&'p str]) -> Vec<&'p str> {
    paths
        .iter()
        .copied()
        .filter(|p| p.ends_with("/gear.gdl"))
        .filter(|p| {
            let dir = parent_dir(p);
            dir.split('/').any(|s| s == "src")
                && !dir
                    .split('/')
                    .any(|s| s == "examples" || SKIP_SEGMENTS.contains(&s))
        })
        .collect()
}

/// What a gear's description says, read from its gear.gdl or gear.toml.
struct DeclaredGear {
    description: Option<String>,
    category: Option<String>,
    /// `capabilities = ["auth", "authz"]`: the capability keys the gear says
    /// it provides, in the workspace's vocabulary. What the Composer matches
    /// on before it falls back to words in the name and description.
    capabilities: Option<Vec<String>>,
    plugins: Option<bool>,
    /// The gear says it IS a plugin.
    ///
    /// `classify_kind` decides this from the crate name instead, and on
    /// today's `gears-rust` the two agree for all forty-two gears — so reading
    /// the declaration changes nothing yet and is insurance, not a fix: a
    /// plugin named without the word, or a gear named with it, is a rename
    /// away.
    is_plugin: Option<bool>,
    /// The gear says it offers a place for somebody else's implementation.
    ///
    /// This is the one that pays now. Twenty-five of the forty-two gears
    /// declare an extension point and eighteen declare plugins, and the
    /// catalogue recorded none of it — zero of forty-two profiles carried
    /// either answer, because until the `[gear]` table could be read the
    /// manifest was unreadable. An extension point is where a company's
    /// specifics attach without the gear knowing about that company, so a
    /// catalogue that cannot say which gears have one cannot answer the
    /// question a brownfield assembly starts from.
    extension_point: Option<bool>,
    /// `maturity = "preview"`: gear.gdl only, where it is required.
    maturity: Option<String>,
    /// The specs of the extension points it declares (gear.gdl only).
    extension_points: Vec<String>,
    /// The spec of the extension point it implements (gear.gdl only).
    implements: Option<String>,
}

impl DeclaredGear {
    /// This description, with its gaps filled from `other`.
    fn or(self, other: DeclaredGear) -> DeclaredGear {
        DeclaredGear {
            description: self.description.or(other.description),
            category: self.category.or(other.category),
            capabilities: self.capabilities.or(other.capabilities),
            plugins: self.plugins.or(other.plugins),
            is_plugin: self.is_plugin.or(other.is_plugin),
            extension_point: self.extension_point.or(other.extension_point),
            maturity: self.maturity.or(other.maturity),
            extension_points: if self.extension_points.is_empty() {
                other.extension_points
            } else {
                self.extension_points
            },
            implements: self.implements.or(other.implements),
        }
    }

    fn empty() -> DeclaredGear {
        DeclaredGear {
            description: None,
            category: None,
            capabilities: None,
            plugins: None,
            is_plugin: None,
            extension_point: None,
            maturity: None,
            extension_points: Vec::new(),
            implements: None,
        }
    }
}

/// The catalogue's fields out of a `gear.gdl`, without the engine.
///
/// Reads the arguments of the top-level `gear(...)` call that are plain
/// strings (`description`, `category`, `maturity`, `implements`), and the
/// spec of every `extension_point(...)`. GDL is declarative, with no
/// expressions to evaluate, so this sees what the engine sees; what it
/// cannot read (a value that is not a string literal) is left unread.
///
/// `fills` is the name `implements` had before gearbox#2, and a description
/// written for an older engine still says it.
fn parse_gear_gdl(body: &str) -> DeclaredGear {
    let mut out = DeclaredGear::empty();
    // GDL 1.0 moved "no code yet" off `maturity` onto a second axis,
    // `implementation = "design"`, and such a gear has no maturity at all.
    let mut design = false;
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    let mut depth = 0usize;
    // The key a string at depth 1 is the value of.
    let mut key: Option<String> = None;
    // Inside `extension_point(`: the depth of its arguments, and whether
    // the spec has been read yet.
    let mut point: Option<usize> = None;
    let mut point_key: Option<String> = None;
    while i < chars.len() {
        let c = chars[i];
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '"' {
            let (s, next) = gdl_string(&chars, i);
            i = next;
            if depth == 1
                && let Some(k) = key.take()
            {
                match k.as_str() {
                    "description" => out.description = Some(s),
                    "category" => out.category = Some(s),
                    "maturity" => out.maturity = Some(s),
                    "implementation" => design = s == "design",
                    "implements" | "fills" => out.implements = Some(s),
                    _ => {}
                }
            } else if point == Some(depth) && point_key.as_deref().is_none_or(|k| k == "spec") {
                out.extension_points.push(s);
                point = None;
            }
            point_key = None;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let next = chars.get(j).copied();
            if next == Some('=') && chars.get(j + 1) != Some(&'=') {
                if depth == 1 {
                    key = Some(ident);
                } else if point == Some(depth) {
                    point_key = Some(ident);
                }
                i = j + 1;
            } else if next == Some('(') && ident == "extension_point" {
                point = Some(depth + 1);
                point_key = None;
                depth += 1;
                i = j + 1;
            }
            continue;
        }
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if point == Some(depth) {
                    point = None;
                }
                depth = depth.saturating_sub(1);
            }
            ',' => {
                key = None;
                point_key = None;
            }
            _ => {}
        }
        i += 1;
    }
    // A gear that offers its own extension point is a host first, even when
    // it also implements another's: rate-provider implements the ledger's
    // point and is where its source plugins attach, and its gear.toml said
    // `is_plugin = false`.
    out.is_plugin = Some(out.implements.is_some() && out.extension_points.is_empty());
    out.extension_point = Some(!out.extension_points.is_empty());
    if design && out.maturity.is_none() {
        out.maturity = Some("design".into());
    }
    out
}

/// The string literal opening at `chars[at]`, unescaped, and the index past
/// its closing quote.
fn gdl_string(chars: &[char], at: usize) -> (String, usize) {
    let mut s = String::new();
    let mut i = at + 1;
    while i < chars.len() {
        match chars[i] {
            '"' => return (s, i + 1),
            '\\' if i + 1 < chars.len() => {
                s.push(match chars[i + 1] {
                    'n' => '\n',
                    't' => '\t',
                    other => other,
                });
                i += 2;
            }
            ch => {
                s.push(ch);
                i += 1;
            }
        }
    }
    (s, i)
}

/// Minimal top-level TOML reader — enough for `description`, `category`/`domain`
/// and a `plugins` declaration, without pulling in a TOML crate.
fn parse_gear_toml(body: &str) -> DeclaredGear {
    let mut out = DeclaredGear::empty();
    // `[gear]` counts as the top level.
    //
    // This used to stop reading at the first `[` of any kind, and every gear in
    // `gears-rust` puts its whole manifest under a `[gear]` table -- so the
    // catalogue read NOTHING out of any of them. Nineteen of the forty-two
    // gears scanned from that repository had no description at all, and the
    // twenty-three that did had it from crates.io rather than from the file
    // that states it: `gears/bss/ledger/gear.toml` says "Append-only
    // double-entry subledger for financially material movements and balances"
    // and the catalogue showed an empty cell.
    //
    // It matters beyond the cell. Matching a product's capabilities against the
    // catalogue scores a component on its name, description, keywords and
    // categories (`compose.ts`), so a gear with none of them could only ever be
    // found by its own name.
    let mut readable = true;
    for raw in body.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            if line.starts_with("[plugins") || line.starts_with("[[plugins") {
                out.plugins = Some(true);
            }
            // Any other table is somebody else's keys -- `[dependencies]` has a
            // `description` about as often as not.
            readable = line.starts_with("[gear]");
            continue;
        }
        if !readable || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim() {
            "description" if out.description.is_none() => out.description = unquote(v),
            "category" | "domain" if out.category.is_none() => out.category = unquote(v),
            "capabilities" if out.capabilities.is_none() => out.capabilities = string_list(v),
            "plugins" | "has_plugins" => {
                let val = v.trim();
                let declared =
                    val.starts_with("true") || (val.starts_with('[') && val.contains('"'));
                out.plugins = Some(declared);
            }
            "is_plugin" => out.is_plugin = Some(v.trim().starts_with("true")),
            "has_extension_point" => out.extension_point = Some(v.trim().starts_with("true")),
            _ => {}
        }
    }
    out
}

/// A one-line TOML array of strings, `["a", "b"]`, as its items. `None` for
/// anything else (a multi-line array is written on one line by convention in
/// gear.toml, and a value this cannot read is left unread, not guessed).
fn string_list(v: &str) -> Option<Vec<String>> {
    let v = v.split('#').next().unwrap_or("").trim();
    let inner = v.strip_prefix('[')?.strip_suffix(']')?;
    let items: Vec<String> = inner
        .split(',')
        .map(|i| {
            i.trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .trim()
                .to_string()
        })
        .filter(|i| !i.is_empty())
        .collect();
    (!items.is_empty()).then_some(items)
}

/// The run-time dependency names one `Cargo.toml` declares. A hand parser, as
/// for gear.toml: table headers decide which lines count, and an entry's name
/// is its key -- or its `package = "..."` when the key is a rename.
pub(crate) fn cargo_dependency_names(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut counting = false;
    for raw in body.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            let table = line.trim_matches(|c| c == '[' || c == ']').trim();
            counting = table == "dependencies"
                || table == "workspace.dependencies"
                || (table.starts_with("target.") && table.ends_with(".dependencies"));
            // `[dependencies.foo]` names one dependency in its header.
            if let Some(name) = table.strip_prefix("dependencies.") {
                out.push(name.trim_matches('"').to_string());
            }
            continue;
        }
        if !counting {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        // `foo.workspace = true` is the dependency `foo`.
        let key = key.split('.').next().unwrap_or(key);
        let renamed = value.split("package").nth(1).and_then(|rest| {
            let rest = rest.trim_start().strip_prefix('=')?.trim_start();
            let rest = rest.strip_prefix('"')?;
            rest.split('"').next().map(str::to_string)
        });
        let name = renamed.unwrap_or_else(|| key.to_string());
        if !name.is_empty() {
            out.push(name);
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Strip surrounding quotes and any trailing inline comment from a TOML scalar.
fn unquote(v: &str) -> Option<String> {
    let mut s = v.trim();
    if let Some(rest) = s.strip_prefix('"') {
        s = rest.split('"').next().unwrap_or("");
    } else if let Some(rest) = s.strip_prefix('\'') {
        s = rest.split('\'').next().unwrap_or("");
    } else if let Some(i) = s.find('#') {
        s = s[..i].trim();
    }
    let s = s.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

/// The brief (`b`) string of a built field value.
fn brief_of(fields: &Value, key: &str) -> Option<String> {
    fields
        .get(key)
        .and_then(|v| v.get("b"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// Other-gear crate names referenced in a Cargo manifest, normalised to the
/// component crate name (`cf-gears-<name>`, with any `-sdk` suffix dropped).
fn cargo_gear_deps(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in body.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if token.starts_with("cf-gears-") && token.len() > "cf-gears-".len() {
            out.push(token.strip_suffix("-sdk").unwrap_or(token).to_string());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Scoped (`@scope/pkg`) dependency names in a package.json — the likely
/// internal FrontX packages. The graph keeps only edges to known components.
fn package_json_dep_keys(body: &str) -> Vec<String> {
    let v: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for section in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(obj) = v.get(section).and_then(|x| x.as_object()) {
            for k in obj.keys() {
                if k.starts_with('@') {
                    out.push(k.clone());
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Scoped dependencies with the version each asks for, across the three
/// sections; a later section does not replace an earlier one's.
fn package_json_dep_versions(body: &str) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return out;
    };
    for section in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(obj) = v.get(section).and_then(|x| x.as_object()) {
            for (k, spec) in obj {
                if k.starts_with('@')
                    && let Some(spec) = spec.as_str()
                {
                    out.entry(k.clone())
                        .or_insert_with(|| Value::String(spec.to_string()));
                }
            }
        }
    }
    out
}

/// A package a shell carries in its own workspace: `packages/<name>/package.json`,
/// one level down. Micro-frontends (`src-app/…`) are mounted, not carried.
fn is_carried_package(rel: &str) -> bool {
    rel.strip_prefix("packages/")
        .and_then(|r| r.strip_suffix("/package.json"))
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

/// A FrontX package's own description, at its root beside `package.json`.
const FRONTX_GDL: &str = "frontx.gdl";

/// A repository read's key by its address: `owner/name@ref`, the name
/// lower-cased (GitHub's are case-insensitive), the ref as the reader
/// normalises it.
pub(crate) fn address_key(repo: &str, git_ref: &str) -> String {
    format!(
        "{}@{}",
        repo.trim().trim_start_matches('/').to_ascii_lowercase(),
        normalize_ref(git_ref)
    )
}

/// A stored read key in the address form [`address_key`] writes. Keys
/// written before it led with the tenant and the connection,
/// `<tenant>/<Some(uuid)|None>/owner/name@ref`: those two parts are dropped,
/// so a read stored under the old form is the same read after the upgrade.
pub(crate) fn canonical_repo_key(key: &str) -> String {
    let mut parts = key.splitn(3, '/');
    let (Some(tenant), Some(connection), Some(rest)) = (parts.next(), parts.next(), parts.next())
    else {
        return key.to_string();
    };
    let old_form = Uuid::parse_str(tenant).is_ok()
        && (connection == "None" || connection.starts_with("Some("));
    if !old_form {
        return key.to_string();
    }
    match rest.rsplit_once('@') {
        Some((repo, git_ref)) => address_key(repo, git_ref),
        None => rest.to_ascii_lowercase(),
    }
}

/// Every `service.gdl` and `kit.gdl` in the tree, outside vendored and built
/// output, shallowest first.
fn passport_paths<'a>(paths: &[&'a str]) -> Vec<&'a str> {
    let mut out: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|p| {
            let name = p.rsplit('/').next().unwrap_or(p);
            (name == super::service_gdl::FILE
                || name == studio_kit_ports::kit_registry::PASSPORT_FILE)
                && !skip_path(p)
        })
        .collect();
    out.sort_by_key(|p| (p.matches('/').count(), *p));
    out
}

/// One own service or kit from its passport at `path` (in directory `dir`)
/// of `repo` at `git_ref`: its node payload, as the catalogue stores it.
fn passport_component(
    repo: &str,
    git_ref: &str,
    path: &str,
    dir: &str,
    body: &str,
    paths: &[&str],
) -> std::result::Result<RepoGear, String> {
    let resolve = |p: &str| crate::gdl_literal::resolve(dir, p);
    let tree = format!("https://github.com/{repo}/tree/{git_ref}/{dir}");
    let (name, description, kind, payload) = if path.ends_with(super::service_gdl::FILE) {
        let s = super::service_gdl::read(body)?;
        let docs = docs_of(dir, &s.docs, paths);
        let mut payload = json!({
            "title": s.name,
            "name": s.name,
            "kind": "service",
            "service_kind": if s.infra.is_some() { "infra" } else { "own" },
            "version": s.version,
            "description": s.description,
            "image": s.image,
            "dockerfile": s.dockerfile.as_deref().and_then(resolve),
            "context": s
                .context
                .as_deref()
                .and_then(resolve)
                .map(|c| if c.is_empty() { ".".to_string() } else { c }),
            "ports": s.ports,
            "health": s.health,
            "env": s.env,
            "requires": s.requires,
            "provides": s.provides,
            "docs": docs,
            "source": "github",
            "repository": format!("https://github.com/{repo}"),
            "repository_path": tree,
            "git_ref": git_ref,
            "passport_path": path,
        });
        // An infra service's facts (ADR-0064 §1): what a project adds to
        // its product and deploys with it.
        if let (Some(i), Some(obj)) = (&s.infra, payload.as_object_mut()) {
            obj.insert(
                "infra".into(),
                json!({
                    "args": i.args,
                    "config": i.config,
                    "secrets": i.secrets,
                    "provides": i.provides,
                    "stateful": i.stateful,
                    "storage": i.storage,
                    "data_path": i.data_path,
                    "chart": i.chart,
                    "chart_version": i.chart_version,
                }),
            );
        }
        (s.name, s.description, "service", payload)
    } else {
        let k = studio_kit_ports::kit_registry::read_passport(body)?;
        let docs = docs_of(dir, &k.docs, paths);
        let manifest = k.manifest.as_deref().and_then(resolve).or_else(|| {
            let beside = if dir.is_empty() {
                KIT_MANIFEST.to_string()
            } else {
                format!("{dir}/{KIT_MANIFEST}")
            };
            paths.contains(&beside.as_str()).then_some(beside)
        });
        let payload = json!({
            "title": k.title.clone().unwrap_or_else(|| k.name.clone()),
            "name": k.name,
            "slug": k.name,
            "kind": "kit",
            "description": k.description,
            "publisher": k.publisher,
            "visibility": k.visibility,
            "version": k.version,
            "kinds": k.kinds,
            "docs": docs,
            "source": "github",
            "repository": format!("https://github.com/{repo}"),
            "repository_path": tree,
            "git_ref": git_ref,
            "manifest_path": manifest,
            "passport_path": path,
        });
        (k.name, k.description, "kit", payload)
    };
    Ok(RepoGear {
        crate_name: name,
        description,
        source_repo: repo.to_string(),
        fields: Value::Null,
        uml: Vec::new(),
        kind: Some(kind.to_string()),
        category: Some(kind.to_string()),
        payload: Some(payload),
        dir: (!dir.is_empty()).then(|| dir.to_string()),
        crates: Vec::new(),
    })
}

/// A component's documents as paths from the repository root: what its
/// passport lists (relative to its directory `dir`, each kept inside the
/// repository), or, when it lists none, the README beside it.
pub(crate) fn docs_of(dir: &str, declared: &[String], paths: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = declared
        .iter()
        .filter_map(|d| crate::gdl_literal::resolve(dir, d))
        .filter(|d| !d.is_empty())
        .collect();
    if out.is_empty() {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        if let Some(readme) = paths.iter().find(|p| {
            p.strip_prefix(prefix.as_str())
                .is_some_and(|rest| rest.eq_ignore_ascii_case("README.md"))
        }) {
            out.push((*readme).to_string());
        }
    }
    out.dedup();
    out
}

/// Lay what a package's `frontx.gdl` — its passport — declares over what the
/// scan guessed.
///
/// `frontx_described` says which the profile holds: `true` when the file read
/// and its facts replaced the guesses, `false` when it is missing or did not
/// read (then `frontx_gdl_error` says why) and the guesses stand unchanged.
/// A declared kind that contradicts the package's `mfe.json` is recorded as
/// `frontx_problem`; the declaration still wins, since the author wrote it.
/// A restated fact that disagrees with the manifest it restates (`pkg`, the
/// package's `package.json`, and the `mfe_extensions` read from its
/// `mfe.json`) is recorded as `frontx_passport_drift`, a warning: the passport
/// still reads, as Gearbox's GBX0722/GBX0723 report it at generation.
fn apply_frontx_description(
    f: &mut serde_json::Map<String, Value>,
    described: Option<&Result<FrontxDescription, String>>,
    has_mfe_json: bool,
    pkg: &str,
) {
    let d = match described {
        None => {
            f.insert("frontx_described".into(), Value::Bool(false));
            return;
        }
        Some(Err(e)) => {
            f.insert("frontx_described".into(), Value::Bool(false));
            f.insert(
                "frontx_gdl_error".into(),
                text(&format!("{FRONTX_GDL}: {e}"), None, None),
            );
            return;
        }
        Some(Ok(d)) => d,
    };
    f.insert("frontx_described".into(), Value::Bool(true));
    f.insert("frontx_kind".into(), text(d.kind(), None, None));
    let strings =
        |items: &[String]| Value::Array(items.iter().cloned().map(Value::String).collect());
    let mut drift = passport_drift(d, f, pkg);
    match d {
        FrontxDescription::Shell(shell) => {
            f.insert("shell_signin".into(), Value::Bool(shell.signs_in));
            f.insert(
                "shell_runtime_env".into(),
                Value::Bool(shell.runtime_env.is_some()),
            );
            match &shell.runtime_env {
                Some(path) => {
                    f.insert("shell_runtime_env_path".into(), Value::String(path.clone()));
                }
                None => {
                    f.remove("shell_runtime_env_path");
                }
            }
            // How it is built and served, and what it reads: only what the
            // passport says; a fact it leaves out is not guessed here.
            for (key, value) in [
                ("shell_api_prefix", &shell.api_prefix),
                ("shell_base", &shell.base),
                ("shell_build", &shell.build),
                ("shell_output", &shell.output),
                ("shell_node", &shell.node),
                ("shell_package_manager", &shell.package_manager),
            ] {
                if let Some(v) = value {
                    f.insert(key.into(), Value::String(v.clone()));
                }
            }
            if !shell.env.is_empty() {
                f.insert(
                    "shell_env".into(),
                    Value::Object(
                        shell
                            .env
                            .iter()
                            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                            .collect(),
                    ),
                );
            }
            if !shell.build_env.is_empty() {
                f.insert("shell_build_env".into(), strings(&shell.build_env));
            }
            if !shell.sign_in_redirect.is_empty() {
                f.insert(
                    "shell_sign_in_redirect".into(),
                    strings(&shell.sign_in_redirect),
                );
            }
            // What it carries, as the passport lists it: its own dependencies
            // and itself too, which the scan's `packages/*` reading does not
            // see. A version that disagrees is already in `drift`.
            if let Some(carries) = &shell.carries {
                let mut merged = f
                    .get("carries")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                for (k, v) in carries {
                    merged.insert(k.clone(), Value::String(v.clone()));
                }
                f.insert("carries".into(), Value::Object(merged));
            }
        }
        FrontxDescription::Mfe(mfe) => {
            // Empty is a statement too: it calls none.
            f.insert("mfe_calls".into(), strings(&mfe.requires));
            if let Some(roles) = &mfe.roles {
                f.insert("mfe_roles".into(), strings(roles));
            }
            if let Some(frontx) = &mfe.frontx {
                f.insert("mfe_frontx".into(), Value::String(frontx.clone()));
            }
            if !mfe.preview.is_empty() {
                f.insert("mfe_preview".into(), strings(&mfe.preview));
            }
            if let Some(fixtures) = &mfe.fixtures {
                f.insert("mfe_fixtures".into(), Value::String(fixtures.clone()));
            }
        }
        FrontxDescription::Library(_) => {}
    }
    let problem = match d {
        FrontxDescription::Mfe(_) if !has_mfe_json => Some(
            "frontx.gdl declares `mfe(...)` but the package has no mfe.json, so it brings no screens",
        ),
        FrontxDescription::Library(_) if has_mfe_json => Some(
            "frontx.gdl declares `library()` but the package has an mfe.json; a library is not mounted",
        ),
        FrontxDescription::Shell(_) if has_mfe_json => Some(
            "frontx.gdl declares `shell(...)` but the package has an mfe.json; a shell mounts micro-frontends, it is not one",
        ),
        _ => None,
    };
    if let Some(p) = problem {
        f.insert("frontx_problem".into(), status(p, "bad"));
    }
    if drift.is_empty() {
        f.remove("frontx_passport_drift");
    } else {
        drift.sort();
        let mut v = status(&drift.join("; "), "watch");
        if let Some(o) = v.as_object_mut() {
            o.insert(
                "b".into(),
                Value::String(format!(
                    "frontx.gdl disagrees with its manifests on {} fact{}",
                    drift.len(),
                    if drift.len() == 1 { "" } else { "s" }
                )),
            );
            o.insert("items".into(), strings(&drift));
        }
        f.insert("frontx_passport_drift".into(), v);
    }
}

/// Where a passport restates a manifest and the two disagree, one line each.
/// The same facts Gearbox checks at generation, as far as the scan has read
/// them: name, version and description against `package.json`; a shell's
/// `node` against `engines.node`, and its `carries` against the packages its
/// workspace carries; a micro-frontend's `frontx` against its
/// `@gears-frontx/react` pin, and its `screens` and `mounts` against its
/// `mfe.json`.
fn passport_drift(
    d: &FrontxDescription,
    f: &serde_json::Map<String, Value>,
    pkg: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    let manifest: Value = serde_json::from_str(pkg).unwrap_or(Value::Null);
    let id = d.identity();
    for (field, declared) in [
        ("name", &id.name),
        ("version", &id.version),
        ("description", &id.description),
    ] {
        if let (Some(declared), Some(written)) = (declared, manifest[field].as_str())
            && declared != written
        {
            out.push(format!(
                "{field}: frontx.gdl says \"{declared}\", package.json \"{written}\""
            ));
        }
    }
    match d {
        FrontxDescription::Shell(shell) => {
            if let (Some(node), Some(engines)) = (&shell.node, manifest["engines"]["node"].as_str())
                && node != engines
            {
                out.push(format!(
                    "node: frontx.gdl says \"{node}\", package.json engines \"{engines}\""
                ));
            }
            if let (Some(declared), Some(scanned)) =
                (&shell.carries, f.get("carries").and_then(Value::as_object))
            {
                for (package, has) in scanned {
                    let Some(has) = has.as_str() else { continue };
                    match declared.get(package) {
                        Some(at) if at == has => {}
                        Some(at) => out.push(format!(
                            "carries: frontx.gdl says {package} {at}, its workspace has {has}"
                        )),
                        None => out.push(format!(
                            "carries: its workspace has {package} {has}, which frontx.gdl does not list"
                        )),
                    }
                }
            }
        }
        FrontxDescription::Mfe(mfe) => {
            if let Some(frontx) = &mfe.frontx {
                let pin = ["dependencies", "devDependencies"]
                    .iter()
                    .find_map(|s| manifest[*s]["@gears-frontx/react"].as_str());
                if pin != Some(frontx.as_str()) {
                    out.push(format!(
                        "frontx: frontx.gdl says \"{frontx}\", package.json pins @gears-frontx/react {}",
                        pin.map_or_else(|| "nowhere".to_string(), |p| format!("\"{p}\""))
                    ));
                }
            }
            let extensions = f
                .get("mfe_extensions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let of = |key: &str| -> Vec<String> {
                extensions
                    .iter()
                    .filter_map(|e| e.get(key).and_then(Value::as_str).map(str::to_string))
                    .collect()
            };
            for (field, declared, written) in [
                ("screens", &mfe.screens, of("label")),
                ("mounts", &mfe.mounts, of("route")),
            ] {
                if let Some(declared) = declared
                    && declared != &written
                {
                    out.push(format!(
                        "{field}: frontx.gdl says {declared:?}, mfe.json {written:?}"
                    ));
                }
            }
        }
        FrontxDescription::Library(_) => {}
    }
    out
}

/// Whether a shell signs its users in: it has an `auth` module in its app
/// (`src-app/app/auth/`), as Studio's portal does and the stock template does not.
fn shell_signs_in(rel: &[&str]) -> bool {
    rel.iter().any(|q| q.starts_with("src-app/app/auth/"))
}

/// What a `package.json` (and the files beside it) say about the package's
/// kind: whether it ships a command (`bin`), builds a module-federation remote
/// (a federation plugin among its dependencies, or a federation config file
/// at its root), and whether it is `private`.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PackageFacts {
    pub bin: bool,
    pub mfe: bool,
    pub private: bool,
}

pub(crate) fn package_json_facts(body: &str, rel: &[&str]) -> PackageFacts {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return PackageFacts::default();
    };
    let bin = match v.get("bin") {
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => false,
    };
    let federation_dep = ["dependencies", "devDependencies"].iter().any(|section| {
        v.get(section)
            .and_then(Value::as_object)
            .is_some_and(|deps| {
                deps.keys().any(|k| {
                    k.starts_with("@module-federation/") || k.contains("vite-plugin-federation")
                })
            })
    });
    let federation_file = rel.iter().any(|p| {
        !p.contains('/') && (*p == "mfe.json" || p.starts_with("module-federation.config"))
    });
    PackageFacts {
        bin,
        mfe: federation_dep || federation_file,
        private: v.get("private").and_then(Value::as_bool).unwrap_or(false),
    }
}

/// How many of a micro-frontend's API sources are read for the gears it
/// calls. Its services sit in a handful of files; the bound keeps one
/// oddly laid out package from costing a request per source file.
const MAX_API_SOURCES: usize = 25;

/// Whether a file of a FrontX package is where it talks to the backend: an
/// API service or a module of its paths (`src/api/…`, `…ApiService.ts`,
/// `accountsPaths.ts`), never a test or a mock.
fn is_api_source(rel: &str) -> bool {
    let is_ts = rel.ends_with(".ts") || rel.ends_with(".tsx");
    let lower = rel.to_ascii_lowercase();
    let test = lower.contains(".test.") || lower.contains(".spec.") || lower.contains("mock");
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    is_ts
        && !test
        && rel.starts_with("src/")
        && (lower.contains("/api/") || file.contains("api") || file.contains("paths"))
}

/// The gears a source file calls: every `/cf/<gear>/v<N>` it spells, which is
/// how a FrontX API service names its base URL. Evidence, not a contract:
/// `mfe.json` has no field for it yet (ADR-0050).
pub(crate) fn gears_called(body: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = body;
    while let Some(i) = rest.find("/cf/") {
        rest = &rest[i + 4..];
        let seg: String = rest
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-' || *c == '_')
            .collect();
        let after = &rest[seg.len()..];
        let versioned =
            after.starts_with("/v") && after[2..].starts_with(|c: char| c.is_ascii_digit());
        if !seg.is_empty() && versioned {
            out.insert(seg);
        }
    }
    out
}

/// The shell placements an `mfe.json` declares, one per extension: the
/// domain it mounts in (the last segment of the domain's type id, e.g.
/// `screen`), and its presentation as the shell draws it.
///
/// Two layouts are in use for the route: this repository's micro-frontends
/// put it in `presentation` beside the label, while FrontX's own
/// (`gears-frontx-templates`' `template-mfe`) put it on the extension itself.
/// The presentation's wins when both are there.
pub(crate) fn mfe_extensions(body: &str) -> Vec<Value> {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(list) = v.get("extensions").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|e| {
            let id = e.get("id")?.as_str()?;
            let domain = e
                .get("domain")
                .and_then(Value::as_str)
                .map(domain_name)
                .unwrap_or_default();
            let p = e.get("presentation").cloned().unwrap_or(Value::Null);
            let s = |k: &str| {
                p.get(k)
                    .cloned()
                    .filter(|x| !x.is_null())
                    .unwrap_or(Value::Null)
            };
            let route = match s("route") {
                Value::Null => e
                    .get("route")
                    .filter(|r| r.is_string())
                    .cloned()
                    .unwrap_or(Value::Null),
                r => r,
            };
            Some(json!({
                "id": id,
                "domain": domain,
                "label": s("label"),
                "icon": s("icon"),
                "route": route,
                "order": s("order"),
                "level": s("level"),
            }))
        })
        .collect()
}

/// `gts.frontx.mfes.ext.domain.v1~frontx.screensets.layout.screen.v1` → `screen`.
fn domain_name(id: &str) -> String {
    let last = id.trim_end_matches('~').rsplit('~').next().unwrap_or(id);
    let last = last.strip_suffix(".v1").unwrap_or(last);
    last.rsplit('.').next().unwrap_or(last).to_string()
}

/// One top-level string field out of a package.json body.
fn package_json_str(body: &str, key: &str) -> Option<String> {
    serde_json::from_str::<Value>(body)
        .ok()?
        .get(key)?
        .as_str()
        .map(str::to_string)
}

/// Pull name / description / version / category out of a package.json body.
fn parse_package_json(
    body: &str,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let v: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return (None, None, None, None),
    };
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string());
    let category = s("category").or_else(|| {
        v.get("keywords")
            .and_then(|k| k.as_array())
            .and_then(|a| a.first())
            .and_then(|x| x.as_str())
            .map(|x| x.to_string())
    });
    (s("name"), s("description"), s("version"), category)
}

/// Lift ```mermaid fenced blocks out of a markdown document into UML entries the
/// catalogue renders, each titled by the nearest preceding heading.
fn extract_uml(content: &str, link: &str) -> Vec<Value> {
    let lines: Vec<&str> = content.lines().collect();
    let mut out: Vec<Value> = Vec::new();
    let mut heading = String::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if let Some(h) = line.strip_prefix('#') {
            heading = h.trim_start_matches('#').trim().to_string();
            i += 1;
            continue;
        }
        if line.starts_with("```mermaid") {
            let mut code = String::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code.push_str(lines[i]);
                code.push('\n');
                i += 1;
            }
            let title = if heading.is_empty() {
                format!("Diagram {}", out.len() + 1)
            } else {
                heading.clone()
            };
            out.push(json!({
                "title": title,
                "kind": uml_kind(&code),
                "src": "docs/DESIGN.md",
                "l": link,
                "code": code.trim_end(),
            }));
        }
        i += 1;
    }
    out
}

/// Guess a mermaid diagram's kind from its first keyword.
fn uml_kind(code: &str) -> &'static str {
    let head = code.trim_start();
    if head.starts_with("sequenceDiagram") {
        "sequence"
    } else if head.starts_with("stateDiagram") {
        "state"
    } else if head.starts_with("erDiagram") {
        "er"
    } else {
        "graph"
    }
}

// ── GitHub API DTOs ──────────────────────────────────────────────────────────

/// One top-level `key = "value"` out of a TOML document.
///
/// One kit as the catalogue records it.
#[derive(Debug, PartialEq, Eq)]
struct ManifestKit {
    slug: String,
    name: String,
    description: Option<String>,
    publisher: Option<String>,
    version: Option<String>,
}

/// The kits one `.cf-studio-kit.toml` declares.
///
/// A manifest holds `[[kits]]` blocks, one per installable kit, and both kit
/// repositories that exist are shaped that way — `cfs` reads them to offer the
/// `--kit` selector on install. Reading only the top level found none of it:
/// every entry came back named after its REPOSITORY, with no description and no
/// version, which is what `studio-kit-sdlc` was doing sitting in the catalogue
/// beside the `sdlc` it is. Three kits in one repository would have come back
/// as one.
///
/// A manifest with no `[[kits]]` block is read the old way — top-level keys,
/// directory name as the slug — because that shape is legal and this is a
/// catalogue, not a validator.
fn manifest_kits(body: &str, fallback_slug: &str) -> Vec<ManifestKit> {
    let mut out: Vec<ManifestKit> = Vec::new();
    let mut current: Option<ManifestKit> = None;
    let mut in_kit = false;
    for raw in body.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            if let Some(kit) = current.take() {
                out.push(kit);
            }
            // `[[kits.resources]]` and friends are a kit's contents, not a kit:
            // they carry an `id`, a `description` and a `kind` of their own,
            // and reading one would describe the kit as its first template.
            in_kit = line.starts_with("[[kits]]");
            if in_kit {
                current = Some(ManifestKit {
                    slug: String::new(),
                    name: String::new(),
                    description: None,
                    publisher: None,
                    version: None,
                });
            }
            continue;
        }
        let Some(kit) = current.as_mut() else {
            continue;
        };
        if !in_kit || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "slug" => kit.slug = value.to_string(),
            "name" => kit.name = value.to_string(),
            "description" => kit.description = Some(value.to_string()),
            "publisher" => kit.publisher = Some(value.to_string()),
            "version" => kit.version = Some(value.to_string()),
            _ => {}
        }
    }
    if let Some(kit) = current.take() {
        out.push(kit);
    }

    if out.is_empty() {
        let slug = toml_string(body, "slug").unwrap_or_else(|| fallback_slug.to_string());
        let name = toml_string(body, "name").unwrap_or_else(|| slug.clone());
        return vec![ManifestKit {
            slug,
            name,
            description: toml_string(body, "description"),
            publisher: toml_string(body, "publisher"),
            version: toml_string(body, "version"),
        }];
    }

    for kit in &mut out {
        if kit.slug.is_empty() {
            kit.slug = fallback_slug.to_string();
        }
        if kit.name.is_empty() {
            kit.name = kit.slug.clone();
        }
    }
    // A repository that declares the same slug twice would otherwise write the
    // same catalogue node twice, and the second write would win silently.
    let mut seen: Vec<String> = Vec::new();
    out.retain(|k| {
        if seen.iter().any(|s| s == &k.slug) {
            return false;
        }
        seen.push(k.slug.clone());
        true
    });
    out
}

/// Deliberately not a TOML parse: the manifest's full schema belongs to the kit
/// registry, and the catalogue needs four strings out of it. A dependency, and a
/// second definition of the manifest's shape to go with it, would each be larger
/// than this and would go stale the moment the registry's schema moved.
fn toml_string(body: &str, key: &str) -> Option<String> {
    for line in body.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            // A table header: everything past it is nested, and only the
            // top-level keys are the kit's own.
            break;
        }
        let Some((found, value)) = line.split_once('=') else {
            continue;
        };
        if found.trim() != key {
            continue;
        }
        let value = value.trim().trim_matches('"').trim();
        if value.is_empty() {
            return None;
        }
        return Some(value.to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_micro_frontend_says_where_it_shows_in_the_shell() {
        let body = r#"{"extensions": [
          {"id": "gts.frontx.mfes.ext.extension.v1~x.people.screens.main.v1",
           "domain": "gts.frontx.mfes.ext.domain.v1~frontx.screensets.layout.screen.v1",
           "presentation": {"label": "People", "icon": "lucide:users", "route": "/people", "order": 30, "level": "organization"}},
          {"id": "gts.frontx.mfes.ext.extension.v1~x.people.sidebar.v1",
           "domain": "gts.frontx.mfes.ext.domain.v1~frontx.screensets.layout.sidebar.v1~"},
          {"domain": "no id: not an extension"}
        ]}"#;
        let ext = mfe_extensions(body);
        assert_eq!(ext.len(), 2);
        assert_eq!(ext[0]["domain"], "screen");
        assert_eq!(ext[0]["route"], "/people");
        assert_eq!(ext[0]["order"], 30);
        assert_eq!(ext[1]["domain"], "sidebar");
        assert!(ext[1]["label"].is_null());
        assert!(mfe_extensions("not json").is_empty());
        assert!(mfe_extensions("{}").is_empty());
    }

    /// Real `mfe.json` files, copied verbatim into `testdata/mfe/`: this
    /// repository's (`studio-frontend/src-app/mfe_packages/*`, route and
    /// level in `presentation`) and FrontX's own (`gears-frontx-templates`'
    /// `template-mfe`, route on the extension, extra `schemas` and
    /// `domains`). Each reads to one placement per extension, with its route.
    #[test]
    fn real_mfe_manifests_read_to_their_placements() {
        let cases: [(&str, &str, usize, &str, &str); 6] = [
            (
                "studio people",
                include_str!("testdata/mfe/studio-people-mfe.json"),
                1,
                "screen",
                "/people",
            ),
            (
                "studio projects",
                include_str!("testdata/mfe/studio-projects-mfe.json"),
                12,
                "screen",
                "/projects",
            ),
            (
                "studio connections",
                include_str!("testdata/mfe/studio-connections-mfe.json"),
                2,
                "screen",
                "/connections",
            ),
            (
                "frontx blank",
                include_str!("testdata/mfe/frontx-templates-blank-mfe.json"),
                1,
                "screen",
                "/blank-home",
            ),
            (
                "frontx demo",
                include_str!("testdata/mfe/frontx-templates-demo-mfe.json"),
                5,
                "screen",
                "/widgets-host",
            ),
            (
                "frontx widgets fixture",
                include_str!("testdata/mfe/frontx-templates-widgets-fixture-a.json"),
                2,
                "main",
                "/widget-alpha",
            ),
        ];
        for (what, body, n, domain, route) in cases {
            let ext = mfe_extensions(body);
            assert_eq!(ext.len(), n, "{what}: extensions");
            assert_eq!(ext[0]["domain"], domain, "{what}: domain");
            assert_eq!(ext[0]["route"], route, "{what}: route");
            assert!(
                ext.iter().all(|e| e["route"].is_string()),
                "{what}: every extension has a route"
            );
        }
        let projects = mfe_extensions(include_str!("testdata/mfe/studio-projects-mfe.json"));
        assert_eq!(projects[0]["level"], "workspace");
        assert_eq!(
            projects.iter().filter(|e| e["domain"] == "overlay").count(),
            3
        );
        let demo = mfe_extensions(include_str!("testdata/mfe/frontx-templates-demo-mfe.json"));
        assert_eq!(demo[1]["label"], "Hello World");
        assert_eq!(demo[1]["order"], 10);
    }

    #[test]
    fn a_route_in_presentation_wins_over_one_on_the_extension() {
        let body = r#"{"extensions": [
          {"id": "a", "domain": "x~frontx.screensets.layout.screen.v1", "route": "/outer",
           "presentation": {"route": "/inner"}},
          {"id": "b", "domain": "x~frontx.screensets.layout.screen.v1", "route": "/outer"},
          {"id": "c", "domain": "x~frontx.screensets.layout.screen.v1", "route": 7}
        ]}"#;
        let ext = mfe_extensions(body);
        assert_eq!(ext[0]["route"], "/inner");
        assert_eq!(ext[1]["route"], "/outer");
        assert!(ext[2]["route"].is_null());
    }

    #[test]
    fn the_gears_a_micro_frontend_calls_are_its_versioned_base_urls() {
        let body = "const A = '/cf/studio-documents/v1';\n\
                    fetch(`/cf/studio-tasks/v1/runs/${id}`);\n\
                    const doc = '/cf/openapi.json'; // not a gear route\n\
                    const odd = '/cf/Upper/v1';";
        let got: Vec<String> = gears_called(body).into_iter().collect();
        assert_eq!(got, ["studio-documents", "studio-tasks"]);
    }

    #[test]
    fn only_api_services_are_read_for_the_gears() {
        assert!(is_api_source("src/api/DocumentsApiService.ts"));
        assert!(is_api_source("src/services/PeopleApiService.ts"));
        assert!(is_api_source("src/accounts/accountsPaths.ts"));
        assert!(!is_api_source("src/api/mocks.ts"));
        assert!(!is_api_source("src/api/DocumentsApiService.test.ts"));
        assert!(!is_api_source("src/screens/Main.tsx"));
        assert!(!is_api_source("api/x.ts"));
    }

    fn deps(names: &[&str]) -> CargoDeps {
        Arc::new(names.iter().map(|n| n.to_string()).collect())
    }

    #[test]
    fn cargo_dependencies_are_kept_while_the_manifests_are_unchanged() {
        let cache = CargoDepsCache::default();
        let print = cargo_fingerprint(&[("Cargo.toml".to_string(), "a1".to_string())]);
        cache.put("t1/None/o/r@HEAD".into(), print.clone(), deps(&["serde"]));
        assert_eq!(
            cache.get("t1/None/o/r@HEAD", &print).as_deref(),
            Some(&*deps(&["serde"]))
        );
    }

    #[test]
    fn an_added_or_edited_manifest_is_read_again() {
        let cache = CargoDepsCache::default();
        let before = cargo_fingerprint(&[("Cargo.toml".to_string(), "a1".to_string())]);
        let edited = cargo_fingerprint(&[("Cargo.toml".to_string(), "b2".to_string())]);
        let added = cargo_fingerprint(&[
            ("Cargo.toml".to_string(), "a1".to_string()),
            ("x/Cargo.toml".to_string(), "c3".to_string()),
        ]);
        assert_ne!(before, edited);
        assert_ne!(before, added);
        cache.put("t1/None/o/r@HEAD".into(), before, deps(&["serde"]));
        assert!(cache.get("t1/None/o/r@HEAD", &edited).is_none());
        assert!(cache.get("t1/None/o/r@HEAD", &added).is_none());
    }

    #[test]
    fn one_tenants_cargo_dependencies_are_not_anothers() {
        let cache = CargoDepsCache::default();
        let print = cargo_fingerprint(&[("Cargo.toml".to_string(), "a1".to_string())]);
        cache.put("t1/None/o/r@HEAD".into(), print.clone(), deps(&["serde"]));
        assert!(cache.get("t2/None/o/r@HEAD", &print).is_none());
    }

    #[test]
    fn a_gears_principal_document_is_found_by_its_name_not_one_path() {
        // The gears-rust layout: the gear's own pair, beside a feature's.
        let rel = [
            "docs/specs/alerts/PRD.md",
            "docs/PRD.md",
            "docs/DESIGN.md",
            "docs/prd-review.md",
            "src/lib.rs",
        ];
        assert_eq!(principal_doc(&rel, "PRD"), Some("docs/PRD.md"));
        assert_eq!(principal_doc(&rel, "DESIGN"), Some("docs/DESIGN.md"));
        assert_eq!(principal_doc(&rel, "DECOMPOSITION"), None);

        // Named for the gear, in lower case, or kept in a directory per kind.
        let rel = ["docs/PERMISSION_PRD.md", "docs/permission-design.md"];
        assert_eq!(principal_doc(&rel, "PRD"), Some("docs/PERMISSION_PRD.md"));
        assert_eq!(
            principal_doc(&rel, "DESIGN"),
            Some("docs/permission-design.md")
        );
        let rel = [
            "docs/design/storage.md",
            "docs/design/api.md",
            "docs/prd.md",
        ];
        assert_eq!(principal_doc(&rel, "PRD"), Some("docs/prd.md"));
        assert_eq!(principal_doc(&rel, "DESIGN"), Some("docs/design/api.md"));

        // At one depth the exact name wins; outside `docs/` nothing counts.
        let rel = ["docs/AUTHN_PRD.md", "docs/PRD.md"];
        assert_eq!(principal_doc(&rel, "PRD"), Some("docs/PRD.md"));
        assert_eq!(principal_doc(&["PRD.md", "notes/DESIGN.md"], "PRD"), None);
        // A name that only contains the kind is something else.
        assert_eq!(principal_doc(&["docs/design-led-rules.md"], "DESIGN"), None);
    }

    /// The shape of a gear PRD written from the spec template: the template's
    /// instructions sit in a comment, and the purpose follows the title.
    #[test]
    fn a_documents_excerpt_is_its_prose_without_the_template() {
        let body = "# PRD — Billing Ledger\n\
            <!--\n PURPOSE: say what it is.\n ```\n code in a comment\n ```\n-->\n\
            - [ ] `p1` - **ID**: `cpt-ledger-prd`\n\
            ## 1. Overview\n\n\
            Append-only   double-entry subledger.\n\
            | Term | Meaning |\n|---|---|\n\
            ```mermaid\ngraph TD; a-->b\n```\n\
            [Design](DESIGN.md)\n\
            It records every financially material movement.\n";
        assert_eq!(
            doc_excerpt(body, 1000),
            "PRD — Billing Ledger 1. Overview Append-only double-entry subledger. \
             It records every financially material movement."
        );
        assert_eq!(doc_excerpt(body, 12), "PRD — Billin");
        assert_eq!(doc_excerpt("<!-- never closed", 100), "");
    }

    /// The table of contents a spec template generates is not the purpose. It
    /// filled the whole excerpt of every gear PRD on the stand (2026-10-07).
    #[test]
    fn a_table_of_contents_is_not_part_of_the_excerpt() {
        let body = "# PRD — Ledger\n\
            - [1. Overview](#1-overview)\n  - [1.1 Purpose](#11-purpose)\n\
            1. [Scope](#scope)\n\
            ## 1. Overview\n\
            Records every movement. See [the design](DESIGN.md) for how.\n";
        assert_eq!(
            doc_excerpt(body, 1000),
            "PRD — Ledger 1. Overview Records every movement. See [the design](DESIGN.md) for how."
        );
    }

    /// `gears/bss/ledger/gear.toml`, verbatim. Every gear in `gears-rust` is
    /// shaped like this -- a `[gear]` table and nothing above it -- which is
    /// the case the parser used to read nothing out of.
    const LEDGER_GEAR_TOML: &str = r#"[gear]
name = "Billing Ledger"
description = "Append-only double-entry subledger for financially material movements and balances."
category = "bss"
is_plugin = false
has_plugins = false
has_extension_point = false
"#;

    /// `constructorfabric/studio-kit-sdlc/.cf-studio-kit.toml`, trimmed to the
    /// shape that matters: one `[[kits]]` block and resources under it.
    const SDLC_KIT_MANIFEST: &str = r#"# Generated by cfs kit normalize.

manifest_version = "1.0"

[[kits]]
slug = "sdlc"
name = "sdlc"
version = "1.0"

[[kits.resources]]
id = "adr_template"
kind = "template"
source = "artifacts/ADR/template.md"
description = "ADR artifact template"
"#;

    #[test]
    fn a_kit_is_named_after_itself_and_not_after_its_repository() {
        // This is what `studio-kit-sdlc` was doing in the catalogue: an entry
        // named after the repository, with no description and no version,
        // sitting beside the `sdlc` it is.
        let kits = manifest_kits(SDLC_KIT_MANIFEST, "studio-kit-sdlc");
        assert_eq!(kits.len(), 1);
        assert_eq!(kits[0].slug, "sdlc");
        assert_eq!(kits[0].name, "sdlc");
        assert_eq!(kits[0].version.as_deref(), Some("1.0"));
    }

    #[test]
    fn a_kits_resources_do_not_describe_the_kit() {
        // `[[kits.resources]]` blocks carry an `id`, a `kind` and a
        // `description` of their own; reading one would describe the kit as its
        // first template.
        let kits = manifest_kits(SDLC_KIT_MANIFEST, "fallback");
        assert_eq!(kits[0].description, None);
    }

    #[test]
    fn every_kit_in_a_repository_is_its_own_component() {
        let body = "manifest_version = \"1.0\"\n\n\
                    [[kits]]\nslug = \"compete\"\nname = \"Competitive Analysis\"\n\n\
                    [[kits.resources]]\nid = \"x\"\n\n\
                    [[kits]]\nslug = \"discovery\"\nname = \"Discovery\"\n";
        let kits = manifest_kits(body, "studio-kits-pm");
        assert_eq!(
            kits.iter().map(|k| k.slug.as_str()).collect::<Vec<_>>(),
            vec!["compete", "discovery"]
        );
        assert_eq!(kits[0].name, "Competitive Analysis");
    }

    #[test]
    fn a_manifest_with_no_kits_block_is_still_read_the_old_way() {
        // That shape is legal, and this is a catalogue rather than a validator.
        let kits = manifest_kits(
            "name = \"Legacy\"\ndescription = \"A flat one.\"\n\n[install]\nslug = \"not-the-kit\"\n",
            "legacy-dir",
        );
        assert_eq!(kits.len(), 1);
        // `[install] slug` is a different key; reading it would name the kit
        // after one of its sections.
        assert_eq!(kits[0].slug, "legacy-dir");
        assert_eq!(kits[0].name, "Legacy");
        assert_eq!(kits[0].description.as_deref(), Some("A flat one."));
    }

    #[test]
    fn a_kit_block_with_no_slug_falls_back_to_where_it_was_found() {
        let kits = manifest_kits("[[kits]]\nname = \"Unnamed\"\n", "from-the-directory");
        assert_eq!(kits[0].slug, "from-the-directory");
    }

    #[test]
    fn a_slug_declared_twice_is_one_component() {
        // Two nodes under one key means the second write wins silently.
        let kits = manifest_kits(
            "[[kits]]\nslug = \"dup\"\nname = \"First\"\n\n[[kits]]\nslug = \"dup\"\nname = \"Second\"\n",
            "repo",
        );
        assert_eq!(kits.len(), 1);
        assert_eq!(kits[0].name, "First");
    }

    #[test]
    fn a_manifest_under_a_gear_table_is_read() {
        let parsed = parse_gear_toml(LEDGER_GEAR_TOML);
        assert_eq!(
            parsed.description.as_deref(),
            Some(
                "Append-only double-entry subledger for financially material movements and balances."
            )
        );
        assert_eq!(parsed.category.as_deref(), Some("bss"));
        assert_eq!(parsed.plugins, Some(false));
    }

    #[test]
    fn a_manifest_with_bare_top_level_keys_is_still_read() {
        // The shape the parser was written for, and the one the prototype's own
        // scaffold writes. Both have to work.
        let parsed = parse_gear_toml(
            "description = \"A flat one.\"
category = \"platform\"

[plugins]
declared = false
",
        );
        assert_eq!(parsed.description.as_deref(), Some("A flat one."));
        assert_eq!(parsed.category.as_deref(), Some("platform"));
        assert_eq!(parsed.plugins, Some(true));
    }

    #[test]
    fn another_tables_description_is_not_the_gears() {
        // `[package]` and `[dependencies]` carry a `description` about as often
        // as not, and reading one would put a crate's blurb on the gear.
        let parsed = parse_gear_toml(
            "[gear]
description = \"The gear.\"

[package]
description = \"The crate.\"
category = \"wrong\"
",
        );
        assert_eq!(parsed.description.as_deref(), Some("The gear."));
        assert_eq!(parsed.category, None);
    }

    #[test]
    fn a_gear_says_whether_it_is_a_plugin_and_whether_it_offers_a_seam() {
        // `credstore` declares both, and until the `[gear]` table could be read
        // the catalogue recorded neither: zero of the forty-two scanned gears
        // carried a plugins or extension-point answer at all.
        let parsed = parse_gear_toml(
            "[gear]\nname = \"Credentials Store\"\nis_plugin = false\n\
             has_plugins = true\nhas_extension_point = true\n",
        );
        assert_eq!(parsed.is_plugin, Some(false));
        assert_eq!(parsed.extension_point, Some(true));
        assert_eq!(parsed.plugins, Some(true));
    }

    #[test]
    fn a_plugin_says_so_rather_than_being_guessed_from_its_name() {
        let parsed = parse_gear_toml("[gear]\nname = \"ECB rates\"\nis_plugin = true\n");
        assert_eq!(parsed.is_plugin, Some(true));
    }

    #[test]
    fn a_manifest_that_says_nothing_leaves_the_guess_in_place() {
        // `None`, not `Some(false)`: the service falls back to reading the
        // crate name, and an invented `false` would take that fallback away
        // from every gear whose manifest predates the key.
        let parsed = parse_gear_toml("[gear]\nname = \"Ledger\"\ncategory = \"bss\"\n");
        assert_eq!(parsed.is_plugin, None);
        assert_eq!(parsed.extension_point, None);
    }

    #[test]
    fn a_gear_that_declares_plugins_says_so_from_inside_its_table() {
        let parsed = parse_gear_toml(
            "[gear]
name = \"Credentials Store\"
has_plugins = true
has_extension_point = true
",
        );
        assert_eq!(parsed.plugins, Some(true));
    }

    #[test]
    fn a_package_says_which_versions_it_asks_for() {
        let wants = package_json_dep_versions(
            r#"{"dependencies":{"@gears-frontx/react":"0.2.0-alpha.0","react":"19.0.0"},
                "peerDependencies":{"@gears-frontx/react":"*","@gears-frontx/api":">=0.2.0-0"}}"#,
        );
        assert_eq!(
            wants.get("@gears-frontx/react"),
            Some(&json!("0.2.0-alpha.0"))
        );
        assert_eq!(wants.get("@gears-frontx/api"), Some(&json!(">=0.2.0-0")));
        assert!(!wants.contains_key("react"));
        assert!(package_json_dep_versions("not json").is_empty());
    }

    #[test]
    fn a_shell_carries_the_packages_one_level_under_its_own_packages() {
        assert!(is_carried_package("packages/framework/package.json"));
        assert!(!is_carried_package("packages/framework/src/package.json"));
        assert!(!is_carried_package(
            "src-app/mfe_packages/people-mfe/package.json"
        ));
        assert!(!is_carried_package("package.json"));
        assert!(shell_signs_in(&[
            "src-app/app/auth/keycloakOidcProvider.ts"
        ]));
        assert!(!shell_signs_in(&["src-app/app/main.tsx"]));
    }

    /// What the scan guessed for a package before its `frontx.gdl` is read:
    /// a shell found by its `src-app/app/auth/` and no `public/env.js`, and the
    /// gears its API services spell.
    fn guessed() -> serde_json::Map<String, Value> {
        serde_json::from_value(json!({
            "shell_signin": true,
            "shell_runtime_env": false,
            "mfe_calls": ["studio-tasks"],
        }))
        .unwrap()
    }

    fn described(src: &str) -> Result<FrontxDescription, String> {
        frontx_gdl::read(src)
    }

    #[test]
    fn a_package_with_no_frontx_gdl_keeps_the_guesses_and_says_so() {
        let mut f = guessed();
        apply_frontx_description(&mut f, None, true, "{}");
        assert_eq!(f.get("frontx_described"), Some(&json!(false)));
        assert!(!f.contains_key("frontx_gdl_error"));
        assert!(!f.contains_key("frontx_kind"));
        assert_eq!(f["shell_signin"], json!(true));
        assert_eq!(f["mfe_calls"], json!(["studio-tasks"]));
    }

    #[test]
    fn a_frontx_gdl_that_does_not_read_keeps_the_guesses_and_says_why() {
        let mut f = guessed();
        let d = described(
            "gdl_version = \"1.6\"
shell(signs_in = maybe)",
        );
        apply_frontx_description(&mut f, Some(&d), false, "{}");
        assert_eq!(f["frontx_described"], json!(false));
        let why = f["frontx_gdl_error"]["v"].as_str().unwrap();
        assert!(why.starts_with("frontx.gdl: line 2"), "{why}");
        assert_eq!(f["shell_signin"], json!(true));
        assert_eq!(f["mfe_calls"], json!(["studio-tasks"]));
        assert!(!f.contains_key("frontx_kind"));
    }

    #[test]
    fn a_declared_shell_replaces_the_sign_in_and_runtime_env_guesses() {
        let mut f = guessed();
        let d = described(
            "gdl_version = \"1.6\"
shell(signs_in = False, runtime_env = \"public/env.js\")",
        );
        apply_frontx_description(&mut f, Some(&d), false, "{}");
        assert_eq!(f["frontx_described"], json!(true));
        assert_eq!(f["frontx_kind"]["v"], json!("shell"));
        assert_eq!(f["shell_signin"], json!(false));
        assert_eq!(f["shell_runtime_env"], json!(true));
        assert_eq!(f["shell_runtime_env_path"], json!("public/env.js"));
        assert!(!f.contains_key("frontx_problem"));

        // A shell that takes its addresses at build names no file.
        let mut f = guessed();
        let d = described(
            "gdl_version = \"1.6\"
shell(signs_in = True)",
        );
        apply_frontx_description(&mut f, Some(&d), false, "{}");
        assert_eq!(f["shell_runtime_env"], json!(false));
        assert!(!f.contains_key("shell_runtime_env_path"));
    }

    #[test]
    fn a_declared_micro_frontend_calls_what_it_requires_and_nothing_guessed() {
        let mut f = guessed();
        let d = described(
            "gdl_version = \"1.6\"
mfe(requires = [\"studio-user\", \"account-management\"])",
        );
        apply_frontx_description(&mut f, Some(&d), true, "{}");
        assert_eq!(f["frontx_kind"]["v"], json!("mfe"));
        assert_eq!(f["mfe_calls"], json!(["account-management", "studio-user"]));
        assert!(!f.contains_key("frontx_problem"));

        // `[]` says it calls none, where the guess had found one.
        let mut f = guessed();
        apply_frontx_description(
            &mut f,
            Some(&described(
                "gdl_version = \"1.6\"
mfe(requires = [])",
            )),
            true,
            "{}",
        );
        assert_eq!(f["mfe_calls"], json!([]));
    }

    #[test]
    fn a_declared_library_is_marked_one_and_keeps_its_own_calls() {
        // A library's calls are still read from its services: a micro-frontend
        // that has no frontx.gdl reaches them through it (`deps_names`).
        let mut f = guessed();
        apply_frontx_description(
            &mut f,
            Some(&described(
                "gdl_version = \"1.6\"
library()",
            )),
            false,
            "{}",
        );
        assert_eq!(f["frontx_described"], json!(true));
        assert_eq!(f["frontx_kind"]["v"], json!("library"));
        assert_eq!(f["mfe_calls"], json!(["studio-tasks"]));
        assert!(!f.contains_key("frontx_problem"));
    }

    #[test]
    fn a_declared_kind_that_contradicts_mfe_json_is_a_problem_not_a_failure() {
        for (src, has_mfe_json, says) in [
            ("library()", true, "library()"),
            ("shell(signs_in = True)", true, "shell(...)"),
            ("mfe(requires = [])", false, "no mfe.json"),
        ] {
            let mut f = guessed();
            let d = described(&format!(
                "gdl_version = \"1.6\"
{src}"
            ));
            apply_frontx_description(&mut f, Some(&d), has_mfe_json, "{}");
            assert_eq!(f["frontx_described"], json!(true), "{src}");
            let problem = f["frontx_problem"]["v"].as_str().unwrap();
            assert!(problem.contains(says), "{src}: {problem}");
            assert_eq!(f["frontx_problem"]["s"], json!("bad"));
        }
    }

    #[test]
    fn a_shells_passport_reaches_the_profile() {
        let mut f = guessed();
        f.insert(
            "carries".into(),
            json!({"@gears-frontx/react": "0.2.0-alpha.15"}),
        );
        let d = described(
            r#"gdl_version = "1.5"
shell(
    name = "@acme/shell", version = "1.2.0",
    signs_in = True, sign_in_redirect = "/callback",
    runtime_env = "public/env.js",
    env = {"apiBase": "gateway.url", "oidcIssuer": "oidc.issuer"},
    node = ">=24", package_manager = "npm",
    build = "npm run build", output = "dist", base = "/", api_prefix = "/cf/",
    carries = {"@gears-frontx/react": "0.2.0-alpha.15", "@acme/shell": "1.2.0"},
)"#,
        );
        let pkg = r#"{"name": "@acme/shell", "version": "1.2.0", "engines": {"node": ">=24"}}"#;
        apply_frontx_description(&mut f, Some(&d), false, pkg);
        assert_eq!(f["shell_api_prefix"], json!("/cf/"));
        assert_eq!(f["shell_build"], json!("npm run build"));
        assert_eq!(f["shell_output"], json!("dist"));
        assert_eq!(f["shell_node"], json!(">=24"));
        assert_eq!(
            f["shell_env"],
            json!({"apiBase": "gateway.url", "oidcIssuer": "oidc.issuer"})
        );
        assert_eq!(f["shell_sign_in_redirect"], json!(["/callback"]));
        assert_eq!(f["carries"]["@acme/shell"], json!("1.2.0"));
        assert!(!f.contains_key("frontx_passport_drift"), "{f:?}");
    }

    #[test]
    fn a_passport_that_disagrees_with_its_manifests_is_a_warning_not_a_refusal() {
        let mut f = guessed();
        f.insert(
            "carries".into(),
            json!({"@gears-frontx/react": "0.2.0-alpha.15"}),
        );
        let d = described(
            r#"gdl_version = "1.5"
shell(name = "@acme/shell", version = "1.1.0", signs_in = True,
      carries = {"@gears-frontx/react": "0.2.0-alpha.14"})"#,
        );
        let pkg = r#"{"name": "@acme/shell", "version": "1.2.0"}"#;
        apply_frontx_description(&mut f, Some(&d), false, pkg);
        assert_eq!(f["frontx_described"], json!(true));
        let drift = &f["frontx_passport_drift"];
        assert_eq!(drift["s"], json!("watch"));
        let items: Vec<&str> = drift["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(items.len(), 2, "{items:?}");
        assert!(items.iter().any(|i| i.starts_with("version:")), "{items:?}");
        assert!(
            items.iter().any(|i| i.contains("0.2.0-alpha.14")),
            "{items:?}"
        );

        // A micro-frontend: its pin and its mfe.json.
        let mut f = guessed();
        f.insert(
            "mfe_extensions".into(),
            json!([{"id": "a", "label": "People", "route": "/people"}]),
        );
        let d = described(
            r#"gdl_version = "1.5"
mfe(frontx = "0.2.0-alpha.15", screens = ["Persons"], mounts = ["/people"], roles = ["people.read"])"#,
        );
        let pkg = r#"{"name": "@acme/people-mfe", "dependencies": {"@gears-frontx/react": "0.2.0-alpha.0"}}"#;
        apply_frontx_description(&mut f, Some(&d), true, pkg);
        assert_eq!(f["mfe_roles"], json!(["people.read"]));
        let items = f["frontx_passport_drift"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2, "{items:?}");
        assert!(
            items[0].as_str().unwrap().starts_with("frontx:"),
            "{items:?}"
        );
        assert!(
            items[1].as_str().unwrap().starts_with("screens:"),
            "{items:?}"
        );
    }

    /// The descriptions this repository's own frontend carries read, each as
    /// the kind its directory says it is. Read from the checkout rather than
    /// copied into `testdata`, so a copy cannot drift; skipped when the crate
    /// is built without the rest of the repository beside it.
    #[test]
    fn this_repositorys_frontx_descriptions_read() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../studio-frontend");
        let Ok(shell) = std::fs::read_to_string(root.join("frontx.gdl")) else {
            return;
        };
        assert_eq!(
            frontx_gdl::read(&shell).unwrap(),
            FrontxDescription::Shell(Box::new(frontx_gdl::ShellPassport {
                identity: frontx_gdl::Identity {
                    name: Some("@gears-frontx/frontx-template-shell".into()),
                    version: Some("0.1.0-alpha.2".into()),
                    description: Some(
                        "Standard FrontX application template — target scaffold for template-side code relocation".into(),
                    ),
                    docs: Vec::new(),
                },
                signs_in: true,
                sign_in_redirect: vec!["/".into()],
                runtime_env: Some("public/env.js".into()),
                env: std::collections::BTreeMap::from([
                    ("DISCORD_URL".to_string(), "discord.url".to_string()),
                    ("OIDC_CLIENT_ID".to_string(), "oidc.client_id".to_string()),
                    ("OIDC_ISSUER".to_string(), "oidc.issuer".to_string()),
                ]),
                build_env: vec![
                    "VITE_DISCORD_URL".into(),
                    "VITE_OIDC_CLIENT_ID".into(),
                    "VITE_OIDC_ISSUER".into(),
                ],
                node: Some("24".into()),
                package_manager: Some("npm".into()),
                build: Some("npm run build".into()),
                output: Some("dist".into()),
                base: Some("/".into()),
                api_prefix: Some("/cf/".into()),
                carries: Some(std::collections::BTreeMap::from([
                    ("@gears-frontx/api".to_string(), "0.3.0".to_string()),
                    ("@gears-frontx/auth".to_string(), "0.2.0-alpha.3".to_string()),
                    ("@gears-frontx/framework".to_string(), "0.2.0-alpha.16".to_string()),
                    ("@gears-frontx/frontx-template-shell".to_string(), "0.1.0-alpha.2".to_string()),
                    ("@gears-frontx/gts-plugin".to_string(), "0.4.0".to_string()),
                    ("@gears-frontx/i18n".to_string(), "0.2.0-alpha.2".to_string()),
                    ("@gears-frontx/mfes".to_string(), "0.4.0".to_string()),
                    ("@gears-frontx/react".to_string(), "0.2.0-alpha.15".to_string()),
                    ("@gears-frontx/routing".to_string(), "0.4.0".to_string()),
                    ("@gears-frontx/state".to_string(), "0.2.0-alpha.4".to_string()),
                    ("@gears-frontx/studio".to_string(), "0.2.0-alpha.3".to_string()),
                    ("@gears-frontx/ui-kit".to_string(), "0.4.10".to_string()),
                ])),
            }))
        );
        let packages = root.join("src-app/mfe_packages");
        let mut read = 0;
        for entry in std::fs::read_dir(&packages).unwrap() {
            let dir = entry.unwrap().path();
            if !dir.join("package.json").exists() {
                continue;
            }
            let body = std::fs::read_to_string(dir.join("frontx.gdl"))
                .unwrap_or_else(|_| panic!("{} has no frontx.gdl", dir.display()));
            let d = frontx_gdl::read(&body).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            let has_mfe_json = dir.join("mfe.json").exists();
            match d {
                FrontxDescription::Mfe(_) => assert!(has_mfe_json, "{}", dir.display()),
                FrontxDescription::Library(_) => assert!(!has_mfe_json, "{}", dir.display()),
                FrontxDescription::Shell(_) => panic!("{} is not a shell", dir.display()),
            }
            read += 1;
        }
        assert!(read >= 2, "{read}");
    }

    /// Every `package.json` in `constructorfabric/gears-frontx` at `develop`,
    /// as the git trees API returns it (verbatim, minus `node_modules`), plus a
    /// couple of build-output and vendored paths to prove they are dropped.
    ///
    /// Worth spelling out, because the shape is not the obvious one: the two
    /// scaffolding templates sit at the repository ROOT, `template-shell` keeps
    /// six real `@gears-frontx/*` packages under its own `packages/`, and both
    /// templates declare their `src-app/**` bodies as npm workspaces — which is
    /// what made those bodies look like components.
    fn frontx_tree() -> Vec<&'static str> {
        vec![
            "package.json",
            "internal/depcruise-config/package.json",
            "internal/eslint-config/package.json",
            "internal/test-support/package.json",
            "packages/api/package.json",
            "packages/cli/package.json",
            "packages/cyber-pilot-kit-frontx/package.json",
            "packages/gts-plugin/package.json",
            "packages/mfes/package.json",
            "packages/telemetry/package.json",
            "packages/ui-kit/package.json",
            "packages/ui-kit/src/index.ts",
            "packages/ui-kit/src/button.test.tsx",
            "template-shell/package.json",
            "template-shell/packages/auth/package.json",
            "template-shell/packages/framework/package.json",
            "template-shell/packages/i18n/package.json",
            "template-shell/packages/react/package.json",
            "template-shell/packages/state/package.json",
            "template-shell/packages/studio/package.json",
            "template-mfe/package.json",
            // Generated-skeleton bodies and verification fixtures: what the
            // templates PRODUCE, not components of the repository.
            "template-mfe/src-app/mfe_packages/_blank-mfe/package.json",
            "template-mfe/src-app/mfe_packages/demo-mfe/package.json",
            "template-mfe/src-app/mfe_packages/widgets-fixture-a/package.json",
            "template-mfe/src-app/mfe_packages/widgets-fixture-b/package.json",
            "template-design-guardrails/src-app/verify_packages/design-verify/package.json",
            // Never components.
            "packages/ui-kit/node_modules/react/package.json",
            "packages/ui-kit/dist/package.json",
        ]
    }

    #[test]
    fn manifest_paths_skip_vendored_and_built_output() {
        let tree = frontx_tree();
        let got = frontx_manifest_paths(&tree);
        assert!(!got.iter().any(|p| p.contains("node_modules")));
        assert!(!got.iter().any(|p| p.contains("/dist/")));
        // Shallowest first, so the workspace root is seen before its packages.
        assert_eq!(got.first(), Some(&"package.json"));
    }

    /// The `src-app` rule: a template's generated skeleton is not a set of
    /// components, while the packages beside it are -- and so are the
    /// micro-frontends in its `mfe_packages`, which is what the frontend
    /// constructor offers (ADR-0050).
    #[test]
    fn generated_app_skeletons_are_not_components() {
        let tree = frontx_tree();
        let got = frontx_manifest_paths(&tree);
        assert!(
            !got.contains(
                &"template-design-guardrails/src-app/verify_packages/design-verify/package.json"
            ),
            "a verification package is skeleton, not a component"
        );
        for mfe in [
            "template-mfe/src-app/mfe_packages/_blank-mfe/package.json",
            "template-mfe/src-app/mfe_packages/demo-mfe/package.json",
            "template-mfe/src-app/mfe_packages/widgets-fixture-a/package.json",
            "template-mfe/src-app/mfe_packages/widgets-fixture-b/package.json",
        ] {
            assert!(got.contains(&mfe), "micro-frontend skipped: {mfe}");
        }
        // The six real packages the shell template carries are kept.
        for kept in [
            "template-shell/packages/auth/package.json",
            "template-shell/packages/framework/package.json",
            "template-shell/packages/i18n/package.json",
            "template-shell/packages/react/package.json",
            "template-shell/packages/state/package.json",
            "template-shell/packages/studio/package.json",
        ] {
            assert!(got.contains(&kept), "not kept: {kept}");
        }
    }

    #[test]
    fn manifest_paths_include_root_level_templates() {
        let tree = frontx_tree();
        let got = frontx_manifest_paths(&tree);
        assert!(got.contains(&"template-shell/package.json"));
        assert!(got.contains(&"template-mfe/package.json"));
        assert!(got.contains(&"packages/ui-kit/package.json"));
    }

    #[test]
    fn workspace_root_is_a_container_and_a_package_is_not() {
        assert!(is_workspace_container(
            r#"{"name":"gears-frontx","workspaces":["packages/*"]}"#
        ));
        assert!(is_workspace_container(
            r#"{"name":"root","workspaces":{"packages":["packages/*"]}}"#
        ));
        assert!(!is_workspace_container(
            r#"{"name":"@gears-frontx/ui-kit","version":"0.4.0-alpha.1"}"#
        ));
        // Malformed JSON is not a container — the caller decides what to do
        // with a package it could not parse.
        assert!(!is_workspace_container("not json"));
    }

    #[test]
    fn refs_are_normalised_to_what_the_github_api_accepts() {
        // What a person types after looking at `git branch -a`.
        assert_eq!(normalize_ref("origin/develop"), "develop");
        assert_eq!(normalize_ref("refs/heads/main"), "main");
        assert_eq!(normalize_ref("refs/remotes/origin/develop"), "develop");
        // Plain names and empties.
        assert_eq!(normalize_ref("develop"), "develop");
        assert_eq!(normalize_ref("  main  "), "main");
        assert_eq!(normalize_ref(""), "HEAD");
        // A branch that merely starts with the word is left alone.
        assert_eq!(normalize_ref("originals"), "originals");
    }

    /// Every `package.json` and `mfe.json` in
    /// `constructorfabric/gears-frontx-templates` at `main` (2026-10-28), as
    /// the trees API lists them: the repository the frontend constructor
    /// suggests as its first FrontX source.
    fn frontx_templates_tree() -> Vec<&'static str> {
        vec![
            "package.json",
            "template-design-guardrails/src-app/verify_packages/design-verify/package.json",
            "template-mfe/package.json",
            "template-mfe/src-app/mfe_packages/_blank-mfe/mfe.json",
            "template-mfe/src-app/mfe_packages/_blank-mfe/package.json",
            "template-mfe/src-app/mfe_packages/demo-mfe/mfe.json",
            "template-mfe/src-app/mfe_packages/demo-mfe/package.json",
            "template-mfe/src-app/mfe_packages/widgets-fixture-a/mfe.json",
            "template-mfe/src-app/mfe_packages/widgets-fixture-a/package.json",
            "template-mfe/src-app/mfe_packages/widgets-fixture-b/mfe.json",
            "template-mfe/src-app/mfe_packages/widgets-fixture-b/package.json",
            "template-shell/__tests__/build/fixtures/shared-chunk-css/mfe.json",
            "template-shell/package.json",
            "template-shell/packages/auth/package.json",
            "template-shell/packages/framework/package.json",
            "template-shell/packages/i18n/package.json",
            "template-shell/packages/react/package.json",
            "template-shell/packages/state/package.json",
            "template-shell/packages/studio/package.json",
        ]
    }

    /// The micro-frontends sit in a subfolder (`template-mfe/src-app/...`),
    /// not at the root: the scan finds them there.
    #[test]
    fn micro_frontends_in_a_nested_app_are_found() {
        let tree = frontx_templates_tree();
        let got = frontx_manifest_paths(&tree);
        let mfes: Vec<&str> = got
            .iter()
            .copied()
            .filter(|p| p.contains("/mfe_packages/"))
            .collect();
        assert_eq!(
            mfes,
            [
                "template-mfe/src-app/mfe_packages/_blank-mfe/package.json",
                "template-mfe/src-app/mfe_packages/demo-mfe/package.json",
                "template-mfe/src-app/mfe_packages/widgets-fixture-a/package.json",
                "template-mfe/src-app/mfe_packages/widgets-fixture-b/package.json",
            ]
        );
        assert!(!got.iter().any(|p| p.contains("verify_packages")));
    }

    /// This repository's own frontend: `studio-frontend/src-app/mfe_packages/*`,
    /// the screens the portal is made of, plus the shared library they call
    /// the backend through.
    #[test]
    fn this_repositorys_micro_frontends_are_found() {
        let tree = [
            "studio-frontend/package.json",
            "studio-frontend/packages/react/package.json",
            "studio-frontend/src-app/mfe_packages/people-mfe/package.json",
            "studio-frontend/src-app/mfe_packages/people-mfe/mfe.json",
            "studio-frontend/src-app/mfe_packages/projects-mfe/package.json",
            "studio-frontend/src-app/mfe_packages/shared/package.json",
            "studio-frontend/src-app/mfe_packages/people-mfe/node_modules/x/package.json",
            "studio-frontend/src-app/mfe_packages/people-mfe/dist/package.json",
        ];
        let got = frontx_manifest_paths(&tree);
        assert_eq!(
            got,
            [
                "studio-frontend/package.json",
                "studio-frontend/packages/react/package.json",
                "studio-frontend/src-app/mfe_packages/people-mfe/package.json",
                "studio-frontend/src-app/mfe_packages/projects-mfe/package.json",
                "studio-frontend/src-app/mfe_packages/shared/package.json",
            ]
        );
    }

    #[test]
    fn only_mfe_packages_is_let_through_src_app() {
        assert!(!skip_path("src-app/mfe_packages/a/package.json"));
        assert!(!skip_path("app/src-app/mfe_packages/a/src/api/x.ts"));
        assert!(skip_path("src-app/verify_packages/a/package.json"));
        assert!(skip_path("src-app/package.json"));
        assert!(skip_path(
            "src-app/mfe_packages/a/node_modules/b/package.json"
        ));
        assert!(skip_path(
            "packages/cli/fixtures/src-app/mfe_packages/a/package.json"
        ));
    }

    #[test]
    fn skipped_segments_match_whole_directories_only() {
        assert!(skip_path("packages/x/node_modules/y/package.json"));
        assert!(skip_path("dist/package.json"));
        // A package whose NAME contains a skipped word is still a package.
        assert!(!skip_path("packages/dist-utils/package.json"));
        assert!(!skip_path("packages/ui-kit/package.json"));
    }

    #[test]
    fn a_repository_source_says_what_it_contributes() {
        assert_eq!(RepoMode::parse("kits"), RepoMode::Kits);
        assert_eq!(RepoMode::parse("kit"), RepoMode::Kits);
        assert_eq!(RepoMode::parse("frontx"), RepoMode::Frontx);
        // Anything unrecognised is a gear repository, which is also what a
        // caller that sends no mode at all means.
        assert_eq!(RepoMode::parse(""), RepoMode::Gears);
        assert_eq!(RepoMode::parse("something-else"), RepoMode::Gears);
    }

    #[test]
    fn a_manifest_field_is_read_off_the_top_level() {
        let body = "slug = \"sdlc\"\nname = \"Software Delivery Lifecycle\"\n";
        assert_eq!(toml_string(body, "slug").as_deref(), Some("sdlc"));
        assert_eq!(
            toml_string(body, "name").as_deref(),
            Some("Software Delivery Lifecycle")
        );
        assert_eq!(toml_string(body, "publisher"), None);
    }

    #[test]
    fn a_field_inside_a_table_is_not_a_top_level_field() {
        // `[install] slug = ...` is a different key. Reading it as the kit's
        // own slug would name the kit after one of its sections.
        let body = "name = \"Kit\"\n\n[install]\nslug = \"not-the-kit\"\n";
        assert_eq!(toml_string(body, "name").as_deref(), Some("Kit"));
        assert_eq!(toml_string(body, "slug"), None);
    }

    #[test]
    fn an_empty_value_reads_as_absent() {
        // `publisher = ""` is a field somebody left blank, not a publisher
        // whose name happens to be the empty string.
        assert_eq!(toml_string("publisher = \"\"\n", "publisher"), None);
    }

    #[test]
    fn a_gear_toml_declares_its_capabilities() {
        let parsed = parse_gear_toml(
            "[gear]\nname = \"AuthN\"\ncapabilities = [\"auth\", 'authz'] # what it provides\n",
        );
        assert_eq!(
            parsed.capabilities,
            Some(vec!["auth".to_string(), "authz".to_string()])
        );
        assert_eq!(parse_gear_toml("[gear]\nname = \"x\"\n").capabilities, None);
        // Only the [gear] table speaks for the gear.
        assert_eq!(
            parse_gear_toml("[gear]\nname = \"x\"\n[metadata]\ncapabilities = [\"billing\"]\n")
                .capabilities,
            None
        );
    }

    /// What a product is made of is what it depends on at run time: renames
    /// resolved, workspace inheritance read, dev and build tables left out.
    #[test]
    fn a_manifest_names_its_runtime_dependencies() {
        let body = r#"
[package]
name = "studio-backend"

[dependencies]
cf-gears-api-gateway = { workspace = true }
authn = { package = "cf-gears-authn-resolver", version = "0.1" }
serde.workspace = true
"cf-gears-credstore" = "0.2"   # quoted key

[dependencies.cf-gears-file-storage]
version = "0.1"

[target.'cfg(unix)'.dependencies]
cf-gears-nodes-registry = "0.1"

[dev-dependencies]
cf-gears-test-support = "0.1"

[build-dependencies]
cc = "1"

[workspace.dependencies]
cf-gears-types-registry = { git = "https://github.com/x/y" }
"#;
        assert_eq!(
            cargo_dependency_names(body),
            [
                "cf-gears-api-gateway",
                "cf-gears-authn-resolver",
                "cf-gears-credstore",
                "cf-gears-file-storage",
                "cf-gears-nodes-registry",
                "cf-gears-types-registry",
                "serde",
            ]
        );
    }

    // ---- which crate a gear directory is -----------------------------------

    /// The shape of `gears-rust` for the gears the old `cf-gears-<dir>` guess
    /// got wrong, checked against the Gearbox engine's catalogue of the same
    /// corpus (`package.crate_name` / `package.path`).
    fn rust_tree() -> Vec<&'static str> {
        vec![
            "gears/bss/ledger/gear.toml",
            "gears/bss/ledger/ledger/Cargo.toml",
            "gears/bss/ledger/ledger-sdk/Cargo.toml",
            "gears/bss/rate-provider/gear.toml",
            "gears/bss/rate-provider/rate-provider/Cargo.toml",
            "gears/bss/rate-provider/plugins/ecb-plugin/gear.toml",
            "gears/bss/rate-provider/plugins/ecb-plugin/Cargo.toml",
            "gears/chat-engine/gear.toml",
            "gears/chat-engine/chat-engine/Cargo.toml",
            "gears/chat-engine/chat-engine-sdk/Cargo.toml",
            "gears/chat-engine/chat-engine/tests/fixtures/Cargo.toml",
            "gears/system/api-gateway/gear.toml",
            "gears/system/api-gateway/Cargo.toml",
            "gears/approval-service/gear.toml",
            "gears/approval-service/docs/PRD.md",
        ]
    }

    /// The same corpus after gears-rust#4793 retired gear.toml: each gear.gdl
    /// beside the crate it describes, a plugin compiled into mini-chat's
    /// crate, and a toolkit example.
    fn gdl_tree() -> Vec<&'static str> {
        vec![
            "gears/bss/ledger/ledger/gear.gdl",
            "gears/bss/ledger/ledger/Cargo.toml",
            "gears/bss/ledger/ledger-sdk/Cargo.toml",
            "gears/bss/ledger/docs/PRD.md",
            "gears/bss/rate-provider/rate-provider/gear.gdl",
            "gears/bss/rate-provider/rate-provider/Cargo.toml",
            "gears/bss/rate-provider/plugins/ecb-plugin/gear.gdl",
            "gears/bss/rate-provider/plugins/ecb-plugin/Cargo.toml",
            "gears/chat-engine/chat-engine/gear.gdl",
            "gears/chat-engine/chat-engine/Cargo.toml",
            "gears/chat-engine/chat-engine-sdk/Cargo.toml",
            "gears/system/api-gateway/gear.gdl",
            "gears/system/api-gateway/Cargo.toml",
            "gears/system/event-broker/gear.gdl",
            "gears/system/event-broker/event-broker/Cargo.toml",
            "gears/approval-service/gear.gdl",
            "gears/approval-service/docs/PRD.md",
            "gears/mini-chat/mini-chat/gear.gdl",
            "gears/mini-chat/mini-chat/Cargo.toml",
            "gears/mini-chat/mini-chat/src/infra/plugins/static_audit/gear.gdl",
            "examples/toolkit/api-contracts/api-contracts/gear.gdl",
        ]
    }

    #[test]
    fn a_gear_gdl_makes_the_same_gear_directories_the_gear_toml_did() {
        assert_eq!(
            gear_dirs(&gdl_tree()),
            vec![
                "gears/bss/ledger",
                "gears/bss/rate-provider",
                "gears/bss/rate-provider/plugins/ecb-plugin",
                "gears/chat-engine",
                "gears/system/api-gateway",
                "gears/system/event-broker",
                "gears/approval-service",
                "gears/mini-chat",
            ],
            "a gdl in its crate names the outer directory; src/ and examples/ are not gears"
        );
        // The directories the gear.toml files gave, for the same gears.
        assert_eq!(
            gear_dirs(&rust_tree()),
            vec![
                "gears/bss/ledger",
                "gears/bss/rate-provider",
                "gears/bss/rate-provider/plugins/ecb-plugin",
                "gears/chat-engine",
                "gears/system/api-gateway",
                "gears/approval-service",
            ]
        );
    }

    #[test]
    fn a_gear_described_twice_is_one_gear() {
        let tree = [
            "gears/bss/ledger/gear.toml",
            "gears/bss/ledger/ledger/gear.gdl",
            "gears/audit-log/gear.toml",
            "gears/audit-log/gear.gdl",
        ];
        assert_eq!(
            gear_dirs(&tree),
            vec!["gears/bss/ledger", "gears/audit-log"]
        );
    }

    #[test]
    fn the_crate_is_still_found_from_a_gdl_directory() {
        let tree = gdl_tree();
        let dirs = gear_dirs(&tree);
        assert_eq!(
            gear_manifests("gears/bss/ledger", &dirs, &tree),
            vec![
                "ledger-sdk/Cargo.toml".to_string(),
                "ledger/Cargo.toml".to_string()
            ]
        );
        let named: Vec<(String, String)> = vec![
            (
                "ledger-sdk/Cargo.toml".into(),
                "cf-gears-bss-ledger-sdk".into(),
            ),
            ("ledger/Cargo.toml".into(), "cf-gears-bss-ledger".into()),
        ];
        assert_eq!(
            primary_crate("ledger", &named).as_deref(),
            Some("cf-gears-bss-ledger")
        );
        assert_eq!(
            gear_manifests("gears/bss/rate-provider", &dirs, &tree),
            vec!["rate-provider/Cargo.toml".to_string()],
            "the ECB plugin is its own gear here too"
        );
    }

    #[test]
    fn a_gear_owns_its_manifests_but_not_a_nested_gear_s() {
        let tree = rust_tree();
        let dirs = gear_dirs(&tree);
        assert_eq!(
            gear_manifests("gears/bss/rate-provider", &dirs, &tree),
            vec!["rate-provider/Cargo.toml".to_string()],
            "the ECB plugin has its own gear.toml and names its own crate"
        );
        assert_eq!(
            gear_manifests("gears/chat-engine", &dirs, &tree),
            vec![
                "chat-engine-sdk/Cargo.toml".to_string(),
                "chat-engine/Cargo.toml".to_string()
            ],
            "a fixture crate is not the gear's"
        );
        assert!(gear_manifests("gears/approval-service", &dirs, &tree).is_empty());
    }

    #[test]
    fn the_package_name_is_read_from_the_package_table_only() {
        let body = "[workspace]\nmembers = []\n\n[package]\nname = \"cf-gears-bss-ledger\" # the gear\nversion = \"0.1.0\"\n\n[dependencies]\nname = \"not-this\"\n";
        assert_eq!(
            cargo_package_name(body).as_deref(),
            Some("cf-gears-bss-ledger")
        );
        assert_eq!(cargo_package_name("[workspace]\nmembers = [\"a\"]\n"), None);
    }

    fn named(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(r, n)| (r.to_string(), n.to_string()))
            .collect()
    }

    #[test]
    fn the_gear_is_the_crate_at_its_directory_or_named_like_it() {
        assert_eq!(
            primary_crate(
                "api-gateway",
                &named(&[("Cargo.toml", "cf-gears-api-gateway")])
            )
            .as_deref(),
            Some("cf-gears-api-gateway")
        );
        assert_eq!(
            primary_crate(
                "ledger",
                &named(&[
                    ("ledger-sdk/Cargo.toml", "cf-gears-bss-ledger-sdk"),
                    ("ledger/Cargo.toml", "cf-gears-bss-ledger"),
                ])
            )
            .as_deref(),
            Some("cf-gears-bss-ledger")
        );
        assert_eq!(
            primary_crate(
                "chat-engine",
                &named(&[
                    ("chat-engine-sdk/Cargo.toml", "cf-chat-engine-sdk"),
                    ("chat-engine/Cargo.toml", "cf-chat-engine"),
                ])
            )
            .as_deref(),
            Some("cf-chat-engine"),
            "the crate is not always cf-gears-<dir>"
        );
    }

    #[test]
    fn otherwise_the_only_child_that_is_not_an_sdk_or_nothing() {
        assert_eq!(
            primary_crate(
                "x",
                &named(&[
                    ("core/Cargo.toml", "cf-x-core"),
                    ("x-sdk/Cargo.toml", "cf-x-sdk")
                ])
            )
            .as_deref(),
            Some("cf-x-core")
        );
        assert_eq!(
            primary_crate(
                "x",
                &named(&[("a/Cargo.toml", "cf-a"), ("b/Cargo.toml", "cf-b")])
            ),
            None,
            "two candidates: undecided, not a coin toss"
        );
        assert_eq!(primary_crate("approval-service", &[]), None);
    }

    #[test]
    fn package_json_says_tool_federation_and_private() {
        let cli = package_json_facts(
            r#"{"name":"@gears-frontx/cli","bin":{"frontx":"dist/cli.js"}}"#,
            &[],
        );
        assert!(cli.bin && !cli.mfe);
        let mfe = package_json_facts(
            r#"{"name":"@acme/orders","devDependencies":{"@originjs/vite-plugin-federation":"1"}}"#,
            &[],
        );
        assert!(mfe.mfe);
        let by_file = package_json_facts(
            r#"{"name":"@acme/x","private":true}"#,
            &["mfe.json", "src/a.ts"],
        );
        assert!(by_file.mfe && by_file.private);
        assert_eq!(package_json_facts("nope", &[]), PackageFacts::default());
    }

    #[test]
    fn a_template_manifest_is_not_a_package() {
        assert!(is_template_manifest(
            r#"{"name":"@gears-frontx/{{mfeName}}-mfe","version":"0.0.0"}"#
        ));
        assert!(!is_template_manifest(
            r#"{"name":"@gears-frontx/ui-kit","version":"0.4.0"}"#
        ));
        assert!(!is_template_manifest("not json"));
    }

    // ---- gear.gdl -----------------------------------------------------------

    /// `gears/system/authn-resolver/authn-resolver/gear.gdl` from
    /// gears-rust#4793, with a comment that must not be read.
    const AUTHN_RESOLVER_GDL: &str = r#"# Gearbox product metadata for the authn-resolver gear.
#
# description = "not this one: a comment"

gear(
    maturity = "preview",
    name = "Authentication Resolver",
    description = "Authentication primitives with pluggable token validation backends.",
    category = "core-platform-integration",
    visibility = "internal",

    package = cargo(
        crate_name = "cf-gears-authn-resolver",
        lib = "authn_resolver",
        path = ".",
    ),

    sdk = cargo(
        crate_name = "cf-gears-authn-resolver-sdk",
        lib = "authn_resolver_sdk",
        path = "../authn-resolver-sdk",
    ),

    extension_points = [
        extension_point("cf.core.authn_resolver.plugin.v1~", trait = "AuthNResolverPluginClient"),
    ],

    config_schema = config(exposes = ["vendor"]),
)
"#;

    #[test]
    fn a_gear_gdl_gives_the_fields_a_gear_toml_did() {
        let parsed = parse_gear_gdl(AUTHN_RESOLVER_GDL);
        assert_eq!(
            parsed.description.as_deref(),
            Some("Authentication primitives with pluggable token validation backends.")
        );
        assert_eq!(
            parsed.category.as_deref(),
            Some("core-platform-integration")
        );
        assert_eq!(parsed.maturity.as_deref(), Some("preview"));
        assert_eq!(
            parsed.extension_points,
            ["cf.core.authn_resolver.plugin.v1~"]
        );
        assert_eq!(parsed.extension_point, Some(true));
        assert_eq!(parsed.is_plugin, Some(false));
        assert_eq!(parsed.implements, None);
    }

    #[test]
    fn a_plugin_gdl_says_what_it_implements_under_either_name() {
        let parsed = parse_gear_gdl(
            r#"gear(
    maturity = "preview",
    package = cargo(crate_name = "cf-gears-oidc-authn-plugin", lib = "oidc_authn_plugin", path = "."),
    implements = "cf.core.authn_resolver.plugin.v1~",
    config_schema = config(exposes = ["vendor", "priority"]),
)"#,
        );
        assert_eq!(
            parsed.implements.as_deref(),
            Some("cf.core.authn_resolver.plugin.v1~")
        );
        assert_eq!(parsed.is_plugin, Some(true));
        assert_eq!(parsed.extension_point, Some(false));
        // The keyword before gearbox#2.
        let older = parse_gear_gdl(r#"gear(fills = "cf.core.x.plugin.v1~")"#);
        assert_eq!(older.implements.as_deref(), Some("cf.core.x.plugin.v1~"));
        // The engine's scaffold writes it as a comment when no host is chosen.
        let commented = parse_gear_gdl(
            "gear(\n    maturity = \"experimental\",\n    # implements = \"cf.core.x.plugin.v1~\",\n)\n",
        );
        assert_eq!(commented.implements, None);
    }

    #[test]
    fn only_the_gears_own_arguments_are_read() {
        // A nested `description` belongs to the call it sits in, and a spec
        // can be named as well as positional.
        let parsed = parse_gear_gdl(
            r#"gear(maturity = "design", id = "bss-rating",
    serves = [endpoint(name = "rest", description = "not the gear's")],
    extension_points = [extension_point(trait = "T", spec = "cf.bss.x.plugin.v1~")],
    description = "Escaped \"quotes\" stay.")"#,
        );
        assert_eq!(parsed.maturity.as_deref(), Some("design"));
        assert_eq!(
            parsed.description.as_deref(),
            Some("Escaped \"quotes\" stay.")
        );
        assert_eq!(parsed.extension_points, ["cf.bss.x.plugin.v1~"]);
    }

    #[test]
    fn a_gdl_1_0_design_reads_as_design_and_its_source_is_not_its_own() {
        // As gears-rust writes it since GDL 1.0: the strings inside
        // `git(...)` are the source's, not the gear's.
        let parsed = parse_gear_gdl(
            r#"gear(
    gdl_version = "1.0",
    source = git(url = "https://github.com/o/gears-rust", path = "gears/approval-service"),
    implementation = "design",
    name = "Approval Service",
    description = "Generic approval workflow.",
)"#,
        );
        assert_eq!(parsed.maturity.as_deref(), Some("design"));
        assert_eq!(
            parsed.description.as_deref(),
            Some("Generic approval workflow.")
        );
        let built = parse_gear_gdl(
            r#"gear(gdl_version = "1.0", maturity = "preview", implementation = "in-progress")"#,
        );
        assert_eq!(built.maturity.as_deref(), Some("preview"));
    }

    #[test]
    fn the_gdl_wins_and_the_toml_fills_its_gaps() {
        let gdl = parse_gear_gdl(r#"gear(maturity = "experimental", name = "Audit Log")"#);
        let toml = parse_gear_toml(
            "[gear]\nname = \"Audit Log\"\ndescription = \"Audit trail.\"\n\
             category = \"bss\"\nis_plugin = true\n",
        );
        let merged = gdl.or(toml);
        assert_eq!(merged.description.as_deref(), Some("Audit trail."));
        assert_eq!(merged.category.as_deref(), Some("bss"));
        assert_eq!(merged.maturity.as_deref(), Some("experimental"));
        // The gdl implements nothing, and the gdl is the description.
        assert_eq!(merged.is_plugin, Some(false));
    }

    #[test]
    fn a_read_is_keyed_by_its_address_and_old_keys_become_the_same_key() {
        let new = address_key("Constructorfabric/Studio-Web", "main");
        assert_eq!(new, "constructorfabric/studio-web@main");
        for old in [
            "a9e9f2c4-b9c7-4023-8ab0-69d3c1d46362/Some(2aaca5b5-0000-4000-8000-000000000001)/constructorfabric/studio-web@main",
            "a9e9f2c4-b9c7-4023-8ab0-69d3c1d46362/Some(a8bf6f82-c3ea-4641-8ec5-ff5d815abded)/constructorfabric/studio-web@main",
            "a9e9f2c4-b9c7-4023-8ab0-69d3c1d46362/None/constructorfabric/studio-web@main",
        ] {
            assert_eq!(canonical_repo_key(old), new, "{old}");
        }
        assert_eq!(canonical_repo_key(&new), new);
        assert_eq!(canonical_repo_key("k"), "k");
    }

    #[test]
    fn a_service_passport_is_a_component_with_its_paths_from_the_root() {
        let tree = ["theia/service.gdl", "theia/Dockerfile", "theia/README.md"];
        let body = "gdl_version = \"1.6\"\nservice(name = \"studio-theia\", dockerfile = \"Dockerfile\", context = \"..\", ports = {\"http\": 3000})\n";
        let g =
            passport_component("o/r", "main", "theia/service.gdl", "theia", body, &tree).unwrap();
        assert_eq!(g.crate_name, "studio-theia");
        assert_eq!(g.kind.as_deref(), Some("service"));
        let p = g.payload.unwrap();
        assert_eq!(p["dockerfile"], "theia/Dockerfile");
        assert_eq!(p["context"], ".");
        assert_eq!(p["ports"]["http"], 3000);
        assert_eq!(p["docs"], json!(["theia/README.md"]));
        assert_eq!(p["passport_path"], "theia/service.gdl");
    }

    /// The `kit.gdl` [`a_kit_passport_finds_the_manifest_beside_it`] reads.
    const SDLC_KIT_GDL: &str = "gdl_version = \"1.6\"\nkit(name = \"sdlc\", version = \"1.0.0\", docs = [\"../../README.md\"])\n";

    /// What the core's reader makes of [`SDLC_KIT_GDL`]; any other passport
    /// does not read here.
    fn read_sdlc(
        src: &str,
    ) -> std::result::Result<studio_kit_ports::kit_registry::KitPassport, String> {
        if src != SDLC_KIT_GDL {
            return Err("only the sdlc kit's passport reads in these tests".to_string());
        }
        Ok(studio_kit_ports::kit_registry::KitPassport {
            name: "sdlc".to_string(),
            version: Some("1.0.0".to_string()),
            docs: vec!["../../README.md".to_string()],
            ..Default::default()
        })
    }

    fn no_claims(_: &str) -> Vec<studio_kit_ports::kit_registry::GearClaims> {
        Vec::new()
    }

    fn no_tools() -> Vec<(&'static str, studio_kit_ports::mcp::Tool)> {
        Vec::new()
    }

    // The core's kit registry, as this crate's tests have it. A kit's crate
    // links no core, and without one `studio_kit_ports::kit_registry` reads
    // no passport. Reading a `kit.gdl` is the core's, tested there
    // (`kit_registry::kit_gdl`); what the catalogue makes of the passport is
    // this crate's. No gear has claims or tools, as with no core.
    inventory::submit! {
        studio_kit_ports::kit_registry::KitRegistryCore {
            read_passport: read_sdlc,
            gear_claims: no_claims,
            tools_by_gear: no_tools,
        }
    }

    #[test]
    fn a_kit_passport_finds_the_manifest_beside_it() {
        let tree = ["kits/sdlc/kit.gdl", "kits/sdlc/.cf-studio-kit.toml"];
        let g = passport_component(
            "o/r",
            "main",
            "kits/sdlc/kit.gdl",
            "kits/sdlc",
            SDLC_KIT_GDL,
            &tree,
        )
        .unwrap();
        let p = g.payload.unwrap();
        assert_eq!(p["slug"], "sdlc");
        assert_eq!(p["manifest_path"], "kits/sdlc/.cf-studio-kit.toml");
        assert_eq!(p["docs"], json!(["README.md"]));
        assert_eq!(p["version"], "1.0.0");
    }

    #[test]
    fn passports_are_found_anywhere_but_in_vendored_trees() {
        let tree = [
            "a/b/service.gdl",
            "kit.gdl",
            "node_modules/x/service.gdl",
            "a/service.gdl.bak",
        ];
        assert_eq!(passport_paths(&tree), vec!["kit.gdl", "a/b/service.gdl"]);
    }

    #[test]
    fn documents_fall_back_to_the_readme_beside_the_component() {
        let tree = ["pkg/README.md", "pkg/docs/x.md", "README.md"];
        assert_eq!(docs_of("pkg", &[], &tree), vec!["pkg/README.md"]);
        assert_eq!(docs_of("", &[], &tree), vec!["README.md"]);
        assert_eq!(
            docs_of(
                "pkg",
                &["docs/x.md".into(), "../../escape.md".into()],
                &tree
            ),
            vec!["pkg/docs/x.md"]
        );
        assert!(docs_of("other", &[], &tree).is_empty());
    }

    #[test]
    fn a_host_has_plugins_when_another_gear_implements_its_point() {
        let gear = |name: &str, fields: Value| RepoGear {
            crate_name: name.to_string(),
            description: None,
            source_repo: "constructorfabric/gears-rust".to_string(),
            fields,
            uml: Vec::new(),
            kind: None,
            category: None,
            payload: None,
            dir: None,
            crates: Vec::new(),
        };
        let mut gears = vec![
            gear(
                "cf-gears-authn-resolver",
                json!({"extpoint_specs": ["cf.core.authn_resolver.plugin.v1~"]}),
            ),
            gear(
                "cf-gears-oidc-authn-plugin",
                json!({"implements": "cf.core.authn_resolver.plugin.v1~"}),
            ),
            gear(
                "cf-gears-bss-ledger",
                json!({"extpoint_specs": ["cf.bss.rate_provider.plugin.v1~"]}),
            ),
            gear(
                "cf-gears-credstore",
                json!({"extpoint_specs": ["cf.core.credstore.plugin.v1~"], "plugins": {"b": "yes"}}),
            ),
            gear("cf-gears-api-gateway", json!({})),
            gear(
                "cf-gears-mini-chat",
                json!({"extpoint_specs": ["cf.core.mini_chat_audit.plugin.v1~"]}),
            ),
        ];
        attach_plugins(
            &mut gears,
            &["cf.core.mini_chat_audit.plugin.v1~".to_string()],
        );
        let plugins = |i: usize| {
            gears[i]
                .fields
                .get("plugins")
                .and_then(|v| v.get("b"))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        assert_eq!(plugins(0).as_deref(), Some("yes"));
        assert_eq!(plugins(2).as_deref(), Some("no"));
        assert_eq!(
            plugins(3).as_deref(),
            Some("yes"),
            "a gear.toml's own answer is kept"
        );
        assert_eq!(plugins(4), None, "no extension point, nothing to say");
        assert_eq!(
            plugins(5).as_deref(),
            Some("yes"),
            "a plugin compiled into the host's crate counts"
        );
    }

    #[test]
    fn a_plugin_inside_its_hosts_crate_is_found_but_is_not_a_gear() {
        let tree = gdl_tree();
        assert_eq!(
            in_crate_plugin_gdls(&tree),
            ["gears/mini-chat/mini-chat/src/infra/plugins/static_audit/gear.gdl"]
        );
    }

    #[test]
    fn a_gear_with_its_own_extension_point_is_a_host_even_when_it_implements_one() {
        // gears/bss/rate-provider/rate-provider/gear.gdl, trimmed.
        let parsed = parse_gear_gdl(
            r#"gear(maturity = "preview",
    implements = "cf.bss.rate_provider.plugin.v1~",
    extension_points = [extension_point("cf.bss.rate_provider_source.plugin.v1~", trait = "RateSource")])"#,
        );
        assert_eq!(parsed.is_plugin, Some(false));
        assert_eq!(
            parsed.implements.as_deref(),
            Some("cf.bss.rate_provider.plugin.v1~")
        );
        assert_eq!(parsed.extension_point, Some(true));
    }
}
