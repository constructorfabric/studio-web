//! What another gear may ask the sync of a project's repositories for: the
//! artifacts port (ADR-0079 §4), filled on the ClientHub by the Project Git
//! kit's studio-artifact-ingest and read by the core and the other kits.
//! Moved from the gear's own `port` (which re-exports it) when the gear moved
//! into the kit's crate (#1201).
//!
//! The first seam is the mirror of the documents port ([`crate::documents`]).
//! That seam exists because the ingest walks a repository and ends up holding every file's text, while
//! the documents gear owns the type catalogue — neither can answer alone. This
//! one is the same shape read the other way: the documents gear knows which
//! files are specs and what type each is, and needs their TEXT to have them
//! analysed.
//!
//! Nobody stored that text on purpose. The graph keeps an excerpt and drops the
//! rest (`bounded_payload`), and a binding records a path and a verdict, never
//! the bytes. So the only thing that can produce a document's text is whatever
//! holds the checkout, which is this gear.
//!
//! Until this existed, the only caller that could join the two was the browser:
//! it read the files through `GET /repo-files`, held a repository in memory,
//! and posted the text back to be analysed — a full round trip of bytes the
//! backend had just read off its own disk.
//!
//! Published on the ClientHub rather than reached for directly, for the same
//! reason as the other seam: a deployment without a checkout volume simply has
//! no reader, and a consumer that resolves nothing says so instead of failing.

use std::collections::BTreeSet;

use async_trait::async_trait;

/// Reads the working copy a sync left on disk.
///
/// Its working tree, as it stands, by the workspace (or project) tenant and
/// directory -- the older of the two readers. A new reader of a project's
/// repository uses [`crate::checkout::ProjectCheckout`], which reads the commit the last sync
/// read; the `*_synced_clone*` methods here read the legacy
/// `STUDIO_ARTIFACT_WORKDIR` layout and go when it does.
#[async_trait]
pub trait RepoFileReader: Send + Sync + 'static {
    /// Every text file of one repository's checkout, as `(path, text)`.
    ///
    /// `repo_dir` is the directory a sync cloned into, as the workspace's
    /// settings record it. An empty vector is the ordinary answer for a
    /// repository nobody has cloned yet — not an error, because a project may
    /// legitimately have sources it has never synced.
    async fn read_repo_files(
        &self,
        workspace_id: &str,
        repo_dir: &str,
    ) -> anyhow::Result<Vec<(String, String)>>;

    /// The same, from the copy a sync cloned for itself — addressed the way the
    /// sync was, by the connection's `secret_ref` and `owner/repo`. Empty when
    /// this deployment keeps no clones or has not cloned this one yet.
    async fn read_synced_clone(
        &self,
        _secret_ref: &str,
        _repo_full_path: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        Ok(Vec::new())
    }

    /// Every file of the checkout [`Self::read_repo_files`] reads, text or
    /// not, as `(path, text)` — the text for exactly the files that method
    /// returns. A link in a document may lead to any file, a template or an
    /// image as much as another document, so whether it resolves is a
    /// question about this listing, not about the text files.
    ///
    /// The default knows only the text files, which is all a reader that
    /// cannot walk the checkout has to give.
    async fn read_repo_listing(
        &self,
        workspace_id: &str,
        repo_dir: &str,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        Ok(self
            .read_repo_files(workspace_id, repo_dir)
            .await?
            .into_iter()
            .map(|(path, text)| (path, Some(text)))
            .collect())
    }

    /// The same, from the sync's clone [`Self::read_synced_clone`] reads.
    async fn read_synced_clone_listing(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        Ok(self
            .read_synced_clone(secret_ref, repo_full_path)
            .await?
            .into_iter()
            .map(|(path, text)| (path, Some(text)))
            .collect())
    }

    /// [`Self::read_repo_listing`], with the text of the `wanted` paths only:
    /// every other file is listed by its path alone. What a caller reading a
    /// few documents out of a large checkout asks, so the rest of its text is
    /// never loaded. The default reads the whole listing and drops the rest;
    /// an implementation that walks the checkout should not read it at all.
    async fn read_repo_listing_of(
        &self,
        workspace_id: &str,
        repo_dir: &str,
        wanted: &BTreeSet<String>,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        Ok(text_of(
            self.read_repo_listing(workspace_id, repo_dir).await?,
            wanted,
        ))
    }

    /// The same, from the sync's clone [`Self::read_synced_clone`] reads.
    async fn read_synced_clone_listing_of(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
        wanted: &BTreeSet<String>,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        Ok(text_of(
            self.read_synced_clone_listing(secret_ref, repo_full_path)
                .await?,
            wanted,
        ))
    }

    /// The commit and branch the checkout [`Self::read_repo_files`] reads is
    /// at: what a document read from it was read at. `None` when there is no
    /// such checkout or it is not a git one — the default, for a reader that
    /// cannot tell.
    async fn checkout_revision(&self, _workspace_id: &str, _repo_dir: &str) -> Option<GitRevision> {
        None
    }

    /// The same, for the sync's clone [`Self::read_synced_clone`] reads.
    async fn synced_clone_revision(
        &self,
        _secret_ref: &str,
        _repo_full_path: &str,
    ) -> Option<GitRevision> {
        None
    }

    /// Why the sync's own clone of a repository is missing, when it is known:
    /// the last clone of it failed, or the clone volume cannot be written.
    /// `None` when nothing failed — the default, for a reader that keeps no
    /// clones of its own.
    async fn clone_failure(&self, _secret_ref: &str, _repo_full_path: &str) -> Option<String> {
        None
    }

    /// The history of the checkout [`Self::read_repo_files`] reads: the
    /// newest `max` commits of its `HEAD`, each with the files it changed.
    /// Local git only, never the provider. `None` when there is no such
    /// checkout -- the default, for a reader that keeps none.
    async fn checkout_history(
        &self,
        _workspace_id: &str,
        _repo_dir: &str,
        _max: usize,
    ) -> anyhow::Result<Option<CheckoutHistory>> {
        Ok(None)
    }

    /// One text file of the checkout [`Self::read_repo_files`] reads, by its
    /// repo-relative `path`. `None` when the checkout does not hold it as text.
    ///
    /// The default walks the whole checkout; an implementation that can open
    /// the one file should, since a reader opening a document asks for one.
    async fn read_repo_file(
        &self,
        workspace_id: &str,
        repo_dir: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>> {
        Ok(self
            .read_repo_files(workspace_id, repo_dir)
            .await?
            .into_iter()
            .find_map(|(p, text)| (p == path).then_some(text)))
    }

    /// The same, from the sync's clone [`Self::read_synced_clone`] reads.
    async fn read_synced_clone_file(
        &self,
        secret_ref: &str,
        repo_full_path: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>> {
        Ok(self
            .read_synced_clone(secret_ref, repo_full_path)
            .await?
            .into_iter()
            .find_map(|(p, text)| (p == path).then_some(text)))
    }
}

/// What a checkout on the server says of its own history
/// ([`RepoFileReader::checkout_history`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckoutHistory {
    /// The full SHA of `HEAD`: what the history was read at.
    pub commit: String,
    /// Newest first.
    pub commits: Vec<LoggedCommit>,
    /// The checkout holds only part of its history (a `--depth` clone): an
    /// author missing here may only be missing from the clone.
    pub shallow: bool,
}

