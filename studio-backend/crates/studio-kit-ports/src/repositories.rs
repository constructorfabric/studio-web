//! The repository port: a repository read and written through the connection
//! that reaches it, for a kit's gear that writes code (the product kit's
//! studio-product: a gear scaffolded, a declaration, a description
//! published, a project's repository made).
//!
//! The core's studio-connector keeps the connections, their secrets and the
//! drivers; it publishes [`Repositories`] on the ClientHub. A kit opens a
//! repository through it ([`Repositories::open`]) and gets a
//! [`RepositoryAccess`]: the connection's driver bound to one repository and
//! ref, with the reads and the writes a commit, a pull request, a tag or an
//! issue needs. The answers are the Git-host port's shapes
//! ([`crate::git_host`]) plus the three a write answers, moved here from the
//! core's driver (which re-exports them).
//!
//! Every call that uses a connection takes the core's proof of the tenant it
//! acts in ([`Reached`], ADR-0079 Amendment 3): the connection is read, and
//! its token used, as [`Reached::acting`], and the ownership rule
//! ([`Repositories::ensure_owned`]) is the core's. Shaped as
//! [`crate::git_host::SourceHosts`] is for the sync's reads; a separate port
//! so the Git-host driver contract does not grow.

use std::sync::Arc;

use async_trait::async_trait;
use uuid::Uuid;

use crate::connectors::NotOwned;
use crate::git_host::{CreatedRepository, RemoteCommit, RemoteFileList, RemoteFileText};
use crate::reach::Reached;

/// A pull request a write opened, or found open.
#[derive(Debug, Clone)]
pub struct OpenedPullRequest {
    pub number: i64,
    pub url: Option<String>,
    /// False when a pull request for this head → base was already open and was
    /// reused. Publishing twice should update the branch, not pile up requests.
    pub created: bool,
}

/// An issue opened in a repository.
#[derive(Debug, Clone)]
pub struct CreatedIssue {
    pub number: i64,
    pub url: Option<String>,
}

/// One file of a multi-file commit.
#[derive(Debug, Clone)]
pub struct FileToWrite {
    /// Repo-relative path.
    pub path: String,
    pub content: String,
}

/// The connection provider a gear repository (ADR-0046) is connected with:
/// what [`Repositories::open`] names to read one.
pub const GEAR_REPOSITORY_PROVIDER: &str = "gear-repository";

/// A gear repository a tenant holds (ADR-0046), as the server clones it.
#[derive(Clone)]
pub struct GearRepositorySource {
    pub connection_id: Uuid,
    /// The root's name for the engine and `product.gdl`.
    pub source_id: String,
    /// `owner/repo`.
    pub repo: String,
    /// The clone URL.
    pub url: String,
    /// Blank: the repository's default branch.
    pub git_ref: String,
    pub username: String,
    /// Empty for a public repository. Never logged or returned.
    pub token: String,
    /// Where "Create a gear" writes in this tenant (ADR-0046 phase 3).
    pub create_target: bool,
}

impl std::fmt::Debug for GearRepositorySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GearRepositorySource")
            .field("source_id", &self.source_id)
            .field("url", &self.url)
            .field("git_ref", &self.git_ref)
            .finish_non_exhaustive()
    }
}

/// A source id the engine takes as a root's directory name: lowercase
/// letters, digits and single hyphens, starting with a letter.
pub fn is_source_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !id.is_empty()
        && bytes[0].is_ascii_lowercase()
        && !id.ends_with('-')
        && !id.contains("--")
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// A repository reached through one connection, at one ref (`None`: its
/// default branch). Every read is at that ref.
#[async_trait]
pub trait RepositoryAccess: Send + Sync {
    /// The connection's id: what keeps two connections to one host on
    /// separate checkouts.
    fn connection_id(&self) -> Uuid;

    /// `owner/name`.
    fn repo(&self) -> &str;

    /// The ref every read is at; `None` means the default branch.
    fn git_ref(&self) -> Option<&str>;

    /// The repository's default branch.
    async fn default_branch(&self) -> anyhow::Result<String>;

    /// Every file and directory at the ref, and whether the provider cut the
    /// listing short.
    async fn tree(&self) -> anyhow::Result<RemoteFileList>;

    /// `path`'s text at the ref; `None` when it is not there.
    async fn read_file(&self, path: &str) -> anyhow::Result<Option<RemoteFileText>>;

    /// `path`'s bytes at the ref; `None` when it is not there.
    async fn read_bytes(&self, path: &str) -> anyhow::Result<Option<Vec<u8>>>;

    /// The last `limit` commits that touched `path`, newest first.
    async fn history(&self, path: &str, limit: u32) -> anyhow::Result<Vec<RemoteCommit>>;

    /// One page of the repository's tags, newest first.
    async fn tags(&self, page: u32, per_page: u32) -> anyhow::Result<Vec<String>>;

    /// Commit `files` written and `deleted` removed onto `branch`, made off
    /// `base_branch` when it is not there: the commit's sha.
    async fn commit_changes(
        &self,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        deleted: &[String],
        message: &str,
    ) -> anyhow::Result<String>;

