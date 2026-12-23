//! Where the shares are kept: one row per organization of
//! [`SHARES_METADATA_TYPE`], and the frozen artifacts in one row of
//! [`ARTIFACTS_METADATA_TYPE`] on the vendor's organization, both read and
//! written as this gear through the kits' records port
//! (`studio_kit_ports::records`), after the service decided the caller may,
//! each on the core's proof of the side that acts (`within`, ADR-0079
//! Amendment 3): the core keeps a row only in a tenant that proof sees.
//!
//! A write is read-change-write against the row's version: a write that
//! raced another is read again and redone, a few times.

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use studio_kit_ports::reach::Reached;
use studio_kit_ports::records::{KitRecords, RecordConflict};

use super::share::{ARTIFACTS_METADATA_TYPE, Ledger, PartKind, SHARES_METADATA_TYPE};

/// The gear the rows are held by.
pub const GEAR: &str = "studio-vendor-code";

/// How many times a write that raced another is redone.
const ATTEMPTS: usize = 5;

/// A frozen artifact this large is not kept: the copy fails, saying so.
pub const MAX_ARTIFACT_BYTES: usize = 4 * 1024 * 1024;

/// `org`'s ledger, read on `within`'s proof; empty when it was never
/// written.
pub async fn ledger(
    records: &dyn KitRecords,
    within: &Reached,
    org: Uuid,
) -> anyhow::Result<Ledger> {
    Ok(
        match records
            .load(GEAR, within, org, SHARES_METADATA_TYPE)
            .await?
        {
            Some(row) => serde_json::from_value(row.value)
                .map_err(|e| anyhow::anyhow!("the organization's shares are unreadable: {e}"))?,
            None => Ledger::default(),
        },
    )
}

/// Change `org`'s ledger with `change`, on `within`'s proof, which answers
/// what the caller is told, or an error that leaves the row as it was.
/// Redone on a race.
pub async fn update<T, E>(
    records: &dyn KitRecords,
    within: &Reached,
    org: Uuid,
    mut change: impl FnMut(&mut Ledger) -> Result<T, E>,
) -> Result<T, Failed<E>> {
    for _ in 0..ATTEMPTS {
        let row = records
            .load(GEAR, within, org, SHARES_METADATA_TYPE)
            .await
            .map_err(Failed::Store)?;
        let (mut ledger, version) = match row {
            Some(row) => (
                serde_json::from_value::<Ledger>(row.value).map_err(|e| {
                    Failed::Store(anyhow::anyhow!(
                        "the organization's shares are unreadable: {e}"
                    ))
                })?,
                Some(row.version),
            ),
            None => (Ledger::default(), None),
        };
        let answer = change(&mut ledger).map_err(Failed::Refused)?;
        let value = serde_json::to_value(&ledger).map_err(|e| Failed::Store(e.into()))?;
        match records
            .save(GEAR, within, org, SHARES_METADATA_TYPE, value, version)
            .await
        {
            Ok(()) => return Ok(answer),
            Err(e) if e.downcast_ref::<RecordConflict>().is_some() => continue,
            Err(e) => return Err(Failed::Store(e)),
        }
    }
    Err(Failed::Store(anyhow::anyhow!(
        "the organization's shares changed under every attempt to write them; try again"
    )))
}

/// Why an [`update`] did not write.
#[derive(Debug)]
pub enum Failed<E> {
    /// The change refused.
    Refused(E),
    /// The row could not be read or written.
    Store(anyhow::Error),
}

/// The SHA-256 of `content` as it is kept (compact JSON), in hex.
pub fn content_hash(content: &Value) -> String {
    let bytes = serde_json::to_vec(content).unwrap_or_default();
    let mut h = Sha256::new();
    h.update(&bytes);
    h.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}

/// Keep a frozen artifact under the vendor's organization, once per content:
/// answers its id (`sha256:<hash>`) and hash. Content kept already is not
/// written again. On the proof of the vendor's side (`within`).
pub async fn keep_artifact(
    records: &dyn KitRecords,
    within: &Reached,
    vendor: Uuid,
    kind: PartKind,
    content: &Value,
) -> anyhow::Result<(String, String)> {
    let size = serde_json::to_vec(content)?.len();
    if size > MAX_ARTIFACT_BYTES {
        anyhow::bail!(
            "the {} copy is {size} bytes, more than the {MAX_ARTIFACT_BYTES} a version keeps",
            kind.as_str()
        );
    }
    let hash = content_hash(content);
    let id = format!("sha256:{hash}");
    for _ in 0..ATTEMPTS {
        let row = records
            .load(GEAR, within, vendor, ARTIFACTS_METADATA_TYPE)
            .await?;
        let (mut value, version) = match row {
            Some(row) => (row.value, Some(row.version)),
            None => (json!({ "blobs": {} }), None),
        };
        let blobs = value
            .as_object_mut()
            .and_then(|o| {
                o.entry("blobs")
                    .or_insert_with(|| Value::Object(Map::new()))
                    .as_object_mut()
            })
            .ok_or_else(|| anyhow::anyhow!("the organization's frozen copies are unreadable"))?;
        if blobs.contains_key(&id) {
            return Ok((id, hash));
        }
        blobs.insert(
            id.clone(),
            json!({ "kind": kind.as_str(), "bytes": size, "content": content }),
        );
        match records
            .save(
                GEAR,
                within,
                vendor,
                ARTIFACTS_METADATA_TYPE,
                value,
                version,
            )
            .await
        {
            Ok(()) => return Ok((id, hash)),
            Err(e) if e.downcast_ref::<RecordConflict>().is_some() => continue,
            Err(e) => return Err(e),
        }
    }
    anyhow::bail!("the organization's frozen copies changed under every attempt to write them")
}