pub use crate::git_checkout::LoggedCommit;

/// Where a checkout stands in its repository's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRevision {
    /// The full SHA of `HEAD`.
    pub commit: String,
    /// The branch checked out; `None` on a detached `HEAD`.
    pub git_ref: Option<String>,
}

/// `listing` with the text of the `wanted` paths only.
pub fn text_of(
    listing: Vec<(String, Option<String>)>,
    wanted: &BTreeSet<String>,
) -> Vec<(String, Option<String>)> {
    listing
        .into_iter()
        .map(|(path, text)| {
            let text = text.filter(|_| wanted.contains(&path));
            (path, text)
        })
        .collect()
}

/// One ingested file, as a screen listing a project's specs needs it.
///
/// Four fields out of a node that carries far more: enough to show the row and
/// to match a later scan back to it, and nothing that would make this a second
/// spelling of the artifact DTO.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestedFile {
    /// Graph instance id — what a binding and a finding are keyed on.
    pub node_id: String,
    /// Repo-relative path.
    pub path: String,
    /// The repository it came from, for the provenance column. Empty when the
    /// sync did not record one.
    pub repo: String,
}

/// The files a sync ingested, for the gear that decides what they are.
///
/// WHY THIS EXISTS, like the rollup counts port's artifact counter
/// (`crate::rollups::ArtifactCounter`). The Specs screen built
/// this list in the browser: `GET /v1/nodes?type=file` in a loop over every
/// page, for the sole purpose of finding which files nothing has classified
/// yet and which repository each came from. The projection cannot narrow by a
/// payload field, so each of those pages is a slice of the tenant's whole
/// typed node set — the same walk the portfolio was paying for, this time once
/// per page rather than once per row.
///
/// Through here it is one projection read in this process, against the cache
/// the ingest gear already holds.
#[async_trait]
pub trait ArtifactFiles: Send + Sync + 'static {
    /// Every `file` node whose payload names `scope` as its workspace or its
    /// project, directories excluded.
    ///
    /// `Ok(files)` is the list. An `Err` means it is UNKNOWN — a caller must
    /// not render that as "this project has no files".
    async fn list_files(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<IngestedFile>>;

    /// The repository each of `node_ids` came from, for those that are
    /// files of `scope` with a repository: what counting specs per source
    /// needs, without the scope's whole file listing.
    ///
    /// Defaulted to [`ArtifactFiles::list_files`] narrowed here. An `Err`
    /// means it is UNKNOWN, as for `list_files`.
    async fn repos_of_files(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
        node_ids: &[String],
    ) -> anyhow::Result<std::collections::HashMap<String, String>> {
        let wanted: std::collections::HashSet<&str> = node_ids.iter().map(String::as_str).collect();
        Ok(self
            .list_files(ctx, scope)
            .await?
            .into_iter()
            .filter(|f| !f.repo.is_empty() && wanted.contains(f.node_id.as_str()))
            .map(|f| (f.node_id, f.repo))
            .collect())
    }

    /// Each document's recorded verdicts in `scope`, folded, keyed by the
    /// verdict's `subject`: a file's node id, or `studio-doc:<id>` for a
    /// document written in Studio. A document with no entry was never checked.
    ///
    /// Beside the files because the Specs list needs both, and paged every
    /// `spec_finding` in the browser to fold this itself.
    ///
    /// `dismissed` holds the fingerprints of findings members marked as not a
    /// problem; they are not counted.
    async fn reviews(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
        dismissed: &std::collections::BTreeSet<String>,
    ) -> anyhow::Result<std::collections::HashMap<String, ReviewSummary>>;

    /// `repo node id -> full_path` for every repository in `scope`: what
    /// [`IngestedFile::repo`] names, spelled the way a reader knows it.
    async fn repo_paths(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<std::collections::HashMap<String, String>>;

    /// Every open pull request the sync kept in `scope`, with the files it
    /// changes as the sync linked them (`modifies`): what is open against a
    /// directory, answered from what was synced rather than asked of the
    /// provider. An `Err` means it is UNKNOWN.
    async fn open_pull_files(
        &self,
        _ctx: &toolkit_security::SecurityContext,
        _scope: &str,
    ) -> anyhow::Result<Vec<OpenPullFiles>> {
        anyhow::bail!("open pull requests' files are not offered here")
    }
}

/// One open pull request and the files it changes ([`ArtifactFiles::open_pull_files`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenPullFiles {
    /// `owner/repo`.
    pub repo: String,
    pub number: i64,
    /// Repo-relative paths of the files the sync linked it to: those it
    /// changes that the repository's listing holds.
    pub paths: Vec<String>,
}