    /// Commit `files` onto `branch` made afresh off `base_branch`, whatever
    /// it held before: the commit's sha.
    async fn commit_replacing_branch(
        &self,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        message: &str,
    ) -> anyhow::Result<String>;

    /// The branches whose name starts with `prefix`, with their heads.
    async fn branches_with_prefix(&self, prefix: &str) -> anyhow::Result<Vec<(String, String)>>;

    /// The open pull request from `head` into `base`, if there is one.
    async fn open_pull_request_from(
        &self,
        head: &str,
        base: &str,
    ) -> anyhow::Result<Option<OpenedPullRequest>>;

    /// `branch`'s head commit; `None` when there is no such branch.
    async fn head_of(&self, branch: &str) -> anyhow::Result<Option<String>>;

    /// Tag `sha` as `tag`.
    async fn create_tag(&self, tag: &str, sha: &str) -> anyhow::Result<()>;

    /// Open a pull request from `head` into `base`, or answer the one open.
    async fn open_pull_request(
        &self,
        head: &str,
        base: &str,
        title: &str,
        body: Option<&str>,
    ) -> anyhow::Result<OpenedPullRequest>;

    /// Open an issue assigned to the given host accounts.
    async fn create_issue(
        &self,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<CreatedIssue>;

    /// What a checkout clones with: `(url, username, token)`. The token is
    /// for the server's clone and never leaves it.
    fn clone_source(&self) -> anyhow::Result<(String, String, String)>;
}

/// The repositories a kit's gear reads and writes, through the connections
/// the core keeps. Published on the ClientHub by the core's studio-connector.
#[async_trait]
pub trait Repositories: Send + Sync + 'static {
    /// `repo` through the `provider` connection `connection_id` names, or --
    /// when none is -- the first one of `tenant` the proof's subject can use,
    /// found from `tenant` as [`Reached::acting`], at `git_ref`.
    async fn open(
        &self,
        reached: &Reached,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
        repo: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>>;

    /// A public `repo` read with no connection, at the provider's default
    /// host and with no token: for a read of a public source in a tenant with
    /// no connection of its own. Never for a write.
    fn public(
        &self,
        provider: &str,
        repo: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>>;

    /// A new repository `name` (under `owner`, an organization when
    /// `is_org`), made through the connection [`Self::open`] would use.
    #[allow(clippy::too_many_arguments)]
    async fn create(
        &self,
        reached: &Reached,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository>;

    /// Whether the proof's tenant may write through the `provider`
    /// connection `connection_id` names (or the default one), found from
    /// `tenant`: only one held by its organization, one of its workspaces or
    /// one of its projects -- or the platform's, for the platform.
    async fn ensure_owned(
        &self,
        reached: &Reached,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        provider: &str,
    ) -> Result<(), NotOwned>;

    /// The tenant, `from` or one above it, whose catalogue lists connection
    /// `id`, read as [`Reached::acting`]; `None` when none does.
    async fn locate(&self, reached: &Reached, from: Uuid, id: Uuid) -> Option<Uuid>;

    /// The gear repositories the proof's tenant itself holds (ADR-0046),
    /// oldest first, each with what a clone needs.
    async fn gear_repositories(
        &self,
        reached: &Reached,
    ) -> anyhow::Result<Vec<GearRepositorySource>>;

    /// The gear repositories the platform's root holds (ADR-0046), oldest
    /// first: the corpus every organization's catalogue starts from. Read by
    /// the core as the platform, with no proof: the list is the platform's
    /// own and of one kind only, a member reads the catalogue it makes on
    /// every engine route, and its tokens stay in the server's clones. A
    /// kit's gear reaches no other tenant's connections this way.
    async fn platform_gear_repositories(&self) -> anyhow::Result<Vec<GearRepositorySource>>;

    /// One of the platform's gear repositories, the one connected as
    /// `connection_id` ([`Self::platform_gear_repositories`]), opened to
    /// contribute to it on the core's word for the contributor
    /// ([`crate::reach::PlatformContribution`]): that repository through the
    /// platform's connection, and no other repository or connection of the
    /// root. Provided as refused.
    async fn open_platform_gear_repository(
        &self,
        contribution: &crate::reach::PlatformContribution,
        connection_id: Uuid,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>> {
        let _ = (contribution, connection_id);
        anyhow::bail!("contributing to the platform's gear repositories is not offered here")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gear_repository_never_prints_its_token() {
        let source = GearRepositorySource {
            connection_id: Uuid::nil(),
            source_id: "gears".into(),
            repo: "acme/gears".into(),
            url: "https://example.test/acme/gears.git".into(),
            git_ref: String::new(),
            username: "x-access-token".into(),
            token: "s3cr3t".into(),
            create_target: true,
        };
        let printed = format!("{source:?}");
        assert!(printed.contains("gears"));
        assert!(!printed.contains("s3cr3t"));
    }
}