#[cfg(test)]
pub mod memory {
    //! The records port in memory, for the tests: versions and races as the
    //! real one answers them.

    use std::collections::HashMap;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use serde_json::Value;
    use uuid::Uuid;

    use studio_kit_ports::reach::Reached;
    use studio_kit_ports::records::{KeptRecord, KitRecords, RecordConflict};

    #[derive(Default)]
    pub struct Records {
        rows: Mutex<HashMap<(Uuid, String), KeptRecord>>,
        /// Saves answered with a conflict before one goes through.
        pub races: Mutex<usize>,
    }

    impl Records {
        pub fn row(&self, tenant: Uuid, type_id: &str) -> Option<Value> {
            self.rows
                .lock()
                .unwrap()
                .get(&(tenant, type_id.to_owned()))
                .map(|r| r.value.clone())
        }
    }

    #[async_trait]
    impl KitRecords for Records {
        async fn load(
            &self,
            _gear: &str,
            _within: &Reached,
            tenant: Uuid,
            type_id: &str,
        ) -> anyhow::Result<Option<KeptRecord>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&(tenant, type_id.to_owned()))
                .cloned())
        }

        async fn save(
            &self,
            _gear: &str,
            _within: &Reached,
            tenant: Uuid,
            type_id: &str,
            value: Value,
            expected_version: Option<i64>,
        ) -> anyhow::Result<()> {
            {
                let mut races = self.races.lock().unwrap();
                if *races > 0 {
                    *races -= 1;
                    return Err(RecordConflict.into());
                }
            }
            let mut rows = self.rows.lock().unwrap();
            let key = (tenant, type_id.to_owned());
            let now = rows.get(&key).map(|r| r.version);
            if now != expected_version {
                return Err(RecordConflict.into());
            }
            rows.insert(
                key,
                KeptRecord {
                    value,
                    version: now.unwrap_or(0) + 1,
                },
            );
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A proof of `tenant`, made with this test binary's voucher.
    fn within(tenant: Uuid) -> Reached {
        let ctx = toolkit_security::SecurityContext::builder()
            .subject_id(Uuid::from_u128(0x5ee))
            .subject_tenant_id(tenant)
            .build()
            .unwrap();
        Reached::vouch(crate::test_voucher(), &ctx, tenant).unwrap()
    }

    #[tokio::test]
    async fn a_write_that_raced_is_redone() {
        let records = memory::Records::default();
        *records.races.lock().unwrap() = 2;
        let org = Uuid::from_u128(1);
        let n: Result<usize, Failed<()>> = update(&records, &within(org), org, |l| {
            l.received.push(crate::share::ReceivedShare {
                share_id: Uuid::from_u128(2),
                vendor_organization_id: Uuid::from_u128(3),
                at: "now".to_owned(),
            });
            Ok(l.received.len())
        })
        .await;
        assert_eq!(n.unwrap(), 1, "each attempt starts from the row as read");
        assert_eq!(
            ledger(&records, &within(org), org)
                .await
                .unwrap()
                .received
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn an_artifact_is_kept_once_per_content() {
        let records = memory::Records::default();
        let vendor = Uuid::from_u128(1);
        let content = json!({ "files": [{ "path": "docs/a.md", "text": "A" }] });
        let (id, hash) = keep_artifact(
            &records,
            &within(vendor),
            vendor,
            PartKind::Specifications,
            &content,
        )
        .await
        .unwrap();
        assert_eq!(id, format!("sha256:{hash}"));
        assert_eq!(hash.len(), 64);
        let again = keep_artifact(
            &records,
            &within(vendor),
            vendor,
            PartKind::Specifications,
            &content,
        )
        .await
        .unwrap();
        assert_eq!(again.0, id);
        let row = records.row(vendor, ARTIFACTS_METADATA_TYPE).unwrap();
        assert_eq!(row["blobs"].as_object().unwrap().len(), 1);
        assert_eq!(row["blobs"][&id]["content"], content);
    }
}
