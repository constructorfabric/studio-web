//! Which gears go into a project's product, as the gears-matcher service
//! reads its specifications (`docs/design/product-gear-match.md`).
//!
//! A person asks for a match; the request is checked as them (they reach the
//! project, its documents are read as they read them) and becomes one
//! `product.gear_match` run on studio-tasks ([`task`]), which submits the
//! documents to the matcher, follows its run and keeps the coverage report
//! with the project ([`store`]). Reading the report for a person -- per
//! requirement its verdict, candidates, evidence, passage and what Studio
//! offers -- is [`report`]. Nothing here changes the product: a proposed gear
//! goes in when a member adds it, through the product's own completion.
//!
//! The matcher is optional. Without its address or secret ([`config`]) every
//! route of the match answers 503 saying which, and nothing else of the
//! product changes.

pub mod client;
pub mod config;
pub mod report;
pub mod services;
pub mod settings;
pub mod store;
pub mod task;
pub mod usage;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use client::{Matcher, MatcherError};
use config::MatcherConfig;
use report::SentDocument;
use services::{MatcherDirectory, NOT_CONFIGURED, NOT_CONNECTED, SHIPPED_STRATEGY};
use store::{Change, Match, MatchStore, Note};

/// The matcher's own defaults (`GET /v1/info` `limits`), used when it does
/// not say.
const MAX_DOCUMENTS: usize = 20;
const MAX_DOCUMENT_BYTES: usize = 500_000;
const MAX_REQUEST_BYTES: usize = 2_000_000;

/// How many matches a project's history lists.
pub const HISTORY_MAX: u64 = 50;

/// Why a match was not started or read.
#[derive(Debug)]
pub enum Refusal {
    /// The matcher, the database or a port is not here: 503.
    Unavailable(String),
    /// The caller does not reach the project, or no such match: 404.
    NotFound(String),
    /// The request cannot be served as it is: 400 naming the field.
    Invalid {
        field: &'static str,
        why: String,
    },
    Internal(anyhow::Error),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(m) | Self::NotFound(m) => f.write_str(m),
            Self::Invalid { field, why } => write!(f, "{field}: {why}"),
            Self::Internal(e) => write!(f, "{e:#}"),
        }
    }
}

impl From<anyhow::Error> for Refusal {
    fn from(e: anyhow::Error) -> Self {
        Self::Internal(e)
    }
}

/// What a person asks a match to read.
#[derive(Debug, Default, Clone)]
pub struct StartRequest {
    pub paths: Vec<String>,
    pub glob: Option<String>,
    /// Gears that are the product itself, never offered as candidates.
    pub own_gears: Vec<String>,
    /// Read documents not in the spec format too, with at most this many
    /// model calls; the deployment's default when absent.
    pub extract_max_calls: Option<u32>,
    pub idempotency_key: Option<String>,
}

/// The services, the store and the ports a match needs.
pub struct GearMatches {
    pub config: MatcherConfig,
    /// The deployment's own gears-matcher (`config.gears_matcher`): the
    /// shipped strategy's service where the organization connected none.
    pub matcher: Arc<dyn Matcher>,
    store: Option<Arc<MatchStore>>,
    hub: Arc<ClientHub>,
    /// The services organizations connected for their strategies.
    directory: Arc<dyn MatcherDirectory>,
    /// The last `GET /v1/info` per organization and strategy, for the
    /// organization page's live check.
    info_cache: tokio::sync::Mutex<
        std::collections::HashMap<(Uuid, String), (std::time::Instant, LiveInfo)>,
    >,
}

/// How long a live check of the service is kept before it is asked again.
pub const INFO_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// What the service said when it was last asked (`GET /v1/info`).
#[derive(Clone, Debug, PartialEq)]
pub struct LiveInfo {
    /// When it was asked, epoch milliseconds.
    pub checked_at_ms: i64,
    /// Its answer; `Err` saying why when it did not answer.
    pub answer: Result<Value, String>,
}

