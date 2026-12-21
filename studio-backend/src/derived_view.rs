//! A derived view: what a gear computes from a project's synced repositories,
//! computed when they move and kept, so a screen reads it in milliseconds.
//!
//! The Components tab read every source repository live from the provider on
//! every open (a tree, a GraphQL query for open pull requests, the history of
//! up to 25 directories): 17-18 s on the local stand, each time. Nothing in
//! that answer changes between two syncs of the repositories, so it is
//! computed once per change and stored:
//!
//! - **Inputs.** What a view is computed from is what a sync stored (files,
//!   pull requests and the links between them, in the model) and the
//!   server's own clone of the repository (its `git log`). Never the
//!   provider: fetching from the provider is the sync's job alone.
//! - **When.** Every repository sync that finishes tells
//!   `repository_synced::notify` (a core port the syncing kit calls); [`RecomputeOnSync`] queues
//!   a `studio-tasks` run of each registered view for the project. A person
//!   can ask for one too (the screen's ↻), and a project nobody computed yet
//!   is queued by its first read. Runs of one view and project share a
//!   partition and a waiting run is joined, so a burst of syncs computes once.
//! - **Where.** The result is gear-held domain objects (ADR-0066 §8a): one
//!   item object per row ([`ViewSpec::item_entity`]) and one state object per
//!   project ([`ViewSpec::state_entity`]) saying what it was computed from
//!   (each source and its commit), when, and whether a computation is
//!   running or failed. A failed or running computation keeps the last
//!   result readable.
//!
//! The mechanism knows nothing of components. A gear declares a [`ViewSpec`],
//! implements [`Derive`], registers a [`DeriveTask`] and the spec with
//! [`RecomputeOnSync`], and reads with [`ViewSpec::read`]. Each gear has its
//! own state type: a type has exactly one holder (ADR-0037).

use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use serde_json::{Value, json};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;
use tracing::{info, warn};
use uuid::Uuid;

use crate::domain_model::port::{DomainObjects, KeptByGear, OwnedObject};
use crate::tasks::sdk::{TaskContext, TaskHandler, TaskOutcome};

// The shapes and a kit's side of the mechanism are the derived-view port
// (`studio_kit_ports::derived`, ADR-0079 Amendment 4); the mechanism below is
// the core's, and answers the port (`DerivedViewsCore`).
pub use studio_kit_ports::derived::{
    Derive, DerivePayload, Derived, ViewInput, ViewSpec, ViewState, ViewStatus, ViewStore,
    now_rfc3339,
};
use studio_kit_ports::derived::{DerivedViews, DerivedViewsCore, PROJECT_FIELD};

