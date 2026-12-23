//! The kit-runtime port (ADR-0079 §4): how a built-in kit's function joins
//! studio-kits without studio-kits naming it.
//!
//! A kit's function (ADR-0068 §9: compiled in until kit functions run in
//! Studio's function runtime) lives in its own module, `src/<kit>/`, and
//! registers a [`KitFunction`] there. studio-kits collects every registration
//! and names none:
//!
//! - **at init** it starts each one with a [`KitHost`]: the [`KitRuntime`]
//!   (whether the kit applies, the organization's model in step with its
//!   kits, the project's own object), the ClientHub and the organization
//!   access check. What the function registers on the hub for other gears
//!   (a project's phase, `studio_kit_ports::project::ProjectPhases`) it
//!   registers there.
//! - **in `register_rest`** it mounts the routes each started function serves
//!   on its own router ([`mount`]), in [`KitFunction::order`], under the same
//!   `KIT_NOT_INSTALLED` layer as studio-kits' other claimed writes.
//!
//! **A kit serves only what its manifest claims.** [`mount`] records every
//! operation a function registers and holds it to the kit's compiled-in
//! `kit.json` ([`super::claims::kit_serves`]): a write its `gears` claim on
//! studio-kits, a read its `permissions.reads` names. One unclaimed route
//! stops studio-kits at start, naming it.
//!
//! The MCP tools a kit's function serves go through the core's MCP port
//! (`crate::mcp::sdk::ToolSet`), registered beside its [`KitFunction`].
//!
//! **A kit whose backend is a crate of its own** (`kits/<slug>/backend/`,
//! issue #1201: M&A due diligence's and Project lifecycle's; no built-in
//! kit's function is left in this crate) registers the port's own
//! [`studio_kit_ports::runtime::KitFunction`] instead, and is started with
//! the port's host: its kit's state in a project through
//! [`studio_kit_ports::runtime::KitObjects`] (answered here over the
//! [`KitRuntime`], [`PortObjects`], an organization's projects too),
//! whether a caller reaches a project
//! ([`PortAccess`]), and its refusals answered as studio-kits' own
//! ([`port_refused`]). Both kinds are started, ordered and mounted alike.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use serde_json::{Value, json};
use toolkit::api::OpenApiRegistry;
use toolkit::api::operation_builder::OperationSpec;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use utoipa::openapi::{RefOr, schema::Schema};
use uuid::Uuid;

use super::installed::KitInstaller;
pub use super::installed::Refusal;
/// The REST answer to a [`Refusal`], with the codes a client branches on:
/// the one a kit's routes give, as studio-kits' own do.
pub use super::rest::refused;
use crate::domain_model::port::{DomainObjects, is_refusal, kit_entity_id, type_absence};
use crate::org_scope::OrgAccess;
use studio_kit_ports::runtime as port;
/// A started kit function's routes: the port's, so a function in the core
/// and one in a kit's crate are mounted alike.
pub use studio_kit_ports::runtime::KitRoutes;

/// The gear a kit's function serves its routes and tools on.
pub const GEAR: &str = port::GEAR;