/// The engine's catalogue gears a matcher cannot see: every gear of a root
/// other than the platform's `platform` root (the organization's gear
/// repositories, its projects' own), as `gears` of `POST /v1/runs`. A gear
/// whose ids do not fit the matcher's `<source>/<gear id>` is left out, and
/// texts are cut to the matcher's bounds.
pub fn matcher_gears(catalogue: &Value, platform: &str) -> Vec<Value> {
    const MAX_GEARS: usize = 1000;
    let source_ok = |s: &str| {
        s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    let id_ok = |s: &str| {
        s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    fn text<'a>(g: &'a Value, k: &str) -> Option<&'a str> {
        g.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
    }
    let Some(gears) = catalogue.get("gears").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out: Vec<Value> = gears
        .values()
        .filter_map(|g| {
            let id = text(g, "id")?;
            let source = text(g, "source")?;
            if source == platform || !source_ok(source) || !id_ok(id) {
                return None;
            }
            let caps: Vec<String> = g
                .get("runtime_caps")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .filter(|c| !c.is_empty())
                        .take(50)
                        .map(|c| cut(c, 100))
                        .collect()
                })
                .unwrap_or_default();
            Some(json!({
                "id": format!("{source}/{id}"),
                "name": cut(text(g, "display_name").unwrap_or(id), 200),
                "category": text(g, "category").map(|c| cut(c, 100)),
                "description": text(g, "description").map(|d| cut(d, 4000)),
                "capabilities": caps,
                "crate": g.pointer("/package/crate_name").and_then(Value::as_str).map(|c| cut(c, 200)),
                "path": text(g, "gdl_path").map(|p| cut(p, 300)),
            }))
        })
        .collect();
    out.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    out.truncate(MAX_GEARS);
    out
}

/// How long a run waits for the projects' roots after a restart.
pub(super) const PROJECT_ROOTS_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