/// What a project's synced repositories show about its delivery: the CI runs
/// and the pull requests waiting on a review — the evidence the documents
/// gear's stage gates of kind `tests` and `review` read (issue #782).
#[async_trait]
pub trait DeliveryEvidence: Send + Sync + 'static {
    /// Every CI run the sync kept in `scope` (a project's tenant id).
    async fn ci_runs(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<CiRun>>;

    /// How many open pull requests in `scope` wait on a reviewer.
    async fn pulls_waiting_on_review(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<u32>;
}

/// One open pull request and who it waits on, as `open-pull-requests`
/// classifies it — the accounts as the provider names them, for a gear that
/// reads them as people itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenPull {
    pub id: String,
    pub number: i64,
    pub title: String,
    pub url: Option<String>,
    /// The project whose sync wrote it.
    pub project_id: Option<String>,
    pub author: Option<String>,
    /// `review`, `author`, `merge`, `draft` or `nobody`.
    pub waiting: String,
    /// The accounts at the front of its queue.
    pub waiting_on: Vec<String>,
    /// Everybody asked to review it or who did.
    pub reviewers: Vec<String>,
    pub days_open: Option<u32>,
    pub days_since_update: Option<u32>,
}

/// A project's open pull requests, classified — what the organization's
/// overview counts stuck work from. One indexed read in scope.
#[async_trait]
pub trait OpenPullRequests: Send + Sync + 'static {
    async fn open_pulls(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<OpenPull>>;

    /// [`Self::open_pulls`] for several projects at once, in the order the
    /// projects are given: one read for all of them. A project whose read
    /// failed contributes nothing. Defaulted to one read per project.
    async fn open_pulls_in(
        &self,
        ctx: &toolkit_security::SecurityContext,
        projects: &[String],
    ) -> Vec<OpenPull> {
        let reads =
            futures_util::future::join_all(projects.iter().map(|p| self.open_pulls(ctx, p))).await;
        reads.into_iter().filter_map(Result::ok).flatten().collect()
    }
}

