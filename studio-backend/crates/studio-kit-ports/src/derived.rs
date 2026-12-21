//! The derived-view port (ADR-0079 Amendment 3): what a gear computes from a
//! project's synced repositories, computed when they move and kept, so a
//! screen reads it in milliseconds.
//!
//! The mechanism is the core's: how a view's state and rows are kept
//! (gear-held domain objects, ADR-0066 §8a), the `studio-tasks` run that
//! computes one, the recompute queued after every repository sync, a lost run
//! taken up again. A kit's gear names only the shapes here and its own
//! [`Derive`], and reaches the mechanism through [`register`], [`request`],
//! [`in_org_of`] and [`store`]. The core answers them once, with
//! `inventory::submit! { DerivedViewsCore(&...) }`, so a gear may register at
//! `init` before any core gear has started. In a build that links no core,
//! [`register`] and [`request`] refuse and [`store`] answers `None`: the gear
//! runs without its views.
//!
//! Moved from the core's `derived_view` (which re-exports each item and keeps
//! the mechanism), #1201.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::objects::TypeNeed;

/// A computation still `computing` after this long is taken for lost (its
/// process died): the next read queues it again.
const LOST_AFTER: time::Duration = time::Duration::minutes(15);

/// One derived view of a gear.
#[derive(Debug)]
pub struct ViewSpec {
    /// The gear that computes and holds it.
    pub gear: &'static str,
    /// The view's name, stored on its state: `project-components`.
    pub view: &'static str,
    /// The `studio-tasks` task type that computes it.
    pub task_type: &'static str,
    /// The model type of its rows.
    pub item_entity: &'static str,
    pub item_name: &'static str,
    pub item_description: &'static str,
    /// The rows' fields a query narrows by, `(name, type expression)`; the
    /// payload carries more.
    pub item_fields: &'static [(&'static str, &'static str)],
    /// The model type of its state, one object per project.
    pub state_entity: &'static str,
    pub state_name: &'static str,
}

/// One input a view was computed from: a source and where it stood.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewInput {
    /// `owner/repo`.
    pub source: String,
    /// The commit its files and history were read at, when known.
    pub commit: Option<String>,
    /// When the sync that stored its files finished, when known.
    pub synced_at: Option<String>,
    /// What part of the view could not be read from it, and why: the rows
    /// still show, without it.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewStatus {
    /// Queued or running; the rows are the last computation's.
    #[default]
    Computing,
    Ready,
    /// The last computation failed; the rows are the one before.
    Failed,
}

/// What a view was last computed from, when, and how that went.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    pub view: String,
    pub project_id: String,
    pub status: ViewStatus,
    pub inputs: Vec<ViewInput>,
    /// When the rows were computed (RFC 3339); `None` before the first.
    pub computed_at: Option<String>,
    /// When the computation now running was asked for.
    pub requested_at: Option<String>,
    pub error: Option<String>,
    pub items: u32,
    /// What the gear keeps beside the rows (its own shape).
    pub detail: Value,
}

impl ViewState {
    /// A computation asked for long ago that never finished: its run was lost.
    pub fn lost(&self, now: time::OffsetDateTime) -> bool {
        self.status == ViewStatus::Computing
            && self
                .requested_at
                .as_deref()
                .and_then(parse_time)
                .is_none_or(|at| now - at > LOST_AFTER)
    }
}

/// What a computation produced.
#[derive(Debug, Clone, Default)]
pub struct Derived {
    pub inputs: Vec<ViewInput>,
    /// `(key, payload)` of each row; the key is unique within the project.
    pub items: Vec<(String, Value)>,
    pub detail: Value,
}

/// The payload of a view's run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DerivePayload {
    pub project_id: String,
}

fn parse_time(s: &str) -> Option<time::OffsetDateTime> {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).ok()
}

/// Now, as a view's times are written (RFC 3339).
pub fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// The payload's `project_id`, the one field every row and state carries.
pub const PROJECT_FIELD: &str = "project_id";

