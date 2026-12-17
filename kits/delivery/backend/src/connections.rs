//! The connections this gear reads and checks: the core's catalogue, as the
//! ClientHub publishes it (`studio_kit_ports::connectors::ConnectionCatalog`,
//! studio-connector's). In a deployment without it, a catalogue that finds
//! nothing and opens nothing, so every check refuses in words instead of
//! the gear failing to start.

use std::sync::Arc;

use studio_kit_ports::connectors::{ConnectionAuth, ConnectionCatalog, ConnectionInfo};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The catalogue on `hub`, or [`NoConnections`].
pub fn catalog(hub: &ClientHub) -> Arc<dyn ConnectionCatalog> {
    hub.get::<dyn ConnectionCatalog>()
        .unwrap_or_else(|_| Arc::new(NoConnections))
}

/// What answers when the deployment has no connections.
pub struct NoConnections;

const UNAVAILABLE: &str = "connections are not available in this deployment";

#[async_trait::async_trait]
impl ConnectionCatalog for NoConnections {
    async fn find(&self, _: &SecurityContext, _: Uuid, _: Uuid) -> Option<ConnectionInfo> {
        None
    }

    async fn own(&self, _: &SecurityContext, _: &[Uuid], _: &str) -> Option<ConnectionInfo> {
        None
    }

    async fn check_owned(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
        _: Option<Uuid>,
    ) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }

    async fn open(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> anyhow::Result<(ConnectionInfo, ConnectionAuth)> {
        Err(anyhow::anyhow!(UNAVAILABLE))
    }
}
