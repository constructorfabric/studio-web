//! The languages each of a project's repositories is written in, counted at
//! the commit the last sync read.
//!
//! Counted by [`super::languages`] from the project's one checkout of the
//! source (`port::ProjectCheckout`), never from the provider: `ls-tree` of
//! the synced commit for paths and sizes, its root `.gitattributes`, and a
//! `cat-file` of the candidates for the binary check — well under a second on
//! a 7 000-file repository.
//!
//! Counted once per synced commit and kept in `studio_source_languages`, one
//! row per (project, repository), keyed like the clone status
//! ([`super::clone_status::repository_of`]). Two writers keep it current:
//!
//! - the sync, right after it marks the commit it read ([`SourceLanguagesStore::refresh`]);
//! - the reader, `GET /studio-artifact-ingest/v1/sources/languages`, for a
//!   source whose row is missing or names another commit than its checkout
//!   now holds (a checkout synced before this table existed, or one the sync
//!   could not count).
//!
//! The project's own languages are the sum of its sources', computed on read.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::Query;
use axum::{Extension, Router};
use sea_orm::{ActiveValue, EntityTrait};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_db::Db;
use toolkit_db::secure::{SecureEntityExt, SecureInsertExt, SecureOnConflict};
use toolkit_security::{AccessScope, SecurityContext};
use uuid::Uuid;

use super::clone_status::repository_of;
use super::entity::source_languages as row;
use super::languages::{self, LanguageKind, LanguageShare};
use super::rest::StudioArtifactIngestError;

/// One source's languages, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredLanguages {
    pub repository: String,
    pub commit: String,
    pub computed_at_ms: i64,
    pub languages: Vec<LanguageShare>,
}

/// The Postgres half: one row per (project, repository).
pub struct SourceLanguagesStore {
    db: Db,
}

fn now_ms() -> i64 {
    i64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .unwrap_or_default()
}

impl SourceLanguagesStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// Every stored count of the project's sources.
    pub async fn of_project(&self, project: Uuid) -> anyhow::Result<Vec<StoredLanguages>> {
        let conn = self.db.conn()?;
        let rows = row::Entity::find()
            .secure()
            .scope_with(&AccessScope::for_tenant(project))
            .all(&conn)
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| StoredLanguages {
                repository: r.repository,
                commit: r.commit_sha,
                computed_at_ms: r.computed_at_ms,
                // A row this version cannot read is recounted, not an error.
                languages: serde_json::from_value(r.languages).unwrap_or_default(),
            })
            .collect())
    }

    async fn put(&self, project: Uuid, stored: &StoredLanguages) -> anyhow::Result<()> {
        let conn = self.db.conn()?;
        let model = row::ActiveModel {
            tenant_id: ActiveValue::Set(project),
            repository: ActiveValue::Set(stored.repository.clone()),
            commit_sha: ActiveValue::Set(stored.commit.clone()),
            computed_at_ms: ActiveValue::Set(stored.computed_at_ms),
            languages: ActiveValue::Set(serde_json::to_value(&stored.languages)?),
        };
        let on_conflict = SecureOnConflict::<row::Entity>::columns([
            row::Column::TenantId,
            row::Column::Repository,
        ])
        .update_columns([
            row::Column::CommitSha,
            row::Column::ComputedAtMs,
            row::Column::Languages,
        ])?;
        row::Entity::insert(model)
            .secure()
            .scope_unchecked(&AccessScope::for_tenant(project))?
            .on_conflict(on_conflict)
            .exec(&conn)
            .await?;
        Ok(())
    }

    /// The languages of the source `clone_url` at `commit`, counted from its
    /// checkout at `dir` unless `known` already holds that commit, and
    /// stored. `None` when the URL keys no repository or the checkout does
    /// not hold the commit.
    pub async fn refresh(
        &self,
        project: Uuid,
        clone_url: &str,
        dir: PathBuf,
        commit: String,
        known: Option<&StoredLanguages>,
    ) -> anyhow::Result<Option<StoredLanguages>> {
        let Some(repository) = repository_of(clone_url) else {
            return Ok(None);
        };
        if let Some(known) = known.filter(|k| k.repository == repository && k.commit == commit) {
            return Ok(Some(known.clone()));
        }
        let at = commit.clone();
        let Some(counted) =
            tokio::task::spawn_blocking(move || languages::of_checkout(&dir, &at)).await?
        else {
            return Ok(None);
        };
        let stored = StoredLanguages {
            repository,
            commit,
            computed_at_ms: now_ms(),
            languages: counted,
        };
        self.put(project, &stored).await?;
        Ok(Some(stored))
    }

    /// [`Self::refresh`] reading the stored row itself: what the sync calls
    /// after it marks a commit.
    pub async fn refresh_after_sync(
        &self,
        project: Uuid,
        clone_url: &str,
        dir: PathBuf,
        commit: String,
    ) -> anyhow::Result<()> {
        let key = repository_of(clone_url);
        let stored = self.of_project(project).await?;
        let known = stored.iter().find(|s| Some(&s.repository) == key.as_ref());
        self.refresh(project, clone_url, dir, commit, known).await?;
        Ok(())
    }
}

