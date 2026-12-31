//! A project, as a kit's gear reads it: whether the caller reaches it, its
//! Git sources, and a file of a source as the last sync left it.
//!
//! Each is a trait the ClientHub has (`hub.get::<dyn ProjectReach>()`),
//! resolved per use, so a kit's gear does not depend on the order gears
//! start in. Every call takes the caller's `SecurityContext` and a project
//! id: the answer is what that caller may see of that project, and nothing
//! here names an organization's or the platform's layer, so a kit that brings
//! its own types to a level (ADR-0070) reads a project the same way.

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::reach::Reached;

/// Whether a caller reaches a project. Filled by Application model's documents
/// gear (the kit a kit that reads a project's documents requires).
#[async_trait]
pub trait ProjectReach: Send + Sync + 'static {
    /// The project's parent (its organization's workspace), after checking
    /// the caller reaches both. `None` when the caller does not, or there is
    /// no such project: one answer, so a caller learns nothing about a
    /// project not theirs.
    async fn project_workspace(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Option<Uuid>>;
}

/// A source's files at the commit the last sync marked, as
/// [`ProjectSources::synced_tree`] lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedTree {
    /// The full SHA the last sync marked: every path is of this commit, and
    /// [`ProjectSources::synced_texts`] reads at it.
    pub commit: String,
    /// Every file's path from the repository's root, `/`-separated.
    pub files: Vec<String>,
}

/// Which commit of a source [`ProjectSources::snapshot`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotAt<'a> {
    /// The one the last sync marked, as [`ProjectSources::synced_tree`].
    Synced,
    /// The head of a branch, as the source's host has it now. While the host
    /// cannot be asked, as it was last fetched.
    Branch(&'a str),
}

/// A source's files at one commit, as this server holds them. Its calls run
/// `git` and block: read it off the async runtime.
pub trait SourceSnapshot: Send + Sync + 'static {
    /// The full SHA.
    fn commit(&self) -> &str;

    /// When it was committed, in UTC: `2026-12-23T09:00:00Z`.
    fn committed_at(&self) -> &str;

    /// Every file's path from the repository's root, `/`-separated.
    fn files(&self) -> Vec<String>;

    /// A file's bytes; an error of kind `NotFound` when the commit holds no
    /// such file.
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>>;

    /// What this commit changes against `base`, a commit of another snapshot
    /// of the same source: each changed file it holds, with its hunks and
    /// three lines around them.
    fn patches(&self, base: &str) -> anyhow::Result<Vec<(String, String)>>;
}

/// One of a project's Git sources, as [`ProjectSources::sources`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRef {
    /// Its name: the directory it is checked out into, and its name in the
    /// Git proxy (`…/sources/{dir}`).
    pub dir: String,
    /// `owner/repo` (or a GitLab group path) on the provider.
    pub full_path: String,
}

/// A project's Git sources and their checkouts on this server. Filled by the
/// core (studio-organizations), over the project's config and the checkout
/// port the syncing kit fills.
#[async_trait]
pub trait ProjectSources: Send + Sync + 'static {
    /// The project's sources, in the project's order, read with `ctx`.
    /// `None` when it has no config the caller sees, or the config could not
    /// be read (logged by the core).
    async fn sources(&self, ctx: &SecurityContext, project_id: Uuid) -> Option<Vec<SourceRef>>;

    /// The first of `paths` that source `source`'s checkout (the project's
    /// first source when `None`) holds, and its text: its index in `paths`.
    /// Every path is read at one commit, the one the last sync marked, so a
    /// sync that lands between two reads does not mix two commits.
    /// `Ok(None)` when the source is not there, no sync has marked a commit
    /// in it yet (a checkout the IDE cloned is not read at its `HEAD`), or it
    /// holds none of `paths`.
    async fn first_synced_file(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        source: Option<&str>,
        paths: &[&str],
    ) -> anyhow::Result<Option<(usize, String)>>;

    /// Every file of source `source`'s checkout at the commit the last sync
    /// marked (`git ls-tree` of it), and that commit. `Ok(None)` when the
    /// source is not the project's, or no sync has marked a commit in it yet.
    /// A port that predates it answers `Ok(None)` (0.1.1).
    async fn synced_tree(
        &self,
        _ctx: &SecurityContext,
        _project_id: Uuid,
        _source: &str,
    ) -> anyhow::Result<Option<SyncedTree>> {
        Ok(None)
    }

    /// The text of each of `paths` in source `source`'s checkout at `commit`
    /// (a [`SyncedTree::commit`]), in the order asked: one look-up of the
    /// checkout for many files, so a kit that reads a repository's manifests
    /// does not resolve the project's config once per file. A path the commit
    /// does not hold, or that is not text, is left out. A port that predates
    /// it answers nothing (0.1.1).
    async fn synced_texts(
        &self,
        _ctx: &SecurityContext,
        _project_id: Uuid,
        _source: &str,
        _commit: &str,
        _paths: &[String],
    ) -> anyhow::Result<Vec<(String, String)>> {
        Ok(Vec::new())
    }

    /// Source `source`'s files at one commit, to be read one by one: for a kit
    /// that reads most of a repository, or another branch of it than the
    /// project's. The host's credential stays with the core. `Ok(None)` when
    /// the source is not the project's, was never synced here, or has no such
    /// branch. A port that predates it answers `Ok(None)`.
    async fn snapshot(
        &self,
        _ctx: &SecurityContext,
        _project_id: Uuid,
        _source: &str,
        _at: SnapshotAt<'_>,
    ) -> anyhow::Result<Option<std::sync::Arc<dyn SourceSnapshot>>> {
        Ok(None)
    }

    /// `path`'s text in source `source`'s checkout, at the commit the last
    /// sync marked: [`Self::first_synced_file`] of one path.
    async fn synced_file(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        source: Option<&str>,
        path: &str,
    ) -> anyhow::Result<Option<String>> {
        Ok(self
            .first_synced_file(ctx, project_id, source, &[path])
            .await?
            .map(|(_, text)| text))
    }
}