impl ViewSpec {
    /// The two types the view needs in the model, both held by its gear.
    pub fn needs(&self) -> Vec<TypeNeed> {
        let need = |id: &str, name: &str, description: &str, fields: &[(&str, &str)]| TypeNeed {
            declared_by: self.gear.to_owned(),
            held_by: Some(self.gear.to_owned()),
            id: id.to_owned(),
            name: name.to_owned(),
            description: description.to_owned(),
            extends: Some("record".to_owned()),
            bucket: Some("content".to_owned()),
            fields: fields
                .iter()
                .map(|(n, t)| ((*n).to_owned(), (*t).to_owned(), String::new()))
                .collect(),
            relations: Vec::new(),
            searchable: false,
        };
        let mut item_fields: Vec<(&str, &str)> = vec![(PROJECT_FIELD, "string")];
        item_fields.extend(self.item_fields.iter().copied());
        vec![
            need(
                self.item_entity,
                self.item_name,
                self.item_description,
                &item_fields,
            ),
            need(
                self.state_entity,
                self.state_name,
                "What a derived view of a project was last computed from (each source and its \
                 commit), when, and whether a computation is running or failed.",
                &[
                    (PROJECT_FIELD, "string"),
                    ("status", "string"),
                    ("computed_at", "timestamp?"),
                ],
            ),
        ]
    }

    /// The model id of `project`'s state object.
    pub fn state_id(&self, project: Uuid) -> String {
        format!("{}:{project}", self.state_entity)
    }

    /// The model id of `project`'s row `key`.
    pub fn item_id(&self, project: Uuid, key: &str) -> String {
        format!("{}:{project}:{key}", self.item_entity)
    }
}

/// What a gear computes a view with.
#[async_trait]
pub trait Derive: Send + Sync + 'static {
    fn spec(&self) -> &'static ViewSpec;
    /// Compute the view of `project` from what its syncs stored. `ctx` is
    /// the run's worker identity; `org` the same acting in the project's
    /// organization.
    async fn derive(
        &self,
        ctx: &SecurityContext,
        org: &SecurityContext,
        project: Uuid,
    ) -> anyhow::Result<Derived>;
}

/// Where a view's state and rows are kept, reached as the gear: the view's
/// records are the gear's, and its routes decide who reads them. `ctx` acts
/// where the records live, the project's organization ([`in_org_of`]).
#[async_trait]
pub trait ViewStore: Send + Sync {
    /// Make sure `ctx`'s model has the view's types ([`ViewSpec::needs`]).
    async fn ensure_types(
        &self,
        ctx: &SecurityContext,
        spec: &'static ViewSpec,
    ) -> anyhow::Result<()>;

    /// The state and the rows of `project`, as stored: `None` before the
    /// first computation was asked for.
    async fn read(
        &self,
        ctx: &SecurityContext,
        spec: &'static ViewSpec,
        project: Uuid,
    ) -> anyhow::Result<(Option<ViewState>, Vec<Value>)>;

    /// Say a computation was asked for, keeping the last rows readable.
    async fn mark_computing(
        &self,
        ctx: &SecurityContext,
        spec: &'static ViewSpec,
        project: Uuid,
    ) -> anyhow::Result<ViewState>;

    /// Keep a computation's rows and say what they were computed from. Rows
    /// the last one had and this one has not are removed.
    async fn store(
        &self,
        ctx: &SecurityContext,
        spec: &'static ViewSpec,
        project: Uuid,
        derived: Derived,
    ) -> anyhow::Result<ViewState>;
}

/// The core's derived-view mechanism.
#[async_trait]
pub trait DerivedViews: Send + Sync + 'static {
    /// Compute `derive`'s view in a `studio-tasks` run of its task type, and
    /// queue that run for a project after every sync of one of its
    /// repositories.
    fn register(&self, hub: Arc<ClientHub>, derive: Arc<dyn Derive>) -> anyhow::Result<()>;

    /// Queue a computation of `spec` for `project` in `tenant`'s queue:
    /// joined to one already waiting, behind one running.
    async fn request(
        &self,
        hub: &ClientHub,
        ctx: &SecurityContext,
        tenant: Uuid,
        spec: &'static ViewSpec,
        project: Uuid,
    ) -> anyhow::Result<Uuid>;

    /// Where views are kept; `None` when the deployment keeps no model.
    fn store(&self, hub: &ClientHub) -> Option<Arc<dyn ViewStore>>;
}

