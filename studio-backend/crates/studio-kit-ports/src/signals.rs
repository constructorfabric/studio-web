//! The work-signals port: where people work on a project, as a kit's gear
//! knows it.
//!
//! People is a core screen: it places the organization's members on its
//! projects from what the core knows (who is online, whose desktop is open)
//! and draws without any kit. What a project's repositories say of who works
//! there -- the open pull requests and who each waits on, what was checked
//! and said -- is a kit's: its gear registers [`WorkSignals`] here, and the
//! core's studio-user asks every registration whose kit applies to the
//! organization (`GET /studio-user/v1/me/work-signals`). A registration reads
//! through its own routes as the person ([`Api`]), so a person is shown
//! exactly what those routes show them.
//!
//! The records keep the shape People reads:
//!
//! - an open pull request: `id`, `repo`, `number`, `title`, `url`,
//!   `author`, `waiting` (`review`, `author`, `merge`, `draft`, `nobody`),
//!   `waiting_on`, `reviewers`, `created_at`, `updated_at`, `days_open`;
//!   each person as `{login, user_id, display_name, in_organization}`;
//! - an event: `id`, `kind` (`check`, `comment`), `event`, `subject`, `by`
//!   (a login), `recorded` (RFC 3339), `severity`.
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::signals::WorkSignals {
//!         id: "acme",
//!         kit: "acme",
//!         gear: "studio-acme",
//!         order: 10,
//!         read: acme_signals,
//!     }
//! }
//! ```

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::mcp::Api;

/// What one registration read of one project. A part it could not read is
/// an `Err` with why: what it holds is not known, never nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectSignals {
    /// The project's open pull requests.
    pub open_pull_requests: Result<Vec<Value>, String>,
    /// What happened in the project: checks and comments, newest first. As
    /// far back as People shows it (90 days) at least; a registration whose
    /// feed is paged may stop reading there.
    pub events: Result<Vec<Value>, String>,
}

impl ProjectSignals {
    /// Nothing, read.
    pub fn none() -> Self {
        Self {
            open_pull_requests: Ok(Vec::new()),
            events: Ok(Vec::new()),
        }
    }
}

pub type SignalsFuture = Pin<Box<dyn Future<Output = ProjectSignals> + Send>>;

/// A kit's signals of where people work on a project.
pub struct WorkSignals {
    /// Its id, as the answer names the registrations that were asked.
    pub id: &'static str,
    /// The kit it belongs to: it is asked only where that kit applies to the
    /// organization.
    pub kit: &'static str,
    /// The gear that reads it: a gear the deployment does not run is not
    /// asked.
    pub gear: &'static str,
    /// Where its records stand among the registrations', lowest first.
    pub order: u16,
    /// Its signals of one project (the id), read as the person.
    pub read: fn(Api, String) -> SignalsFuture,
}

inventory::collect!(WorkSignals);

/// Every registration, as submitted (the core orders and filters them).
pub fn registrations() -> impl Iterator<Item = &'static WorkSignals> {
    inventory::iter::<WorkSignals>.into_iter()
}

/// What a kit's gear counts of an organization's members' work over a
/// window: pull requests authored and reviews given, per git login, as its
/// own route answers it. The core's studio-user asks every registration
/// whose kit applies to the organization
/// (`POST /studio-user/v1/me/people-figures`), as the person, and People
/// shows them beside the signals.
pub struct PeopleFigures {
    /// Its id, as the answer names the registrations that were asked.
    pub id: &'static str,
    /// The kit it belongs to: asked only where that kit applies.
    pub kit: &'static str,
    /// The gear that reads it: a gear the deployment does not run is not
    /// asked.
    pub gear: &'static str,
    /// Where its figures stand among the registrations', lowest first.
    pub order: u16,
    /// Its figures for the query, read as the person: `{logins, authored,
    /// reviewed, truncated}`, `authored` and `reviewed` one row per login
    /// and repository; `null` when it has nothing to say here (its gear's
    /// upstream is not set up), which People shows as no figures, not as a
    /// failure.
    pub read: fn(Api, FiguresQuery) -> FiguresFuture,
}

/// Whose figures, over how long.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FiguresQuery {
    pub organization: String,
    /// The git logins asked about; a registration answers only those the
    /// organization's members confirmed.
    pub logins: Vec<String>,
    /// The window, in days back from now.
    pub days: u32,
}

pub type FiguresFuture = Pin<Box<dyn Future<Output = Result<Value, crate::mcp::ToolError>> + Send>>;

inventory::collect!(PeopleFigures);

/// Every [`PeopleFigures`] registration, as submitted.
pub fn figures() -> impl Iterator<Item = &'static PeopleFigures> {
    inventory::iter::<PeopleFigures>.into_iter()
}

/// The `items` of a list answer (`{items: [...]}`), none when it has none.
pub fn items_of(answer: Value) -> Vec<Value> {
    match answer {
        Value::Object(mut map) => match map.remove("items") {
            Some(Value::Array(items)) => items,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_answer_gives_its_items() {
        let answer = serde_json::json!({ "items": [{ "id": "a" }], "total": 1 });
        assert_eq!(items_of(answer), vec![serde_json::json!({ "id": "a" })]);
        assert!(items_of(serde_json::json!({ "total": 0 })).is_empty());
        assert!(items_of(serde_json::json!([1, 2])).is_empty());
    }

    #[test]
    fn nothing_read_is_nothing_known_to_be_missing() {
        let none = ProjectSignals::none();
        assert_eq!(none.open_pull_requests, Ok(Vec::new()));
        assert_eq!(none.events, Ok(Vec::new()));
    }
}