/// One of a project's Git sources as its configuration names it, with the
/// branch it is checked out at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfiguredSource {
    /// `owner/repo` (or a GitLab group path) on the provider.
    pub full_path: String,
    /// The branch it is checked out at; the repository's default when `None`.
    pub branch: Option<String>,
}

/// What a project's configuration says, as a kit reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectConfig {
    /// Who owns the project, a subject id, set when it was created; `None`
    /// when the configuration names nobody.
    pub owner_id: Option<String>,
    /// Its Git sources, in the project's order.
    pub sources: Vec<ConfiguredSource>,
}

/// A project's configuration (#1201). Filled by the core
/// (studio-organizations), which reads it from account-management as the
/// caller.
#[async_trait]
pub trait ProjectConfigs: Send + Sync + 'static {
    /// The project's configuration, read with `ctx`: `Ok(None)` when it has
    /// none, `Err` with the reason, in words, when it could not be read.
    async fn config(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Result<Option<ProjectConfig>, String>;

    /// The project's Git sources with the connection each is read through,
    /// in the project's order, read with `ctx` (ADR-0086 Amendment 1: a
    /// vendor's whole project, shared). `Ok(vec![])` when it has none. A
    /// port that predates it answers none (0.3.0).
    async fn source_connections(
        &self,
        _ctx: &SecurityContext,
        _project_id: Uuid,
    ) -> Result<Vec<SourceConnection>, String> {
        Ok(Vec::new())
    }
}

/// One of a project's Git sources with its connection, as
/// [`ProjectConfigs::source_connections`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceConnection {
    /// `owner/repo` (or a GitLab group path) on the provider.
    pub full_path: String,
    /// The connection it is read through; `None` when the entry names none.
    pub connection_id: Option<Uuid>,
    /// The branch it is checked out at; the repository's default when `None`.
    pub branch: Option<String>,
}

/// One repository of a project a kit creates: [`NewProject::sources`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProjectSource {
    /// The connection it is read through, one the organization reaches.
    pub connection_id: Uuid,
    /// `owner/repo` (or a GitLab group path) on the provider.
    pub full_path: String,
    /// What the project's sessions clone: no credential in it.
    pub clone_url: String,
    /// The branch to check out; the repository's default when `None`.
    pub branch: Option<String>,
}

/// A project a kit creates in an organization, as Studio, with no person
/// behind the request (ADR-0086 Amendment 1: the company's project of a
/// vendor's share). The kit has decided before that it may; the core checks
/// the proof it is handed ([`ProjectCreation`]).
#[derive(Debug, Clone, PartialEq)]
pub struct NewProject {
    /// The organization it is created in: in its first workspace, or the
    /// one [`ProjectCreation::ensure_project_in`] names.
    pub organization_id: Uuid,
    /// Chosen by the kit: the same id is the same project, so asking again
    /// brings the one made before up to this one rather than making another.
    pub project_id: Uuid,
    pub name: String,
    /// Recorded as who asked (the creation's author).
    pub asked_by: Uuid,
    /// Who owns it (`project.config` `owner_id`); `asked_by` when `None`.
    pub owner_id: Option<Uuid>,
    /// Its type: the kit that defines it and the subtype's GTS id
    /// (ADR-0073).
    pub project_type_kit: Option<String>,
    pub project_type_id: Option<String>,
    /// Further `project.config` fields, the kit's own (a status already
    /// there is kept).
    pub fields: serde_json::Map<String, serde_json::Value>,
    /// Its repositories, in order: each added once, none removed.
    pub sources: Vec<NewProjectSource>,
    /// Kits it asks for, by slug.
    pub kits: Vec<String>,
}

