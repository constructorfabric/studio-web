//! Organization limits: the core's admission port (ADR-0085 §8).
//!
//! Before Studio creates something an organization's limits count -- an IDE
//! sessions and previews today; environments, projects and members later
//! (ADR-0085 §11) -- the creating gear asks this port. It answers in Studio's
//! words: a resource (`studio.sessions.running`), an organization, an amount.
//! What counts them is a kit's business: the `quotas` kit registers an
//! [`AdmissionPort`] in the ClientHub at init, and the core never names it or
//! any type of the platform's quota gears (ADR-0079).
//!
//! An assembly without a registered port **admits everything**, so an
//! installation without the kit behaves as before. A creating gear holds an
//! [`Admission`] handle, resolved per call like the metering port's
//! [`crate::metering::Usage`]: Studio's gears share one crate, so the toolkit's
//! `deps` cannot order a creating gear after the kit's.
//!
//! The flow of an allocation (something that exists until it is removed):
//!
//! 1. [`Admission::reserve`] before creating: a [`Lease`] (capacity held for
//!    a while), a [`Refusal`] (the limit is reached) or
//!    [`Verdict::Unavailable`] (the limits could not be read: refuse, fail
//!    closed, ADR-0085 §6);
//! 2. [`Admission::commit`] once it exists, or [`Admission::release`] when
//!    creating failed;
//! 3. [`Admission::give_back`] when it is removed, from the [`Allocation`]
//!    the lease named -- which the creating gear keeps with what it created,
//!    because the removal may happen in another process, long after.
//!
//! Spending known only afterwards (tokens) goes through [`Admission::debit`].

use std::sync::Arc;

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The resources the core asks about, in Studio's own words. A kit maps each
/// to whatever its backend counts; a resource a kit does not know is not
/// limited by it.
pub mod resources {
    pub const PREVIEWS_RUNNING: &str = "studio.previews.running";
    /// IDE sessions running at once in an organization: an allocation, one
    /// per session, taken at launch and given back when the session ends.
    pub const SESSIONS_RUNNING: &str = "studio.sessions.running";
}

/// The code a refusal answers with (`429`, ADR-0085 §3).
pub const LIMIT_EXHAUSTED: &str = "ORGANIZATION_LIMIT_EXHAUSTED";
/// The code an unanswerable admission answers with (`503`, ADR-0085 §6).
pub const LIMITS_UNAVAILABLE: &str = "ORGANIZATION_LIMITS_UNAVAILABLE";

/// What a granted reservation holds, and what is given back when the thing
/// it was for is removed. Everything here is the caller's to keep: a gear
/// that cannot rebuild it at removal cannot give the capacity back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allocation {
    /// The organization's tenant: every limit is on the organization
    /// (ADR-0085 §4).
    pub org: Uuid,
    /// One of [`resources`].
    pub resource: String,
    pub amount: u64,
    /// Identifies this one use, the same on every retry of it: a kit derives
    /// the idempotency keys of its calls from it.
    pub key: String,
}

/// A granted reservation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    pub allocation: Allocation,
    /// The kit's handle of what it holds; `None` when nothing is held -- no
    /// port, no limit on this resource for this organization -- and then
    /// commit, release and give-back have nothing to do.
    pub token: Option<String>,
}

impl Lease {
    /// A lease that holds nothing: admitted without counting.
    pub fn unlimited(allocation: Allocation) -> Self {
        Self {
            allocation,
            token: None,
        }
    }

    /// Whether anything is held, so that something must be given back.
    pub fn holds(&self) -> bool {
        self.token.is_some()
    }
}

/// The organization's limit on a resource is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub org: Uuid,
    pub resource: String,
    /// The limit, when the kit could read it.
    pub limit: Option<u64>,
    /// How much of it is used, when the kit could read it.
    pub used: Option<u64>,
}

impl Refusal {
    /// The sentence a person reads.
    pub fn detail(&self) -> String {
        let numbers = match (self.limit, self.used) {
            (Some(limit), Some(used)) => format!(" ({used} of {limit} used)"),
            (Some(limit), None) => format!(" (the limit is {limit})"),
            _ => String::new(),
        };
        format!(
            "your organization has reached its limit on {}{numbers}; ask your administrator \
             to raise it",
            self.resource
        )
    }

    /// The violation of a `429 resource_exhausted`: the resource as its
    /// `subject`, and a description that starts with [`LIMIT_EXHAUSTED`] and
    /// names the limit and the use.
    pub fn violation(&self) -> (String, String) {
        let limit = self
            .limit
            .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
        let used = self
            .used
            .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
        (
            self.resource.clone(),
            format!(
                "{LIMIT_EXHAUSTED} (limit {limit}, used {used}): {}",
                self.detail()
            ),
        )
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{LIMIT_EXHAUSTED}: {}", self.detail())
    }
}

impl std::error::Error for Refusal {}

/// The limits could not be read, so nothing counted is created (fail
/// closed, ADR-0085 §6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitsUnavailable(pub String);

impl LimitsUnavailable {
    /// The `503`'s detail, starting with [`LIMITS_UNAVAILABLE`].
    pub fn detail(&self) -> String {
        format!(
            "{LIMITS_UNAVAILABLE}: your organization's limits could not be checked ({}); \
             try again shortly",
            self.0
        )
    }
}

