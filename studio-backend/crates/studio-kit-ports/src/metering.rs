//! The metering port (ADR-0079 §4 "Cost metering", issue #781): what Studio
//! meters, in its own words, where a use is recorded, and what an
//! organization spent as the kit that keeps the records says.
//!
//! - A [`UsageRecord`] is one model call or one window of an IDE session: a
//!   **quantity**, never money. The core's metering gears (studio-llm-proxy,
//!   studio-session) make them; the costs kit's gear registers the
//!   [`UsageRecorder`] they go to on the ClientHub
//!   (`hub.register::<dyn UsageRecorder>(…)`), resolved per record by the
//!   core, which names no kit.
//! - A [`CostMeter`] is what the costs kit's gear registers for the
//!   organization's metrics board: whether the caller may see the
//!   organization's costs, and what was spent over a window, priced:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::metering::CostMeter {
//!         gear: "studio-usage",
//!         order: 10,
//!         source: &UsageMeter,
//!     }
//! }
//! ```
//!
//! Every key is built from what identifies the use and nothing that changes
//! between two sends: the recorder deduplicates by it, so a record sent again
//! with the same key and the same content is absorbed.

use async_trait::async_trait;
use time::OffsetDateTime;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// What was used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A call to a model provider through studio-llm-proxy.
    Llm,
    /// An IDE session's pod, for a window of time it ran.
    Session,
}

/// Whose money it was. A model call goes out on somebody's key (see
/// `llm_proxy::keys`); this is whose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Payer {
    /// The person's own: a key in their profile, or their personal AI
    /// connection. Counted in the organization's total only when asked to.
    Personal,
    /// A workspace's AI connection.
    Workspace,
    /// The organization's AI connection, or the organization's own
    /// infrastructure (an IDE session).
    Organization,
}

impl Payer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Workspace => "workspace",
            Self::Organization => "organization",
        }
    }
}

/// Tokens of one model call, in the units a model's price is quoted in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenCounts {
    /// Input neither read from nor written to the provider's cache.
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

/// How big a session's pod was asked to be, and how long of it this is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Runtime {
    pub seconds: u64,
    pub cpu_millicores: u32,
    pub memory_mib: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageRecord {
    /// Idempotency key, the same every time this use is sent: the provider's
    /// request id for a model call, `session:{launch}:{window}` for a window
    /// of a session.
    pub key: String,
    /// Where it happened: the workspace or project a request named, else the
    /// caller's home tenant. An organization's costs are the records of every
    /// tenant in its tree.
    pub tenant_id: Uuid,
    /// Who: the caller of a model call. `None` for a session, which a person
    /// launched but the runtime does not say who.
    pub person_id: Option<Uuid>,
    pub source: Source,
    pub payer: Payer,
    /// `anthropic`, `openai`; the session driver (`kubernetes`, `docker`).
    pub provider: String,
    /// What a price is looked up by: the model that answered, or
    /// [`SESSION_ITEM`].
    pub item: String,
    /// When it happened — part of the collector's dedup identity, so a record
    /// sent again must carry the same instant.
    pub occurred_at: OffsetDateTime,
    pub tokens: TokenCounts,
    pub runtime: Runtime,
}

/// The item a session's records are priced under.
pub const SESSION_ITEM: &str = "ide-session";

/// Where records go: the costs kit's recorder, or a test's.
#[async_trait]
pub trait UsageRecorder: Send + Sync {
    /// Keep `records`, as `ctx`: the recorder may ask the PDP whether `ctx`
    /// may record in each record's tenant.
    async fn record(&self, ctx: &SecurityContext, records: Vec<UsageRecord>) -> anyhow::Result<()>;
}

/// A meter of an organization's spend, registered by the kit gear that
/// keeps it.
pub struct CostMeter {
    /// The gear that meters (`studio-usage`), for logs and readers.
    pub gear: &'static str,
    /// Where it stands among the meters, lowest first: the first one's
    /// currency is the board's.
    pub order: u16,
    pub source: &'static dyn MeterSource,
}

inventory::collect!(CostMeter);

#[async_trait]
pub trait MeterSource: Send + Sync {
    /// Whether `ctx` may see `org`'s costs through this meter; `false` too
    /// when the meter's gear is not in this assembly.
    async fn may_view(&self, hub: &ClientHub, ctx: &SecurityContext, org: Uuid) -> bool;

    /// What `org` spent over `[from, to)`, its own money only.
    async fn spent(
        &self,
        hub: &ClientHub,
        ctx: &SecurityContext,
        org: Uuid,
        from: OffsetDateTime,
        to: OffsetDateTime,
    ) -> anyhow::Result<Metered>;
}

/// One window's spend, as a meter says it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metered {
    pub currency: String,
    pub items: Vec<MeteredItem>,
}

/// One metered item.
#[derive(Clone, Debug, PartialEq)]
pub struct MeteredItem {
    /// The tenant it was spent in: the organization, a workspace or a project.
    pub tenant: Uuid,
    /// What it cost; `None` when it has no price.
    pub cost: Option<f64>,
    /// What it was (`provider/model`), named when it has no price.
    pub item: String,
}
