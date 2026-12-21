//! Publication requests and the platform's gear curators (ADR-0042 §4).
//!
//! Giving a gear to the platform is two people's decision. An organization
//! administrator asks (`request_publication`, recorded on the entry), and the
//! request joins the platform's queue. A platform curator -- a platform
//! administrator, or a person the platform's administrators named
//! (`platform-gear-curator`) -- publishes it, which opens the pull request
//! into the platform's gear repository (`registry_publish.rs`), or declines
//! it with a reason. Either answer leaves the queue. The publish is written
//! on the core's word that the curator contributes to the platform
//! (`reach::contribute_to_platform`, ADR-0079 Amendment 4), which reads the
//! core's own list: a platform administrator's change of this list hands
//! its ids to the core (`registry_curation_rest.rs`).
//!
//! Both lists live in the platform's (root) tenant, in its registry settings
//! record: the queue spans every organization, and the curators are the
//! platform's. Whoever asks reads them as the catalogue reads the platform's
//! tier (`CatalogService::platform_reader`); who may ask is the routes'
//! check. They are written only on the core's proof of the root, a platform
//! administrator's (`reach::reach_platform`, ADR-0079 Amendment 3): anybody
//! else's write is refused, and nothing is written.
//!
//! The list rules are pure ([`with_request`], [`without_request`],
//! [`normalize_curators`], [`is_curator`]) and tested with tables.
//!
//! Where the queue is kept is a setting (ADR-0066 §8a,
//! `gears.studio-components-catalog.config.storage.publication_requests`):
//! `model` keeps each request as an `approval-request` domain object in the
//! platform's tenant, so the domain query reads the queue; `settings` keeps
//! the array in the settings record. Under `model`, an array still in the
//! record moves into the model the first time the queue is touched, and is
//! emptied.

use serde::{Deserialize, Serialize};
use serde_json::json;

use studio_kit_ports::objects::{OrgObjects, OwnedObject, TypeNeed};

/// Where the publication queue is kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestStorage {
    /// `approval-request` domain objects (the default).
    #[default]
    Model,
    /// The array in the platform's registry settings record.
    Settings,
}

const REQUEST_TYPE: &str = "approval-request";
const REQUEST_KIND: &str = "gear-publication";

pub(super) fn request_need() -> TypeNeed {
    let f = |n: &str, t: &str| (n.to_string(), t.to_string(), String::new());
    TypeNeed {
        declared_by: "studio-components-catalog".to_owned(),
        id: REQUEST_TYPE.to_string(),
        fields: vec![
            f("kind", "string"),
            f("organization_id", "string"),
            f("organization_name", "string?"),
            f("name", "string"),
            f("version", "string?"),
            f("reason", "string?"),
            f("requested_by", "string"),
            f("requested_by_name", "string?"),
            f("at", "timestamp"),
        ],
        ..Default::default()
    }
}

fn request_object_id(organization_id: Uuid, name: &str) -> String {
    format!("{REQUEST_KIND}:{organization_id}:{}", name.to_lowercase())
}

fn request_object(r: &PublicationRequest) -> anyhow::Result<OwnedObject> {
    let mut payload = serde_json::to_value(r)?;
    payload["kind"] = json!(REQUEST_KIND);
    Ok(OwnedObject {
        id: request_object_id(r.organization_id, &r.name),
        scope: String::new(),
        payload,
    })
}
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::gts;
use super::registry;
use super::service::CatalogService;
use super::tiers::PLATFORM_TENANT;

/// One organization's request that the platform take one of its gears.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicationRequest {
    pub organization_id: Uuid,
    /// The organization's name when it asked, for a curator who cannot read
    /// the organization.
    #[serde(default)]
    pub organization_name: Option<String>,
    /// The registry entry's name.
    pub name: String,
    /// The version the organization asks to give, when it named one.
    #[serde(default)]
    pub version: Option<String>,
    /// Why the platform should take it.
    #[serde(default)]
    pub reason: Option<String>,
    /// The person who asked: their Studio id, else the token's subject.
    pub requested_by: String,
    #[serde(default)]
    pub requested_by_name: Option<String>,
    /// RFC 3339.
    pub at: String,
}

/// A person who may publish into the platform beside its administrators.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Curator {
    /// Their Studio person id.
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
}

fn same_request(r: &PublicationRequest, organization_id: Uuid, name: &str) -> bool {
    r.organization_id == organization_id && r.name.eq_ignore_ascii_case(name)
}