/// Creating a project for a kit (ADR-0086 Amendment 1). Filled by the core
/// (studio-organizations), over its project creation run: as Studio, step by
/// step, resumable.
///
/// Bounded by a proof: the project's organization is created in only where
/// `reached`'s subject reaches it ([`Reached::tenant`] is
/// [`NewProject::organization_id`]: the company's owner accepting a share),
/// or where the proof is of a vendor organization (ADR-0073 Amendment 4:
/// the company's project of the vendor's share, made as its versions
/// land). Any other organization is refused before anything is queued.
#[async_trait]
pub trait ProjectCreation: Send + Sync + 'static {
    /// Create `project`, or bring the project made before under its id up to
    /// it (its sources and kits added, its fields set): one creation run,
    /// queued. Answers the run's id. `Err` when `reached` does not admit the
    /// organization, the organization has no workspace, or the run could not
    /// be queued.
    async fn ensure_project(&self, reached: &Reached, project: NewProject) -> anyhow::Result<Uuid>;

    /// [`Self::ensure_project`] in `workspace`, a workspace of the project's
    /// organization the kit chose, instead of the organization's first (the
    /// Vendor code kit's company project goes to the vendor's workspace,
    /// ADR-0086 Amendment 3). `Err` when `workspace` is not a workspace of
    /// that organization.
    async fn ensure_project_in(
        &self,
        reached: &Reached,
        project: NewProject,
        workspace: Uuid,
    ) -> anyhow::Result<Uuid>;
}

/// The history of a project's sources, from this server's checkout of each
/// (never the provider) (#1201). Filled by the core over the checkout port
/// the syncing kit fills.
#[async_trait]
pub trait SourceHistory: Send + Sync + 'static {
    /// Commit authors of source `full_path` (`owner/repo`, any case) by their
    /// number of commits, most first, over its newest `max_commits` commits:
    /// `(author, commits)`, an author being the commit's name, not a host
    /// login. `Err` with the reason, in words, when the source was never
    /// synced to this server or its history could not be read.
    async fn authors(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        full_path: &str,
        max_commits: usize,
    ) -> Result<Vec<(String, u64)>, String>;
}

/// Every project's phase in an organization (#1201): what studio-organizations'
/// rollups carry on a project's row, so the projects list shows it without a
/// request per row. Registered on the ClientHub by the kit that keeps a
/// project's phase (Project lifecycle's function, ADR-0068 §7); read by the
/// core, which names no kit.
#[async_trait]
pub trait ProjectPhases: Send + Sync + 'static {
    /// The phase of each project of the organization `reached` reached
    /// ([`Reached::tenant`]) that has one, by project id; `None` where the
    /// kit that keeps the phase does not apply to it.
    async fn phases_in(
        &self,
        reached: &Reached,
    ) -> anyhow::Result<Option<std::collections::HashMap<Uuid, String>>>;
}

/// The repository a write or a read goes to, through which connection, and
/// its base branch: a project's home repository as [`ProjectRepository`]
/// answers it (studio-product's writers take the same target).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepositoryTarget {
    /// The tenant whose connection reaches the repository.
    pub tenant: Uuid,
    pub connection_id: Option<Uuid>,
    /// `owner/name`.
    pub repo: String,
    pub base_branch: String,
}

/// A project's home repository and its files, as a gear that builds or reads
/// the project's code needs them (the delivery kit's own build, ADR-0054
/// §7): the core's port (ADR-0079), filled by the core's studio-organizations over
/// the project's config, the connections and the checkout port. No kit's gear
/// has to run for it -- a Vendor code project in Glasshouse, where Project
/// product does not run, builds from its repository through it (#1199).
#[async_trait]
pub trait ProjectRepository: Send + Sync {
    /// The project's home repository (the source its description travels
    /// with: the one marked to publish, else the first with a connection,
    /// else the first), through a connection the project's
    /// organization holds.
    async fn repository(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<RepositoryTarget>;

    /// `path`'s text in the home repository, at the commit its last sync read,
    /// from the server's checkout (never the provider); `None` when absent.
    async fn read(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>>;
}

/// One of a project's sources as its configuration names it, with what a
/// build clones it through ([`SourceCheckouts::sources`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSourceEntry {
    /// The connection it is read through. `None` when the entry names none or
    /// names it unreadably: it is still cloned, without credentials.
    pub connection_id: Option<Uuid>,
    /// `owner/repo` (or a GitLab group path) on the provider.
    pub full_path: String,
    /// The source host's clone URL.
    pub clone_url: String,
    /// The branch to check out; the repository's default when absent.
    pub branch: Option<String>,
    /// A published `product.gdl` goes here.
    pub publish_here: bool,
}

/// The source a project's description travels with: the one marked to
/// publish, else the first with a connection, else the first. The core's
/// rule for its own sources (`project_sources::description_home`), said for
/// [`ProjectSourceEntry`].
pub fn description_home(sources: &[ProjectSourceEntry]) -> Option<&ProjectSourceEntry> {
    sources
        .iter()
        .find(|s| s.publish_here)
        .or_else(|| sources.iter().find(|s| s.connection_id.is_some()))
        .or_else(|| sources.first())
}

/// This server's checkout of one source of a project, as the last sync left
/// it: a directory a kit reads through local `git`, at [`Self::commit`],
/// never through the working tree and never through the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutDir {
    /// `owner/repo` (or a GitLab group path).
    pub full_path: String,
    /// The checkout's directory.
    pub dir: std::path::PathBuf,
    /// The full SHA the last sync read, or `HEAD` for a checkout no sync has
    /// marked yet.
    pub commit: String,
    /// The checkout holds only part of its history.
    pub shallow: bool,
}

