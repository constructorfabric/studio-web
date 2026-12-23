//! Where forwarded Theia events go after the ingress authenticates them.
//!
//! The ingress is transport; the sink is policy. [`StudioEventsSink`] is the
//! default: it republishes onto the assembly's own `studio-events` channel, so
//! the portal sees Theia activity through the same stream as everything else.
//! `EventBrokerEventSink` (behind the `theia-event-broker` feature) plugs in
//! here without touching the ingress: it takes an `EventBrokerApi` from
//! ClientHub and republishes each event as a typed event, tenant-scoped by the
//! reverse-resolved identity.

use async_trait::async_trait;
use uuid::Uuid;

/// One event forwarded from a Theia container's `StudioRuntimeClient`.
///
/// `payload` is the callback argument verbatim (an operation event, an audit
/// entry, a repositories list, …); `kind` says which.
#[derive(Debug, Clone)]
pub struct TheiaForwardedEvent {
    /// Trusted tenant, recovered from the S2S control token — NOT from the
    /// request body. The forwarder envelope's `workspaceId` is advisory.
    pub tenant_id: Uuid,
    /// The core's proof of `tenant_id` (ADR-0079 Amendment 3), when the
    /// ingress has one: the session's own for a container, the member's for
    /// a desktop. A sink that acts in the tenant acts on it.
    pub within: Option<studio_kit_ports::reach::Reached>,
    /// Trusted workspace the session belongs to (from the control token).
    pub workspace_id: Uuid,
    /// The live session the token resolved to: a container session, or a
    /// desktop session's lease (ADR-0027 phase 4).
    pub session_id: Uuid,
    /// Which runtime `session_id` is: `container` or `desktop`.
    pub runtime: &'static str,
    /// The bridge protocol the event came in on (ADR-0080 §4): 1 for a
    /// Theia container or desktop on `X-CFS-Theia-Token` (republished as
    /// `theia.<kind>`, as always), 2 for an IDE on `X-CFS-Ide-Token`
    /// (republished as `ide.<kind>`).
    pub protocol: u8,
    /// The session's IDE runtime id, when the credential names one.
    pub ide: Option<&'static str>,
    /// Event kind: `operation` | `audit` | `repositories-changed` |
    /// `workspace-snapshot-changed` | `workspace-activity`.
    pub kind: String,
    /// Monotonic sequence for the ordered kinds (`operation`, `audit`).
    pub sequence: Option<i64>,
    /// The verbatim callback payload.
    pub payload: serde_json::Value,
}

/// Consumer of forwarded Theia events. Republish to `event-broker`, feed the
/// artifact graph, notify — one policy per implementation.
#[async_trait]
pub trait TheiaEventSink: Send + Sync {
    async fn accept(&self, event: TheiaForwardedEvent);
}

// The forwarded kinds [`StudioEventsSink`] republishes, as `theia.<kind>`
// from a v1 bridge and `ide.<kind>` from a v2 one: the catalogue's rows.
pub use crate::kinds::{REPUBLISHED_KINDS, REPUBLISHED_KINDS_V2};

/// The `studio-events` kind a forwarded event is republished as, or `None`
/// when its protocol does not carry that kind.
#[cfg_attr(feature = "theia-event-broker", allow(dead_code))]
fn republished_kind(protocol: u8, kind: &str) -> Option<String> {
    let (prefix, kinds) = if protocol >= 2 {
        ("ide.", REPUBLISHED_KINDS_V2)
    } else {
        ("theia.", REPUBLISHED_KINDS)
    };
    kinds.contains(&kind).then(|| format!("{prefix}{kind}"))
}

/// Default sink: republish onto the `studio-events` channel, so a forwarded
/// Theia event reaches the portal like any other studio event.
///
/// The bridge's vocabulary stops here. Downstream the event is just
/// `theia.<kind>` about a **workspace**, with everything Theia-specific —
/// session id, sequence, the raw callback argument — inside `payload`. That is
/// what keeps one producer's protocol out of the contract every consumer has
/// to live with.
///
/// The publisher is resolved lazily rather than at construction: gear init
/// order is not guaranteed, and with no channel available this degrades to the
/// structured trace it has always emitted.
// The broker sink replaces this one under `theia-event-broker`
// (`gear.rs` picks by feature), which leaves it unconstructed there.
#[cfg_attr(feature = "theia-event-broker", allow(dead_code))]
pub struct StudioEventsSink {
    hub: std::sync::Arc<toolkit::client_hub::ClientHub>,
}