/// The queue with `request` in it: a second request for the same entry
/// replaces the first, oldest first otherwise.
pub fn with_request(
    mut queue: Vec<PublicationRequest>,
    request: PublicationRequest,
) -> Vec<PublicationRequest> {
    queue.retain(|r| !same_request(r, request.organization_id, &request.name));
    queue.push(request);
    queue.sort_by(|a, b| a.at.cmp(&b.at));
    queue
}

/// The queue without the request for one entry, and whether it was there.
pub fn without_request(
    mut queue: Vec<PublicationRequest>,
    organization_id: Uuid,
    name: &str,
) -> (Vec<PublicationRequest>, bool) {
    let before = queue.len();
    queue.retain(|r| !same_request(r, organization_id, name));
    let removed = queue.len() != before;
    (queue, removed)
}

/// Curators once each, by id, without blank ids, in the order given.
pub fn normalize_curators(curators: Vec<Curator>) -> Vec<Curator> {
    let mut out: Vec<Curator> = Vec::new();
    for mut c in curators {
        c.id = c.id.trim().to_owned();
        c.name = c
            .name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty());
        if c.id.is_empty() || out.iter().any(|o| o.id == c.id) {
            continue;
        }
        out.push(c);
    }
    out
}

/// Whether the person `id` is one of `curators`.
pub fn is_curator(curators: &[Curator], id: &str) -> bool {
    curators.iter().any(|c| c.id == id)
}

