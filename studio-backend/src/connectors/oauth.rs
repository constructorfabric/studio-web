//! A connection signed in to rather than pasted (ADR-0049 §1): OAuth 2.0
//! authorization code with PKCE, against an OpenID Connect provider.
//!
//! The client, the PKCE pair and the token endpoint's answer are the
//! connector-driver port's (`studio_kit_ports::oauth`), so a kit's driver
//! that is signed in to uses the same client; re-exported where they were.
//! The state between the two halves of a sign-in stays the service's
//! business (`ConnectorService::oauth_start` / `oauth_complete`).

pub use studio_kit_ports::oauth::{OAuthClient, Pkce, Tokens};
