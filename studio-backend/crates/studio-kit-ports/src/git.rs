//! The Git connections a kit reads and writes repositories through.
//!
//! The core keeps the connections, their secrets and the drivers that speak
//! each provider (`studio-connector`). It publishes [`GitConnections`] on the
//! ClientHub (`hub.get::<dyn GitConnections>()`), resolved per use rather than
//! at `init`, so a kit's gear does not depend on the order gears start in. A
//! kit asks for one connection, read with the caller's identity, and gets what
//! a clone, a push and a new repository need -- never the driver itself.

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The connections of every tenant, as a caller may use them.
#[async_trait]
pub trait GitConnections: Send + Sync + 'static {
    /// Connection `connection_id`, looked up from `tenant` and read with
    /// `ctx`: its provider's driver and its credential, or why it cannot be
    /// used (not there, not the caller's, its token unreadable).
    async fn open(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
        connection_id: Uuid,
    ) -> anyhow::Result<Box<dyn GitConnection>>;
}

/// One connection, opened: what a kit does with a Git host through it.
#[async_trait]
pub trait GitConnection: Send + Sync {
    /// Plain HTTPS clone URL (no credentials) of `repository` (`owner/name`,
    /// or a GitLab group path) on this connection's host.
    fn clone_url(&self, repository: &str) -> anyhow::Result<String>;

    /// The username and password a clone authenticates with. Fed to git
    /// through a credential helper, so the token never lands in the URL, the
    /// process arguments or a log line.
    fn clone_credentials(&self) -> (String, String);

    /// Make an empty repository `name` under `owner` (an organization when
    /// `owner_is_org`; the connection's own account when `owner` is `None`),
    /// for content that arrives as its first push. Answers the repository's
    /// full name.
    async fn create_empty_repository(
        &self,
        owner: Option<&str>,
        owner_is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<String>;
}