impl GearMatches {
    /// The organization's gears for the matcher ([`matcher_gears`]), read
    /// from the engine as the organization's scope sees it. None when the
    /// engine is off or its catalogue cannot be read: the match runs on the
    /// matcher's own catalogue, as before.
    pub(super) async fn organization_gears(
        &self,
        organization: &studio_kit_ports::reach::Reached,
    ) -> Vec<Value> {
        let org = organization.tenant();
        let Some(gearbox) = super::port::engine(&self.hub) else {
            tracing::info!(%org, "studio-product: the matcher gets no organization gears: the engine is off");
            return Vec::new();
        };
        let scope =
            super::gear_roots::scope_for(&gearbox, &self.hub, Some(organization), false).await;
        // Right after a restart the projects' roots are read in the background,
        // and a catalogue read before they land lacks a project's own gears --
        // the match started first after a restart sent none. Waited for in the
        // run, which has the time.
        let deadline = std::time::Instant::now() + PROJECT_ROOTS_WAIT;
        while super::gear_roots::projects_still_reading(&gearbox, org)
            && std::time::Instant::now() < deadline
        {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        if super::gear_roots::projects_still_reading(&gearbox, org) {
            tracing::info!(%org, "studio-product: the projects' gears are still being read; the matcher gets the organization's gear repositories only");
        }
        match gearbox.catalogue_json(scope).await {
            Ok((raw, _)) => {
                let platform = gearbox.corpus_source_id(scope);
                let gears = matcher_gears(&raw, &platform);
                // Counted here: inside the macro `Value` is tracing's.
                let in_catalogue = raw
                    .get("gears")
                    .and_then(Value::as_object)
                    .map_or(0, |m| m.len());
                tracing::info!(
                    %org,
                    scope = ?scope,
                    platform = %platform,
                    catalogue = in_catalogue,
                    sent = gears.len(),
                    "studio-product: organization gears for the matcher"
                );
                gears
            }
            Err(e) => {
                tracing::warn!(error = %e, "studio-product: the matcher gets no organization gears: the engine's catalogue could not be read");
                Vec::new()
            }
        }
    }

    pub fn new(
        config: MatcherConfig,
        matcher: Arc<dyn Matcher>,
        store: Option<Arc<MatchStore>>,
        hub: Arc<ClientHub>,
    ) -> Self {
        let directory = Arc::new(services::ConnectionDirectory::new(
            Arc::clone(&hub),
            config.request_timeout_secs,
        ));
        Self {
            config,
            matcher,
            store,
            hub,
            directory,
            info_cache: tokio::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// The same, finding the strategies' services in `directory` (a test's).
    #[cfg(test)]
    pub fn with_directory(mut self, directory: Arc<dyn MatcherDirectory>) -> Self {
        self.directory = directory;
        self
    }

    /// The service that runs `strategy`'s matches in organization `org`: the
    /// one the organization connected for it, else -- for the shipped
    /// strategy -- the deployment's own.
    pub async fn matcher_for(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        strategy: &str,
    ) -> Result<Arc<dyn Matcher>, Refusal> {
        self.service_for(ctx, org, strategy).await.map(|(m, _)| m)
    }

    /// The same, saying whose service it is: the organization's own
    /// connection, or the deployment's, which every organization shares.
    pub async fn service_for(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        strategy: &str,
    ) -> Result<(Arc<dyn Matcher>, settings::ServiceScope), Refusal> {
        match self.directory.connected(ctx, org, strategy).await {
            Ok(Some(m)) => return Ok((m, settings::ServiceScope::Organization)),
            Ok(None) => {}
            Err(why) => tracing::warn!(%org, strategy, "studio-product: {why}"),
        }
        if strategy == SHIPPED_STRATEGY {
            return match self.matcher.missing() {
                None => Ok((
                    Arc::clone(&self.matcher),
                    settings::ServiceScope::Deployment,
                )),
                Some(why) => Err(Refusal::Unavailable(why)),
            };
        }
        Err(Refusal::Unavailable(format!(
            "no service is connected for the `{strategy}` strategy: an organization \
             administrator connects one on Organization › Gears matcher (its address and \
             secret, as an assembly service connection)"
        )))
    }

    /// Why `strategy`'s matches cannot run in `org`, as a code and a
    /// sentence; `None` when they can.
    pub async fn service_refusal(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        strategy: &str,
    ) -> Option<(&'static str, String)> {
        if let Err(r) = self.store() {
            return Some((NOT_CONFIGURED, r.to_string()));
        }
        match self.matcher_for(ctx, org, strategy).await {
            Ok(_) => None,
            Err(r) if strategy == SHIPPED_STRATEGY => Some((NOT_CONFIGURED, r.to_string())),
            Err(r) => Some((NOT_CONNECTED, r.to_string())),
        }
    }

    /// Whether `strategy`'s service answers now: its `GET /v1/info`, asked
    /// at most once per [`INFO_TTL`]. `None` when there is no service to ask
    /// (not configured, not connected).
    pub async fn live_info(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        strategy: &str,
    ) -> Option<LiveInfo> {
        let matcher = self.matcher_for(ctx, org, strategy).await.ok()?;
        let key = (org, strategy.to_owned());
        let mut cache = self.info_cache.lock().await;
        if let Some((at, info)) = cache.get(&key)
            && at.elapsed() < INFO_TTL
        {
            return Some(info.clone());
        }
        let info = LiveInfo {
            checked_at_ms: store::now_ms(),
            answer: matcher.info().await.map_err(|e| e.to_string()),
        };
        cache.insert(key, (std::time::Instant::now(), info.clone()));
        Some(info)
    }

    /// Forget what the service said when last asked, so the next live check
    /// asks again: its run settings changed, and with them its models. The
    /// deployment's service is every organization's, so its answer is
    /// forgotten for all of them.
    pub async fn forget_info(&self, org: Uuid, strategy: &str, scope: settings::ServiceScope) {
        let mut cache = self.info_cache.lock().await;
        match scope {
            settings::ServiceScope::Organization => {
                cache.remove(&(org, strategy.to_owned()));
            }
            settings::ServiceScope::Deployment => cache.retain(|(_, s), _| s != strategy),
        }
    }

    pub fn store(&self) -> Result<&Arc<MatchStore>, Refusal> {
        self.store.as_ref().ok_or_else(|| {
            Refusal::Unavailable(
                "gear matches are not kept in this deployment: studio-product has no database"
                    .to_owned(),
            )
        })
    }

    /// `strategy`'s service can be called in `org` and its reports kept.
    pub async fn available_for(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        strategy: &str,
    ) -> Result<(&Arc<MatchStore>, Arc<dyn Matcher>), Refusal> {
        let store = self.store()?;
        Ok((store, self.matcher_for(ctx, org, strategy).await?))
    }

    fn queue(&self) -> Result<Arc<dyn studio_kit_ports::tasks::TaskQueue>, Refusal> {
        self.hub
            .get_scoped::<dyn studio_kit_ports::tasks::TaskQueue>(&ClientScope::gts_id(
                studio_kit_ports::tasks::TASK_QUEUE_INSTANCE_ID,
            ))
            .map_err(|_| {
                Refusal::Unavailable(
                    "a gear match cannot run here: studio-tasks has no database".to_owned(),
                )
            })
    }

    /// The core's proof that the caller reaches `org`: the queue files,
    /// reads and stops a match's run only on it (ADR-0079 Amendment 3).
    async fn reach_org(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> Result<studio_kit_ports::reach::Reached, Refusal> {
        studio_kit_ports::reach::reach(&self.hub, ctx, org)
            .await
            .map_err(|e| match e {
                studio_kit_ports::reach::NotReached::Refused(_) => {
                    Refusal::NotFound(format!("there is no organization {org} for this caller"))
                }
                studio_kit_ports::reach::NotReached::Unavailable(m) => Refusal::Unavailable(m),
            })
    }

    /// Start a match of `project` (in organization `org`) as the caller:
    /// read its specifications as they read them, prepare what is sent, keep
    /// the match and queue its run. The same idempotency key answers the
    /// match it made first.
    pub async fn start(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        project: Uuid,
        product: &str,
        strategy: &str,
        request: StartRequest,
    ) -> Result<Match, Refusal> {
        let (store, matcher) = self.available_for(ctx, org, strategy).await?;
        let key = match request.idempotency_key.as_deref().map(str::trim) {
            Some(k) if !k.is_empty() => {
                if !key_ok(k) {
                    return Err(Refusal::Invalid {
                        field: "idempotency_key",
                        why: "1 to 100 characters of letters, digits, `.`, `_`, `:` and `-`".into(),
                    });
                }
                Some(k.to_owned())
            }
            _ => None,
        };
        let id = key.as_deref().map_or_else(Uuid::new_v4, |k| {
            // The shipped strategy's key as before, so a resend after the
            // upgrade still answers its match.
            let name = if strategy == SHIPPED_STRATEGY {
                format!("gear-match:{project}:{k}")
            } else {
                format!("gear-match:{project}:{strategy}:{k}")
            };
            Uuid::new_v5(&Uuid::NAMESPACE_OID, name.as_bytes())
        });
        if let Some(existing) = store.get(org, project, id).await? {
            return Ok(existing);
        }

        // The service's limits, and the proof that it answers, before
        // anything is read or kept.
        let info = matcher.info().await.map_err(|e| match e {
            MatcherError::NotConfigured(m) => Refusal::Unavailable(m),
            other => Refusal::Unavailable(format!("{other}")),
        })?;
        let limit = |k: &str, d: usize| {
            info["limits"][k]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(d)
        };
        let (max_docs, max_doc, max_body) = (
            limit("max_documents", MAX_DOCUMENTS),
            limit("max_document_bytes", MAX_DOCUMENT_BYTES),
            limit("max_request_bytes", MAX_REQUEST_BYTES),
        );

        let (texts, unread) = self.spec_texts(ctx, project, &request).await?;
        let nothing_named = request.paths.is_empty() && request.glob.is_none();
        if let Some(why) = unreadable_prds(&texts, &unread, nothing_named) {
            return Err(Refusal::Invalid {
                field: "paths",
                why,
            });
        }
        let mut docs = default_selection(texts, nothing_named);
        if docs.is_empty() {
            return Err(Refusal::Invalid {
                field: "paths",
                why: "the project has no specification to read: write or upload a PRD first".into(),
            });
        }
        if docs.len() > max_docs {
            return Err(Refusal::Invalid {
                field: "paths",
                why: format!(
                    "{} documents selected; the matcher reads at most {max_docs} at once -- name \
                     the PRD and specifications to read with `paths` or `glob`",
                    docs.len()
                ),
            });
        }

        // The project's answers to earlier questions go beside the
        // requirements they answer, in the copy sent.
        let answers = store.notes(org, project, store::NOTE_ANSWER).await?;
        let (by_requirement, general) = split_answers(&answers);
        let mut sent = Vec::with_capacity(docs.len());
        let mut body_docs = Vec::with_capacity(docs.len());
        for (i, d) in docs.drain(..).enumerate() {
            let (mut text, mut answered) = report::with_answers(&d.text, &by_requirement);
            if i == 0 && !general.is_empty() {
                let pairs: Vec<(String, String)> = general
                    .iter()
                    .map(|(topic, answer, _)| (topic.clone(), answer.clone()))
                    .collect();
                text = report::with_general_answers(&text, &pairs);
                answered.extend(general.iter().map(|(_, _, id)| id.clone()));
            }
            if text.len() > max_doc {
                return Err(Refusal::Invalid {
                    field: "paths",
                    why: format!(
                        "{} is {} KB; the matcher reads documents of at most {} KB",
                        d.path,
                        text.len() / 1000,
                        max_doc / 1000
                    ),
                });
            }
            let matcher_path = unique_path(&sent, report::matcher_path(&d.path));
            let sha256 = report::sha256_hex(&text);
            sent.push(SentDocument {
                path: d.path,
                matcher_path: matcher_path.clone(),
                sha256: sha256.clone(),
                bytes: text.len() as u64,
                doc_type: d.doc_type,
                commit: d.commit,
                branch: d.branch,
                answered,
            });
            body_docs.push(json!({ "path": matcher_path, "sha256": sha256, "content": text }));
        }
        let mut options = serde_json::Map::new();
        if let Some(n) = self.config.max_calls {
            options.insert("max_calls".into(), json!(n));
        }
        if let Some(n) = request.extract_max_calls.or(self.config.extract_max_calls) {
            options.insert("extract_max_calls".into(), json!(n.max(1)));
        }
        let mut body = json!({
            "product": product,
            "own_gears": request.own_gears,
            "documents": body_docs,
        });
        // The organization's own gears are added by the run, before it
        // submits (`task.rs`): reading them can wait for the projects' roots
        // after a restart, which a request cannot (Dev, 2026-11-30: 504 after
        // 12 s).
        if !options.is_empty() {
            body["options"] = Value::Object(options);
        }
        let request_text = body.to_string();
        if request_text.len() > max_body {
            return Err(Refusal::Invalid {
                field: "paths",
                why: format!(
                    "the documents come to {} KB; the matcher takes at most {} KB at once -- \
                     select fewer",
                    request_text.len() / 1000,
                    max_body / 1000
                ),
            });
        }

        let now = store::now_ms();
        let row = Match {
            tenant_id: org,
            project_id: project,
            id,
            run_id: None,
            state: store::QUEUED.to_owned(),
            requested_by: ctx.subject_id().to_string(),
            created_at_ms: now,
            updated_at_ms: now,
            finished_at_ms: None,
            idempotency_key: format!("studio-{id}"),
            product: product.to_owned(),
            documents: serde_json::to_string(&sent).map_err(anyhow::Error::from)?,
            request: request_text,
            matcher_run_id: None,
            info: Some(info_summary(&info).to_string()),
            progress: None,
            report: None,
            totals: None,
            usage: None,
            error: None,
            cancel_requested: false,
            strategy: strategy.to_owned(),
        };
        let queue = self.queue()?;
        // Before the match is kept: one that cannot be queued is not kept.
        let reached = self.reach_org(ctx, org).await?;
        store.insert(row.clone()).await?;
        let project_key = project.to_string();
        let run = queue
            .enqueue(
                &reached,
                studio_kit_ports::tasks::NewRun {
                    tenant: org,
                    task_type: task::TASK_TYPE,
                    payload: json!(task::Payload {
                        match_id: id,
                        project_id: project
                    }),
                    partition_key: Some(&project_key),
                    idempotency_key: Some(&row.idempotency_key),
                    coalesce_queued: false,
                    notify_workspace_id: None,
                },
            )
            .await;
        match run {
            Ok(run_id) => {
                store
                    .update(
                        org,
                        project,
                        id,
                        Change {
                            run_id: Some(run_id),
                            ..Change::default()
                        },
                    )
                    .await?;
                Ok(Match {
                    run_id: Some(run_id),
                    ..row
                })
            }
            Err(e) => {
                let why = format!("the match could not be queued: {e:#}");
                store
                    .update(
                        org,
                        project,
                        id,
                        Change {
                            state: Some(store::FAILED),
                            error: Some(why.clone()),
                            finished: true,
                            ..Change::default()
                        },
                    )
                    .await?;
                Err(Refusal::Unavailable(why))
            }
        }
    }

    async fn spec_texts(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        request: &StartRequest,
    ) -> Result<(Vec<studio_kit_ports::spec_texts::SpecText>, Vec<String>), Refusal> {
        use studio_kit_ports::spec_texts::{SpecTexts, SpecTextsRefused};
        let port = self.hub.get::<dyn SpecTexts>().map_err(|_| {
            Refusal::Unavailable(
                "a project's specifications cannot be read here: studio-documents is not part of \
                 this deployment"
                    .to_owned(),
            )
        })?;
        // The project, on the core's proof that the caller reaches it
        // (ADR-0079 Amendment 3).
        let reached = studio_kit_ports::reach::reach(&self.hub, ctx, project)
            .await
            .map_err(|e| match e {
                studio_kit_ports::reach::NotReached::Refused(_) => {
                    Refusal::NotFound(format!("there is no project {project} for this caller"))
                }
                studio_kit_ports::reach::NotReached::Unavailable(m) => Refusal::Unavailable(m),
            })?;
        let read = port
            .spec_texts(&reached, &request.paths, request.glob.as_deref())
            .await
            .map_err(|e| match e {
                SpecTextsRefused::NotFound(m) => Refusal::NotFound(m),
                SpecTextsRefused::UnknownSelection(m) => Refusal::Invalid {
                    field: "paths",
                    why: m,
                },
                SpecTextsRefused::Unavailable(m) => Refusal::Unavailable(m),
                SpecTextsRefused::Failed(e) => Refusal::Internal(e),
            })?;
        if !read.unread.is_empty() {
            tracing::info!(
                %project,
                unread = ?read.unread,
                "studio-product: a gear match goes without the documents no checkout holds"
            );
        }
        let documents = read
            .documents
            .into_iter()
            .filter(|d| !d.text.trim().is_empty())
            .collect();
        Ok((documents, read.unread))
    }

    /// The match as it stands, with a run that stopped without telling it
    /// brought up to date: one cancelled or given up on in Background work.
    /// `ctx` is the caller acting in `org`, whose connections a stopped
    /// matcher's run is reached through.
    pub async fn read(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        project: Uuid,
        id: Uuid,
    ) -> Result<Match, Refusal> {
        let store = self.store()?;
        let row = store
            .get(org, project, id)
            .await?
            .ok_or_else(|| Refusal::NotFound(format!("the project has no gear match {id}")))?;
        Ok(self.reconcile(ctx, store, row).await)
    }

    /// The project's latest match of `strategy`, if any.
    pub async fn latest(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        project: Uuid,
        strategy: &str,
    ) -> Result<Option<Match>, Refusal> {
        let store = self.store()?;
        match store
            .list(org, project, Some(strategy), 1)
            .await?
            .into_iter()
            .next()
        {
            Some(row) => Ok(Some(self.reconcile(ctx, store, row).await)),
            None => Ok(None),
        }
    }

    async fn reconcile(&self, ctx: &SecurityContext, store: &MatchStore, row: Match) -> Match {
        if store::is_final(&row.state) {
            return row;
        }
        let (Some(run_id), Ok(queue)) = (row.run_id, self.queue()) else {
            return row;
        };
        let Ok(reached) = self.reach_org(ctx, row.tenant_id).await else {
            return row;
        };
        let Ok(Some(view)) = queue.run(&reached, run_id).await else {
            return row;
        };
        use studio_kit_ports::tasks::RunState;
        let (state, error) = match view.state {
            RunState::Cancelled => (store::CANCELLED, None),
            RunState::Failed => (
                store::FAILED,
                Some(
                    view.last_error
                        .unwrap_or_else(|| "the run gave up".to_owned()),
                ),
            ),
            _ => return row,
        };
        // A run stopped from Background work leaves the matcher's run going:
        // stop it too, so it does not spend more calls for nobody. Reached
        // through the organization's connection as the caller reads it.
        if state == store::CANCELLED
            && let Some(mid) = row.matcher_run_id.as_deref()
            && let Ok(matcher) = self.matcher_for(ctx, row.tenant_id, &row.strategy).await
            && let Err(e) = matcher.cancel(mid).await
        {
            tracing::warn!(error = %e, "studio-product: the matcher's run could not be cancelled");
        }
        let change = Change {
            state: Some(state),
            error: error.clone(),
            finished: true,
            ..Change::default()
        };
        if let Err(e) = store
            .update(row.tenant_id, row.project_id, row.id, change)
            .await
        {
            tracing::warn!(error = %e, "studio-product: a stopped gear match could not be recorded");
        }
        Match {
            state: state.to_owned(),
            error: error.or(row.error.clone()),
            finished_at_ms: Some(store::now_ms()),
            ..row
        }
    }

    /// Ask a match to stop: its run, and through it the matcher's.
    pub async fn cancel(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        project: Uuid,
        id: Uuid,
    ) -> Result<Match, Refusal> {
        let store = self.store()?;
        let row = self.read(ctx, org, project, id).await?;
        if store::is_final(&row.state) {
            return Ok(row);
        }
        store
            .update(
                org,
                project,
                id,
                Change {
                    state: Some(store::CANCELLING),
                    cancel_requested: Some(true),
                    ..Change::default()
                },
            )
            .await?;
        if let Some(run_id) = row.run_id {
            let reached = self.reach_org(ctx, org).await?;
            self.queue()?.request_cancel(&reached, run_id).await?;
        }
        Ok(Match {
            state: store::CANCELLING.to_owned(),
            cancel_requested: true,
            ..row
        })
    }

    /// The project's notes of `kind`, by `(subject, gear_id)`.
    pub async fn notes(
        &self,
        org: Uuid,
        project: Uuid,
        kind: &str,
    ) -> Result<BTreeMap<(String, String), Note>, Refusal> {
        Ok(self
            .store()?
            .notes(org, project, kind)
            .await?
            .into_iter()
            .map(|n| ((n.subject.clone(), n.gear_id.clone()), n))
            .collect())
    }
}

/// A key the matcher's `Idempotency-Key` takes once prefixed.
fn key_ok(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 100
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

/// Whether a document is a PRD: typed so, under a `prd/` folder, or named
/// `prd…`.
fn is_prd(path: &str, doc_type: Option<&str>) -> bool {
    let name = path
        .rsplit(['/', ':'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    doc_type.is_some_and(|t| t.eq_ignore_ascii_case("prd"))
        || path.to_ascii_lowercase().contains("/prd/")
        || path.to_ascii_lowercase().starts_with("prd/")
        || name.starts_with("prd")
}

/// With nothing named, the PRDs are what is read; when the project has PRDs
/// but none of them could be read (no checkout holds them), why, naming
/// them. Falling back to "everything readable" then sent another document
/// in the PRD's place: on the local stand (2026-11-18) a 9 KB uploaded
/// design note went instead of `docs/prd/constructor-studio.md`, whose
/// repository's branch was gone, and the matcher refused it.
fn unreadable_prds(
    texts: &[studio_kit_ports::spec_texts::SpecText],
    unread: &[String],
    nothing_named: bool,
) -> Option<String> {
    if !nothing_named || texts.iter().any(|d| is_prd(&d.path, d.doc_type.as_deref())) {
        return None;
    }
    let prds: Vec<&str> = unread
        .iter()
        .filter(|p| is_prd(p, None))
        .map(String::as_str)
        .collect();
    if prds.is_empty() {
        return None;
    }
    let shown: Vec<&str> = prds.iter().take(3).copied().collect();
    Some(format!(
        "the project's PRD{} {}{} could not be read: the server holds no copy of {} repository \
         (sync the source on the Sources tab, on a branch that exists), or name the documents \
         to read",
        if prds.len() == 1 { "" } else { "s" },
        shown.join(", "),
        if prds.len() > shown.len() {
            format!(" and {} more", prds.len() - shown.len())
        } else {
            String::new()
        },
        if prds.len() == 1 { "its" } else { "their" },
    ))
}

/// With nothing named: the project's PRDs when it has any, else everything.
fn default_selection(
    texts: Vec<studio_kit_ports::spec_texts::SpecText>,
    nothing_named: bool,
) -> Vec<studio_kit_ports::spec_texts::SpecText> {
    if !nothing_named {
        return texts;
    }
    let is_prd =
        |d: &studio_kit_ports::spec_texts::SpecText| is_prd(&d.path, d.doc_type.as_deref());
    if texts.iter().any(is_prd) {
        texts.into_iter().filter(is_prd).collect()
    } else {
        texts
    }
}

/// A matcher path not used by an earlier document (`-2`, `-3` before `.md`).
fn unique_path(sent: &[SentDocument], path: String) -> String {
    if !sent.iter().any(|d| d.matcher_path == path) {
        return path;
    }
    let stem = path.strip_suffix(".md").unwrap_or(&path).to_owned();
    (2..)
        .map(|n| format!("{stem}-{n}.md"))
        .find(|p| !sent.iter().any(|d| &d.matcher_path == p))
        .unwrap_or(path)
}

/// An answer note's value: `{text, topic}`.
pub fn answer_value(text: &str, topic: Option<&str>) -> String {
    json!({ "text": text, "topic": topic }).to_string()
}

/// An answer note's text and topic.
pub fn answer_of(note: &Note) -> (String, Option<String>) {
    match serde_json::from_str::<Value>(&note.value) {
        Ok(v) => (
            v["text"].as_str().unwrap_or_default().to_owned(),
            v["topic"].as_str().map(str::to_owned),
        ),
        Err(_) => (note.value.clone(), None),
    }
}

/// The answers to requirements (`(id, text)`), and the report's own
/// questions' (`(topic, text, id)`).
#[allow(clippy::type_complexity)]
fn split_answers(notes: &[Note]) -> (Vec<(String, String)>, Vec<(String, String, String)>) {
    let mut by_requirement = Vec::new();
    let mut general = Vec::new();
    for n in notes {
        let (text, topic) = answer_of(n);
        if text.trim().is_empty() {
            continue;
        }
        if n.subject.starts_with("c-") {
            general.push((
                topic.unwrap_or_else(|| n.subject.clone()),
                text,
                n.subject.clone(),
            ));
        } else {
            by_requirement.push((n.subject.clone(), text));
        }
    }
    (by_requirement, general)
}

/// What a match keeps of `GET /v1/info`: the versions and the catalogue.
pub fn info_summary(info: &Value) -> Value {
    json!({
        "service_version": info["service_version"],
        "matcher_version": info["matcher_version"],
        "report_schema_versions": info["report_schema_versions"],
        "catalogue": info["catalogue"],
        "models": info["models"],
    })
}

#[cfg(all(test, feature = "test-support"))]
#[path = "strategy_service_tests.rs"]
mod strategy_service_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use studio_kit_ports::spec_texts::SpecText;

    /// The stand's catalogue in short: gears-rust is the matcher's own, the
    /// organization's studio-web gears are what it could not see.
    #[test]
    fn the_matcher_gets_every_gear_but_the_platforms() {
        let catalogue = json!({"gears": {
            "authn-resolver": {"id": "authn-resolver", "source": "gears-rust", "display_name": "AuthN Resolver"},
            "studio-artifact-ingest": {
                "id": "studio-artifact-ingest", "source": "studio-backend",
                "display_name": "Studio Artifact Ingest", "category": "core-functionality",
                "description": "Pull issues, pull requests and files.", "runtime_caps": ["db", "rest"],
                "package": {"crate_name": "cf-studio-backend"}, "gdl_path": "src/artifact_ingest/gear.gdl"
            },
            "later": {"id": "later", "source": "studio-backend", "description": "Described, not built."},
            "Bad Id": {"id": "Bad Id", "source": "studio-backend"},
            "odd-source": {"id": "x", "source": "Studio_Backend"}
        }});
        let gears = matcher_gears(&catalogue, "gears-rust");
        let ids: Vec<&str> = gears.iter().filter_map(|g| g["id"].as_str()).collect();
        assert_eq!(
            ids,
            [
                "studio-backend/later",
                "studio-backend/studio-artifact-ingest"
            ]
        );
        let ingest = &gears[1];
        assert_eq!(ingest["name"], "Studio Artifact Ingest");
        assert_eq!(ingest["capabilities"], json!(["db", "rest"]));
        assert_eq!(ingest["crate"], "cf-studio-backend");
        // A gear with no crate is described, not usable: said by its missing crate.
        assert!(gears[0]["crate"].is_null());
        assert_eq!(gears[0]["name"], "later");
        // The matcher's pick is the engine's own id.
        assert_eq!(
            report::pick_of("studio-backend/studio-artifact-ingest"),
            "studio-artifact-ingest"
        );
        assert!(matcher_gears(&json!({}), "gears-rust").is_empty());
    }

    fn doc(path: &str, doc_type: Option<&str>) -> SpecText {
        SpecText {
            path: path.into(),
            text: "x".into(),
            doc_type: doc_type.map(str::to_owned),
            commit: None,
            branch: None,
        }
    }

    #[test]
    fn with_nothing_named_the_prds_are_read_else_everything() {
        let all = vec![
            doc("docs/prd/constructor-studio.md", None),
            doc("docs/design/x.md", Some("design")),
            doc("upload:PRD.md", None),
        ];
        let picked: Vec<String> = default_selection(all.clone(), true)
            .into_iter()
            .map(|d| d.path)
            .collect();
        assert_eq!(
            picked,
            vec!["docs/prd/constructor-studio.md", "upload:PRD.md"]
        );
        assert_eq!(default_selection(all.clone(), false).len(), 3);
        let none = vec![doc("docs/design/x.md", Some("design"))];
        assert_eq!(default_selection(none, true).len(), 1);
    }

    #[test]
    fn a_prd_no_checkout_holds_is_named_not_replaced_by_another_document() {
        let read = vec![doc("studio:f8345044", Some("design"))];
        let unread = vec![
            "docs/adr/0001-identity-mapping.md".to_owned(),
            "docs/prd/constructor-studio.md".to_owned(),
        ];
        let why = unreadable_prds(&read, &unread, true).expect("refused");
        assert!(why.contains("docs/prd/constructor-studio.md"), "{why}");
        assert!(why.contains("Sources"), "{why}");
        // A PRD that was read, documents named, or no PRD anywhere: nothing to say.
        let with_prd = vec![doc("upload:PRD.md", None)];
        assert_eq!(unreadable_prds(&with_prd, &unread, true), None);
        assert_eq!(unreadable_prds(&read, &unread, false), None);
        assert_eq!(
            unreadable_prds(&read, &["docs/adr/0001.md".to_owned()], true),
            None
        );
    }

    #[test]
    fn two_documents_never_share_a_matcher_path() {
        let sent = vec![SentDocument {
            matcher_path: "a.md".into(),
            ..SentDocument::default()
        }];
        assert_eq!(unique_path(&sent, "a.md".into()), "a-2.md");
        assert_eq!(unique_path(&sent, "b.md".into()), "b.md");
    }

    #[test]
    fn a_caller_key_is_checked() {
        assert!(key_ok("2026-11-17:abc_1.2"));
        assert!(!key_ok("a b"));
        assert!(!key_ok(&"k".repeat(101)));
    }

    #[test]
    fn answers_split_into_requirements_and_the_reports_own() {
        let note = |subject: &str, value: String| Note {
            tenant_id: Uuid::nil(),
            project_id: Uuid::nil(),
            kind: store::NOTE_ANSWER.into(),
            subject: subject.into(),
            gear_id: String::new(),
            value,
            author: "a".into(),
            updated_at_ms: 0,
            match_id: None,
        };
        let (reqs, general) = split_answers(&[
            note("cpt-x-fr-a", answer_value("within 2 s", None)),
            note("c-0123456789ab", answer_value("read-only", Some("Offline"))),
            note("cpt-x-fr-b", answer_value("  ", None)),
        ]);
        assert_eq!(
            reqs,
            vec![("cpt-x-fr-a".to_owned(), "within 2 s".to_owned())]
        );
        assert_eq!(
            general,
            vec![(
                "Offline".to_owned(),
                "read-only".to_owned(),
                "c-0123456789ab".to_owned()
            )]
        );
    }
}
