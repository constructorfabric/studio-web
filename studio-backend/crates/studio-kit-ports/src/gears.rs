//! The gears a project's product is built from, as kits ask each other about
//! them (ADR-0079 Amendment 4, "How kits depend on each other"): contracts
//! between kits, each answered on the ClientHub by the kit that keeps the
//! data and absent without it.
//!
//! - [`GearEngine`]: the Gearbox engine and the corpus of gears it reads --
//!   what each gear's `gear.gdl` says, the gears a set needs to resolve, a
//!   checkout of a gear repository. Answered by the kit that runs the engine
//!   (the product kit's studio-product) when the deployment configures one.
//! - [`ProjectGears`]: a project's gear repository and the gears its product
//!   picks, as recorded. Answered by the kit that keeps a project's product.
//! - [`GearWrites`]: a gear written into a repository -- declared (its
//!   manifest), scaffolded (a new gear's skeleton) or contributed (its files,
//!   with a pull request), and a version tagged. Answered by the kit that
//!   writes gears (studio-product).
//! - [`OrganizationGearRepository`]: an organization's gear repository, where
//!   a new gear goes when its project has none. Answered by the kit that
//!   keeps the organization's registry (the components kit's
//!   studio-components-catalog).
//!
//! A consumer resolves each when it uses it ([`engine`], `hub.get`), so it does
//! not depend on the order gears start in; without the provider it gets no
//! data and works without that feature. No kit's crate names another's.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::catalogue::EngineChange;
use crate::product::{DeclarationFile, DeclarationWritten, PullRequestText};
use crate::project::RepositoryTarget;
use crate::reach::Reached;

/* ── The engine and its corpus ── */

/// A gear repository the engine can check out: a root of its corpus, or a
/// catalogue source whose files another kit reads.
#[derive(Clone)]
pub struct CorpusSource {
    /// `owner/repo@ref`, as a person reads it.
    pub label: String,
    /// Namespaces the checkout directory, so two sources never share one.
    pub key: String,
    pub repo: String,
    pub url: String,
    pub username: String,
    /// Held in memory only, for the refresh fetch; never logged or returned.
    pub token: String,
    pub git_ref: String,
    /// A project source's one checkout on this server. Set, the copy under
    /// the engine's working directory is filled from it, at the commit its
    /// last sync read, from the local disk alone: `url` and `token` then only
    /// name the repository, and the provider is never fetched for it.
    pub local: Option<PathBuf>,
}

/// The Gearbox engine, over the platform's corpus: its gear repositories
/// (ADR-0046), which an organization's sync never changes.
#[async_trait]
pub trait GearEngine: Send + Sync + 'static {
    /// The engine's working directory, where a reader may keep a cache file
    /// of its own beside the checkouts.
    fn workdir(&self) -> PathBuf;

    /// The corpus as a label: each root's `owner/repo@ref`.
    fn corpus_label(&self) -> String;

    /// The engine's catalogue of every gear in the corpus, as it answers it,
    /// and the commit it was read at.
    async fn catalogue_json(&self) -> anyhow::Result<(Arc<Value>, Option<String>)>;

    /// What the engine knows about each gear, keyed by crate name, as
    /// profile fields; with the corpus label it was read from.
    async fn facts(&self) -> anyhow::Result<(String, BTreeMap<String, Value>)>;

    /// What the engine would add to `gears` for them to resolve, and what it
    /// says cannot run, with no configuration set on them.
    async fn complete(&self, gears: &[String]) -> anyhow::Result<Vec<EngineChange>>;

    /// `source` checked out (cloned, or brought to its ref) under the
    /// engine's working directory: the directory.
    async fn checkout(&self, source: &CorpusSource) -> anyhow::Result<PathBuf>;

    /// `source`'s checkout as the last [`Self::checkout`] left it, without
    /// fetching; `None` when there is none yet.
    fn checkout_as_is(&self, source: &CorpusSource) -> Option<PathBuf>;

    /// `router` with the platform's gear repositories read into the engine on
    /// the way into a route that may run it.
    fn with_gear_roots(&self, router: axum::Router) -> axum::Router;
}

/// The engine `hub` has: `None` when the deployment configures none, or
/// without the kit that runs it.
pub fn engine(hub: &ClientHub) -> Option<Arc<dyn GearEngine>> {
    hub.get::<dyn GearEngine>().ok()
}

/// `router` with the engine's gear repositories read on the way in
/// ([`GearEngine::with_gear_roots`]); `router` unchanged without an engine.
pub fn with_gear_roots(router: axum::Router, hub: &ClientHub) -> axum::Router {
    match engine(hub) {
        Some(engine) => engine.with_gear_roots(router),
        None => router,
    }
}