/// A project's sources with their connections, and this server's checkout of
/// each (#1201). Filled by the core (studio-organizations) over the
/// project's config and the checkout port the syncing kit fills. Every read
/// is the caller's: reading the project's configuration is the access
/// decision.
#[async_trait]
pub trait SourceCheckouts: Send + Sync + 'static {
    /// The project's sources, in the project's order, read with `ctx`:
    /// `Ok(None)` when it has no config, `Err` with the reason, in words, when
    /// the config could not be read (never "no sources").
    async fn sources(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Result<Option<Vec<ProjectSourceEntry>>, String>;

    /// Every source of the project, read as `ctx` reads its config, with its
    /// checkout on this server; `None` for one never synced here. Empty when
    /// the config cannot be read by `ctx`.
    async fn checkouts(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Vec<(ProjectSourceEntry, Option<CheckoutDir>)>;

    /// The checkout of the project's source `full_path` (`owner/repo`, any
    /// case). `None` when it is no source of the project's or was never
    /// synced.
    async fn checkout_of(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        full_path: &str,
    ) -> Option<CheckoutDir> {
        let wanted = full_path.trim().trim_matches('/');
        self.checkouts(ctx, project_id)
            .await
            .into_iter()
            .find(|(s, _)| s.full_path.trim().eq_ignore_ascii_case(wanted))
            .and_then(|(_, c)| c)
    }
}

// Which kit owns which part of a project's status and delivery path
// (ADR-0079 §4, "Kit parts"), and how it words them: registered with
// `inventory` in the kit's own crate or module, assembled by the core's
// studio-organizations, which names no kit.

/// The parts of a project's status and path one kit owns, and its words for
/// them.
pub struct ProjectKitParts {
    /// The kit (`project-specs`), as `kit_registry` lists it.
    pub kit: &'static str,
    /// Steps of the status path done in its tab (`types`, `model`): what a
    /// project type's next step may be done by (`done_when`), whether or not
    /// its words say the step on a project.
    pub steps: &'static [&'static str],
    /// Signals read for it, by key (`stuck`, `specs`).
    pub signals: &'static [&'static str],
    /// Stages of the delivery path shown in its tab.
    pub stages: &'static [PathStage],
    /// The project tab a step or signal opens, by its id or key, where the
    /// kit's screen holds it: `("kind", "components")`. A kit may name a
    /// tab for a part it does not own (the IDE answers comment threads).
    pub opens: &'static [(&'static str, &'static str)],
    /// How it words its steps, signals and stages from a project's facts
    /// (`status::StatusWords`); `None` for a kit that only names tabs.
    pub words: Option<&'static dyn crate::status::StatusWords>,
}

/// A stage of the delivery path, as the kit whose tab holds it says it.
pub struct PathStage {
    /// The stage (`documents`, `build`).
    pub id: &'static str,
    /// Its place on the whole path, from 1, the same on every tab and with
    /// any kit off: Sources, the shell's own, is 1. The core lists the
    /// stages by it, and its tests hold that no two linked kits' stages
    /// share one.
    pub number: u32,
    /// Its title (`Domain model`).
    pub title: &'static str,
    /// The project tab that holds its evidence (`releases`).
    pub tab: &'static str,
}

inventory::collect!(ProjectKitParts);

/// The kit whose screen draws a project's path (the Overview's path strip,
/// project-git's `overviewPath` since 2026-12-01). Registered by that kit's
/// gear, like [`ProjectKitParts`], so the core names no kit:
///
/// ```ignore
/// inventory::submit! { studio_kit_ports::project::ProjectPathOwner { kit: "project-git" } }
/// ```
pub struct ProjectPathOwner {
    /// The kit (`project-git`), as `kit_registry` lists it.
    pub kit: &'static str,
}

inventory::collect!(ProjectPathOwner);