impl std::fmt::Display for LimitsUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail())
    }
}

impl std::error::Error for LimitsUnavailable {}

/// The answer to a reservation or a debit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Admitted(Lease),
    Refused(Refusal),
    /// Why the limits could not be read.
    Unavailable(String),
}

impl Verdict {
    /// The lease, or the refusal or unavailability as an error a REST layer
    /// recovers with `downcast_ref` ([`Refusal`], [`LimitsUnavailable`]).
    pub fn into_lease(self) -> anyhow::Result<Lease> {
        match self {
            Self::Admitted(lease) => Ok(lease),
            Self::Refused(refusal) => Err(refusal.into()),
            Self::Unavailable(why) => Err(LimitsUnavailable(why).into()),
        }
    }
}

/// One limit of an organization, for the screens (ADR-0085 §9).
// Phase 2 callers (ADR-0085 §11-§12): token debits and the Limits screens.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitState {
    pub resource: String,
    /// `None`: not bounded.
    pub limit: Option<u64>,
    pub used: u64,
}

/// What a kit registers to count an organization's resources.
// Phase 2 callers (ADR-0085 §11-§12): token debits and the Limits screens.
#[cfg_attr(not(test), allow(dead_code))]
#[async_trait]
pub trait AdmissionPort: Send + Sync {
    /// Hold `allocation.amount` of `allocation.resource` for the
    /// organization while the thing is created, as `ctx`.
    async fn reserve(&self, ctx: &SecurityContext, allocation: Allocation) -> Verdict;

    /// The thing exists: the held amount stays counted until
    /// [`Self::give_back`].
    async fn commit(&self, lease: &Lease) -> anyhow::Result<()>;

    /// Creating failed: let go of what the lease holds, uncounted.
    async fn release(&self, lease: &Lease) -> anyhow::Result<()>;

    /// The thing is removed: return a committed allocation. Asked without a
    /// caller (a reaper ends a session), and possibly more than once for one
    /// removal, so a kit makes it idempotent by [`Allocation::key`].
    async fn give_back(&self, allocation: &Allocation) -> anyhow::Result<()>;

    /// Count spending known only afterwards. A refusal here means the limit
    /// is spent and the next use is refused; this one is already done.
    async fn debit(&self, ctx: &SecurityContext, allocation: Allocation) -> Verdict;

    /// The organization's limits and their use.
    async fn state(&self, ctx: &SecurityContext, org: Uuid) -> anyhow::Result<Vec<LimitState>>;
}

/// What a creating gear holds to ask for admission.
#[derive(Clone)]
pub struct Admission(Source);

#[derive(Clone)]
#[cfg_attr(not(test), allow(dead_code))]
enum Source {
    /// The [`AdmissionPort`] registered in the hub, looked up per call.
    Hub(Arc<ClientHub>),
    /// A given port: what a test counts with.
    Fixed(Arc<dyn AdmissionPort>),
}

// `fixed` is for tests and kits' own tests; `debit` and `state` wait for
// their phase 2 callers.
#[cfg_attr(not(test), allow(dead_code))]
impl Admission {
    /// The port registered in the hub, looked up per call.
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self(Source::Hub(hub))
    }

    /// A given port.
    pub fn fixed(port: Arc<dyn AdmissionPort>) -> Self {
        Self(Source::Fixed(port))
    }

    /// Admits everything.
    pub fn none() -> Self {
        Self(Source::Hub(Arc::new(ClientHub::new())))
    }

    fn port(&self) -> Option<Arc<dyn AdmissionPort>> {
        match &self.0 {
            Source::Hub(hub) => hub.get::<dyn AdmissionPort>().ok(),
            Source::Fixed(port) => Some(Arc::clone(port)),
        }
    }

    pub async fn reserve(&self, ctx: &SecurityContext, allocation: Allocation) -> Verdict {
        match self.port() {
            Some(port) => port.reserve(ctx, allocation).await,
            None => Verdict::Admitted(Lease::unlimited(allocation)),
        }
    }

    pub async fn commit(&self, lease: &Lease) -> anyhow::Result<()> {
        match self.port() {
            Some(port) if lease.holds() => port.commit(lease).await,
            _ => Ok(()),
        }
    }

    pub async fn release(&self, lease: &Lease) -> anyhow::Result<()> {
        match self.port() {
            Some(port) if lease.holds() => port.release(lease).await,
            _ => Ok(()),
        }
    }

    pub async fn give_back(&self, allocation: &Allocation) -> anyhow::Result<()> {
        match self.port() {
            Some(port) => port.give_back(allocation).await,
            None => Ok(()),
        }
    }

    pub async fn debit(&self, ctx: &SecurityContext, allocation: Allocation) -> Verdict {
        match self.port() {
            Some(port) => port.debit(ctx, allocation).await,
            None => Verdict::Admitted(Lease::unlimited(allocation)),
        }
    }

    /// No port: nothing is limited, so there is nothing to show.
    pub async fn state(&self, ctx: &SecurityContext, org: Uuid) -> anyhow::Result<Vec<LimitState>> {
        match self.port() {
            Some(port) => port.state(ctx, org).await,
            None => Ok(Vec::new()),
        }
    }
}
