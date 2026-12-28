//! The audit port (ADR-0079 §4, ADR-0092): who did what, in which
//! organization, and when, as the gears that act say it.
//!
//! - An [`AuditEvent`] names the person, the tenant it happened in, the
//!   action and what it acted on, the request it came with ([`RequestFacts`])
//!   and how it ended ([`Outcome`]). It never carries code or a secret.
//! - Every writer, the core's gears and kits alike, writes through one
//!   handle, [`Audit`]: [`Audit::attempt`] for a gated action, before the
//!   change, closed with [`Attempt::done`] or [`Attempt::failed`] after it;
//!   [`Audit::note`] for a noted one (ADR-0092 D5, D6).
//! - Each action is declared in code where it is written, as an
//!   [`AuditAction`] (`inventory::submit!`), with whether it is gated and the
//!   detail keys it carries. The handle holds a writer to its declaration.
//! - Where events go is an [`AuditRecorder`] the audit kit registers on the
//!   ClientHub (`hub.get::<dyn AuditRecorder>()`), resolved per event; an
//!   assembly without one keeps nothing, and the writer goes on.
//! - Where the deployment's edition guarantees the audit ([`GUARANTEE`] in
//!   its file's `guarantees`, ADR-0092 D2), a gated action whose attempt is
//!   not kept is refused: [`Audit::attempt`] answers [`AuditUnavailable`],
//!   the writer changes nothing and answers [`AUDIT_UNAVAILABLE`] (503).
//!
//! The core re-exports all of it from `crate::audit`.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use axum::http::HeaderMap;
use serde::Serialize;
use serde_json::Value;
use time::OffsetDateTime;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The shape of an event this crate writes: 1 was the event of 0.2.0, 2 added
/// the request's facts, 3 is this one, with the session and the client's
/// label (ADR-0092 D3, ADR-0094 D8).
pub const SCHEMA: u16 = 3;

/// The header a client names its channel with (`ui`, `mcp`, `agent`, `ide`,
/// `token`): what the request says, never proof of anything (ADR-0092 D3).
pub const CHANNEL_HEADER: &str = "x-studio-channel";

/// The header the MCP endpoint names the tool with, on each call a tool makes.
pub const TOOL_HEADER: &str = "x-studio-tool";

/// The header an IDE session's own calls name the session with
/// (`STUDIO_SESSION_ID`): one session's events read together. What the
/// request says, never proof of anything.
pub const SESSION_HEADER: &str = "x-studio-session";
/// The header a client names itself with (`construct-browser`, `opencode`,
/// `claude-code`): an audit label only, never proof (ADR-0094 D8).
pub const CLIENT_HEADER: &str = "x-studio-client";
/// The header a request's correlation id may come in, when no `traceparent`
/// says one.
pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// How long a gated action waits for its attempt to be kept (ADR-0092 D6).
pub const ATTEMPT_DEADLINE: Duration = Duration::from_secs(2);

/// The word an edition's file says, in `guarantees`, when the core
/// guarantees the audit there (ADR-0092 D2): a word of the core's, not a
/// kit's slug.
pub const GUARANTEE: &str = "audit";

/// The code a gated action refused for its unkept event answers with:
/// `service_unavailable` (503), the `detail` starting with it.
pub const AUDIT_UNAVAILABLE: &str = "AUDIT_UNAVAILABLE";

/// The longest detail value a failed outcome's `reason` keeps.
const MAX_REASON_CHARS: usize = 500;

// ── The event ───────────────────────────────────────────────────────────────

/// How an event ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// A gated action, written before the change.
    Attempted,
    /// Done: a noted action, or a gated one's outcome.
    Done,
    /// Refused before anything was changed.
    Refused,
    /// Tried, and failed.
    Failed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Attempted => "attempted",
            Self::Done => "done",
            Self::Refused => "refused",
            Self::Failed => "failed",
        }
    }
}

