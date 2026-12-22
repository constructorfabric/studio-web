//! Documents a kit's gear keeps on a tenant, written and read by the core as
//! Studio -- never as a caller, and never as an identity the kit makes --
//! after the gear's own rules decided the caller may (a vendor's project
//! shares, ADR-0086; an organization's environments and price list).
//!
//! The core fills [`KitRecords`] over account-management's tenant metadata:
//! one document per tenant and type, versioned, so a write names the version
//! it read and a write that raced another is refused with
//! [`RecordConflict`]. The type must be one the gear holds
//! ([`crate::access::GearHeldMetadata`]): the core refuses any other, and the
//! PDP refuses anybody's own write of it. Each type is also registered with
//! the types registry (the deployment's configuration), as every metadata
//! type is. The tenant is one the caller's proof sees ([`KitRecords`]), so a
//! kit keeps nothing where its caller does not reach (ADR-0079 Amendment 3).
//! A document the gear keeps in the model ([`client_for`]) is read and
//! written there, as its gear's own reads are.
//!
//! A gear that keeps its documents through account-management itself (the
//! costs kit's price list and budgets) and wants their records to be domain
//! objects, as the core's own gears' are (ADR-0066 §8a), says which documents
//! and which of their lists ([`MetadataKind`]), registers them
//! ([`ModelKinds`]) and reads and writes through [`client_for`]: the
//! account-management client the core puts in front of the gear's, which
//! keeps those documents in the domain model where the gear's
//! `storage.metadata` setting says so.

use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use async_trait::async_trait;
use serde_json::Value;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::reach::Reached;

/// One kept document and its version.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptRecord {
    pub value: Value,
    pub version: i64,
}

/// A write that named a version the document no longer has: read it again
/// and redo the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordConflict;

impl std::fmt::Display for RecordConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the document changed since it was read")
    }
}

impl std::error::Error for RecordConflict {}

/// The documents kit gears keep, as the ClientHub has them
/// (`hub.get::<dyn KitRecords>()`).
///
/// Every call names the tenant the document is on and the core's proof of
/// the caller it is kept for (`within`, ADR-0079 Amendment 3). The core reads
/// and writes it as Studio, in that tenant, only where the proof sees it: the
/// tenant `within` proves or one under it (a project of the organization
/// proven); any organization, for a proof of a vendor organization (a share
/// lands in the company); a vendor organization's own, for any proof (a
/// company answers a share in the vendor's ledger, ADR-0086). Any other
/// tenant is refused with nothing read or written: the error's chain carries
/// [`crate::reach::NotReached::Refused`].
#[async_trait]
pub trait KitRecords: Send + Sync + 'static {
    /// Gear `gear`'s document of `type_id` on `tenant`; `None` when it was
    /// never written.
    async fn load(
        &self,
        gear: &str,
        within: &Reached,
        tenant: Uuid,
        type_id: &str,
    ) -> anyhow::Result<Option<KeptRecord>>;

    /// Write it. `expected_version` is the version read (`None`: it did not
    /// exist); a document changed since answers [`RecordConflict`] (in the
    /// error's chain: `err.downcast_ref::<RecordConflict>()`).
    async fn save(
        &self,
        gear: &str,
        within: &Reached,
        tenant: Uuid,
        type_id: &str,
        value: Value,
        expected_version: Option<i64>,
    ) -> anyhow::Result<()>;
}

/// One list (or map) inside a kept document, and the model type its records
/// become.
#[derive(Debug)]
pub struct MetadataPart {
    /// The document's field that holds the records.
    pub field: &'static str,
    pub entity: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// The record fields that identify it in the list; empty for a map,
    /// whose key does.
    pub key: &'static [&'static str],
}

/// A document kept in the model: its metadata type and its parts. Every
/// other field of the document is a setting, kept on its `tenant-document`.
#[derive(Debug)]
pub struct MetadataKind {
    pub type_id: &'static str,
    /// The gear that keeps it, and so writes it.
    pub gear: &'static str,
    pub parts: &'static [MetadataPart],
}

/// The documents a kit's gear keeps in the model, registered in its own
/// module so the core's model declares their types:
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::records::ModelKinds { gear: "studio-usage", kinds: MODEL_KINDS }
/// }
/// ```
pub struct ModelKinds {
    pub gear: &'static str,
    pub kinds: &'static [MetadataKind],
}

inventory::collect!(ModelKinds);

/// Every registered [`ModelKinds`].
pub fn model_kinds() -> impl Iterator<Item = &'static ModelKinds> {
    inventory::iter::<ModelKinds>.into_iter()
}

