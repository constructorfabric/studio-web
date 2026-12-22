//! The kit-runtime port (ADR-0079 §4), as a kit's own crate joins it: a
//! built-in kit's function, whose routes studio-kits mounts.
//!
//! A kit's function registers a [`KitFunction`] in its own crate:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::runtime::KitFunction { kit: "mna", order: 20, start }
//! }
//! ```
//!
//! studio-kits starts it once, at init, with a [`KitHost`] (where the kit's
//! function reads and writes its state, whether a caller reaches a project,
//! the ClientHub, and how a [`Refusal`] is answered over REST), and mounts the
//! routes it answers ([`KitRoutes`]) on its own router in `register_rest`,
//! held to what the kit's `kit.json` claims: one route the kit does not claim
//! stops studio-kits at start. Its MCP tools go through the MCP port
//! (`crate::mcp::ToolSet`, gear [`GEAR`]).
//!
//! **Every call takes the caller and a proof.** Nothing here names an
//! organization's model, a store or a type id: a function asks whether its
//! kit applies to a project ([`KitObjects::applies`]) and gets a
//! [`KitScope`] back -- like [`crate::reach::Reached`], a value only the core
//! makes -- and reads and writes the project's own object and its kit's types
//! *by their names in its overlay* through that scope. Where the
//! objects live (today the organization's model; ADR-0070's layers later) is
//! the core's to answer.

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use serde_json::Value;
use toolkit::api::OpenApiRegistry;
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::reach::{Reached, Voucher};

/// The gear a kit's function serves its routes and tools on.
pub const GEAR: &str = "studio-kits";

/// The `permission_denied` reason a write answers when the PDP refuses the
/// caller (`domain.edit`).
pub const DOMAIN_EDIT_REQUIRED: &str = "DOMAIN_EDIT_REQUIRED";

/// Why a kit's function does not do what it was asked. Answered over REST by
/// [`KitHost::refused`], with the codes a client branches on.
#[derive(Debug)]
pub enum Refusal {
    /// 403 with this reason.
    Forbidden(&'static str),
    /// 400 `invalid_argument`.
    Invalid(String),
    /// 404: `(resource, detail)`.
    NotFound(String, String),
    /// 400 `failed_precondition`, `KIT_NOT_INSTALLED`: the kit does not apply
    /// where it was asked (ADR-0071 §4).
    KitNotInstalled(String),
    /// 400 `failed_precondition`: what the function needs first is not there:
    /// `(subject, description, kind)`.
    Precondition(&'static str, String, &'static str),
    /// The domain type is not in use here (ADR-0070 §4): dormant, or its
    /// kit not installed. Answered as the domain model answers it, with
    /// `DOMAIN_TYPE_DORMANT` or `DOMAIN_TYPE_NOT_INSTALLED` and the kit.
    TypeAbsent(crate::model::TypeAbsence),
    /// The core's own refusal, already answered as the core answers it.
    Answered(CanonicalError),
    /// 500.
    Internal(anyhow::Error),
}

impl From<anyhow::Error> for Refusal {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

/// Where a kit applies to a project, as [`KitObjects::applies`] answers it:
/// what every read and write of the kit's objects there goes through.
#[derive(Clone, Debug)]
pub struct KitScope {
    kit: String,
    organization: Uuid,
    project: Uuid,
    caller: SecurityContext,
}

impl KitScope {
    /// Made by the core only, which holds the [`Voucher`]: `project` is
    /// `organization`'s, and `caller` the caller as the kit's objects in
    /// `project` are read and written, shown to reach it.
    pub fn new(
        voucher: &Voucher,
        kit: &str,
        organization: Uuid,
        project: Uuid,
        caller: SecurityContext,
    ) -> Self {
        let _ = voucher;
        Self {
            kit: kit.to_owned(),
            organization,
            project,
            caller,
        }
    }

    /// The kit, by slug.
    pub fn kit(&self) -> &str {
        &self.kit
    }

    /// The organization the project belongs to.
    pub fn organization(&self) -> Uuid {
        self.organization
    }

    /// The project.
    pub fn project(&self) -> Uuid {
        self.project
    }

    /// The caller, as the kit's objects are read and written.
    pub fn caller(&self) -> &SecurityContext {
        &self.caller
    }
}

/// One of a kit's objects in a project: the id the store gave it, and its
/// payload as written.
#[derive(Clone, Debug, PartialEq)]
pub struct KitObject {
    pub instance_id: String,
    pub payload: Value,
}

/// A kit's state in a project, as its function reads and writes it. Filled by
/// studio-kits.
#[async_trait]
pub trait KitObjects: Send + Sync + 'static {
    /// Where `kit` applies to `project` for `ctx` (a base kit, the project's
    /// organization's or its own), with what the kit brings to the model
    /// there, so its types and fields are in place before it reads them.
    /// `None` where it does not apply. The caller has been shown to reach
    /// the project.
    async fn applies(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kit: &str,
    ) -> Result<Option<KitScope>, Refusal>;

    /// The project's own object, whole (its kit's fields included): `None`
    /// when it has none yet.
    async fn project_object(&self, scope: &KitScope) -> Result<Option<Value>, Refusal>;

    /// Write the project's own object whole, as the scope's caller. A PDP
    /// refusal is [`Refusal::Forbidden`] with [`DOMAIN_EDIT_REQUIRED`].
    async fn put_project_object(&self, scope: &KitScope, payload: Value) -> Result<(), Refusal>;

