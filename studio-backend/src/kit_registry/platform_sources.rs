//! The platform shelf's kits a deployment names (#1156):
//! `STUDIO_KIT_PLATFORM_SOURCES`, so a fresh installation comes up with them
//! without a person adding each one.
//!
//! The variable is a JSON array of sources, each the body of `POST
//! /platform-shelf` plus `base`: `{connection_id, repository, path?, ref?,
//! slug?, base?}`. Unset or `[]` adds nothing; a value that does not read
//! stops the gear at start, as `STUDIO_KIT_CATALOGUE` does.
//!
//! In the background after start, as the gear's own identity, each source
//! not yet on the platform's shelf is added ([`super::shelf`]); one already
//! there is left as it is, not refreshed, so what an administrator did to it
//! since stands. A source this run added with `base: true` is also installed
//! as a base kit, unless the root already records it. A source that cannot be
//! read yet (the connector not up, the repository unreachable) is logged and
//! tried again a few times; it never stops the backend.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use serde::Deserialize;
use uuid::Uuid;

use super::installed::KitInstaller;
use super::shelf::{ShelfKit, SourceInput, normalize_input};

/// The deployment's platform shelf sources.
pub const PLATFORM_SOURCES_ENV: &str = "STUDIO_KIT_PLATFORM_SOURCES";

/// How long after start the first pass waits, then each retry of what is
/// left: the connector and the account service come up beside this gear.
const DELAYS: [Duration; 5] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];

/// One source of `STUDIO_KIT_PLATFORM_SOURCES`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformSource {
    pub connection_id: Uuid,
    /// `owner/name`.
    pub repository: String,
    /// The kit's directory in the repository; empty for its root.
    #[serde(default)]
    pub path: String,
    /// The ref it follows; unset is the default branch.
    #[serde(default, rename = "ref")]
    pub git_ref: Option<String>,
    /// Which kit of a multi-kit `.cf-studio-kit.toml`.
    #[serde(default)]
    pub slug: Option<String>,
    /// Also install it as a base kit, for every organization.
    #[serde(default)]
    pub base: bool,
}

impl PlatformSource {
    /// What adding it to the shelf names, checked as a request's would be.
    fn input(&self) -> anyhow::Result<SourceInput> {
        normalize_input(SourceInput {
            connection_id: self.connection_id,
            repository: self.repository.clone(),
            path: self.path.clone(),
            git_ref: self.git_ref.clone(),
            slug: self.slug.clone(),
        })
        .map_err(|r| anyhow::anyhow!("{r}"))
    }
}

/// Read the variable's value: a JSON array of sources, each well formed.
pub fn parse(json: &str) -> anyhow::Result<Vec<PlatformSource>> {
    let sources: Vec<PlatformSource> =
        serde_json::from_str(json).context("not a JSON array of kit sources")?;
    for (i, source) in sources.iter().enumerate() {
        source
            .input()
            .with_context(|| format!("source {i} ({})", source.repository))?;
    }
    Ok(sources)
}

/// `STUDIO_KIT_PLATFORM_SOURCES`, read once at start. Unset or blank is none;
/// a value that does not read is refused.
pub fn from_env() -> anyhow::Result<Vec<PlatformSource>> {
    match std::env::var(PLATFORM_SOURCES_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        Some(json) => parse(&json).context(PLATFORM_SOURCES_ENV),
        None => Ok(Vec::new()),
    }
}

/// Is the kit `input` names already on the shelf: the slug, when the source
/// names one, else the same directory of the same repository through the
/// same connection.
fn on_shelf(shelf: &[ShelfKit], input: &SourceInput) -> bool {
    shelf.iter().any(|kit| match &input.slug {
        Some(slug) => kit.kit.slug == *slug,
        None => {
            kit.origin.connection_id == input.connection_id
                && kit
                    .origin
                    .repository
                    .eq_ignore_ascii_case(&input.repository)
                && kit.origin.path.trim_matches('/') == input.path
        }
    })
}

/// A source still to do: added to the shelf by this run when `added` names
/// its kit, so only its base installation is left.
#[derive(Clone, Debug)]
pub struct Todo {
    pub source: PlatformSource,
    pub added: Option<String>,
}

impl From<PlatformSource> for Todo {
    fn from(source: PlatformSource) -> Self {
        Self {
            source,
            added: None,
        }
    }
}

/// One pass over `todo`: what is left, each with why it failed.
pub async fn apply(installer: &KitInstaller, todo: Vec<Todo>) -> Vec<(Todo, String)> {
    let mut left = Vec::new();
    for mut item in todo {
        if let Err(why) = apply_one(installer, &mut item).await {
            left.push((item, why));
        }
    }
    left
}

async fn apply_one(installer: &KitInstaller, item: &mut Todo) -> Result<(), String> {
    let slug = match item.added.clone() {
        Some(slug) => slug,
        None => {
            let input = item.source.input().map_err(|e| e.to_string())?;
            let shelf = installer
                .platform_shelf()
                .await
                .map_err(|r| r.to_string())?;
            if on_shelf(&shelf, &input) {
                return Ok(());
            }
            let kit = installer
                .add_platform_shelf_kit_as_gear(input)
                .await
                .map_err(|r| r.to_string())?;
            tracing::info!(
                kit = %kit.kit.slug,
                repository = %kit.origin.repository,
                commit = %kit.origin.commit,
                "studio-kits: {PLATFORM_SOURCES_ENV} put a kit on the platform's shelf"
            );
            item.added = Some(kit.kit.slug.clone());
            kit.kit.slug
        }
    };
    if item.source.base
        && let Some(kit) = installer
            .install_base_as_gear(&slug)
            .await
            .map_err(|r| r.to_string())?
    {
        tracing::info!(
            kit = %kit.kit_slug,
            version = %kit.version,
            "studio-kits: {PLATFORM_SOURCES_ENV} installed a base kit"
        );
    }
    Ok(())
}

/// Add `sources` in the background, retrying what fails. Nothing when there
/// are none.
pub fn start(installer: Arc<KitInstaller>, sources: Vec<PlatformSource>) {
    if sources.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let mut todo: Vec<Todo> = sources.into_iter().map(Todo::from).collect();
        for (attempt, delay) in DELAYS.iter().enumerate() {
            tokio::time::sleep(*delay).await;
            let left = apply(&installer, todo).await;
            if left.is_empty() {
                return;
            }
            let last = attempt + 1 == DELAYS.len();
            for (item, why) in &left {
                tracing::warn!(
                    repository = %item.source.repository,
                    path = %item.source.path,
                    error = %why,
                    "studio-kits: {PLATFORM_SOURCES_ENV}: a source was not added{}",
                    if last { "; giving up until the next start" } else { "; trying again" }
                );
            }
            todo = left.into_iter().map(|(item, _)| item).collect();
        }
    });
}

#[cfg(test)]
#[path = "platform_sources_tests.rs"]
mod tests;