/// How the request reached Studio, as it says (ADR-0092 D3). Nothing reads
/// it to decide access.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// The portal.
    Ui,
    /// An MCP tool, named in [`AuditEvent::tool`].
    Mcp,
    /// An agent in a session, calling the API itself.
    Agent,
    /// The IDE.
    Ide,
    /// A background run, as its gear's service subject.
    Service,
    /// A client with a token of its own that names no channel.
    Token,
    /// Nothing said.
    #[default]
    Unknown,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ui => "ui",
            Self::Mcp => "mcp",
            Self::Agent => "agent",
            Self::Ide => "ide",
            Self::Service => "service",
            Self::Token => "token",
            Self::Unknown => "unknown",
        }
    }

    /// The channel `raw` names; [`Channel::Unknown`] for anything else.
    /// `service` is never taken from a header: only studio-tasks says it.
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ui" => Self::Ui,
            "mcp" => Self::Mcp,
            "agent" => Self::Agent,
            "ide" => Self::Ide,
            "token" => Self::Token,
            _ => Self::Unknown,
        }
    }
}

/// One action a person took, or a gear took for one.
///
/// Made with [`AuditEvent::new`] and its builders; the handle fills what the
/// request says ([`RequestFacts`]) when it records it. The recorder adds the
/// organization (`org::OrganizationOf`) and the person (`org::PersonResolver`)
/// when it keeps it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct AuditEvent {
    /// The event's version ([`SCHEMA`]).
    pub schema: u16,
    /// A UUIDv7, made once: what a retry resends and the store deduplicates
    /// by, and what an outcome refers to.
    pub id: Uuid,
    /// When it happened.
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    /// Who acted: the subject the caller's token proves.
    pub actor: Uuid,
    /// For a background run, the person it acts for (the run's
    /// `requested_by`).
    pub on_behalf_of: Option<Uuid>,
    /// The tenant it happened in: an organization, a workspace or a project.
    pub tenant: Uuid,
    /// The other organizations it concerns (a share's company): their
    /// readers see it too.
    pub parties: Vec<Uuid>,
    /// The gear that recorded it (`studio-kits`).
    pub gear: &'static str,
    /// What was done, as `<object>.<verb>` in the past tense
    /// (`kit.installed`), as the gear's [`AuditAction`] declares it.
    pub action: String,
    /// How it ended.
    pub outcome: Outcome,
    /// For an outcome, the attempt it closes.
    pub refers_to: Option<Uuid>,
    /// How the request reached Studio.
    pub channel: Channel,
    /// The MCP tool, when the channel is `mcp`.
    pub tool: Option<String>,
    /// The request's id, or the run's: one request's events read together.
    pub correlation: Option<String>,
    /// The client's address, as the request carried it.
    pub client: Option<String>,
    /// The client's name for itself ([`CLIENT_HEADER`]): a label, never
    /// proof.
    pub client_label: Option<String>,
    /// The IDE session the request came from ([`SESSION_HEADER`]), when it
    /// came from one.
    pub session: Option<String>,
    /// The route and method (`POST /studio-kits/v1/…/{kit_slug}`).
    pub route: Option<String>,
    /// What it was done to, by id or name (`org-costs`), when it names one.
    pub subject: Option<String>,
    /// More about it, as data, under the keys the action declares: never
    /// code, never a secret, never a name or an address -- file paths of
    /// files read, touched or transferred excepted, bounded (ADR-0092
    /// Amendment 1).
    pub detail: Value,
}

impl AuditEvent {
    /// `actor` did `action` in `tenant`, now. A fresh id; the channel and the
    /// request's facts are filled by the handle that records it.
    pub fn new(
        ctx: &SecurityContext,
        tenant: Uuid,
        gear: &'static str,
        action: impl Into<String>,
    ) -> Self {
        Self::by_subject(ctx.subject_id(), tenant, gear, action)
    }

    /// The caller the core's proof carries did `action` in the tenant it
    /// proves, now: what a kit records an act in a tenant with, so the
    /// record goes where the act was checked (ADR-0079 Amendment 3).
    pub fn in_reached(
        reached: &crate::reach::Reached,
        gear: &'static str,
        action: impl Into<String>,
    ) -> Self {
        Self::by_subject(
            reached.caller().subject_id(),
            reached.tenant(),
            gear,
            action,
        )
    }

    /// Subject `actor` did `action` in `tenant`, now: for a gear that records
    /// its own act under its own subject id (the audit kit's dropped
    /// events), with no context of a caller to read it from.
    pub fn by_subject(
        actor: Uuid,
        tenant: Uuid,
        gear: &'static str,
        action: impl Into<String>,
    ) -> Self {
        Self {
            schema: SCHEMA,
            id: Uuid::now_v7(),
            at: OffsetDateTime::now_utc(),
            actor,
            on_behalf_of: None,
            tenant,
            parties: Vec::new(),
            gear,
            action: action.into(),
            outcome: Outcome::Done,
            refers_to: None,
            channel: Channel::Unknown,
            tool: None,
            correlation: None,
            client: None,
            client_label: None,
            session: None,
            route: None,
            subject: None,
            detail: Value::Null,
        }
    }