#[cfg_attr(feature = "theia-event-broker", allow(dead_code))]
impl StudioEventsSink {
    pub fn new(hub: std::sync::Arc<toolkit::client_hub::ClientHub>) -> Self {
        Self { hub }
    }
}

#[async_trait]
impl TheiaEventSink for StudioEventsSink {
    async fn accept(&self, event: TheiaForwardedEvent) {
        tracing::info!(
            kind = %event.kind,
            tenant = %event.tenant_id,
            workspace = %event.workspace_id,
            session = %event.session_id,
            sequence = ?event.sequence,
            payload_bytes = event.payload.to_string().len(),
            "studio-theia: received forwarded Theia event"
        );
        let Some(kind) = republished_kind(event.protocol, &event.kind) else {
            tracing::warn!(
                kind = %event.kind,
                protocol = event.protocol,
                "studio-theia: not republished, the kind is not in docs/events-catalog.md"
            );
            return;
        };
        let Ok(events) = self
            .hub
            .get::<dyn studio_kit_ports::events::StudioEventPublisher>()
        else {
            return; // no channel in this assembly — the trace above is the record
        };
        events.publish(
            studio_kit_ports::events::StudioEvent::new(
                event.tenant_id,
                kind,
                "workspace",
                event.workspace_id.to_string(),
                "studio-theia",
            )
            .with_payload({
                let mut payload = serde_json::json!({
                    "workspace_id": event.workspace_id,
                    "session_id": event.session_id,
                    "runtime": event.runtime,
                    "sequence": event.sequence,
                    "event": event.payload,
                });
                // v2 names the IDE beside the event; a v1 event stays as it
                // always was.
                if event.protocol >= 2 {
                    payload["ide"] = serde_json::json!(event.ide);
                }
                payload
            }),
        );
    }
}

/// Real sink: republish forwarded Theia events onto the `event-broker` gear.
///
/// Gated behind `theia-event-broker`. NOTE: this compiles the SDK wiring, but a
/// publish only succeeds once (a) the broker is linked with a storage backend
/// and (b) the topic + event-type schema below are registered in the broker's
/// types-registry. The GTS ids are PLACEHOLDERS — confirm the final names with
/// the platform team before registering.
#[cfg(feature = "theia-event-broker")]
mod broker {
    use std::collections::HashMap;
    use std::sync::Arc;

    use async_trait::async_trait;
    use event_broker_sdk::{
        Ack, DirectProducer, EventBrokerApi, EventBrokerError, EventV1, GtsTypeId,
    };
    use studio_kit_ports::reach::Reached;
    use tokio::sync::RwLock;
    use toolkit::client_hub::ClientHub;
    use uuid::Uuid;

    use super::{TheiaEventSink, TheiaForwardedEvent};

    // GTS identifiers — PLACEHOLDERS pending registration in the broker.
    const EB_TOPIC: &str = "gts.cf.core.events.topic.v1~studio.theia.forwarded.v1";
    const EB_TYPE_ID: &str = "gts.cf.core.events.event_type.v1~studio.theia.forwarded.v1";
    const EB_SUBJECT_TYPE: &str = "gts.cf.core.events.subject.v1~studio.workspace.v1";
    const SOURCE: &str = "studio-theia";
    const CLIENT_AGENT: &str = concat!("studio-theia/", env!("CARGO_PKG_VERSION"));
    // The gear the producer acts as, in each tenant: its own identity, which
    // the core makes (`reach::as_gear`), not any one session's.
    const GEAR: &str = "studio-theia";

    /// The proof an event is published on: the core's proof of the event's
    /// own tenant, and none for an event without one or with another's.
    pub(super) fn proof_of(event: &TheiaForwardedEvent) -> Option<&Reached> {
        event
            .within
            .as_ref()
            .filter(|w| w.tenant() == event.tenant_id)
    }