fn rfc3339(at_ms: i64) -> Option<String> {
    let at = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(at_ms) * 1_000_000).ok()?;
    at.format(&time::format_description::well_known::Rfc3339)
        .ok()
}

/// The sum of several sources' languages, biggest first, each with its share
/// of the sum.
pub fn aggregate<'a>(sources: impl IntoIterator<Item = &'a [LanguageShare]>) -> Vec<LanguageShare> {
    let mut by_name: HashMap<String, (LanguageKind, u64, u32)> = HashMap::new();
    for shares in sources {
        for s in shares {
            let entry = by_name.entry(s.name.clone()).or_insert((s.kind, 0, 0));
            entry.1 += s.bytes;
            entry.2 += s.files;
        }
    }
    let total: u64 = by_name.values().map(|(_, b, _)| b).sum();
    let mut out: Vec<LanguageShare> = by_name
        .into_iter()
        .map(|(name, (kind, bytes, files))| LanguageShare {
            name,
            kind,
            bytes,
            files,
            #[allow(clippy::cast_precision_loss)]
            share: if total == 0 {
                0.0
            } else {
                ((bytes as f64 / total as f64) * 10_000.0).round() / 10_000.0
            },
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    out
}

/* ── REST ── */

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// One language of a repository (or of the project).
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct LanguageShareDto {
    /// The language's name, as GitHub's linguist spells it (`TypeScript`,
    /// `C#`, `Dockerfile`).
    pub name: String,
    /// `programming`, `markup`, `data` or `prose`. A headline shows
    /// programming (and markup) languages; data and prose are config and
    /// documentation.
    pub kind: String,
    /// Bytes of the language's files at the counted commit.
    pub bytes: u64,
    /// How many files.
    pub files: u32,
    /// `bytes` over every counted byte of the repository (or project), 0..=1.
    pub share: f64,
}

impl From<&LanguageShare> for LanguageShareDto {
    fn from(s: &LanguageShare) -> Self {
        Self {
            name: s.name.clone(),
            kind: s.kind.as_str().to_owned(),
            bytes: s.bytes,
            files: s.files,
            share: s.share,
        }
    }
}

/// One project source and its languages.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SourceLanguagesDto {
    /// The source's clone URL as the project's config records it.
    pub clone_url: String,
    /// `owner/repo` on the provider.
    pub full_path: String,
    /// `counted`, or `never` (no checkout on this server yet: nothing synced).
    pub state: String,
    /// The full SHA the languages were counted at; absent when never.
    pub commit: Option<String>,
    /// RFC 3339, when they were counted; absent when never.
    pub computed_at: Option<String>,
    /// Every counted byte of the repository.
    pub total_bytes: u64,
    /// Biggest first; empty when never.
    pub languages: Vec<LanguageShareDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SourceLanguagesListDto {
    /// One per source in the project's config, in its order.
    pub items: Vec<SourceLanguagesDto>,
    pub total: u32,
    /// The project as a whole: an object of its own, so this list's
    /// collection stays `items` (B1).
    pub project: ProjectLanguagesDto,
}

/// The project's languages: every counted source's summed.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectLanguagesDto {
    /// Biggest first, with shares of the sum.
    pub languages: Vec<LanguageShareDto>,
}

#[derive(Debug, serde::Deserialize)]
pub struct LanguagesQuery {
    pub project_id: String,
}

/// The source's item as the API shows it: `never` without a count.
pub fn item_of(
    source: &studio_kit_ports::sources::ProjectSource,
    counted: Option<&StoredLanguages>,
) -> SourceLanguagesDto {
    SourceLanguagesDto {
        clone_url: source.clone_url.clone(),
        full_path: source.full_path.clone(),
        state: if counted.is_some() {
            "counted"
        } else {
            "never"
        }
        .to_owned(),
        commit: counted.map(|c| c.commit.clone()),
        computed_at: counted.and_then(|c| rfc3339(c.computed_at_ms)),
        total_bytes: counted.map_or(0, |c| c.languages.iter().map(|l| l.bytes).sum()),
        languages: counted
            .map(|c| c.languages.iter().map(LanguageShareDto::from).collect())
            .unwrap_or_default(),
    }
}

/// The list the route answers: an item per source, in their order, and the
/// project's sum of them.
pub fn list_of(
    sources: &[studio_kit_ports::sources::ProjectSource],
    counted: &[Option<StoredLanguages>],
) -> SourceLanguagesListDto {
    let items: Vec<SourceLanguagesDto> = sources
        .iter()
        .zip(counted.iter())
        .map(|(source, c)| item_of(source, c.as_ref()))
        .collect();
    let project_languages = aggregate(counted.iter().flatten().map(|c| c.languages.as_slice()))
        .iter()
        .map(LanguageShareDto::from)
        .collect();
    SourceLanguagesListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
        project: ProjectLanguagesDto {
            languages: project_languages,
        },
    }
}

