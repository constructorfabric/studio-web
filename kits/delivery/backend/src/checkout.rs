//! This server's checkout of a project's source, as this gear reads it: the
//! directory the core hands over (`studio_kit_ports::project::CheckoutDir`,
//! through `SourceCheckouts`), read with local `git` at the commit the last
//! sync read -- never the working tree, which the IDE may have moved, and
//! never the provider. Every read runs off the async runtime.
//!
//! The same reads as the core's `project_checkout::SourceCheckout`, for the
//! ones this gear makes.

use studio_kit_ports::project::CheckoutDir;

use crate::git;

/// The reads of a checkout this gear makes.
#[async_trait::async_trait]
pub trait CheckoutOps {
    /// `file://` and the directory: a URL to mirror this checkout from on the
    /// same server (`git::clone_or_update_into` reads it locally).
    fn local_url(&self) -> String;

    /// `path`'s text at the synced commit; `None` when it holds no such file.
    async fn read_file(&self, path: &str) -> anyhow::Result<Option<String>>;

    /// Every file's path at the synced commit (`git ls-tree`).
    async fn files(&self) -> anyhow::Result<Vec<String>>;

    /// How many commits `to` has that `from` lacks; `None` when the checkout
    /// does not hold either.
    async fn count_between(&self, from: &str, to: &str) -> Option<u32>;

    /// `rev` as a full commit id, when the checkout holds it.
    async fn resolve(&self, rev: &str) -> Option<String>;

    /// The branches of `origin` as the last sync fetched them, newest tip
    /// first, and the branch the checkout has checked out (`None` on a
    /// detached `HEAD`).
    async fn branches(&self) -> anyhow::Result<(Vec<git::RemoteBranch>, Option<String>)>;
}

#[async_trait::async_trait]
impl CheckoutOps for CheckoutDir {
    fn local_url(&self) -> String {
        git::local_url(&self.dir)
    }

    async fn read_file(&self, path: &str) -> anyhow::Result<Option<String>> {
        let (dir, rev, path) = (self.dir.clone(), self.commit.clone(), path.to_owned());
        tokio::task::spawn_blocking(move || git::show_file_at(&dir, &rev, &path))
            .await
            .map_err(|e| anyhow::anyhow!("the checkout read did not finish: {e}"))
    }

    async fn files(&self) -> anyhow::Result<Vec<String>> {
        let (dir, rev) = (self.dir.clone(), self.commit.clone());
        tokio::task::spawn_blocking(move || git::ls_tree_at(&dir, &rev))
            .await
            .map_err(|e| anyhow::anyhow!("the tree read did not finish: {e}"))?
            .map(|files| files.into_iter().map(|(path, _, _)| path).collect())
            .ok_or_else(|| anyhow::anyhow!("{}'s files could not be listed", self.full_path))
    }

    async fn count_between(&self, from: &str, to: &str) -> Option<u32> {
        let (dir, from, to) = (self.dir.clone(), from.to_owned(), to.to_owned());
        tokio::task::spawn_blocking(move || git::count_between(&dir, &from, &to))
            .await
            .ok()
            .flatten()
    }

    async fn resolve(&self, rev: &str) -> Option<String> {
        let (dir, rev) = (self.dir.clone(), rev.to_owned());
        tokio::task::spawn_blocking(move || git::resolve_commit(&dir, &rev))
            .await
            .ok()
            .flatten()
    }

    async fn branches(&self) -> anyhow::Result<(Vec<git::RemoteBranch>, Option<String>)> {
        let dir = self.dir.clone();
        tokio::task::spawn_blocking(move || (git::remote_branches(&dir), git::head_ref(&dir)))
            .await
            .map_err(|e| anyhow::anyhow!("the branches read did not finish: {e}"))
            .and_then(|(branches, head)| {
                branches.map(|b| (b, head)).ok_or_else(|| {
                    anyhow::anyhow!("{}'s branches could not be read", self.full_path)
                })
            })
    }
}

/// The directory a source is cloned into beside others: `acme/Studio.Web` →
/// `studio-web` (the last segment, lower case, anything outside
/// `[a-z0-9_-]` replaced by `-`), as the core names a source's directory.
pub fn checkout_dir(full_path: &str) -> String {
    let last = full_path.split('/').rfind(|s| !s.is_empty()).unwrap_or("");
    let dir: String = last
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if dir.is_empty() {
        FALLBACK_DIR.to_owned()
    } else {
        dir
    }
}

/// The directory of a source whose name gives none.
const FALLBACK_DIR: &str = "source";