    /// What the action was done to.
    #[must_use]
    pub fn on(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// More about the action.
    #[must_use]
    pub fn with(mut self, detail: Value) -> Self {
        self.detail = detail;
        self
    }

    /// The other organizations the event concerns.
    #[must_use]
    pub fn parties(mut self, parties: impl IntoIterator<Item = Uuid>) -> Self {
        for p in parties {
            if p != self.tenant && !p.is_nil() && !self.parties.contains(&p) {
                self.parties.push(p);
            }
        }
        self
    }

    /// The person a background run acts for.
    #[must_use]
    pub fn on_behalf_of(mut self, person: Uuid) -> Self {
        self.on_behalf_of = Some(person);
        self
    }

    /// The request's facts, where the writer said nothing of its own.
    fn filled_from(mut self, facts: Option<RequestFacts>) -> Self {
        let Some(f) = facts else { return self };
        if self.channel == Channel::Unknown {
            self.channel = f.channel;
        }
        self.tool = self.tool.or(f.tool);
        self.correlation = self.correlation.or(f.correlation);
        self.client = self.client.or(f.client);
        self.client_label = self.client_label.or(f.client_label);
        self.session = self.session.or(f.session);
        self.route = self.route.or(f.route);
        self.on_behalf_of = self.on_behalf_of.or(f.on_behalf_of);
        self
    }
}

/// Where events go: the audit kit's recorder, or a test's.
#[async_trait]
pub trait AuditRecorder: Send + Sync {
    /// Keep `events` now, recorded by `ctx`: an attempt waits for this.
    async fn record(&self, ctx: &SecurityContext, events: Vec<AuditEvent>) -> anyhow::Result<()>;

    /// Keep noted `events`, now or soon: a recorder may buffer them
    /// (ADR-0092 D6). Provided as [`Self::record`].
    async fn note(&self, ctx: &SecurityContext, events: Vec<AuditEvent>) -> anyhow::Result<()> {
        self.record(ctx, events).await
    }
}

// ── The catalogue ───────────────────────────────────────────────────────────

/// Whether an action fails closed where the edition guarantees the audit
/// (ADR-0092 D5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    /// Changes who may do or see what, or moves code or data across a
    /// boundary: written ahead with [`Audit::attempt`].
    Gated,
    /// Everything else: written with [`Audit::note`].
    Noted,
}

/// One action a gear writes, declared where it is written:
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::audit::AuditAction {
///         gear: "studio-vendor-code",
///         action: "project_share.revoked",
///         gate: Gate::Gated,
///         routes: &["POST /studio-vendor-code/v1/shares/{share_id}/revoke"],
///         detail: &["share_id", "project_id", "version"],
///         summary: "A vendor revoked a project share.",
///     }
/// }
/// ```
///
/// The audit kit serves the catalogue; the coverage test reads `routes`.
#[derive(Debug)]
pub struct AuditAction {
    /// The gear that writes it.
    pub gear: &'static str,
    /// `<object>.<verb>`, in the past tense.
    pub action: &'static str,
    pub gate: Gate,
    /// The routes that write it, as `METHOD /path` with the path's
    /// parameters in braces.
    pub routes: &'static [&'static str],
    /// The keys its detail may carry. Reviewed with the action: ids and
    /// counts, never a name, an address or free text about a person.
    pub detail: &'static [&'static str],
    /// One sentence, for a reader of the trail.
    pub summary: &'static str,
}

inventory::collect!(AuditAction);

/// Every action this build declares.
pub fn catalogue() -> impl Iterator<Item = &'static AuditAction> {
    inventory::iter::<AuditAction>.into_iter()
}

/// `gear`'s declaration of `action`.
pub fn declared(gear: &str, action: &str) -> Option<&'static AuditAction> {
    catalogue().find(|a| a.gear == gear && a.action == action)
}