#[derive(Clone)]
struct LanguagesApi {
    /// `None` = the gear has no database; the route answers 503.
    store: Option<Arc<SourceLanguagesStore>>,
    /// `None` = the gear booted without its service: only what is stored is
    /// shown.
    checkouts: Option<Arc<dyn super::port::ProjectCheckout>>,
    hub: Arc<ClientHub>,
}

/// GET /studio-artifact-ingest/v1/sources/languages?project_id=
async fn list_languages(
    Extension(ctx): Extension<SecurityContext>,
    Extension(api): Extension<LanguagesApi>,
    Query(query): Query<LanguagesQuery>,
) -> ApiResult<JsonBody<SourceLanguagesListDto>> {
    let project = Uuid::parse_str(query.project_id.trim()).map_err(|_| {
        StudioArtifactIngestError::invalid_argument()
            .with_field_violation("project_id", "must name a project".to_owned(), "INVALID")
            .create()
    })?;
    let store = api.store.as_ref().ok_or_else(|| {
        CanonicalError::service_unavailable()
            .with_detail(
                "source languages are not available in this deployment \
                 (studio-artifact-ingest has no database configured)",
            )
            .create()
    })?;
    let am = api
        .hub
        .get::<dyn account_management_sdk::AccountManagementClient>()
        .map_err(|_| {
            CanonicalError::service_unavailable()
                .with_detail("account-management is not available")
                .create()
        })?;
    // Reading the project's config as the caller IS the access decision.
    let sources = studio_kit_ports::sources::read_checked(am.as_ref(), &ctx, project)
        .await
        .map_err(|why| CanonicalError::internal(why).create())?
        .ok_or_else(|| {
            StudioArtifactIngestError::not_found(format!("project {project} is not found"))
                .with_resource(project.to_string())
                .create()
        })?;
    let stored = store
        .of_project(project)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let mut counted: Vec<Option<StoredLanguages>> = Vec::with_capacity(sources.len());
    for source in &sources {
        let key = repository_of(&source.clone_url);
        let known = stored.iter().find(|s| key.as_ref() == Some(&s.repository));
        let checkout = match &api.checkouts {
            Some(port) => port.source_checkout(project, source, None).await,
            None => None,
        };
        let fresh = match checkout {
            // Counted here when the sync has not (or not at this commit).
            Some(checkout) => store
                .refresh(
                    project,
                    &source.clone_url,
                    checkout.dir,
                    checkout.commit,
                    known,
                )
                .await
                .unwrap_or_else(|e| {
                    tracing::warn!(%project, repo = %source.full_path, error = %format!("{e:#}"), "studio-artifact-ingest: the source's languages could not be counted");
                    known.cloned()
                }),
            // No checkout on this server (yet, or any more): what was counted.
            None => known.cloned(),
        };
        counted.push(fresh);
    }
    Ok(Json(list_of(&sources, &counted)))
}

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    store: Option<Arc<SourceLanguagesStore>>,
    checkouts: Option<Arc<dyn super::port::ProjectCheckout>>,
    hub: Arc<ClientHub>,
) -> Router {
    let router = OperationBuilder::get("/studio-artifact-ingest/v1/sources/languages")
        .operation_id("studio_artifact_ingest.list_source_languages")
        .summary("Which languages each of a project's repositories is written in")
        .description(
            "One item per source in the project's config, in its order: the languages of \
             the commit the last sync read, as bytes per language (by file name and \
             extension, linguist-style; vendored, generated and binary files and files \
             over 1 MiB left out; the repository's `.gitattributes` `linguist-*` \
             attributes honored), biggest first, each with its `kind` (`programming`, \
             `markup`, `data`, `prose`) and `share`. `state` is `never` until the source \
             has a checkout on this server. `project.languages` sums the sources. Counted \
             once per synced commit and kept. 404 when the project is not the caller's to \
             reach; 503 where the gear has no database.",
        )
        .tag("StudioArtifactIngest")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project whose sources to report")
        .handler(list_languages)
        .json_response_with_schema::<SourceLanguagesListDto>(
            openapi,
            StatusCode::OK,
            "The sources' languages",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);
    router.layer(Extension(LanguagesApi {
        store,
        checkouts,
        hub,
    }))
}

// Its PostgreSQL comes from `test-support` (`crate::test_pg`).
#[cfg(all(test, feature = "test-support"))]
#[path = "source_languages_tests.rs"]
mod tests;
