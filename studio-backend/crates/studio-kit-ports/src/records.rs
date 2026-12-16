//! Documents a kit's gear keeps on a tenant, written and read as the gear
//! itself -- never as a caller -- after the gear's own rules decided the
//! caller may (a vendor's project shares, ADR-0086).
//!
//! The core fills [`KitRecords`] over account-management's tenant metadata:
//! one document per tenant and type, versioned, so a write names the version
//! it read and a write that raced another is refused with
//! [`RecordConflict`]. The type must be one the gear holds
//! ([`crate::access::GearHeldMetadata`]): the core refuses any other, and the
//! PDP refuses anybody's own write of it. Each type is also registered with
//! the types registry (the deployment's configuration), as every metadata
//! type is.

use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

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
#[async_trait]
pub trait KitRecords: Send + Sync + 'static {
    /// Gear `gear`'s document of `type_id` on `tenant`; `None` when it was
    /// never written.
    async fn load(
        &self,
        gear: &str,
        tenant: Uuid,
        type_id: &str,
    ) -> anyhow::Result<Option<KeptRecord>>;

    /// Write it. `expected_version` is the version read (`None`: it did not
    /// exist); a document changed since answers [`RecordConflict`] (in the
    /// error's chain: `err.downcast_ref::<RecordConflict>()`).
    async fn save(
        &self,
        gear: &str,
        tenant: Uuid,
        type_id: &str,
        value: Value,
        expected_version: Option<i64>,
    ) -> anyhow::Result<()>;
}