/// What is wrong with writing `event` as `gate`, or `None`: an action the
/// catalogue lacks, a gated action noted or the reverse, a detail key the
/// action does not declare. `reason` is always allowed on a failed or
/// refused outcome.
pub fn misuse(event: &AuditEvent, gate: Gate) -> Option<String> {
    let Some(declared) = declared(event.gear, &event.action) else {
        return Some(format!(
            "{} writes `{}`, which no AuditAction of the gear declares",
            event.gear, event.action
        ));
    };
    if declared.gate != gate {
        return Some(format!(
            "`{}` is declared {:?} and written {:?}: a gated action goes through \
             Audit::attempt, a noted one through Audit::note",
            event.action, declared.gate, gate
        ));
    }
    match &event.detail {
        Value::Null => None,
        Value::Object(map) => map
            .keys()
            .find(|k| {
                !declared.detail.contains(&k.as_str())
                    && !(k.as_str() == "reason"
                        && matches!(event.outcome, Outcome::Failed | Outcome::Refused))
            })
            .map(|k| {
                format!(
                    "`{}` carries the detail key `{k}`, which its AuditAction does not declare \
                     ({:?})",
                    event.action, declared.detail
                )
            }),
        _ => Some(format!(
            "`{}` carries a detail that is not an object",
            event.action
        )),
    }
}

/// A writer that breaks its declaration is a bug: in a debug build (every
/// test) it panics, so the test that wrote it fails; in a release build it is
/// logged and the event is kept as written.
fn hold_to_catalogue(event: &AuditEvent, gate: Gate) {
    if let Some(why) = misuse(event, gate) {
        if cfg!(debug_assertions) {
            panic!("audit: {why}");
        }
        tracing::error!(action = %event.action, gear = event.gear, "audit: {why}");
    }
}

// ── The request's facts ─────────────────────────────────────────────────────

/// What the request an event comes with says about itself: set once per
/// request by the layer every gear's router passes through
/// ([`crate::gate::gate_api`]), and by studio-tasks for a run. The handle
/// reads it; a writer never has to pass it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RequestFacts {
    pub channel: Channel,
    pub tool: Option<String>,
    pub correlation: Option<String>,
    pub client: Option<String>,
    pub client_label: Option<String>,
    pub session: Option<String>,
    pub route: Option<String>,
    pub on_behalf_of: Option<Uuid>,
}

tokio::task_local! {
    static FACTS: RequestFacts;
}

impl RequestFacts {
    /// The facts of a request with `headers`, to `route` (`POST
    /// /studio-kits/v1/…`, the path as the router matched it).
    pub fn from_request(headers: &HeaderMap, route: Option<String>) -> Self {
        let text = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|v| !v.is_empty())
        };
        let channel = text(CHANNEL_HEADER).map_or(Channel::Unknown, Channel::parse);
        let tool = (channel == Channel::Mcp)
            .then(|| text(TOOL_HEADER))
            .flatten()
            .map(|t| t.chars().take(100).collect());
        let correlation = text("traceparent")
            .and_then(trace_id)
            .or_else(|| text(REQUEST_ID_HEADER).map(|r| r.chars().take(100).collect()))
            .or_else(|| Some(Uuid::now_v7().simple().to_string()));
        let client = text("x-forwarded-for")
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .or_else(|| text("x-real-ip"))
            .map(|c| c.chars().take(64).collect());
        // Labels, kept only in a plain shape: whatever else a header says is
        // dropped, not quoted.
        let label = |name: &str, max: usize, ok: fn(char) -> bool| {
            text(name)
                .filter(|v| v.len() <= max && v.chars().all(ok))
                .map(str::to_owned)
        };
        let client_label = label(CLIENT_HEADER, 40, |c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.')
        });
        let session = label(SESSION_HEADER, 64, |c| {
            c.is_ascii_alphanumeric() || c == '-'
        });
        Self {
            channel,
            tool,
            correlation,
            client,
            client_label,
            session,
            route,
            on_behalf_of: None,
        }
    }

    /// The facts of a background run: channel `service`, the run's id as the
    /// correlation, and the person who asked for it, when a person did.
    pub fn for_run(run_id: Uuid, on_behalf_of: Option<Uuid>) -> Self {
        Self {
            channel: Channel::Service,
            correlation: Some(run_id.simple().to_string()),
            on_behalf_of,
            ..Self::default()
        }
    }

    /// The facts of the request being served, if any.
    pub fn current() -> Option<Self> {
        FACTS.try_with(Clone::clone).ok()
    }

    /// Whether a request's facts are set already.
    pub fn is_set() -> bool {
        FACTS.try_with(|_| ()).is_ok()
    }

    /// Run `f` with these facts.
    pub async fn scope<F: Future>(self, f: F) -> F::Output {
        FACTS.scope(self, f).await
    }
}