    /// The kit's objects of its type `type_name` (its name in the kit's
    /// overlay) in the project, in no particular order.
    async fn list(&self, scope: &KitScope, type_name: &str) -> Result<Vec<KitObject>, Refusal>;

    /// Write the kit's object of type `type_name` keyed `key` in the
    /// project, whole: created, or replaced. A PDP refusal is
    /// [`Refusal::Forbidden`] with [`DOMAIN_EDIT_REQUIRED`].
    async fn upsert(
        &self,
        scope: &KitScope,
        type_name: &str,
        key: &str,
        payload: Value,
    ) -> Result<(), Refusal>;

    /// Delete the object `instance_id` ([`KitObject::instance_id`]). A PDP
    /// refusal is [`Refusal::Forbidden`] with [`DOMAIN_EDIT_REQUIRED`].
    async fn delete(&self, scope: &KitScope, instance_id: &str) -> Result<(), Refusal>;

    /// The project objects of the organization `reached` reached
    /// ([`Reached::tenant`]) whose field `field` (one `kit` brings to the
    /// project) holds one of `any_of`, each whole, its project's id in
    /// `tenant_id`, in no particular order (#1201: every project's phase).
    /// `None` where `kit` does not apply to the organization (a base kit or
    /// the organization's own); the model is brought in step with the kit
    /// first. Read as the proof's subject acting there.
    ///
    /// A provided method that refuses, so a host written before it still
    /// builds; studio-kits answers it.
    async fn projects_where(
        &self,
        reached: &Reached,
        kit: &str,
        field: &str,
        any_of: &[String],
    ) -> Result<Option<Vec<Value>>, Refusal> {
        let _ = (reached, kit, field, any_of);
        Err(Refusal::Internal(anyhow::anyhow!(
            "this host does not list an organization's projects"
        )))
    }
}

/// Whether a caller reaches a project, as a kit function's route checks it
/// first.
#[async_trait]
pub trait ProjectAccess: Send + Sync + 'static {
    /// The core's proof that the caller reaches `project` (or an
    /// organization, for a route about one), its [`Reached::acting`] the
    /// caller acting there; otherwise the REST answer (404, so a caller
    /// learns nothing about a project not theirs).
    async fn reach(&self, ctx: &SecurityContext, project: Uuid) -> Result<Reached, CanonicalError>;
}

/// What a kit's function is started with.
pub struct KitHost {
    /// Platform settings with a write-only credential, scoped by the host.
    pub settings: Option<Arc<dyn crate::session::SettingsStore>>,
    /// The kit's state where it acts.
    pub objects: Arc<dyn KitObjects>,
    /// Whether the caller reaches a project.
    pub access: Arc<dyn ProjectAccess>,
    /// The ClientHub: the other ports a kit reads through
    /// (`crate::project`, ...).
    pub hub: Arc<ClientHub>,
    /// A [`Refusal`] as REST answers it, with the codes a client branches on:
    /// the answer studio-kits' own routes give.
    pub refused: fn(Refusal) -> CanonicalError,
}

/// A started kit function: the routes it serves on studio-kits.
pub trait KitRoutes: Send + Sync {
    /// Add its routes to `router`, each registered in `openapi`, with what
    /// their handlers read layered on.
    fn register_rest(&self, router: Router, openapi: &dyn OpenApiRegistry) -> Router;
}

/// A built-in kit's function, registered in the kit's own crate.
pub struct KitFunction {
    /// The kit's slug: the manifest its routes are held to.
    pub kit: &'static str,
    /// Where its routes are mounted, lowest first. Two functions never share
    /// an order.
    pub order: u16,
    /// Called once, in studio-kits' init, while this deployment runs the kit.
    pub start: fn(&KitHost) -> anyhow::Result<Arc<dyn KitRoutes>>,
}

inventory::collect!(KitFunction);

/// Every registered kit function, in [`KitFunction::order`].
pub fn functions() -> Vec<&'static KitFunction> {
    let mut found: Vec<&KitFunction> = inventory::iter::<KitFunction>.into_iter().collect();
    found.sort_by_key(|f| (f.order, f.kit));
    found
}

/// `?project_id=`: the project a kit function's route acts on.
#[derive(Debug, serde::Deserialize)]
pub struct ProjectKitQuery {
    pub project_id: Uuid,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scope_says_where_it_is() {
        let caller = SecurityContext::builder()
            .subject_id(Uuid::from_u128(1))
            .subject_tenant_id(Uuid::from_u128(2))
            .build()
            .unwrap();
        let scope = KitScope::new(
            crate::reach::tests::voucher(),
            "mna",
            Uuid::from_u128(2),
            Uuid::from_u128(3),
            caller,
        );
        assert_eq!(scope.kit(), "mna");
        assert_eq!(scope.organization(), Uuid::from_u128(2));
        assert_eq!(scope.project(), Uuid::from_u128(3));
        assert_eq!(scope.caller().subject_tenant_id(), Uuid::from_u128(2));
    }

    #[test]
    fn an_error_is_an_internal_refusal() {
        let r: Refusal = anyhow::anyhow!("boom").into();
        assert!(matches!(r, Refusal::Internal(_)));
    }
}