/* ── A project's gears ── */

/// A project's gears as the kit that keeps its product records them. Read
/// in the project's tenant (`ctx` already reaches it): the records are the
/// kit's own state (ADR-0079 Amendment 3, "Not yet").
#[async_trait]
pub trait ProjectGears: Send + Sync + 'static {
    /// The gear repository connected to a project, as recorded:
    /// `{tenant, connection_id, repo, branch}`. `None` when none is.
    async fn gear_repo(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Value>>;

    /// The gears the project's product picks (crate names or engine ids),
    /// trimmed, blanks dropped. `None` before anything was picked.
    async fn product_gears(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Vec<String>>>;
}

/* ── Writing a gear ── */

/// Existing code to declare a gear: where its manifest goes and what it says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeclarationSpec {
    /// The gear's name, kebab-case: the engine's id for its `gear.gdl`.
    pub name: String,
    /// The directory the manifest is written into: the module's or crate's.
    pub dir: String,
    pub description: String,
    pub category: Option<String>,
    pub capabilities: Vec<String>,
    pub plugin: bool,
}

/// The manifest file a declaration's files carry: `gear.gdl` when one of
/// `paths` is one, else `gear.toml`.
pub fn declaration_manifest(paths: &[&str]) -> &'static str {
    if paths
        .iter()
        .any(|p| *p == "gear.gdl" || p.ends_with("/gear.gdl"))
    {
        "gear.gdl"
    } else {
        "gear.toml"
    }
}

/// A new gear to scaffold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewGear {
    /// The gear's slug: its branch `scaffold/<slug>`, directory and crate.
    pub slug: String,
    pub app_title: Option<String>,
    /// The PRD's opening sentence.
    pub problem: Option<String>,
    pub origin: Option<String>,
    /// One line saying what the gear is, for its manifest description.
    /// `None` falls back to `problem`.
    pub summary: Option<String>,
    /// When to reach for the gear ("Use when ..."), appended to the description.
    pub use_when: Option<String>,
    /// Directory the gear's own goes under (default `gears`).
    pub parent_dir: Option<String>,
    /// `service` (default), `minimal` or `plugin`.
    pub gear_kind: Option<String>,
    pub plugin_host: Option<String>,
    pub plugin_spec: Option<String>,
    /// The subsystem it belongs to; `None` is `platform`.
    pub category: Option<String>,
    /// Capability keys written into its `gear.toml`.
    pub capabilities: Vec<String>,
    /// Open a pull request back into the base branch.
    pub open_pr: bool,
    /// Answer the files only; nothing is written.
    pub dry_run: bool,
}

/// What a scaffold wrote, or -- on a dry run -- would write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScaffoldOutcome {
    pub branch: String,
    /// Empty on a dry run.
    pub commit_sha: String,
    pub pr_url: Option<String>,
    pub files: Vec<DeclarationFile>,
}

/// Why a scaffold did not happen: the request's mistake, or a failure.
#[derive(Debug)]
pub enum ScaffoldFailure {
    Invalid(String),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for ScaffoldFailure {
    fn from(e: anyhow::Error) -> Self {
        Self::Failed(e)
    }
}

/// A gear written into a repository through the target's connection, on a
/// branch off its base branch with a pull request back (or the one already
/// open answered).
///
/// Every write takes the core's proof of the tenant it acts in
/// ([`Reached`], ADR-0079 Amendment 3): the project's, for a repository its
/// connection reaches from there; the organization's, for its gear
/// repository; the platform's, for a contribution to the platform's. The
/// writer acts as [`Reached::acting`] and nothing else, and the core's
/// connector refuses a connection the proven tenant may not use. Each write
/// is provided and refuses, so a writer offers what it does.
#[async_trait]
pub trait GearWrites: Send + Sync + 'static {
    /// The files a declaration writes (`gear.toml`, and `gear.gdl` from the
    /// engine when one is configured). Nothing is written.
    async fn declaration_files(
        &self,
        spec: &DeclarationSpec,
    ) -> anyhow::Result<Vec<DeclarationFile>> {
        let _ = spec;
        anyhow::bail!("this writer does not declare gears")
    }

    /// Declare it (ADR-0041 P3): commit a declaration's `files` onto
    /// `branch` and open a pull request back.
    async fn open_declaration(
        &self,
        reached: &Reached,
        target: &RepositoryTarget,
        branch: &str,
        files: &[DeclarationFile],
        text: &PullRequestText,
    ) -> anyhow::Result<DeclarationWritten> {
        let _ = (reached, target, branch, files, text);
        anyhow::bail!("this writer does not declare gears")
    }

