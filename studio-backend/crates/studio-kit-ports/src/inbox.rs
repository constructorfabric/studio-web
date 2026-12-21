//! The Inbox port (ADR-0079 §4): a kind of item of the MCP `inbox` tool a
//! kit's gear lists (`deploy`, `review`, `pull`), with the tool to call to
//! act on it, and a source of `GET /studio-user/v1/me/inbox` a kit's gear
//! reads itself, per workspace, as the person ([`InboxSource`], the Project
//! Git kit's `pull-requests`). The core's studio-user collects them
//! (`user_profile::port::tool_sources` and `sources`, which keep only the
//! kinds of a gear that runs) and re-exports each item here.
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::inbox::InboxToolSource {
//!         kind: "deploy",
//!         gear: "studio-environments",
//!         order: 10,
//!         describes: "deploys awaiting approval",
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
    /// What its items are, as the `inbox` tool's description lists the
    /// kinds: `deploys awaiting approval`.
    pub describes: &'static str,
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

/* ── A source of the Inbox a kit's gear reads itself ── */

/// The kit an item comes from (ADR-0068 §6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemKit {
    pub slug: String,
    pub name: String,
    pub version: String,
}

/// One item waiting on the person.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// What its mark is kept under: `review:<id>`, or `pr:<id>@<updated_at>`
    /// (a pull request marked done comes back when somebody moves it), or
    /// `kit:<slug>/<source>:<object id>@<fingerprint>` for a kit's item (it
    /// comes back when its object changes).
    pub key: String,
    /// The source it came from: a registered [`InboxSource`]'s id
    /// (`review-requests`, `pull-requests`), or a
    /// kit's, `kit:<slug>/<source id>`.
    pub source: String,
    /// The kit the source is from; `None` for the shell's own sources.
    pub kit: Option<ItemKit>,
    pub workspace_id: String,
    pub workspace_name: String,
    pub title: String,
    pub url: Option<String>,
    /// When it is due, RFC 3339.
    pub due_at: Option<String>,
    pub overdue: bool,
    /// The source's own record, as its route answers it.
    pub record: Value,
    /// Which screen and tool answer it, as its kit's source declares
    /// (`{route?, mcp_tool?}`); `None` for the shell's own sources and a
    /// source that names none.
    pub destination: Option<Value>,
}

/// What a source read in one workspace.
pub struct WorkspaceRows {
    /// Its records, as its route answers them.
    pub rows: Vec<Value>,
    /// Why it could not be read (all or part of it), for the Inbox to name.
    pub failed: Option<String>,
    /// Whether every account in its records was matched to the
    /// organization's members: when not, "nothing waits on you" may mean
    /// "your account is not known".
    pub members_known: bool,
}

impl WorkspaceRows {
    /// Nothing, read or not.
    pub fn none() -> Self {
        Self {
            rows: Vec::new(),
            failed: None,
            members_known: true,
        }
    }
}

pub type RowsFuture = Pin<Box<dyn Future<Output = WorkspaceRows> + Send>>;

/// A source of a person's Inbox that its kit's gear reads per workspace.
pub struct InboxSource {
    /// Its id, as its items' `source` and its kit's `studio` source name it.
    pub id: &'static str,
    /// The gear that reads it, for readers of the registry.
    pub gear: &'static str,
    /// What its items are, as the Inbox's MCP tool describes the sources:
    /// `review requests waiting for your verdict`.
    pub describes: &'static str,
    /// The subject type whose published events move what it says waits on
    /// a person (`studio_events`): the Inbox reads again after one instead
    /// of waiting out the time its facts are kept. `None`: it waits.
    pub moves_on: Option<&'static str>,
    /// Where its items stand among the sources' (every workspace's of one
    /// source before the next source's), lowest first.
    pub order: u16,
    /// Whether, at an equal due date, its items come before every other
    /// source's (a review asked of the person before a pull request).
    pub first_at_equal_due: bool,
    /// Its records in one workspace (the id), read as the person.
    pub read: fn(Api, String) -> RowsFuture,
    /// The records as items of the workspace `(id, name)`, in the order the
    /// person answers them.
    pub items: fn(&str, &str, Vec<Value>) -> Vec<Item>,
}

inventory::collect!(InboxSource);

/// Every registered source, as submitted (the core orders and filters them).
pub fn sources() -> impl Iterator<Item = &'static InboxSource> {
    inventory::iter::<InboxSource>.into_iter()
}