impl CatalogService {
    /// The platform's registry settings, read as the catalogue reads the
    /// platform's tier ([`CatalogService::platform_reader`]): whoever asks
    /// may read them; who may ask is the routes' check.
    async fn root_settings(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<registry::SettingsRecord> {
        let root = self.platform_reader(ctx).await?;
        self.settings(&root).await
    }

    /// The caller acting in the root to write there: on the core's proof of
    /// the root, a platform administrator's (`reach::reach_platform`,
    /// ADR-0079 Amendment 3). Anybody else is refused
    /// (`NotReached::Refused` in the error's chain), and nothing is written.
    async fn root_writer(&self, ctx: &SecurityContext) -> anyhow::Result<SecurityContext> {
        Ok(self.acting_in(ctx, PLATFORM_TENANT).await?.acting().clone())
    }

    async fn save_root_settings(
        &self,
        root: &SecurityContext,
        mut settings: registry::SettingsRecord,
    ) -> anyhow::Result<()> {
        self.sink.register_types(root).await?;
        settings.organization_id = Some(PLATFORM_TENANT);
        self.sink
            .upsert(
                root,
                &[gts::registry_settings_node(
                    &PLATFORM_TENANT.to_string(),
                    serde_json::to_value(settings)?,
                )],
                &[],
            )
            .await
    }

    /// An organization's name as `ctx` reads it, for the queue.
    pub async fn tenant_name(&self, ctx: &SecurityContext, tenant: Uuid) -> Option<String> {
        let am = self.account_management.get()?;
        am.get_tenant(ctx, tenant).await.ok().map(|t| t.name)
    }

    /// The model's port when the queue is kept there.
    fn request_port(&self) -> Option<std::sync::Arc<dyn OrgObjects>> {
        if self.request_storage.get().copied().unwrap_or_default() != RequestStorage::Model {
            return None;
        }
        self.hub.get()?.get::<dyn OrgObjects>().ok()
    }

    /// The queue as the model holds it. What the settings record still had
    /// moves into it when the caller may write the root; read beside it
    /// otherwise, until a platform administrator touches the queue.
    async fn model_requests(
        &self,
        ctx: &SecurityContext,
        port: &dyn OrgObjects,
    ) -> anyhow::Result<Vec<PublicationRequest>> {
        let reader = self.platform_reader(ctx).await?;
        let settings = self.settings(&reader).await?;
        port.ensure_type(&reader, &request_need()).await?;
        let mut unmoved = Vec::new();
        if !settings.publication_requests.is_empty() {
            match self.root_writer(ctx).await {
                Ok(root) => self.move_requests(&root, port, settings).await?,
                Err(e) => {
                    tracing::debug!(error = %format!("{e:#}"), "components-catalog: the queue's requests in the settings record stay there until a platform administrator touches it");
                    unmoved = settings.publication_requests;
                }
            }
        }
        let (rows, _) = port
            .query(
                &reader,
                json!({"type": REQUEST_TYPE, "where": {"kind": {"_eq": REQUEST_KIND}}, "order_by": [{"field": "at"}]}),
            )
            .await?;
        let mut queue: Vec<PublicationRequest> = rows
            .into_iter()
            .filter_map(|o| serde_json::from_value(o.payload).ok())
            .collect();
        for request in unmoved {
            queue = with_request(queue, request);
        }
        Ok(queue)
    }

    /// Move the settings record's requests into the model, as `root` (a
    /// platform administrator acting there), and empty the array.
    async fn move_requests(
        &self,
        root: &SecurityContext,
        port: &dyn OrgObjects,
        mut settings: registry::SettingsRecord,
    ) -> anyhow::Result<()> {
        port.ensure_type(root, &request_need()).await?;
        let objects = settings
            .publication_requests
            .iter()
            .map(request_object)
            .collect::<anyhow::Result<Vec<_>>>()?;
        port.put_objects(root, REQUEST_TYPE, objects).await?;
        settings.publication_requests.clear();
        self.save_root_settings(root, settings).await
    }

    /// Every organization's open publication requests, oldest first.
    pub async fn publication_requests(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<Vec<PublicationRequest>> {
        if let Some(port) = self.request_port() {
            return self.model_requests(ctx, port.as_ref()).await;
        }
        Ok(self.root_settings(ctx).await?.publication_requests)
    }

    /// The open request for one entry, if there is one.
    pub async fn publication_request(
        &self,
        ctx: &SecurityContext,
        organization_id: Uuid,
        name: &str,
    ) -> anyhow::Result<Option<PublicationRequest>> {
        Ok(self
            .publication_requests(ctx)
            .await?
            .into_iter()
            .find(|r| same_request(r, organization_id, name)))
    }

    /// Put a request in the platform's queue: a write in the root, on a
    /// platform administrator's proof ([`Self::root_writer`]).
    pub async fn put_publication_request(
        &self,
        ctx: &SecurityContext,
        request: PublicationRequest,
    ) -> anyhow::Result<()> {
        let root = self.root_writer(ctx).await?;
        if let Some(port) = self.request_port() {
            self.model_requests(&root, port.as_ref()).await?;
            port.put_objects(&root, REQUEST_TYPE, vec![request_object(&request)?])
                .await?;
            return Ok(());
        }
        let mut settings = self.settings(&root).await?;
        settings.publication_requests =
            with_request(std::mem::take(&mut settings.publication_requests), request);
        self.save_root_settings(&root, settings).await
    }

    /// Take one entry's request out of the queue; `false` when it had none.
    /// Taking it out is a write in the root, on a platform administrator's
    /// proof ([`Self::root_writer`]); finding none writes nothing.
    pub async fn drop_publication_request(
        &self,
        ctx: &SecurityContext,
        organization_id: Uuid,
        name: &str,
    ) -> anyhow::Result<bool> {
        if let Some(port) = self.request_port() {
            let queue = self.model_requests(ctx, port.as_ref()).await?;
            if !queue.iter().any(|r| same_request(r, organization_id, name)) {
                return Ok(false);
            }
            let root = self.root_writer(ctx).await?;
            // A request still in the settings record moves first.
            self.model_requests(&root, port.as_ref()).await?;
            port.remove_objects(
                &root,
                REQUEST_TYPE,
                vec![request_object_id(organization_id, name)],
            )
            .await?;
            return Ok(true);
        }
        let queue = self.root_settings(ctx).await?.publication_requests;
        if !queue.iter().any(|r| same_request(r, organization_id, name)) {
            return Ok(false);
        }
        let root = self.root_writer(ctx).await?;
        let mut settings = self.settings(&root).await?;
        let (queue, removed) = without_request(
            std::mem::take(&mut settings.publication_requests),
            organization_id,
            name,
        );
        if !removed {
            return Ok(false);
        }
        settings.publication_requests = queue;
        self.save_root_settings(&root, settings).await?;
        Ok(true)
    }

    /// The platform's gear curators.
    pub async fn gear_curators(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<Curator>> {
        Ok(self.root_settings(ctx).await?.gear_curators)
    }

    /// Replace the platform's gear curators: a write in the root, on a
    /// platform administrator's proof ([`Self::root_writer`]).
    pub async fn set_gear_curators(
        &self,
        ctx: &SecurityContext,
        curators: Vec<Curator>,
    ) -> anyhow::Result<Vec<Curator>> {
        let root = self.root_writer(ctx).await?;
        let mut settings = self.settings(&root).await?;
        settings.gear_curators = normalize_curators(curators);
        let out = settings.gear_curators.clone();
        self.save_root_settings(&root, settings).await?;
        Ok(out)
    }
}

#[cfg(test)]
#[path = "registry_curation_tests.rs"]
mod tests;