/// How the core keeps a view's state and rows: gear-held domain objects.
#[async_trait]
pub trait ViewSpecExt {
    async fn read(
        &self,
        port: &dyn DomainObjects,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> anyhow::Result<(Option<ViewState>, Vec<Value>)>;
    async fn mark_computing(
        &self,
        port: &dyn DomainObjects,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> anyhow::Result<ViewState>;
    async fn store(
        &self,
        port: &dyn DomainObjects,
        ctx: &SecurityContext,
        project: Uuid,
        derived: Derived,
    ) -> anyhow::Result<ViewState>;
    async fn fail(
        &self,
        port: &dyn DomainObjects,
        ctx: &SecurityContext,
        project: Uuid,
        error: String,
    ) -> anyhow::Result<()>;
}

#[async_trait]
impl ViewSpecExt for ViewSpec {
    /// The state and the rows of `project`, as stored: `None` before the
    /// first computation was asked for.
    async fn read(
        &self,
        port: &dyn DomainObjects,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> anyhow::Result<(Option<ViewState>, Vec<Value>)> {
        let scope = project.to_string();
        let state = read_state(self, port, ctx, project).await?;
        if state.is_none() {
            return Ok((None, Vec::new()));
        }
        let rows = port
            .list_in(ctx, self.item_entity, &scope)
            .await?
            .into_iter()
            .map(|o| o.payload)
            .collect();
        Ok((state, rows))
    }

    /// Say a computation was asked for, keeping the last rows readable.
    async fn mark_computing(
        &self,
        port: &dyn DomainObjects,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> anyhow::Result<ViewState> {
        let mut state = read_state(self, port, ctx, project)
            .await?
            .unwrap_or_else(|| ViewState {
                view: self.view.to_owned(),
                project_id: project.to_string(),
                ..ViewState::default()
            });
        state.status = ViewStatus::Computing;
        state.requested_at = Some(now_rfc3339());
        write_state(self, port, ctx, project, &state).await?;
        Ok(state)
    }

    /// Keep a computation's rows and say what they were computed from. Rows
    /// the last one had and this one has not are removed.
    async fn store(
        &self,
        port: &dyn DomainObjects,
        ctx: &SecurityContext,
        project: Uuid,
        derived: Derived,
    ) -> anyhow::Result<ViewState> {
        let scope = project.to_string();
        let objects: Vec<OwnedObject> = derived
            .items
            .into_iter()
            .map(|(key, mut payload)| {
                payload[PROJECT_FIELD] = json!(scope);
                OwnedObject {
                    id: self.item_id(project, &key),
                    scope: scope.clone(),
                    payload,
                }
            })
            .collect();
        let kept: BTreeSet<String> = objects.iter().map(|o| o.id.clone()).collect();
        let count = objects.len();
        if !objects.is_empty() {
            port.put_objects(ctx, self.item_entity, objects).await?;
        }
        let gone: Vec<String> = port
            .list_in(ctx, self.item_entity, &scope)
            .await?
            .into_iter()
            .map(|o| o.instance_id)
            .filter(|id| {
                !kept
                    .iter()
                    .any(|k| id == k || id.ends_with(&format!(":{k}")))
            })
            .collect();
        if !gone.is_empty() {
            port.remove_objects(ctx, self.item_entity, gone).await?;
        }
        let state = ViewState {
            view: self.view.to_owned(),
            project_id: scope,
            status: ViewStatus::Ready,
            inputs: derived.inputs,
            computed_at: Some(now_rfc3339()),
            requested_at: None,
            error: None,
            items: u32::try_from(count).unwrap_or(u32::MAX),
            detail: derived.detail,
        };
        write_state(self, port, ctx, project, &state).await?;
        Ok(state)
    }

    /// Say the computation failed, keeping the last rows.
    async fn fail(
        &self,
        port: &dyn DomainObjects,
        ctx: &SecurityContext,
        project: Uuid,
        error: String,
    ) -> anyhow::Result<()> {
        let mut state = read_state(self, port, ctx, project)
            .await?
            .unwrap_or_else(|| ViewState {
                view: self.view.to_owned(),
                project_id: project.to_string(),
                ..ViewState::default()
            });
        state.status = ViewStatus::Failed;
        state.error = Some(error);
        write_state(self, port, ctx, project, &state).await
    }
}

async fn read_state(
    spec: &ViewSpec,
    port: &dyn DomainObjects,
    ctx: &SecurityContext,
    project: Uuid,
) -> anyhow::Result<Option<ViewState>> {
    let id = spec.state_id(project);
    Ok(port
        .list_in(ctx, spec.state_entity, &project.to_string())
        .await?
        .into_iter()
        .find(|o| o.instance_id == id || o.instance_id.ends_with(&format!(":{id}")))
        .and_then(|o| serde_json::from_value(o.payload).ok()))
}

async fn write_state(
    spec: &ViewSpec,
    port: &dyn DomainObjects,
    ctx: &SecurityContext,
    project: Uuid,
    state: &ViewState,
) -> anyhow::Result<()> {
    let mut payload = serde_json::to_value(state)?;
    payload[PROJECT_FIELD] = json!(project.to_string());
    port.put_objects(
        ctx,
        spec.state_entity,
        vec![OwnedObject {
            id: spec.state_id(project),
            scope: project.to_string(),
            payload,
        }],
    )
    .await?;
    Ok(())
}

/// The model's port, reached as the gear (`KeptByGear`): the view's records
/// are the gear's, and its routes decide who reads them.
pub fn port(hub: &ClientHub) -> Option<Arc<dyn DomainObjects>> {
    hub.get::<dyn DomainObjects>().ok().map(KeptByGear::wrap)
}

/// `ctx` acting in the organization `project` belongs to: where the view's
/// records live in the model. `ctx` itself when account-management is not on
/// the hub. The core's own, as `org_scope::in_org_of` is; a kit's gear acts
/// there as the core's proof carries it (`studio_kit_ports::reach`).
pub async fn in_org_of(hub: &ClientHub, ctx: &SecurityContext, project: Uuid) -> SecurityContext {
    match hub.get::<dyn account_management_sdk::AccountManagementClient>() {
        Ok(am) => crate::org_scope::in_org_of(am.as_ref(), ctx, project).await,
        Err(_) => ctx.clone(),
    }
}

/// Make sure `ctx`'s model has the view's types, once per organization in
/// this process. Tests always register: each builds its own in-memory model,
/// and one skipped because another test typed the same organization in its
/// model failed CI by test order (2026-11-30). Registering is idempotent.
pub async fn ensure_types(
    port: &dyn DomainObjects,
    ctx: &SecurityContext,
    spec: &'static ViewSpec,
) -> anyhow::Result<()> {
    static TYPED: OnceLock<Mutex<HashSet<(Uuid, &'static str)>>> = OnceLock::new();
    let typed = TYPED.get_or_init(Mutex::default);
    let key = (ctx.subject_tenant_id(), spec.state_entity);
    if !cfg!(test) && typed.lock().is_ok_and(|t| t.contains(&key)) {
        return Ok(());
    }
    for need in spec.needs() {
        port.ensure_type(ctx, &need).await?;
    }
    if let Ok(mut t) = typed.lock() {
        t.insert(key);
    }
    Ok(())
}

/// Queue a computation of `spec` for `project` in `tenant`'s queue: joined
/// to one already waiting, behind one running.
pub async fn request(
    hub: &ClientHub,
    reached: &studio_kit_ports::reach::Reached,
    spec: &'static ViewSpec,
    project: Uuid,
) -> anyhow::Result<Uuid> {
    let queue = hub
        .get_scoped::<dyn crate::tasks::TaskQueue>(&ClientScope::gts_id(
            crate::tasks::TASK_QUEUE_INSTANCE_ID,
        ))
        .map_err(|_| anyhow::anyhow!("studio-tasks is not available in this deployment"))?;
    let partition = format!("{}:{project}", spec.view);
    queue
        .enqueue(
            reached,
            crate::tasks::sdk::NewRun {
                tenant: reached.tenant(),
                task_type: spec.task_type,
                payload: serde_json::to_value(DerivePayload {
                    project_id: project.to_string(),
                })?,
                partition_key: Some(&partition),
                idempotency_key: None,
                coalesce_queued: true,
                notify_workspace_id: None,
            },
        )
        .await
}

/// The `studio-tasks` handler of one view: mark, compute, keep.
pub struct DeriveTask {
    derive: Arc<dyn Derive>,
    hub: Arc<ClientHub>,
}

impl DeriveTask {
    pub fn new(derive: Arc<dyn Derive>, hub: Arc<ClientHub>) -> Self {
        Self { derive, hub }
    }
}

#[async_trait]
impl TaskHandler for DeriveTask {
    fn task_type(&self) -> &'static str {
        self.derive.spec().task_type
    }

    async fn run(&self, ctx: &TaskContext) -> TaskOutcome {
        let spec = self.derive.spec();
        let payload: DerivePayload = match serde_json::from_value(ctx.payload.clone()) {
            Ok(p) => p,
            Err(e) => {
                return TaskOutcome::Failed(format!(
                    "{}: this run's payload names no project ({e})",
                    spec.view
                ));
            }
        };
        let Ok(project) = Uuid::parse_str(payload.project_id.trim()) else {
            return TaskOutcome::Failed(format!("{}: the project is not a UUID", spec.view));
        };
        let Some(port) = port(&self.hub) else {
            return TaskOutcome::Failed(format!(
                "{}: the domain model is not available",
                spec.view
            ));
        };
        let org = in_org_of(&self.hub, &ctx.security, project).await;
        if let Err(e) = ensure_types(port.as_ref(), &org, spec).await {
            return TaskOutcome::Retry(format!("{}: {e:#}", spec.view));
        }
        if let Err(e) = spec.mark_computing(port.as_ref(), &org, project).await {
            return TaskOutcome::Retry(format!("{}: {e:#}", spec.view));
        }
        ctx.progress("computing").await;
        let started = std::time::Instant::now();
        match self.derive.derive(&ctx.security, &org, project).await {
            Ok(derived) => match spec.store(port.as_ref(), &org, project, derived).await {
                Ok(state) => {
                    info!(
                        view = spec.view,
                        %project,
                        items = state.items,
                        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                        "derived view computed"
                    );
                    TaskOutcome::done(format!(
                        "{}: {}",
                        spec.view,
                        crate::plural::plural(state.items, "row", "rows")
                    ))
                }
                Err(e) => TaskOutcome::Retry(format!("{}: {e:#}", spec.view)),
            },
            Err(e) => {
                let error = format!("{e:#}");
                warn!(view = spec.view, %project, error, "derived view failed");
                if let Err(e) = spec.fail(port.as_ref(), &org, project, error.clone()).await {
                    warn!(view = spec.view, %project, error = %format!("{e:#}"), "derived view: the failure could not be recorded");
                }
                TaskOutcome::Failed(format!("{}: {error}", spec.view))
            }
        }
    }
}

/// Queues every registered view of a project when one of its repositories
/// has been synced.
pub struct RecomputeOnSync {
    hub: Arc<ClientHub>,
    spec: &'static ViewSpec,
}

impl RecomputeOnSync {
    /// Register `spec` to follow every repository sync.
    pub fn register(hub: Arc<ClientHub>, spec: &'static ViewSpec) {
        crate::repository_synced::on_repository_synced(Arc::new(Self { hub, spec }));
    }
}

#[async_trait]
impl crate::repository_synced::RepositorySynced for RecomputeOnSync {
    async fn synced(
        &self,
        ctx: &SecurityContext,
        repo: &crate::repository_synced::SyncedRepository,
    ) {
        let Some(project) = repo
            .project_id
            .as_deref()
            .and_then(|p| Uuid::parse_str(p.trim()).ok())
        else {
            return;
        };
        // The core's own recompute, in the tenant the sync ran in: the core
        // vouches for it.
        let queued = async {
            let reached = crate::tasks::core_reached(ctx, repo.run_tenant)?;
            request(&self.hub, &reached, self.spec, project).await
        };
        if let Err(e) = queued.await {
            warn!(view = self.spec.view, %project, error = %format!("{e:#}"), "derived view: could not queue the recomputation after a sync");
        }
    }
}

/// The derived-view port's store: the model, reached as the gear.
struct ModelViews(Arc<dyn DomainObjects>);

#[async_trait]
impl ViewStore for ModelViews {
    async fn ensure_types(
        &self,
        ctx: &SecurityContext,
        spec: &'static ViewSpec,
    ) -> anyhow::Result<()> {
        ensure_types(self.0.as_ref(), ctx, spec).await
    }

    async fn read(
        &self,
        ctx: &SecurityContext,
        spec: &'static ViewSpec,
        project: Uuid,
    ) -> anyhow::Result<(Option<ViewState>, Vec<Value>)> {
        ViewSpecExt::read(spec, self.0.as_ref(), ctx, project).await
    }

    async fn mark_computing(
        &self,
        ctx: &SecurityContext,
        spec: &'static ViewSpec,
        project: Uuid,
    ) -> anyhow::Result<ViewState> {
        ViewSpecExt::mark_computing(spec, self.0.as_ref(), ctx, project).await
    }

    async fn store(
        &self,
        ctx: &SecurityContext,
        spec: &'static ViewSpec,
        project: Uuid,
        derived: Derived,
    ) -> anyhow::Result<ViewState> {
        ViewSpecExt::store(spec, self.0.as_ref(), ctx, project, derived).await
    }
}

/// The core's answer to the derived-view port (`studio_kit_ports::derived`):
/// a kit's gear registers, queues and reads its views through it.
struct CoreViews;

#[async_trait]
impl DerivedViews for CoreViews {
    fn register(&self, hub: Arc<ClientHub>, derive: Arc<dyn Derive>) -> anyhow::Result<()> {
        let spec = derive.spec();
        crate::tasks::sdk::register(Arc::new(DeriveTask::new(derive, Arc::clone(&hub))))?;
        RecomputeOnSync::register(hub, spec);
        Ok(())
    }

    async fn request(
        &self,
        hub: &ClientHub,
        reached: &studio_kit_ports::reach::Reached,
        spec: &'static ViewSpec,
        project: Uuid,
    ) -> anyhow::Result<Uuid> {
        request(hub, reached, spec, project).await
    }

    fn store(&self, hub: &ClientHub) -> Option<Arc<dyn ViewStore>> {
        port(hub).map(|p| Arc::new(ModelViews(p)) as Arc<dyn ViewStore>)
    }
}

inventory::submit! { DerivedViewsCore(&CoreViews) }

#[cfg(test)]
#[path = "derived_view_tests.rs"]
mod tests;
