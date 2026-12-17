//! A Git space: an organization's own place in the installation Git, asked
//! for by its owner and made once a platform administrator approves
//! (ADR-0087).
//!
//! The core keeps what a person and an agent reach: the routes ([`rest`]),
//! the MCP tools ([`mcp`]) and the platform administrator's Inbox item
//! ([`inbox`]), each the same on any Git host. What a space is on the host,
//! and how it is made, is the providing kit's (ADR-0090 §1): every route asks
//! the [`GitSpaceProvider`] a kit's gear registered on the ClientHub (the
//! Gitea kit's today), and answers that there is no installation Git where
//! none did, or where its kit does not apply to the organization. The core
//! names no kit.
//!
//! [`GitSpaceProvider`]: studio_kit_ports::git_space::GitSpaceProvider

mod inbox;
pub(crate) mod mcp;
pub mod rest;

pub use inbox::{SOURCE as INBOX_SOURCE, pending as pending_requests, title as inbox_title};
