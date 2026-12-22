//! The search port: what a kit's gear finds for a person's words.
//!
//! Search is the core's: one box over the organization in scope, which finds
//! its workspaces and projects by name without any kit. What the projects'
//! sources hold (files, issues, pull requests, ...) is a kit's to search: its
//! gear registers a [`SearchProvider`] here, and the core's studio-user asks
//! every provider whose kit applies to the organization and answers their
//! hits together (`GET /studio-user/v1/me/search`). A provider reads through
//! its own routes as the person ([`Api`]), so a person finds exactly what
//! those routes show them.
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::search::SearchProvider {
//!         id: "acme",
//!         kit: "acme",
//!         gear: "studio-acme",
//!         order: 10,
//!         search: acme_search,
//!     }
//! }
//! ```

use std::future::Future;
use std::pin::Pin;

use crate::mcp::{Api, ToolError};

/// The shortest text a provider is asked about: one letter matches
/// everything.
pub const MIN_TEXT_CHARS: usize = 2;

/// What a person typed, and how many hits a provider answers at most.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    pub limit: u32,
}

/// One thing a provider found, and where it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    /// Its id with its provider, unique among that provider's hits.
    pub id: String,
    /// What it is, in the port's words: `repository`, `file`, `issue`,
    /// `pull_request`, `commit`, `comment`, `person`; a screen reads any
    /// other word as something found.
    pub kind: String,
    /// What a person reads first: a file's name, `#12 Fix the build`.
    pub title: String,
    /// What tells two hits apart: a file's path, the repository an issue is
    /// in. Empty when nothing more is needed.
    pub detail: String,
    /// Where it came from (the host's page), when it has one.
    pub url: Option<String>,
    /// The project whose source holds it.
    pub project_id: Option<String>,
    /// That project's workspace.
    pub workspace_id: Option<String>,
    /// A file's path in its repository: a hit with one opens in the
    /// project's IDE.
    pub path: Option<String>,
}

pub type HitsFuture = Pin<Box<dyn Future<Output = Result<Vec<SearchHit>, ToolError>> + Send>>;

/// A kit's search of what its gear holds.
pub struct SearchProvider {
    /// Its id, as the answer names the providers that were asked.
    pub id: &'static str,
    /// The kit it belongs to: it is asked only where that kit applies to the
    /// organization.
    pub kit: &'static str,
    /// The gear that answers it: a gear the deployment does not run is not
    /// asked.
    pub gear: &'static str,
    /// Where its hits stand among the providers', lowest first.
    pub order: u16,
    /// Its hits for the query, most relevant first, read as the person.
    pub search: fn(Api, SearchQuery) -> HitsFuture,
}

inventory::collect!(SearchProvider);

/// Every registered provider, as submitted (the core orders and filters
/// them).
pub fn providers() -> impl Iterator<Item = &'static SearchProvider> {
    inventory::iter::<SearchProvider>.into_iter()
}

/// Whether `text` is long enough to ask a provider about.
pub fn worth_asking(text: &str) -> bool {
    text.trim().chars().count() >= MIN_TEXT_CHARS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_letter_asks_nobody() {
        assert!(!worth_asking(""));
        assert!(!worth_asking("  a "));
        assert!(worth_asking("ab"));
        // Letters, not bytes.
        assert!(!worth_asking("ж"));
        assert!(worth_asking("жу"));
    }
}