/// What studio-kits lends a kit's function: the kit's state where it acts.
#[async_trait]
pub trait KitRuntime: Send + Sync + 'static {
    /// Whether `kit` applies to `project`: a base kit, its organization's or
    /// its own.
    async fn applies_to_project(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kit: &str,
    ) -> Result<bool, Refusal>;

    /// Whether `kit` applies to the organization `org`: a base kit or its
    /// own. The caller has been shown to reach `org`.
    async fn applies_to_organization(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        kit: &str,
    ) -> Result<bool, Refusal>;

    /// `project`'s organization, and the caller acting in it: where the
    /// organization's model is.
    async fn org_ctx(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Result<(Uuid, SecurityContext), Refusal>;

    /// Bring `org`'s model in step with the kits that apply to it, so a
    /// kit's types and fields are there before its function reads them
    /// (cheap when nothing changed).
    async fn models_in_step(&self, org: Uuid) -> Result<(), Refusal>;

    /// The domain model; `None` while it is not running.
    fn models(&self) -> Option<Arc<dyn DomainObjects>>;

    /// The project's own object, whole: its instance id and payload.
    async fn project_object(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Result<Option<(String, Value)>, Refusal>;

    /// Write the project's own object whole, as `ctx`. With
    /// [`Self::project_object`], the one place a kit's function reaches the
    /// type a project's object is stored as (ADR-0073 §6; studio-web#1118
    /// stores it as its kit's subtype of Project): a kit's fields go through
    /// these two, never through a query or a write of their own.
    async fn put_project_object(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        payload: Value,
    ) -> anyhow::Result<()>;
}

/// The model a built-in kit's compiled-in `kit.json` brings: what its
/// function reads its own vocabulary and lifecycles from.
/// Read by tests only since the built-in kits' functions left the core
/// (#1201): a kit's crate reads its own `kit.json`.
#[cfg(test)]
pub fn builtin_overlay(kit: &str) -> Option<crate::domain_model::port::KitOverlay> {
    use super::manifest::{builtin_manifest, overlay_of};
    builtin_manifest(kit).and_then(|m| overlay_of(&m).ok().flatten())
}

/// What a kit's function is started with.
pub struct KitHost {
    pub runtime: Arc<dyn KitRuntime>,
    pub hub: Arc<ClientHub>,
    /// Whether the caller reaches a project or an organization.
    pub access: OrgAccess,
}

/// A built-in kit's function, registered in the kit's own module:
/// `inventory::submit! { crate::kit_registry::runtime::KitFunction { … } }`.
pub struct KitFunction {
    /// The kit's slug: the manifest its routes are held to.
    pub kit: &'static str,
    /// Where its routes are mounted, lowest first. Two functions never share
    /// an order.
    pub order: u16,
    /// Called once, in studio-kits' init.
    pub start: fn(&KitHost) -> anyhow::Result<Arc<dyn KitRoutes>>,
}

inventory::collect!(KitFunction);

/// How a registered kit function starts: a core module's, with this host;
/// a kit crate's, with the port's.
#[derive(Clone, Copy)]
pub enum Start {
    Core(fn(&KitHost) -> anyhow::Result<Arc<dyn KitRoutes>>),
    Port(fn(&port::KitHost) -> anyhow::Result<Arc<dyn KitRoutes>>),
}

/// A registered kit function, of either kind.
#[derive(Clone, Copy)]
pub struct Registered {
    pub kit: &'static str,
    pub order: u16,
    pub start: Start,
}

/// Every registered kit function, the core's and the kit crates', in
/// [`KitFunction::order`].
pub fn functions() -> Vec<Registered> {
    let mut found: Vec<Registered> = inventory::iter::<KitFunction>
        .into_iter()
        .map(|f| Registered {
            kit: f.kit,
            order: f.order,
            start: Start::Core(f.start),
        })
        .chain(port::functions().into_iter().map(|f| Registered {
            kit: f.kit,
            order: f.order,
            start: Start::Port(f.start),
        }))
        .collect();
    found.sort_by_key(|f| (f.order, f.kit));
    found
}

/// The port's host over `host`: what a kit crate's function is started
/// with.
pub fn port_host(host: &KitHost, kit: &'static str) -> port::KitHost {
    port::KitHost {
        settings: Some(Arc::new(crate::kit_storage::Store::new(
            host.hub.clone(),
            kit,
        ))),
        objects: Arc::new(PortObjects(Arc::clone(&host.runtime))),
        access: Arc::new(PortAccess(host.access.clone())),
        hub: Arc::clone(&host.hub),
        refused: port_refused,
    }
}

/// The started functions: what `register_rest` mounts.
pub struct Started(pub Vec<(&'static str, Arc<dyn KitRoutes>)>);

/// Start every registered kit function with `host` whose kit this
/// deployment runs (`crate::composition`, ADR-0079 §5), as a kit's gear
/// starts only then. Started regardless, a Studio with no kit still
/// answered `project-phase` and drew the lifecycle's phase on every
/// Overview (a minimal Studio, 2026-12-01).
pub fn start_all(host: &KitHost) -> anyhow::Result<Started> {
    let mut out = Vec::new();
    for f in functions()
        .into_iter()
        .filter(|f| crate::composition::kit_on(f.kit))
    {
        let started = match f.start {
            Start::Core(start) => start(host),
            Start::Port(start) => start(&port_host(host, f.kit)),
        };
        let routes = started
            .map_err(|e| anyhow::anyhow!("the kit `{}`'s function did not start: {e:#}", f.kit))?;
        out.push((f.kit, routes));
    }
    Ok(Started(out))
}

/// `kit`'s routes on `router`, refused when one of them is not the kit's to
/// serve (the claimed-route gate).
pub fn mount(
    kit: &str,
    routes: &dyn KitRoutes,
    router: Router,
    openapi: &dyn OpenApiRegistry,
) -> anyhow::Result<Router> {
    let recording = Recording {
        inner: openapi,
        seen: Mutex::new(Vec::new()),
    };
    let router = routes.register_rest(router, &recording);
    let seen = recording
        .seen
        .into_inner()
        .unwrap_or_else(|e| e.into_inner());
    let unclaimed: Vec<String> = seen
        .into_iter()
        .filter(|(method, path)| !super::claims::kit_serves(kit, GEAR, method, path))
        .map(|(method, path)| format!("{method} {path}"))
        .collect();
    if unclaimed.is_empty() {
        Ok(router)
    } else {
        Err(anyhow::anyhow!(
            "the kit `{kit}` serves routes its kit.json does not claim: {}. A kit's function \
             serves only a write its `gears` claim on {GEAR} or a read its `permissions.reads` \
             names (ADR-0071 §4, ADR-0079 §4)",
            unclaimed.join(", ")
        ))
    }
}

/// The OpenAPI registry a kit's routes are registered through: every
/// operation is passed on, and its method and path kept for the gate.
struct Recording<'a> {
    inner: &'a dyn OpenApiRegistry,
    seen: Mutex<Vec<(String, String)>>,
}

impl OpenApiRegistry for Recording<'_> {
    fn register_operation(&self, spec: &OperationSpec) {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((spec.method.as_str().to_owned(), spec.path.clone()));
        self.inner.register_operation(spec);
    }

    fn ensure_schema_raw(&self, name: &str, schemas: Vec<(String, RefOr<Schema>)>) -> String {
        self.inner.ensure_schema_raw(name, schemas)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self.inner.as_any()
    }
}

/// studio-kits' [`KitRuntime`]: the installer's answer.
pub(super) struct InstallerRuntime(pub(super) Arc<KitInstaller>);

#[async_trait]
impl KitRuntime for InstallerRuntime {
    async fn applies_to_project(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kit: &str,
    ) -> Result<bool, Refusal> {
        Ok(self
            .0
            .applies_to_project(ctx, project, kit)
            .await?
            .is_some())
    }

    async fn applies_to_organization(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        kit: &str,
    ) -> Result<bool, Refusal> {
        Ok(self
            .0
            .installed(ctx, org)
            .await?
            .effective
            .iter()
            .any(|k| k.kit_slug == kit))
    }

    async fn org_ctx(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Result<(Uuid, SecurityContext), Refusal> {
        let org = self.0.store().organization_of(ctx, project).await;
        let at = crate::org_scope::acting_in(ctx, org)
            .map_err(|e| Refusal::Internal(anyhow::anyhow!("{e}")))?;
        Ok((org, at))
    }

    async fn models_in_step(&self, org: Uuid) -> Result<(), Refusal> {
        self.0.models_in_step(org).await.map(|_| ())
    }

    fn models(&self) -> Option<Arc<dyn DomainObjects>> {
        self.0.models()
    }

    async fn project_object(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Result<Option<(String, Value)>, Refusal> {
        let port = self
            .models()
            .ok_or_else(|| Refusal::Internal(anyhow::anyhow!("the domain model is not running")))?;
        let (rows, _) = port
            .query(
                ctx,
                json!({
                    "type": "project",
                    "project_id": project.to_string(),
                    "where": { "tenant_id": { "_eq": project.to_string() } },
                    "limit": 1,
                }),
            )
            .await
            .map_err(Refusal::Internal)?;
        Ok(rows.into_iter().next().map(|r| (r.instance_id, r.payload)))
    }

    async fn put_project_object(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        payload: Value,
    ) -> anyhow::Result<()> {
        let port = self
            .models()
            .ok_or_else(|| anyhow::anyhow!("the domain model is not running"))?;
        port.upsert_in(ctx, "project", "self", &project.to_string(), payload)
            .await
            .map(|_| ())
    }
}

/// A kit crate's refusal as the core's: the same variant, so it is answered
/// the same.
impl From<port::Refusal> for Refusal {
    fn from(r: port::Refusal) -> Self {
        match r {
            port::Refusal::Forbidden(reason) => Self::Forbidden(reason),
            port::Refusal::Invalid(detail) => Self::Invalid(detail),
            port::Refusal::NotFound(resource, detail) => Self::NotFound(resource, detail),
            port::Refusal::KitNotInstalled(kit) => Self::KitNotInstalled(kit),
            port::Refusal::Precondition(subject, detail, kind) => {
                Self::Precondition(subject, detail, kind)
            }
            port::Refusal::Internal(e) => Self::Internal(e),
            port::Refusal::TypeAbsent(absence) => Self::TypeAbsent(absence),
            // Answered already; never reached through `port_refused`.
            port::Refusal::Answered(e) => Self::Internal(anyhow::anyhow!("{e:?}")),
        }
    }
}

/// The core's refusal as a kit crate sees it: the variants the port has
/// stay themselves, any other is answered here, as studio-kits answers it.
fn to_port(r: Refusal) -> port::Refusal {
    match r {
        Refusal::Forbidden(reason) => port::Refusal::Forbidden(reason),
        Refusal::Invalid(detail) => port::Refusal::Invalid(detail),
        Refusal::NotFound(resource, detail) => port::Refusal::NotFound(resource, detail),
        Refusal::KitNotInstalled(kit) => port::Refusal::KitNotInstalled(kit),
        Refusal::Precondition(subject, detail, kind) => {
            port::Refusal::Precondition(subject, detail, kind)
        }
        Refusal::Internal(e) => port::Refusal::Internal(e),
        Refusal::TypeAbsent(absence) => port::Refusal::TypeAbsent(absence),
        other => port::Refusal::Answered(refused(other)),
    }
}

/// A kit crate's refusal over REST: studio-kits' own answer.
pub fn port_refused(r: port::Refusal) -> toolkit_canonical_errors::CanonicalError {
    match r {
        port::Refusal::Answered(e) => e,
        other => refused(other.into()),
    }
}

/// A write the domain model refused: a type not in use here (dormant, or
/// its kit not installed) is the domain model's own refusal, the same code
/// as over its REST and MCP (ADR-0070 Amendment 1); the PDP's refusal is a
/// 403; anything else a failure.
fn write_refusal(e: anyhow::Error) -> port::Refusal {
    if let Some(absence) = type_absence(&e) {
        port::Refusal::TypeAbsent(absence.clone())
    } else if is_refusal(&e) {
        port::Refusal::Forbidden(port::DOMAIN_EDIT_REQUIRED)
    } else {
        port::Refusal::Internal(e)
    }
}

/// A read the domain model refused for the type itself: its refusal, else a
/// failure.
fn read_refusal(e: anyhow::Error) -> port::Refusal {
    match type_absence(&e) {
        Some(absence) => port::Refusal::TypeAbsent(absence.clone()),
        None => port::Refusal::Internal(e),
    }
}

/// The kit-runtime port's [`port::KitObjects`] over studio-kits'
/// [`KitRuntime`]: a kit applies where the installer says, its objects are
/// the organization's model's, in the project's scope, as the caller acting
/// in the organization; a kit's type is its entity there
/// ([`kit_entity_id`]).
pub struct PortObjects(pub Arc<dyn KitRuntime>);

impl PortObjects {
    fn models(&self) -> Result<Arc<dyn DomainObjects>, port::Refusal> {
        self.0.models().ok_or_else(|| {
            port::Refusal::Internal(anyhow::anyhow!("the domain model is not running"))
        })
    }
}

#[async_trait]
impl port::KitObjects for PortObjects {
    async fn applies(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kit: &str,
    ) -> Result<Option<port::KitScope>, port::Refusal> {
        if !self
            .0
            .applies_to_project(ctx, project, kit)
            .await
            .map_err(to_port)?
        {
            return Ok(None);
        }
        let (org, at) = self.0.org_ctx(ctx, project).await.map_err(to_port)?;
        // The model may not carry the kit's types yet: make it.
        self.0.models_in_step(org).await.map_err(to_port)?;
        Ok(Some(port::KitScope::new(
            crate::org_scope::voucher(),
            kit,
            org,
            project,
            at,
        )))
    }

    async fn project_object(&self, scope: &port::KitScope) -> Result<Option<Value>, port::Refusal> {
        Ok(self
            .0
            .project_object(scope.caller(), scope.project())
            .await
            .map_err(to_port)?
            .map(|(_, payload)| payload))
    }

    async fn put_project_object(
        &self,
        scope: &port::KitScope,
        payload: Value,
    ) -> Result<(), port::Refusal> {
        self.0
            .put_project_object(scope.caller(), scope.project(), payload)
            .await
            .map_err(write_refusal)
    }

    async fn list(
        &self,
        scope: &port::KitScope,
        type_name: &str,
    ) -> Result<Vec<port::KitObject>, port::Refusal> {
        let rows = self
            .models()?
            .list_in(
                scope.caller(),
                &kit_entity_id(scope.kit(), type_name),
                &scope.project().to_string(),
            )
            .await
            .map_err(read_refusal)?;
        Ok(rows
            .into_iter()
            .map(|r| port::KitObject {
                instance_id: r.instance_id,
                payload: r.payload,
            })
            .collect())
    }

    async fn upsert(
        &self,
        scope: &port::KitScope,
        type_name: &str,
        key: &str,
        payload: Value,
    ) -> Result<(), port::Refusal> {
        self.models()?
            .upsert_in(
                scope.caller(),
                &kit_entity_id(scope.kit(), type_name),
                key,
                &scope.project().to_string(),
                payload,
            )
            .await
            .map(|_| ())
            .map_err(write_refusal)
    }

    async fn delete(&self, scope: &port::KitScope, instance_id: &str) -> Result<(), port::Refusal> {
        self.models()?
            .delete(scope.caller(), instance_id)
            .await
            .map_err(write_refusal)
    }

    async fn projects_where(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        kit: &str,
        field: &str,
        any_of: &[String],
    ) -> Result<Option<Vec<Value>>, port::Refusal> {
        let (ctx, org) = (reached.acting(), reached.tenant());
        if !self
            .0
            .applies_to_organization(ctx, org, kit)
            .await
            .map_err(to_port)?
        {
            return Ok(None);
        }
        // The model may not carry the kit's fields yet: make it.
        self.0.models_in_step(org).await.map_err(to_port)?;
        let Some(models) = self.0.models() else {
            return Ok(Some(Vec::new()));
        };
        let (rows, _) = models
            .query(ctx, projects_query(field, any_of))
            .await
            .map_err(port::Refusal::Internal)?;
        Ok(Some(rows.into_iter().map(|r| r.payload).collect()))
    }
}

/// The query [`PortObjects::projects_where`] asks the organization's model:
/// every project object (a kit's subtype of Project too, studio-web#1118)
/// whose `field` holds one of `any_of`.
pub(crate) fn projects_query(field: &str, any_of: &[String]) -> Value {
    let mut filter = serde_json::Map::new();
    filter.insert(field.to_owned(), json!({ "_in": any_of }));
    json!({ "type": "project", "where": filter })
}

/// The port's [`port::ProjectAccess`] over the organization access check: a
/// project is a tenant the caller reaches, and then acts in.
pub struct PortAccess(pub OrgAccess);

#[async_trait]
impl port::ProjectAccess for PortAccess {
    async fn reach(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Result<studio_kit_ports::reach::Reached, toolkit_canonical_errors::CanonicalError> {
        crate::org_scope::resolve_reached(self.0.0.as_ref(), ctx, project).await
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