/// The core's answer, submitted once, by the core:
/// `inventory::submit! { DerivedViewsCore(&...) }`.
pub struct DerivedViewsCore(pub &'static dyn DerivedViews);

inventory::collect!(DerivedViewsCore);

fn core() -> Option<&'static dyn DerivedViews> {
    inventory::iter::<DerivedViewsCore>
        .into_iter()
        .next()
        .map(|c| c.0)
}

const NO_CORE: &str = "derived views need the core, and this build links none";

/// Register `derive`: its run, and its recompute after every repository sync
/// of a project. Refused in a build that links no core.
pub fn register(hub: Arc<ClientHub>, derive: Arc<dyn Derive>) -> anyhow::Result<()> {
    core()
        .ok_or_else(|| anyhow::anyhow!(NO_CORE))?
        .register(hub, derive)
}

/// Queue a computation of `spec` for `project` in `tenant`'s queue (see
/// [`DerivedViews::request`]). Refused in a build that links no core.
pub async fn request(
    hub: &ClientHub,
    ctx: &SecurityContext,
    tenant: Uuid,
    spec: &'static ViewSpec,
    project: Uuid,
) -> anyhow::Result<Uuid> {
    core()
        .ok_or_else(|| anyhow::anyhow!(NO_CORE))?
        .request(hub, ctx, tenant, spec, project)
        .await
}

/// Where views are kept; `None` when the deployment keeps no model or this
/// build links no core.
pub fn store(hub: &ClientHub) -> Option<Arc<dyn ViewStore>> {
    core().and_then(|c| c.store(hub))
}

/// `ctx` acting in the organization `project` belongs to: where the view's
/// records live in the model. `ctx` itself when account-management is not on
/// the hub.
pub async fn in_org_of(hub: &ClientHub, ctx: &SecurityContext, project: Uuid) -> SecurityContext {
    match hub.get::<dyn account_management_sdk::AccountManagementClient>() {
        Ok(am) => crate::org::in_org_of(am.as_ref(), ctx, project).await,
        Err(_) => ctx.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static SPEC: ViewSpec = ViewSpec {
        gear: "studio-example",
        view: "example",
        task_type: "example.derive",
        item_entity: "example-row",
        item_name: "Example Row",
        item_description: "One row.",
        item_fields: &[("name", "string")],
        state_entity: "example-state",
        state_name: "Example State",
    };

    #[test]
    fn both_types_are_held_by_the_gear_and_carry_the_project() {
        let needs = SPEC.needs();
        assert_eq!(needs.len(), 2);
        for need in &needs {
            assert_eq!(need.held_by.as_deref(), Some("studio-example"));
            assert!(need.fields.iter().any(|f| f.0 == PROJECT_FIELD));
        }
        assert!(needs[0].fields.iter().any(|f| f.0 == "name"));
    }

    #[test]
    fn a_computation_that_never_finished_is_taken_for_lost() {
        let now = time::OffsetDateTime::now_utc();
        let at = |t: time::OffsetDateTime| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        };
        let computing = |requested_at| ViewState {
            status: ViewStatus::Computing,
            requested_at,
            ..ViewState::default()
        };
        assert!(computing(None).lost(now));
        assert!(computing(at(now - time::Duration::minutes(16))).lost(now));
        assert!(!computing(at(now - time::Duration::minutes(1))).lost(now));
        let ready = ViewState {
            status: ViewStatus::Ready,
            ..ViewState::default()
        };
        assert!(!ready.lost(now));
    }

    #[test]
    fn ids_name_the_project_and_the_row() {
        let p = Uuid::from_u128(7);
        assert_eq!(SPEC.state_id(p), format!("example-state:{p}"));
        assert_eq!(SPEC.item_id(p, "a"), format!("example-row:{p}:a"));
    }

    #[tokio::test]
    async fn without_a_core_a_gear_runs_without_its_views() {
        let hub = Arc::new(ClientHub::new());
        assert!(store(&hub).is_none());
        struct Nothing;
        #[async_trait]
        impl Derive for Nothing {
            fn spec(&self) -> &'static ViewSpec {
                &SPEC
            }
            async fn derive(
                &self,
                _: &SecurityContext,
                _: &SecurityContext,
                _: Uuid,
            ) -> anyhow::Result<Derived> {
                Ok(Derived::default())
            }
        }
        assert!(register(Arc::clone(&hub), Arc::new(Nothing)).is_err());
    }
}