/// What the core answers [`client_for`] with, submitted once, by the core:
/// `inventory::submit! { KeptInModel { client_for } }`.
#[allow(clippy::type_complexity)] // the signature is the port: one place, read once
pub struct KeptInModel {
    pub client_for: fn(
        &toolkit::GearCtx,
        Arc<dyn AccountManagementClient>,
        &'static [MetadataKind],
    ) -> Arc<dyn AccountManagementClient>,
}

inventory::collect!(KeptInModel);

/// The account-management client a gear keeping `kinds` uses: `am`, with
/// those documents where the gear's `storage.metadata` setting says. In a
/// build that links no core, `am` unchanged.
pub fn client_for(
    ctx: &toolkit::GearCtx,
    am: Arc<dyn AccountManagementClient>,
    kinds: &'static [MetadataKind],
) -> Arc<dyn AccountManagementClient> {
    match inventory::iter::<KeptInModel>.into_iter().next() {
        Some(core) => (core.client_for)(ctx, am, kinds),
        None => am,
    }
}

/// Where the core notes which store a gear keeps a kind of its data in (the
/// data-places listing), submitted once, by the core:
/// `inventory::submit! { StoreNotes { note } }`.
pub struct StoreNotes {
    /// `(gear, kind, store)`: `gear` keeps its `kind` records in `store`.
    pub note: fn(&str, &str, &str),
}

inventory::collect!(StoreNotes);

/// Note with the core that `gear` keeps its `kind` records in `store`
/// (`model`, `tables`, ...), for the data-places listing: what
/// [`keeps_in_model`] does for a setting it reads itself, for a gear that
/// reads its own typed `storage` setting. Nothing in a build that links no
/// core.
pub fn note_store(gear: &str, kind: &str, store: &str) {
    for notes in inventory::iter::<StoreNotes> {
        (notes.note)(gear, kind, store);
    }
}

/// The name a storage setting is written with: `Model` -> `model`.
pub fn store_name(setting: impl std::fmt::Debug) -> String {
    format!("{setting:?}").to_lowercase()
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct AnyStorage {
    storage: serde_json::Map<String, Value>,
}

/// Whether `gear` keeps `kind` of its data in the domain model: its
/// `storage.<kind>` setting, `model` unless it names another store. Noted
/// with the core ([`StoreNotes`]), as the core's own gears' settings are.
pub fn keeps_in_model(ctx: &toolkit::GearCtx, gear: &str, kind: &str) -> bool {
    let store = ctx
        .config_or_default::<AnyStorage>()
        .ok()
        .and_then(|c| {
            c.storage
                .get(kind)
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "model".to_owned());
    for notes in inventory::iter::<StoreNotes> {
        (notes.note)(gear, kind, &store);
    }
    store == "model"
}

/* ── The start-up sweep into the model (ADR-0066 §8a) ── */

/// Something that keeps a tenant's records in the model, and can make one
/// tenant ready ahead of its first request.
/// The core's `model_sweep` asks each one registered with [`register`]
/// shortly after start, for every tenant, as the gear.
#[async_trait]
pub trait TenantMover: Send + Sync {
    /// For the log.
    fn name(&self) -> &str;
    /// Make `tenant` ready. `ctx` is the gear's own identity in the tenant's
    /// organization (the model's tenant).
    async fn prepare(&self, ctx: &SecurityContext, tenant: Uuid) -> anyhow::Result<()>;
    /// Runs before the others for each tenant: what puts objects where the
    /// others then look.
    fn early(&self) -> bool {
        false
    }
    /// Runs again every few minutes after the first sweep: what keeps up with
    /// tenants made since the start rather than moving records once.
    fn periodic(&self) -> bool {
        false
    }
}

fn movers_list() -> &'static std::sync::Mutex<Vec<Arc<dyn TenantMover>>> {
    static MOVERS: std::sync::OnceLock<std::sync::Mutex<Vec<Arc<dyn TenantMover>>>> =
        std::sync::OnceLock::new();
    MOVERS.get_or_init(Default::default)
}

/// Take part in the start-up sweep.
pub fn register(mover: Arc<dyn TenantMover>) {
    if let Ok(mut m) = movers_list().lock() {
        m.push(mover);
    }
}

/// Every registered mover, in the order they were registered.
pub fn movers() -> Vec<Arc<dyn TenantMover>> {
    movers_list().lock().map(|m| m.clone()).unwrap_or_default()
}
