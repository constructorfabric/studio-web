//! A project's product, as a kit's crate reads it: the description Studio
//! keeps (ADR-0053) and where it was last written, and how a kit writes a file
//! into the project's repository the way it takes changes.
//!
//! The core's product gear answers both ([`ProductDescriptions`],
//! [`ProjectFiles`]); the delivery kit builds and deploys what they say. What
//! needs the core's description parsers (a gear's `config`, the source refs a
//! revision pins) is answered by the core, so a kit
//! reads a description the way the product gear wrote it, without a parser
//! of its own.

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde_json::Value;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::reach::Reached;

/// The commits or branches a build takes for each source a description uses
/// (ADR-0060 §3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceRefs {
    /// The ref the home repository is cloned at.
    pub home: Option<String>,
    /// `(description source id, ref)` for each `git(...)` source that is a
    /// project's repository: fetched at this ref instead of the `rev` the
    /// description names.
    pub git: Vec<(String, String)>,
}

/// The latest revision of a project's description Studio keeps
/// ([`ProductDescriptions::latest_description`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptionRevision {
    pub revision: i64,
    pub text: String,
    /// Where it goes in the repository, when the record says.
    pub path: Option<String>,
    /// What a dev build takes: each project source at its branch now.
    pub dev_refs: SourceRefs,
    /// What a protected environment builds: the commits the revision pinned
    /// at save. `Err` names what the revision is missing.
    pub pinned_refs: Result<SourceRefs, String>,
}

impl DescriptionRevision {
    /// The refs a build takes: a dev build each project source's branch, a
    /// protected one the lock's commits.
    pub fn build_refs(&self, protected: bool) -> Result<SourceRefs, String> {
        if protected {
            self.pinned_refs.clone()
        } else {
            Ok(self.dev_refs.clone())
        }
    }
}

/// Where the Product step last committed the product's description
/// ([`ProductDescriptions::saved_description`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedDescription {
    pub path: String,
    pub branch: Option<String>,
}

/// What a kit reads of a project's product: the core's product gear answers.
#[async_trait]
pub trait ProductDescriptions: Send + Sync {
    /// The project's product record as stored (`gears`, `last_preview`,
    /// `written`, ...); `None` before anything was picked.
    async fn product_record(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Value>>;

    /// Where the Product step last committed the description; `None` before
    /// it was ever written. A build that names nothing builds this.
    async fn saved_description(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<SavedDescription>>;

    /// The latest revision of the description Studio keeps; `None` before
    /// anything was saved, or in a deployment that keeps none.
    async fn latest_description(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Option<DescriptionRevision>>;

    /// Each gear's `config` in a description, as JSON, by gear or plugin id.
    fn gear_configs(&self, text: &str) -> BTreeMap<String, Value>;

    /// The engine's repository and commit, for a pipeline that builds a
    /// product with the engine this Studio runs (ADR-0048 §5).
    fn engine_pin(&self) -> (String, Option<String>);
}

/// Where a product's description goes when nothing recorded another path:
/// `products/<id>/product.gdl`.
pub fn product_gdl_path(product_id: &str) -> String {
    format!("products/{product_id}/product.gdl")
}

/// One file a write commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclarationFile {
    pub path: String,
    pub content: String,
}

/// The words of a commit and its pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestText {
    pub message: String,
    pub title: String,
    pub body: String,
}

/// Where a write landed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclarationWritten {
    pub branch: String,
    pub commit_sha: String,
    pub pr_url: Option<String>,
}

/// How another gear writes into a project's repository, the one its product
/// description goes to: read a file there, and commit files the way the
/// repository takes changes (its source's `share_mode`), or always as a
/// pull request when what is written is only a proposal.
#[async_trait]
pub trait ProjectFiles: Send + Sync {
    /// `path`'s text on the repository's base branch; `None` when absent.
    async fn read(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>>;

    /// Commit `files`. With `propose`, or when the repository takes changes
    /// as pull requests, they go on `branch` with a pull request; when it
    /// takes them straight onto its branch, they are committed there.
    async fn write(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        branch: &str,
        files: &[DeclarationFile],
        text: &PullRequestText,
        propose: bool,
    ) -> anyhow::Result<DeclarationWritten>;

    /// Open an issue in the project's repository, assigned to the given host
    /// accounts: `(number, url)`.
    async fn create_issue(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<(i64, Option<String>)>;
}

/// A proposal of which gears build a project's product, from its
/// specifications: what the Specs kit's spec pipeline asks at its last step.
/// A contract between kits (ADR-0079 Amendment 4): answered on the ClientHub
/// by the kit that keeps a project's product (the product kit's
/// studio-product, a gear match); without it the step stops and says so.
/// Nothing in the product changes; a member adds a proposed gear. Moved from
/// studio-product's `port`, which re-exports it (#1201).
#[async_trait]
pub trait ProductProposals: Send + Sync + 'static {
    /// Start a proposal for `project` under `key`, or answer the one already
    /// started under it: the same key never proposes twice. `organization`
    /// is the core's proof that the caller reaches the project's
    /// organization (`reach::reach_organization_of` of the project, ADR-0079
    /// Amendment 3), whose `acting` starts it. `Err` is the reason, for a
    /// person: the matcher is not set up, the project has no PRD.
    async fn propose(
        &self,
        organization: &Reached,
        project: Uuid,
        key: &str,
    ) -> Result<ProposalStarted, String>;
}

/// A proposal started, or found started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalStarted {
    /// The run that makes it (a gear match).
    pub match_id: Uuid,
    /// Its state as stored (`queued`, `running`, `succeeded`, ...).
    pub state: String,
}
