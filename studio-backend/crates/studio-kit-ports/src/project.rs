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

/// Whether a caller reaches a project. Filled by Project model's documents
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
