//! The Inbox port's tool half (ADR-0079 §4): a kind of item of the MCP
//! `inbox` tool a kit's gear lists (`deploy`, `review`, `pull`), with the
//! tool to call to act on it. The core's studio-user collects them
//! (`user_profile::port::tool_sources`, which keeps only the kinds of a gear
//! that runs) and re-exports each item here.
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::inbox::InboxToolSource {
//!         kind: "deploy",
//!         gear: "studio-environments",
//!         order: 10,
//!         read: deploys,
//!     }
//! }
//! ```

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;
use time::OffsetDateTime;

use crate::mcp::{Api, ToolError};

/// Who asks the MCP `inbox` tool, and where.
#[derive(Clone)]
pub struct InboxScope {
    pub organization_id: String,
    /// The organization's workspaces.
    pub workspaces: Vec<String>,
    /// The ids the person is known by: their sign-in subject, their Studio
    /// profile.
    pub me: Vec<String>,
    pub now: OffsetDateTime,
}

pub type ToolItemsFuture = Pin<Box<dyn Future<Output = Result<Vec<Value>, ToolError>> + Send>>;

/// One kind of item of the MCP `inbox` tool: each item says how to act on it
/// (`act`).
pub struct InboxToolSource {
    /// Each item's `source`: `deploy`, `review`, `pull`.
    pub kind: &'static str,
    /// The gear that registered it: a switched-off kit's gear lists nothing.
    pub gear: &'static str,
    /// Where its items are listed when nothing else orders them, lowest first.
    pub order: u16,
    pub read: fn(Api, InboxScope) -> ToolItemsFuture,
}

inventory::collect!(InboxToolSource);

/// Every registered kind, as submitted (the core orders and filters them).
pub fn tool_sources() -> impl Iterator<Item = &'static InboxToolSource> {
    inventory::iter::<InboxToolSource>.into_iter()
}

/// `GET path` with `query` as the person; a route this deployment does not
/// have (404) is a source with nothing to say.
pub async fn list_or_none(
    api: &Api,
    path: &str,
    query: &[(String, String)],
) -> Result<Value, ToolError> {
    let answer = api.get_answer(path, query).await?;
    match answer.status {
        404 => Ok(serde_json::json!({ "items": [] })),
        _ if answer.ok() => Ok(answer.body),
        _ => Err(answer.refusal()),
    }
}

/// A field's text, `""` when it has none.
pub fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