    /// The event the bridge republishes, of the type registered as
    /// `EB_TYPE_ID` (event-broker-sdk 0.7: an untyped `EventV1` whose type
    /// names its topic, `EB_TOPIC`, and keys partitions on the subject): the
    /// verbatim Theia callback (`event`) plus the trusted coordinates the
    /// ingress reverse-resolved. Its subject is the workspace, which keeps a
    /// workspace's events in order; its tenant the one the core proved.
    pub(super) fn forwarded_event(event: TheiaForwardedEvent) -> Result<EventV1, EventBrokerError> {
        EventV1::builder_for(
            GtsTypeId::new(EB_TYPE_ID),
            serde_json::json!({
                "tenant_id": event.tenant_id,
                "workspace_id": event.workspace_id,
                "session_id": event.session_id,
                "kind": event.kind,
                "sequence": event.sequence,
                "event": event.payload,
            }),
        )
        .subject_tenant(event.tenant_id)
        .source(SOURCE)
        .subject(event.workspace_id.to_string())
        .subject_type_of(GtsTypeId::new(EB_SUBJECT_TYPE))
        .build()
    }

    /// Republishes forwarded Theia events onto `event-broker`, tenant-scoped by
    /// the reverse-resolved identity. Producers are built lazily and cached
    /// per tenant: building one prepares the topic and the event type and
    /// registers the producer with the broker, so it must not run per event.
    pub struct EventBrokerEventSink {
        hub: Arc<ClientHub>,
        producers: RwLock<HashMap<Uuid, Arc<DirectProducer>>>,
    }

    impl EventBrokerEventSink {
        pub fn new(hub: Arc<ClientHub>) -> Self {
            Self {
                hub,
                producers: RwLock::new(HashMap::new()),
            }
        }

        /// Get-or-build the cached producer for one tenant. `None` when the
        /// broker client is not yet in ClientHub or building fails (both
        /// logged); the event is then dropped best-effort.
        async fn producer_for(&self, within: &Reached) -> Option<Arc<DirectProducer>> {
            let tenant_id = within.tenant();
            if let Some(existing) = self.producers.read().await.get(&tenant_id) {
                return Some(existing.clone());
            }
            let broker = self.hub.try_get::<dyn EventBrokerApi>()?;
            // The tenant the core proved for the session is the authority;
            // the subject is this gear, made by the core in it. Broker
            // authorization of this identity for the topic is an
            // integration-time concern.
            let ctx = match studio_kit_ports::reach::as_gear(&self.hub, within, GEAR, tenant_id)
                .await
            {
                Ok(ctx) => ctx,
                Err(error) => {
                    tracing::warn!(%error, tenant = %tenant_id, "studio-theia: no producer identity in this tenant");
                    return None;
                }
            };
            let built = DirectProducer::builder()
                .broker(broker)
                .security_context(ctx)
                .source(SOURCE)
                .client_agent(CLIENT_AGENT)
                .topics([EB_TOPIC])
                .event_type_patterns([EB_TYPE_ID])
                .build()
                .await;
            let producer = match built {
                Ok(producer) => Arc::new(producer),
                Err(error) => {
                    tracing::warn!(
                        %error,
                        tenant = %tenant_id,
                        "studio-theia: event-broker producer build failed"
                    );
                    return None;
                }
            };
            self.producers
                .write()
                .await
                .insert(tenant_id, producer.clone());
            Some(producer)
        }
    }