/// The trace id of a W3C `traceparent` (`00-<trace id>-<span id>-<flags>`).
fn trace_id(traceparent: &str) -> Option<String> {
    let id = traceparent.split('-').nth(1)?;
    (id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit()) && id.chars().any(|c| c != '0'))
        .then(|| id.to_ascii_lowercase())
}

// ── The handle ──────────────────────────────────────────────────────────────

/// Events that were not kept since this process started: logged, and counted
/// here (`studio_audit_dropped_total`), so the audit's status can say so.
static NOT_KEPT: AtomicU64 = AtomicU64::new(0);

/// How many events were not kept since this process started.
pub fn not_kept() -> u64 {
    NOT_KEPT.load(Ordering::Relaxed)
}

/// Why a gated action may not go on: its attempt was not kept where the
/// edition guarantees the audit. The writer changes nothing and answers
/// `AUDIT_UNAVAILABLE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditUnavailable(pub String);

impl AuditUnavailable {
    /// What a 503 says in its `detail`: the code first, then why.
    pub fn detail(&self) -> String {
        format!("{AUDIT_UNAVAILABLE}: {self}")
    }
}

impl std::fmt::Display for AuditUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the audit could not keep the action's event: {}", self.0)
    }
}

impl std::error::Error for AuditUnavailable {}

/// What every gear holds to record what people do through it: the core's and
/// the kits' (ADR-0092 D6).
#[derive(Clone)]
pub struct Audit {
    recorder: Recorder,
    /// A test's answer to whether the audit is guaranteed; the deployment's
    /// edition otherwise ([`crate::composition::guaranteed`]).
    guarantee: Option<bool>,
}

#[derive(Clone)]
enum Recorder {
    /// The [`AuditRecorder`] registered in the hub, looked up per event: the
    /// audit kit's gear may start after the writer's.
    Hub(Arc<ClientHub>),
    /// A given recorder: what a test reads back.
    Fixed(Arc<dyn AuditRecorder>),
}

impl Audit {
    /// The recorder registered in the hub, looked up per event.
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self {
            recorder: Recorder::Hub(hub),
            guarantee: None,
        }
    }

    /// A given recorder: what a test reads back.
    pub fn fixed(recorder: Arc<dyn AuditRecorder>) -> Self {
        Self {
            recorder: Recorder::Fixed(recorder),
            guarantee: None,
        }
    }

    /// The same handle, with the guarantee `on` or off whatever the
    /// deployment's edition says: for a test of a gated writer.
    #[must_use]
    pub fn guaranteed(mut self, on: bool) -> Self {
        self.guarantee = Some(on);
        self
    }

    /// Whether a gated action whose attempt is not kept is refused here.
    pub fn is_guaranteed(&self) -> bool {
        self.guarantee
            .unwrap_or_else(|| crate::composition::guaranteed(GUARANTEE))
    }

    fn recorder(&self) -> Option<Arc<dyn AuditRecorder>> {
        match &self.recorder {
            Recorder::Hub(hub) => hub.get::<dyn AuditRecorder>().ok(),
            Recorder::Fixed(recorder) => Some(Arc::clone(recorder)),
        }
    }

    /// Write a gated action's attempt, before the change: kept now, within
    /// [`ATTEMPT_DEADLINE`], retried with the same id while time is left.
    /// Close the [`Attempt`] after the change with its outcome.
    ///
    /// Not kept (no recorder, the store down, the deadline passed): where the
    /// audit is guaranteed, [`AuditUnavailable`], and the writer changes
    /// nothing; elsewhere the action goes on and the gap is logged and
    /// counted.
    pub async fn attempt(
        &self,
        ctx: &SecurityContext,
        event: AuditEvent,
    ) -> Result<Attempt, AuditUnavailable> {
        let mut event = event.filled_from(RequestFacts::current());
        event.outcome = Outcome::Attempted;
        event.refers_to = None;
        hold_to_catalogue(&event, Gate::Gated);
        let attempt = Attempt {
            audit: self.clone(),
            ctx: ctx.clone(),
            event: event.clone(),
        };
        let recorder = self.recorder();
        let kept = match &recorder {
            None => Err(anyhow::anyhow!("no audit recorder is running")),
            Some(recorder) => keep_within(recorder.as_ref(), ctx, &event, ATTEMPT_DEADLINE).await,
        };
        let Err(error) = kept else {
            return Ok(attempt);
        };
        if self.is_guaranteed() {
            NOT_KEPT.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                action = %event.action,
                id = %event.id,
                "audit: the attempt was not kept and the edition guarantees the audit; \
                 the action is refused: {error:#}"
            );
            return Err(AuditUnavailable(format!("{error:#}")));
        }
        if recorder.is_some() {
            NOT_KEPT.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                action = %event.action,
                id = %event.id,
                "audit: the attempt was not kept: {error:#}"
            );
        } else {
            tracing::debug!("no audit recorder in this assembly: the audit is not kept");
        }
        Ok(attempt)
    }

    /// Keep a noted action's `event`. Not kept, it is logged and counted, and
    /// the action stands.
    pub async fn note(&self, ctx: &SecurityContext, event: AuditEvent) {
        let event = event.filled_from(RequestFacts::current());
        hold_to_catalogue(&event, Gate::Noted);
        self.send_noted(ctx, event).await;
    }

    async fn send_noted(&self, ctx: &SecurityContext, event: AuditEvent) {
        let Some(recorder) = self.recorder() else {
            tracing::debug!("no audit recorder in this assembly: the audit is not kept");
            return;
        };
        let (action, id) = (event.action.clone(), event.id);
        if let Err(error) = recorder.note(ctx, vec![event]).await {
            NOT_KEPT.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(action, %id, "audit: the event was not kept: {error:#}");
        }
    }
}