    /// Create a gear (ADR-0042 §2): generate `gear`'s files and -- unless
    /// `dry_run` -- commit them onto `scaffold/<slug>`, with a pull request
    /// when `open_pr`. The engine's corpus is the one of
    /// [`Reached::tenant`]'s organization.
    async fn scaffold_into(
        &self,
        reached: &Reached,
        target: &RepositoryTarget,
        gear: &NewGear,
    ) -> Result<ScaffoldOutcome, ScaffoldFailure> {
        let _ = (reached, target, gear);
        Err(ScaffoldFailure::Failed(anyhow::anyhow!(
            "this writer does not scaffold gears"
        )))
    }

    /// Publish (ADR-0042 §4): commit a gear's `files`, already read and
    /// placed, onto `branch` and open a pull request back.
    async fn contribute(
        &self,
        reached: &Reached,
        target: &RepositoryTarget,
        branch: &str,
        files: &[DeclarationFile],
        text: &PullRequestText,
    ) -> anyhow::Result<DeclarationWritten> {
        let _ = (reached, target, branch, files, text);
        anyhow::bail!("this writer does not contribute gears")
    }

    /// [`Self::contribute`], with `deleted` removed in the same commit: the
    /// pull request Extract opens into the project a gear leaves (ADR-0044).
    /// A writer that cannot delete refuses one that would.
    async fn contribute_changes(
        &self,
        reached: &Reached,
        target: &RepositoryTarget,
        branch: &str,
        files: &[DeclarationFile],
        deleted: &[String],
        text: &PullRequestText,
    ) -> anyhow::Result<DeclarationWritten> {
        if deleted.is_empty() {
            return self.contribute(reached, target, branch, files, text).await;
        }
        anyhow::bail!("this writer cannot delete files")
    }

    /// Tag the tip of the target's base branch as `tag` (Extract's version,
    /// `<gear>/vX.Y.Z`); answers the commit tagged. A tag already there is
    /// not an error.
    async fn tag(
        &self,
        reached: &Reached,
        target: &RepositoryTarget,
        tag: &str,
    ) -> anyhow::Result<String> {
        let _ = (reached, target, tag);
        anyhow::bail!("this writer cannot create tags")
    }
}

/* ── An organization's gear repository ── */

/// An organization's gear repository (ADR-0042 §2), as another kit writes a
/// new gear into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrganizationGearRepo {
    /// The tenant whose catalogue holds the connection: the organization.
    pub tenant: Uuid,
    pub connection_id: Uuid,
    /// `owner/name`.
    pub repo: String,
    /// The branch new gears go back to.
    pub branch: String,
}

impl OrganizationGearRepo {
    /// The repository as a write's target.
    pub fn target(&self) -> RepositoryTarget {
        RepositoryTarget {
            tenant: self.tenant,
            connection_id: Some(self.connection_id),
            repo: self.repo.clone(),
            base_branch: self.branch.clone(),
        }
    }
}

/// Where an organization's new gears go: answered by the kit that keeps its
/// registry.
#[async_trait]
pub trait OrganizationGearRepository: Send + Sync + 'static {
    /// The gear repository of `organization`'s tenant, when it set one; read
    /// as [`Reached::acting`]. `None` when it set none.
    async fn gear_repository(
        &self,
        organization: &Reached,
    ) -> anyhow::Result<Option<OrganizationGearRepo>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_declaration_carrying_a_gear_gdl_names_it_its_manifest() {
        assert_eq!(declaration_manifest(&["src/x/gear.gdl"]), "gear.gdl");
        assert_eq!(declaration_manifest(&["gear.gdl", "gear.toml"]), "gear.gdl");
        assert_eq!(declaration_manifest(&["src/x/gear.toml"]), "gear.toml");
        assert_eq!(declaration_manifest(&["src/x/not-a-gear.gdl"]), "gear.toml");
        assert_eq!(declaration_manifest(&[]), "gear.toml");
    }

    #[test]
    fn an_organization_gear_repo_is_a_target_on_its_own_connection() {
        let repo = OrganizationGearRepo {
            tenant: Uuid::from_u128(7),
            connection_id: Uuid::from_u128(8),
            repo: "acme/gears".into(),
            branch: "main".into(),
        };
        let t = repo.target();
        assert_eq!(t.tenant, Uuid::from_u128(7));
        assert_eq!(t.connection_id, Some(Uuid::from_u128(8)));
        assert_eq!(
            (t.repo.as_str(), t.base_branch.as_str()),
            ("acme/gears", "main")
        );
    }
}
