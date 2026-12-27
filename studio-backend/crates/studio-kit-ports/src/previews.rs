//! The screen-previews port: the pictures a build took of a micro-frontend's
//! screens, as a kit's gear keeps them.
//!
//! The kit library is the core's screen: it shows a kit's page from the
//! kit's manifest. Pictures of a kit's screens are a kit's: its gear
//! registers [`ScreenPreviews`] here, and the core's studio-user asks every
//! registration whose kit applies to the organization
//! (`GET /studio-user/v1/me/screen-previews`), as the person through the
//! registration's own routes ([`Api`]). With none, the library shows no
//! pictures.
//!
//! A picture keeps the shape the library reads: `component`, `screen`,
//! `route`, `kit`, `theme`, `image` (a data URL), `width`, `height`,
//! `taken_at`, and what else the registration's route answers.
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::previews::ScreenPreviews {
//!         id: "acme",
//!         kit: "acme",
//!         gear: "studio-acme",
//!         order: 10,
//!         read: acme_previews,
//!     }
//! }
//! ```

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::mcp::{Api, ToolError};

/// Whose pictures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewsQuery {
    /// The micro-frontend's component name (its package).
    pub component: String,
    /// The organization asked for; `None`: the platform's, as the caller's
    /// home tenant sees them.
    pub organization: Option<String>,
}

pub type PreviewsFuture = Pin<Box<dyn Future<Output = Result<Vec<Value>, ToolError>> + Send>>;

/// A kit's pictures of micro-frontend screens.
pub struct ScreenPreviews {
    /// Its id, as the answer names the registrations that were asked.
    pub id: &'static str,
    /// The kit it belongs to: asked only where that kit applies.
    pub kit: &'static str,
    /// The gear that keeps them: a gear the deployment does not run is not
    /// asked.
    pub gear: &'static str,
    /// Where its pictures stand among the registrations', lowest first.
    pub order: u16,
    /// Its pictures of one component, read as the person.
    pub read: fn(Api, PreviewsQuery) -> PreviewsFuture,
}

inventory::collect!(ScreenPreviews);

/// Every registration, as submitted (the core orders and filters them).
pub fn registrations() -> impl Iterator<Item = &'static ScreenPreviews> {
    inventory::iter::<ScreenPreviews>.into_iter()
}