/// One piece of a project's work, as the sync keeps it: an issue, a pull
/// request or a commit, with the text a person wrote on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkItem {
    /// `issue`, `pull_request` or `commit`.
    pub kind: String,
    /// The issue's or pull request's number; `None` for a commit.
    pub number: Option<i64>,
    /// The title, or a commit's subject line.
    pub title: String,
    /// The body, or a commit's whole message. Empty when the sync dropped an
    /// oversized body.
    pub text: String,
    pub url: Option<String>,
    /// `open` or `closed` for an issue or pull request.
    pub state: Option<String>,
    pub merged: bool,
    /// A commit's short sha.
    pub sha: Option<String>,
}

/// A project's issues, pull requests and commits, for the gear that links
/// them to what the documents require (`docs/project-and-product.md`, "The
/// links"). Three indexed reads in scope, as [`ProjectSignalSource`] makes.
#[async_trait]
pub trait ProjectWork: Send + Sync + 'static {
    /// The work in `scope` (a project's tenant id), in no particular order.
    async fn project_work(
        &self,
        ctx: &toolkit_security::SecurityContext,
        scope: &str,
    ) -> anyhow::Result<Vec<WorkItem>>;
}

/// What a document's recorded verdicts say, for its row on the Specs list
/// ([`ArtifactFiles::reviews`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewSummary {
    /// `recorded_at` of the newest verdict, as written. `None` when no verdict
    /// carries a readable one — never checked, or checked before verdicts
    /// were dated.
    pub checked_at: Option<String>,
    /// The findings still to fix, summed over every detector's verdict.
    pub findings: u32,
}

/// One CI run as the sync kept it ([`DeliveryEvidence::ci_runs`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CiRun {
    pub id: String,
    /// The repo node it ran in.
    pub repo: Option<String>,
    pub workflow: String,
    pub workflow_path: Option<String>,
    pub title: Option<String>,
    pub event: Option<String>,
    pub branch: Option<String>,
    pub sha: String,
    /// `queued`, `in_progress`, `completed`.
    pub status: Option<String>,
    /// For a completed run: `success`, `failure`, `cancelled`, …
    pub conclusion: Option<String>,
    pub url: Option<String>,
    pub number: Option<i64>,
    /// Which attempt the run is at: a re-run reads the same run again.
    pub attempt: Option<i64>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// The branches taken to be a repository's mainline when nothing says which.
pub const MAINLINES: [&str; 3] = ["main", "master", "trunk"];

/// The newest completed run on a mainline, else the newest completed run at
/// all: what says whether the project's code passes its CI now.
pub fn latest_completed(runs: &[CiRun]) -> Option<&CiRun> {
    let completed = || {
        runs.iter()
            .filter(|r| r.status.as_deref() == Some("completed"))
    };
    completed()
        .filter(|r| r.branch.as_deref().is_some_and(|b| MAINLINES.contains(&b)))
        .max_by(|a, b| a.created_at.cmp(&b.created_at))
        .or_else(|| completed().max_by(|a, b| a.created_at.cmp(&b.created_at)))
}

#[cfg(test)]
mod text_of_tests {
    use super::*;

    #[test]
    fn only_the_wanted_paths_keep_their_text_and_every_path_stays_listed() {
        let listing = vec![
            ("docs/PRD.md".to_owned(), Some("# PRD".to_owned())),
            ("src/main.rs".to_owned(), Some("fn main() {}".to_owned())),
            ("logo.png".to_owned(), None),
        ];
        let wanted = BTreeSet::from(["docs/PRD.md".to_owned(), "logo.png".to_owned()]);
        assert_eq!(
            text_of(listing, &wanted),
            [
                ("docs/PRD.md".to_owned(), Some("# PRD".to_owned())),
                ("src/main.rs".to_owned(), None),
                ("logo.png".to_owned(), None),
            ]
        );
    }
}
