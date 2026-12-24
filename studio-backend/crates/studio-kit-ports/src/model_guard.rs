//! The model request hook (#1223, ADR-0039): what decides, before a request
//! leaves for a model provider, whether it may go.
//!
//! `studio-llm-proxy` (the assistant kit's gear) is Studio's one way out to a
//! model provider, so it is where every request is checked: an agent's
//! provider passthrough, the IDE's chat and Studio's own completions alike.
//! The proxy owns the enforcement point; the rules are a kit's, registered on
//! the ClientHub as a [`ModelRequestGuard`] (what counts as protected code,
//! which models may receive it, what to do on a match).
//!
//! The hook fails closed:
//!
//! - a guard that errs or does not answer in time refuses the request
//!   ([`GUARD_FAILED`]), never lets it through;
//! - where the deployment's edition guarantees the hook ([`GUARANTEE`] in its
//!   file's `guarantees`), a request with no guard registered is refused
//!   ([`GUARD_MISSING`]). Elsewhere it goes as before;
//! - a request too large to be read whole for the guard is refused.
//!
//! A guard sees the request's body to judge it and keeps nothing of it.

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The word an edition's `guarantees` says for "no model request leaves
/// unchecked" (`editions/<edition>.json`).
pub const GUARANTEE: &str = "model-guard";

/// The reason a request is refused when the guard failed or timed out.
pub const GUARD_FAILED: &str = "MODEL_GUARD_FAILED";
/// The reason a request is refused when the edition guarantees the hook and
/// no guard is registered.
pub const GUARD_MISSING: &str = "MODEL_GUARD_MISSING";
/// The reason a guard gives for a model the organization did not approve for
/// the code the request is about (#1307).
pub const MODEL_NOT_APPROVED: &str = "MODEL_NOT_APPROVED";

/// Which of the proxy's routes a request came by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModelRoute {
    /// An agent's provider passthrough (`/studio-llm/v1/…/providers/{provider}/…`).
    Agent,
    /// The IDE's OpenAI-compatible chat (`/studio-llm/v1/…/chat/completions`).
    Chat,
    /// A completion another Studio gear asked for (`ModelProviders::complete`).
    Studio,
}

impl ModelRoute {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Chat => "chat",
            Self::Studio => "studio",
        }
    }
}

/// One request, as the guard is shown it before it leaves.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ModelRequest<'a> {
    pub route: ModelRoute,
    /// The provider it goes to (`anthropic`, `openai`, a gateway's name).
    pub provider: &'a str,
    /// The model it asks for, when its body names one.
    pub model: Option<&'a str>,
    /// The workspace the request named: where the session runs. `None` for a
    /// request made outside a workspace.
    pub workspace_id: Option<Uuid>,
    /// The request's body as it will be sent.
    pub body: &'a [u8],
}

impl<'a> ModelRequest<'a> {
    pub fn new(
        route: ModelRoute,
        provider: &'a str,
        model: Option<&'a str>,
        workspace_id: Option<Uuid>,
        body: &'a [u8],
    ) -> Self {
        Self {
            route,
            provider,
            model,
            workspace_id,
            body,
        }
    }
}

/// What a guard decided.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GuardDecision {
    /// The request goes as it is.
    Allow,
    /// It does not go: `code` is a stable reason (`MODEL_NOT_APPROVED`, a
    /// rule's own), `message` the words the caller is shown. Neither carries
    /// any of the request's content.
    Refuse { code: String, message: String },
}

impl GuardDecision {
    pub fn refuse(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Refuse {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// The rules a kit puts on every model request, registered on the ClientHub
/// (`hub.get::<dyn ModelRequestGuard>()`).
#[async_trait]
pub trait ModelRequestGuard: Send + Sync {
    /// Decide `request`, made by `ctx`. An error refuses it
    /// ([`GUARD_FAILED`]): the guard is never skipped for failing.
    async fn check(
        &self,
        ctx: &SecurityContext,
        request: &ModelRequest<'_>,
    ) -> anyhow::Result<GuardDecision>;
}