    #[async_trait]
    impl TheiaEventSink for EventBrokerEventSink {
        async fn accept(&self, event: TheiaForwardedEvent) {
            // Only on the core's proof of the event's tenant.
            let Some(within) = proof_of(&event).cloned() else {
                tracing::warn!(tenant = %event.tenant_id, "studio-theia: an event with no proof of its tenant is not published");
                return;
            };
            let Some(producer) = self.producer_for(&within).await else {
                return; // broker unavailable / build failed — already logged
            };
            let typed = match forwarded_event(event) {
                Ok(typed) => typed,
                Err(error) => {
                    tracing::warn!(%error, "studio-theia: the event is not one the broker takes");
                    return;
                }
            };
            match producer.publish(typed, Ack::Accepted).await {
                Ok(outcome) => {
                    tracing::debug!(?outcome, "studio-theia: event published to broker")
                }
                Err(error) => {
                    tracing::warn!(%error, "studio-theia: event-broker publish failed")
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use studio_kit_ports::reach::{Reached, Voucher};
        use toolkit_security::SecurityContext;
        use uuid::Uuid;

        use super::super::TheiaForwardedEvent;
        use super::{EB_SUBJECT_TYPE, EB_TYPE_ID, SOURCE, forwarded_event, proof_of};

        const TENANT: Uuid = Uuid::from_u128(0x7e);
        const WORKSPACE: Uuid = Uuid::from_u128(0x3a);

        /// This test binary's voucher: what the core holds in Studio.
        fn voucher() -> &'static Voucher {
            static V: std::sync::OnceLock<&'static Voucher> = std::sync::OnceLock::new();
            V.get_or_init(|| Voucher::take().expect("nothing else in this binary takes it"))
        }

        fn proof(tenant: Uuid) -> Reached {
            let session = SecurityContext::builder()
                .subject_id(Uuid::from_u128(0x5e55))
                .subject_type("service")
                .subject_tenant_id(tenant)
                .build()
                .expect("context");
            Reached::vouch(voucher(), &session, tenant).expect("proof")
        }

        fn event(within: Option<Reached>) -> TheiaForwardedEvent {
            TheiaForwardedEvent {
                tenant_id: TENANT,
                within,
                workspace_id: WORKSPACE,
                session_id: Uuid::from_u128(0x5e),
                runtime: "container",
                protocol: 1,
                ide: None,
                kind: "operation".to_owned(),
                sequence: Some(7),
                payload: serde_json::json!({ "operationId": "op-1" }),
            }
        }

        /// An event is published only on the core's proof of its own
        /// tenant: none without a proof, none on another tenant's.
        #[test]
        fn an_event_is_published_only_on_a_proof_of_its_tenant() {
            assert!(proof_of(&event(None)).is_none());
            assert!(proof_of(&event(Some(proof(Uuid::from_u128(0xbad))))).is_none());
            let proven = event(Some(proof(TENANT)));
            assert_eq!(proof_of(&proven).map(Reached::tenant), Some(TENANT));
        }

        /// What goes onto the broker: the placeholder type, the proven
        /// tenant, the workspace as the subject, the callback as the data.
        #[test]
        fn the_republished_event_is_the_workspaces_in_its_tenant() {
            let typed = forwarded_event(event(Some(proof(TENANT)))).expect("a valid event");
            assert_eq!(*typed.event_type(), EB_TYPE_ID);
            assert_eq!(typed.subject_tenant(), TENANT);
            assert_eq!(typed.subject(), WORKSPACE.to_string());
            assert_eq!(*typed.subject_type(), EB_SUBJECT_TYPE);
            assert_eq!(typed.source(), Some(SOURCE));
            let data = typed.data().expect("data");
            assert_eq!(data["kind"], "operation");
            assert_eq!(data["sequence"], 7);
            assert_eq!(data["event"]["operationId"], "op-1");
        }
    }
}

#[cfg(feature = "theia-event-broker")]
pub use broker::EventBrokerEventSink;

#[cfg(test)]
mod tests {
    use super::{REPUBLISHED_KINDS_V2, republished_kind};

    /// The `ide.*` kinds are the bridge protocol's. That they are the events
    /// catalogue's too is the core's test (`api_contract::events`), which
    /// reads the catalogue.
    #[test]
    fn the_v2_kinds_are_the_protocols() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../ide-bridge/protocol.json");
        let protocol: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let kinds: Vec<&str> = protocol["events"]["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k.as_str().unwrap())
            .collect();
        assert_eq!(kinds, REPUBLISHED_KINDS_V2);
    }

    /// A Theia container is republished as it always was; an IDE on v2 as
    /// `ide.*`, and only v2 carries `open-artifact`.
    #[test]
    fn the_protocol_picks_the_prefix() {
        assert_eq!(
            republished_kind(1, "operation").as_deref(),
            Some("theia.operation")
        );
        assert_eq!(
            republished_kind(2, "operation").as_deref(),
            Some("ide.operation")
        );
        assert_eq!(
            republished_kind(2, "open-artifact").as_deref(),
            Some("ide.open-artifact")
        );
        assert_eq!(republished_kind(1, "open-artifact"), None);
        assert_eq!(republished_kind(2, "made-up"), None);
    }
}