/// `event` kept by `recorder`, tried again with the same id while `deadline`
/// allows.
async fn keep_within(
    recorder: &dyn AuditRecorder,
    ctx: &SecurityContext,
    event: &AuditEvent,
    deadline: Duration,
) -> anyhow::Result<()> {
    let started = tokio::time::Instant::now();
    let mut pause = Duration::from_millis(50);
    loop {
        let left = deadline.saturating_sub(started.elapsed());
        let error =
            match tokio::time::timeout(left, recorder.record(ctx, vec![event.clone()])).await {
                Ok(Ok(())) => return Ok(()),
                Ok(Err(e)) => e,
                Err(_) => anyhow::anyhow!("the recorder did not answer within {deadline:?}"),
            };
        if started.elapsed() + pause >= deadline {
            return Err(error);
        }
        tokio::time::sleep(pause).await;
        pause *= 4;
    }
}

/// A gated action's attempt, kept before the change: closed by its outcome
/// after it. One left open (the process stopped between the two) reads as
/// "outcome unknown"; the changed record says whether it happened.
#[must_use = "close an attempt with done or failed once the change is made or not"]
pub struct Attempt {
    audit: Audit,
    ctx: SecurityContext,
    event: AuditEvent,
}

impl Attempt {
    /// The attempt's id, which its outcome refers to.
    pub fn id(&self) -> Uuid {
        self.event.id
    }

    /// The attempt as written.
    pub fn event(&self) -> &AuditEvent {
        &self.event
    }

    /// The change was made; `detail` is what it made (under the action's
    /// declared keys), `Value::Null` for nothing more.
    pub async fn done(self, detail: Value) {
        self.close(Outcome::Done, detail).await;
    }

    /// The change was not made, for `reason` (never a secret).
    pub async fn failed(self, reason: impl Into<String>) {
        let reason: String = reason.into().chars().take(MAX_REASON_CHARS).collect();
        self.close(Outcome::Failed, serde_json::json!({ "reason": reason }))
            .await;
    }

    /// The change was refused, by a check after the attempt, for `reason`.
    pub async fn refused(self, reason: impl Into<String>) {
        let reason: String = reason.into().chars().take(MAX_REASON_CHARS).collect();
        self.close(Outcome::Refused, serde_json::json!({ "reason": reason }))
            .await;
    }

    async fn close(self, outcome: Outcome, detail: Value) {
        let mut event = self.event.clone();
        event.id = Uuid::now_v7();
        event.at = OffsetDateTime::now_utc();
        event.outcome = outcome;
        event.refers_to = Some(self.event.id);
        event.detail = detail;
        // The outcome of a gated action is written as a noted event: the
        // attempt is what the guarantee holds.
        hold_to_catalogue(&event, Gate::Gated);
        self.audit.send_noted(&self.ctx, event).await;
    }
}

#[cfg(test)]
#[path = "audit_tests.rs"]
mod tests;
