//! The core's MCP port (ADR-0079 §4): what a tool is, how a gear registers
//! its tools, and the one way a tool reaches Studio -- the REST API, as the
//! person calling it.
//!
//! A tool never calls a service in process. It sends the request the portal
//! would send, to this backend's own gateway, with the caller's own
//! `Authorization` header, so the authentication, the tenant clamp, the PDP
//! and every check a route makes apply to a tool call exactly as they apply
//! to the portal. An agent cannot do more through MCP than its person can do
//! in the browser, and a route that changes its rules changes them for both.
//!
//! A gear registers its tools as a [`ToolSet`] (and what they are for as an
//! [`Instruction`]) in its own module; the core's studio-mcp collects every
//! set. A gear that composes an answer from other gears' routes reaches them
//! through [`api_as`], once studio-mcp has started and said where the
//! gateway is ([`set_self_api`]).

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::http::HeaderValue;
use serde_json::{Map, Value, json};

/// A gear's tools, registered by the gear itself (the core's MCP port,
/// ADR-0079): `inventory::submit! { studio_kit_ports::mcp::ToolSet { … } }` in the
/// gear's own module. studio-mcp names no gear; it collects every set.
pub struct ToolSet {
    /// The gear that serves the tools (`studio-documents`).
    pub gear: &'static str,
    /// Where the set stands in `tools/list`, lowest first. Two sets never
    /// share an order: what an agent reads first is decided here, not by
    /// link order.
    pub order: u16,
    pub tools: fn() -> Vec<Tool>,
}

inventory::collect!(ToolSet);

/// What a gear's tools are for, as one phrase of the server's
/// `instructions` (`Constructor Studio: <phrases>. …`), registered by the gear
/// beside its [`ToolSet`] (ADR-0079 §4).
pub struct Instruction {
    /// The gear whose tools it names, for readers of the registry.
    pub gear: &'static str,
    /// Where the phrase stands in the list, lowest first.
    pub order: u16,
    /// A noun phrase: `the spec-quality detectors`.
    pub phrase: &'static str,
}

inventory::collect!(Instruction);

/// How many calls of one tool one person may make in an hour, registered by
/// the gear that serves the tool, beside its [`ToolSet`]: a guard against an
/// agent calling in a loop (ADR-0079 §4). The tool counts a call with
/// [`Api::take`]; studio-mcp builds its [`Limits`] from every registration,
/// and the deployment may set another number per tool. studio-mcp names no
/// tool.
pub struct ToolLimit {
    /// The tool's name, as its [`Tool::name`] and its [`Api::take`] say it.
    pub tool: &'static str,
    /// Calls one person may make in an hour; `0` for no limit.
    pub per_hour: u32,
}

inventory::collect!(ToolLimit);

/// Every tool's limit the linked gears register.
pub fn tool_limits() -> impl Iterator<Item = &'static ToolLimit> {
    inventory::iter::<ToolLimit>.into_iter()
}

/// One tool an agent can call. The gear that owns the routes it uses declares
/// it, next to them (`<gear>/mcp.rs`), and registers it as part of its
/// [`ToolSet`]; `studio-mcp` only collects them.
pub struct Tool {
    /// The name the agent calls it by: `<area>_<what>`, snake case.
    pub name: &'static str,
    /// Written for the agent: what it answers, when to call it, what it does
    /// not do. This text is the whole of what the agent knows about the tool.
    pub description: &'static str,
    /// The JSON Schema of the arguments.
    pub input_schema: fn() -> Value,
    /// What a call does to Studio, told to the agent as MCP's annotations so
    /// it can ask its person before a change.
    pub effect: Effect,
    /// May still change shape or go away; said first in the description.
    pub experimental: bool,
    pub run: Run,
}

/// What a tool call does to what Studio holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Reads or checks; changes nothing a person sees.
    Read,
    /// Adds to what is there, and can be undone.
    Write,
    /// Changes or removes what is there. Still undoable where the owner
    /// records a version, but the agent should say what it will do first.
    Destructive,
}

impl Effect {
    /// MCP's tool annotations (`readOnlyHint` and the rest).
    pub fn annotations(self) -> Value {
        json!({
            "readOnlyHint": self == Effect::Read,
            "destructiveHint": self == Effect::Destructive,
            "idempotentHint": self == Effect::Read,
            "openWorldHint": false,
        })
    }
}

/// How a call becomes REST requests.
pub enum Run {
    /// `GET path`. Each `{name}` in the path is filled from the argument of
    /// that name; every other argument is a query parameter.
    Get(&'static str),
    /// `POST path`, the arguments as the JSON body, except those named in
    /// `query`, which go in the query string.
    Post {
        path: &'static str,
        query: &'static [&'static str],
    },
    /// `PUT path`, the arguments as the JSON body, except those named in
    /// `query`, which go in the query string.
    Put {
        path: &'static str,
        query: &'static [&'static str],
    },
    /// `PATCH path`, `{name}`s from the arguments, the rest as the JSON body.
    Patch(&'static str),
    /// `DELETE path`, `{name}`s from the arguments, every other argument a
    /// query parameter; no body is sent.
    Delete(&'static str),
    /// Anything that is more than one request (a submit and its wait).
    Custom(fn(Api, Map<String, Value>) -> ToolFuture),
}

pub type ToolFuture = Pin<Box<dyn Future<Output = Result<Value, ToolError>> + Send>>;

/// A call that did not answer: said to the agent as the tool's result, with
/// `isError`, so it can read why and correct the call (MCP's tool errors).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError(pub String);

impl ToolError {
    pub fn new(why: impl Into<String>) -> Self {
        Self(why.into())
    }
}

/// The client and the gateway URL the tools use, once studio-mcp has started.
static SELF_API: OnceLock<(reqwest::Client, String)> = OnceLock::new();

/// Said once, by the core's studio-mcp when it starts: the client and the
/// gateway's URL (with its prefix) [`api_as`] answers with. A second call is
/// ignored.
pub fn set_self_api(client: reqwest::Client, api_url: String) {
    let _ = SELF_API.set((client, api_url));
}

/// This backend's REST API as the caller of a request, for a gear that
/// composes an answer from other gears' routes the way the portal composed
/// it (a project's status, a person's Inbox): the caller's own
/// `Authorization` header is sent on, so every route's checks apply as they
/// would to the portal and the composed answer shows no more than they do.
/// `None` while studio-mcp has not started (it holds the gateway's address)
/// or the request came without the header.
pub fn api_as(authorization: Option<HeaderValue>) -> Option<Api> {
    let (client, url) = SELF_API.get()?;
    Some(Api::new(client.clone(), url, Some(authorization?)))
}

/// The backend's REST API, as one caller.
#[derive(Clone)]
pub struct Api {
    client: reqwest::Client,
    /// `http://127.0.0.1:8090/cf`: the gateway, with its prefix, no slash.
    base: String,
    /// The caller's own `Authorization` header, sent on unchanged.
    auth: Option<HeaderValue>,
    /// Who is calling, for the limits; and the limits.
    who: String,
    limits: Option<Arc<Limits>>,
    /// The channel said on every request ([`crate::audit::CHANNEL_HEADER`]):
    /// `mcp` from the MCP endpoint; none for a gear composing an answer,
    /// which passes on what its own request said.
    channel: Option<crate::audit::Channel>,
    /// The tool making the calls, said with the `mcp` channel.
    tool: Option<&'static str>,
}

/// How much of a failed answer is passed to the agent.
const MAX_ERROR_CHARS: usize = 4000;

impl Api {
    pub fn new(client: reqwest::Client, base: &str, auth: Option<HeaderValue>) -> Self {
        Self {
            client,
            base: base.trim_end_matches('/').to_owned(),
            auth,
            who: String::new(),
            limits: None,
            channel: None,
            tool: None,
        }
    }

    /// The same API, saying `channel` on every request it sends: the MCP
    /// endpoint's is `mcp` (ADR-0092 D3). What the request says, not proof.
    pub fn via(mut self, channel: crate::audit::Channel) -> Self {
        self.channel = Some(channel);
        self
    }

    /// The same API, naming `tool` as the one making the calls.
    pub fn for_tool(mut self, tool: &'static str) -> Self {
        self.tool = Some(tool);
        self
    }

    /// The same API, counting `who`'s calls against `limits`.
    pub fn acting_for(mut self, who: String, limits: Arc<Limits>) -> Self {
        self.who = who;
        self.limits = Some(limits);
        self
    }

    /// Who is calling: the subject id, for the record of each call.
    pub fn who(&self) -> &str {
        &self.who
    }

    /// Count one `what` for the caller, or say when it may be tried again.
    pub fn take(&self, what: &'static str) -> Result<(), ToolError> {
        let Some(limits) = &self.limits else {
            return Ok(());
        };
        limits.take(&self.who, what, Instant::now()).map_err(|wait| {
            ToolError::new(format!(
                "you have reached the limit of {} `{what}` calls an hour; try again in {} minutes",
                limits.per_hour(what),
                wait.as_secs().div_ceil(60).max(1)
            ))
        })
    }

    pub async fn get(&self, path: &str, query: &[(String, String)]) -> Result<Value, ToolError> {
        self.send(self.client.get(self.url(path)).query(query))
            .await
    }

    pub async fn post(
        &self,
        path: &str,
        query: &[(String, String)],
        body: &Value,
    ) -> Result<Value, ToolError> {
        self.send(self.client.post(self.url(path)).query(query).json(body))
            .await
    }

    pub async fn put(
        &self,
        path: &str,
        query: &[(String, String)],
        body: &Value,
    ) -> Result<Value, ToolError> {
        self.send(self.client.put(self.url(path)).query(query).json(body))
            .await
    }

    pub async fn patch(&self, path: &str, body: &Value) -> Result<Value, ToolError> {
        self.send(self.client.patch(self.url(path)).json(body))
            .await
    }

    pub async fn delete(&self, path: &str, query: &[(String, String)]) -> Result<Value, ToolError> {
        self.send(self.client.delete(self.url(path)).query(query))
            .await
    }

    /// `GET`, answering the status with the body whatever the status: for a
    /// tool to which a refusal is an answer (404: nothing there yet).
    pub async fn get_answer(
        &self,
        path: &str,
        query: &[(String, String)],
    ) -> Result<Answer, ToolError> {
        self.exchange(self.client.get(self.url(path)).query(query))
            .await
    }

    /// `POST`, answering the status with the body whatever the status: for a
    /// tool to which a refusal is an answer (409: saved against a stale base).
    pub async fn post_answer(
        &self,
        path: &str,
        query: &[(String, String)],
        body: &Value,
    ) -> Result<Answer, ToolError> {
        self.exchange(self.client.post(self.url(path)).query(query).json(body))
            .await
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// What the request says of itself for the audit (ADR-0092 D6): this
    /// API's channel and tool, or what the request being served said; that
    /// request's correlation id, so the events of both read together; and
    /// the client's label and the IDE session it named, passed on, so a
    /// tool's calls read with the client and session that made them (#1308).
    fn said(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        use crate::audit::{
            CHANNEL_HEADER, CLIENT_HEADER, Channel, REQUEST_ID_HEADER, RequestFacts,
            SESSION_HEADER, TOOL_HEADER,
        };
        let facts = RequestFacts::current();
        let (channel, tool) = match self.channel {
            Some(channel) => (channel, self.tool.map(str::to_owned)),
            None => facts
                .as_ref()
                .map_or((Channel::Unknown, None), |f| (f.channel, f.tool.clone())),
        };
        let mut req = req;
        if !matches!(channel, Channel::Unknown | Channel::Service) {
            req = req.header(CHANNEL_HEADER, channel.as_str());
            if let Some(tool) = tool.filter(|_| channel == Channel::Mcp) {
                req = req.header(TOOL_HEADER, tool);
            }
        }
        if let Some(facts) = facts {
            if let Some(correlation) = facts.correlation {
                req = req.header(REQUEST_ID_HEADER, correlation);
            }
            if let Some(client) = facts.client_label {
                req = req.header(CLIENT_HEADER, client);
            }
            if let Some(session) = facts.session {
                req = req.header(SESSION_HEADER, session);
            }
        }
        req
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Value, ToolError> {
        let answer = self.exchange(req).await?;
        if !answer.ok() {
            return Err(answer.refusal());
        }
        Ok(answer.body)
    }

    async fn exchange(&self, req: reqwest::RequestBuilder) -> Result<Answer, ToolError> {
        let req = match &self.auth {
            Some(auth) => req.header(axum::http::header::AUTHORIZATION, auth.clone()),
            None => req,
        };
        let req = self.said(req);
        let res = req
            .send()
            .await
            .map_err(|e| ToolError::new(format!("Studio did not answer: {e}")))?;
        let status = res.status().as_u16();
        let text = res.text().await.unwrap_or_default();
        Ok(Answer::new(status, text))
    }
}

/// A route's answer, refusal or not.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub status: u16,
    /// The body as JSON; a body that is not JSON as a string; none as null.
    pub body: Value,
    text: String,
}

impl Answer {
    pub fn new(status: u16, text: String) -> Self {
        let body = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text.clone()))
        };
        Self { status, body, text }
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The refusal, in the words the route used, as any tool reports it.
    pub fn refusal(&self) -> ToolError {
        ToolError::new(refusal(self.status, &self.text))
    }
}

/// A failed precondition's own sentences: each violation as `TYPE: description`.
/// Its `detail` is only "Operation precondition not met" (docs/errors-catalog.md).
fn violations(v: &Value) -> Option<String> {
    let said: Vec<String> = v
        .pointer("/context/violations")?
        .as_array()?
        .iter()
        .filter_map(|x| {
            let description = x.get("description")?.as_str()?.trim();
            if description.is_empty() {
                return None;
            }
            Some(
                match x
                    .get("type")
                    .or_else(|| x.get("type_"))
                    .and_then(Value::as_str)
                {
                    Some(kind) if !kind.is_empty() => format!("{kind}: {description}"),
                    _ => description.to_owned(),
                },
            )
        })
        .collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// A type not installed where the call acts (ADR-0070 §4): the not-found's
/// resource is `DOMAIN_TYPE_NOT_INSTALLED:<kit>`, which its `detail` does not
/// repeat. Said first, as `KIT_NOT_INSTALLED (kit k)` is, so an agent reads
/// the code and the kit to install (`kits_describe`). A dormant type's
/// refusal is a violation and says its code already.
fn with_type_absence(body: &str, said: String) -> String {
    const CODE: &str = crate::model::DOMAIN_TYPE_NOT_INSTALLED;
    if said.contains(CODE) {
        return said;
    }
    let Some(at) = body.find(&format!("{CODE}:")) else {
        return said;
    };
    let kit: String = body[at + CODE.len() + 1..]
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if kit.is_empty() {
        format!("{CODE}: {said}")
    } else {
        format!("{CODE} (kit {kit}): {said}")
    }
}

/// A route's refusal, in the words the route used: a failed precondition's
/// violations, else the problem's `detail` and its field violations when it
/// has them, the body as it came otherwise.
fn refusal(status: u16, body: &str) -> String {
    let said = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            if let Some(said) = violations(&v) {
                return Some(said);
            }
            let detail = v
                .get("detail")
                .or_else(|| v.get("message"))
                .or_else(|| v.get("title"))
                .and_then(Value::as_str)?
                .to_owned();
            Some(
                match v
                    .get("errors")
                    .or_else(|| v.get("field_violations"))
                    .or_else(|| v.pointer("/context/field_violations"))
                {
                    Some(more) if !more.is_null() => format!("{detail} {more}"),
                    _ => detail,
                },
            )
        })
        .unwrap_or_else(|| body.trim().to_owned());
    let said = with_type_absence(body, said);
    let mut said: String = said.chars().take(MAX_ERROR_CHARS).collect();
    if said.is_empty() {
        said = "no detail".to_owned();
    }
    format!("Studio answered {status}: {said}")
}

/// Run one tool with the arguments the agent sent.
pub async fn call(tool: &Tool, api: Api, args: Map<String, Value>) -> Result<Value, ToolError> {
    // Every request the tool makes names it, for the audit (ADR-0092 D10).
    let api = api.for_tool(tool.name);
    if let Run::Custom(run) = &tool.run {
        return run(api, args).await;
    }
    let req = request(&tool.run, args)?;
    match req.method {
        Method::Get => api.get(&req.path, &req.query).await,
        Method::Post => api.post(&req.path, &req.query, &req.body).await,
        Method::Put => api.put(&req.path, &req.query, &req.body).await,
        Method::Patch => api.patch(&req.path, &req.body).await,
        Method::Delete => api.delete(&req.path, &req.query).await,
    }
}

/// The method of the request a [`Run`] sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

/// The one request a [`Run`] other than `Custom` makes of the arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub query: Vec<(String, String)>,
    /// `null` for a request without a body.
    pub body: Value,
}

/// What `run` sends for `args`, without sending it. `Custom` makes no one
/// request and is refused.
pub fn request(run: &Run, args: Map<String, Value>) -> Result<Request, ToolError> {
    let (method, template, in_query): (Method, &str, Option<&[&str]>) = match run {
        Run::Get(path) => (Method::Get, path, None),
        Run::Delete(path) => (Method::Delete, path, None),
        Run::Post { path, query } => (Method::Post, path, Some(query)),
        Run::Put { path, query } => (Method::Put, path, Some(query)),
        Run::Patch(path) => (Method::Patch, path, Some(&[])),
        Run::Custom(_) => {
            return Err(ToolError::new("this tool makes more than one request"));
        }
    };
    let (path, mut rest) = fill_path(template, args)?;
    // Without a body every other argument is a query parameter; with one,
    // only those named.
    let Some(names) = in_query else {
        return Ok(Request {
            method,
            path,
            query: query_pairs(&rest),
            body: Value::Null,
        });
    };
    let mut q = Map::new();
    for name in names {
        if let Some(v) = rest.remove(*name) {
            q.insert((*name).to_owned(), v);
        }
    }
    Ok(Request {
        method,
        path,
        query: query_pairs(&q),
        body: Value::Object(rest),
    })
}

/// How many of a kind of call one person may make in an hour, counted per
/// replica: a guard against an agent calling in a loop, not a quota.
pub struct Limits {
    per_hour: HashMap<&'static str, u32>,
    seen: Mutex<HashMap<(String, &'static str), VecDeque<Instant>>>,
}

const HOUR: Duration = Duration::from_secs(3600);

impl Limits {
    /// `0` means no limit for that kind.
    pub fn new(per_hour: impl IntoIterator<Item = (&'static str, u32)>) -> Self {
        Self {
            per_hour: per_hour.into_iter().filter(|(_, n)| *n > 0).collect(),
            seen: Mutex::new(HashMap::new()),
        }
    }

    pub fn per_hour(&self, what: &str) -> u32 {
        self.per_hour.get(what).copied().unwrap_or(0)
    }

    /// Count one call at `now`, or answer how long until one is allowed.
    pub fn take(&self, who: &str, what: &'static str, now: Instant) -> Result<(), Duration> {
        let Some(&limit) = self.per_hour.get(what) else {
            return Ok(());
        };
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let calls = seen.entry((who.to_owned(), what)).or_default();
        while calls
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= HOUR)
        {
            calls.pop_front();
        }
        if calls.len() >= limit as usize {
            let oldest = calls.front().copied().unwrap_or(now);
            return Err(HOUR.saturating_sub(now.saturating_duration_since(oldest)));
        }
        calls.push_back(now);
        Ok(())
    }
}

/// `/types/{id}` with `id` taken out of the arguments and put in the path.
pub fn fill_path(
    template: &str,
    mut args: Map<String, Value>,
) -> Result<(String, Map<String, Value>), ToolError> {
    let mut path = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let close = rest[open..]
            .find('}')
            .map(|c| open + c)
            .ok_or_else(|| ToolError::new(format!("bad path template {template}")))?;
        let name = &rest[open + 1..close];
        let value = args
            .remove(name)
            .and_then(|v| match v {
                Value::String(s) => Some(s),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| ToolError::new(format!("`{name}` is required")))?;
        path.push_str(&rest[..open]);
        path.push_str(&encode_segment(&value));
        rest = &rest[close + 1..];
    }
    path.push_str(rest);
    Ok((path, args))
}

/// Arguments as query parameters: a list repeats its key, an object is sent
/// as JSON, null is left out.
pub fn query_pairs(args: &Map<String, Value>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (key, value) in args {
        match value {
            Value::Null => {}
            Value::Array(items) => {
                out.extend(items.iter().map(|v| (key.clone(), scalar(v))));
            }
            v => out.push((key.clone(), scalar(v))),
        }
    }
    out
}

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// One path segment, percent-encoded: everything but RFC 3986's unreserved
/// characters, so an id cannot add a segment or a query.
fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A text argument that must be there and not blank.
pub fn required_text(args: &Map<String, Value>, name: &str) -> Result<String, ToolError> {
    optional_text(args, name).ok_or_else(|| ToolError::new(format!("`{name}` is required")))
}

/// A text argument, when it is given and not blank.
pub fn optional_text(args: &Map<String, Value>, name: &str) -> Option<String> {
    match args.get(name)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The `project_id` argument, as every project tool describes it.
pub fn project_id() -> Value {
    json!({ "type": "string",
        "description": "The project: the id in the portal's address of that project (its tenant id)." })
}

/// For a gear's tests: the request the tool called `name` in `tools` sends
/// for `args`.
#[cfg(any(test, feature = "test-support"))]
pub fn request_of(tools: &[Tool], name: &str, args: Value) -> Request {
    let tool = tools
        .iter()
        .find(|t| t.name == name)
        .unwrap_or_else(|| panic!("no tool {name}"));
    let args = args.as_object().cloned().unwrap_or_default();
    request(&tool.run, args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
}

/// A poll interval and a deadline, for a tool that waits.
pub async fn pause(d: Duration) {
    tokio::time::sleep(d).await;
}

/// `{"type":"object","properties":…,"required":[…]}` without the noise.
pub fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn sent(api: &Api) -> reqwest::Request {
        api.said(reqwest::Client::new().get("http://127.0.0.1:1/cf/x"))
            .build()
            .unwrap()
    }

    #[test]
    fn the_mcp_endpoints_calls_say_their_channel_and_tool() {
        use crate::audit::{CHANNEL_HEADER, Channel, TOOL_HEADER};
        let api = Api::new(reqwest::Client::new(), "http://127.0.0.1:1/cf", None)
            .via(Channel::Mcp)
            .for_tool("kits_list");
        let req = sent(&api);
        assert_eq!(req.headers()[CHANNEL_HEADER], "mcp");
        assert_eq!(req.headers()[TOOL_HEADER], "kits_list");
        // A gear's own call outside any request says nothing.
        let req = sent(&Api::new(
            reqwest::Client::new(),
            "http://127.0.0.1:1/cf",
            None,
        ));
        assert!(req.headers().get(CHANNEL_HEADER).is_none());
    }

    #[tokio::test]
    async fn a_composed_answer_passes_on_what_its_request_said() {
        use crate::audit::{CHANNEL_HEADER, REQUEST_ID_HEADER, RequestFacts};
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(CHANNEL_HEADER, HeaderValue::from_static("ui"));
        headers.insert(REQUEST_ID_HEADER, HeaderValue::from_static("req-1"));
        let facts = RequestFacts::from_request(&headers, None);
        let api = Api::new(reqwest::Client::new(), "http://127.0.0.1:1/cf", None);
        let req = facts.scope(async { sent(&api) }).await;
        assert_eq!(req.headers()[CHANNEL_HEADER], "ui");
        assert_eq!(req.headers()[REQUEST_ID_HEADER], "req-1");
    }

    #[test]
    fn a_path_argument_is_taken_out_and_encoded() {
        let (path, rest) = fill_path(
            "/studio-domain-model/v1/types/{id}",
            map(json!({"id": "a/b c", "x": 1})),
        )
        .unwrap();
        assert_eq!(path, "/studio-domain-model/v1/types/a%2Fb%20c");
        assert_eq!(rest, map(json!({"x": 1})));
    }

    #[test]
    fn a_put_sends_the_named_arguments_in_the_query_and_the_rest_as_the_body() {
        let req = request(
            &Run::Put {
                path: "/s/{key}",
                query: &["project_id"],
            },
            map(json!({"key": "K", "project_id": "p", "value": "v"})),
        )
        .unwrap();
        assert_eq!(req.method, Method::Put);
        assert_eq!(req.path, "/s/K");
        assert_eq!(req.query, vec![("project_id".to_owned(), "p".to_owned())]);
        assert_eq!(req.body, json!({"value": "v"}));
    }

    #[test]
    fn a_delete_sends_what_is_not_in_the_path_as_the_query() {
        let req = request(
            &Run::Delete("/s/{key}"),
            map(json!({"key": "K", "project_id": "p"})),
        )
        .unwrap();
        assert_eq!(req.method, Method::Delete);
        assert_eq!(req.query, vec![("project_id".to_owned(), "p".to_owned())]);
        assert_eq!(req.body, Value::Null);
    }

    #[test]
    fn an_answer_reads_its_body_and_says_its_refusal() {
        let a = Answer::new(409, r#"{"message":"stale"}"#.to_owned());
        assert!(!a.ok());
        assert_eq!(a.body["message"], "stale");
        assert_eq!(a.refusal(), ToolError::new("Studio answered 409: stale"));
        assert_eq!(Answer::new(204, String::new()).body, Value::Null);
    }

    #[test]
    fn a_text_argument_is_trimmed_and_blank_is_absent() {
        let args = map(json!({"a": " x ", "b": "  ", "n": 3}));
        assert_eq!(optional_text(&args, "a").as_deref(), Some("x"));
        assert_eq!(optional_text(&args, "b"), None);
        assert_eq!(optional_text(&args, "n").as_deref(), Some("3"));
        assert_eq!(
            required_text(&args, "b").unwrap_err(),
            ToolError::new("`b` is required")
        );
    }

    #[test]
    fn a_missing_path_argument_is_named() {
        let err = fill_path("/t/{id}", Map::new()).unwrap_err();
        assert_eq!(err, ToolError::new("`id` is required"));
    }

    #[test]
    fn a_list_repeats_its_key_and_null_is_left_out() {
        let pairs = query_pairs(&map(json!({"path": ["a", "b"], "n": 2, "z": null})));
        assert_eq!(
            pairs,
            vec![
                ("n".to_owned(), "2".to_owned()),
                ("path".to_owned(), "a".to_owned()),
                ("path".to_owned(), "b".to_owned()),
            ]
        );
    }

    #[test]
    fn a_limit_counts_per_person_and_frees_up_after_an_hour() {
        let limits = Limits::new([("spec_check", 2), ("free", 0)]);
        let t0 = Instant::now();
        assert!(limits.take("ann", "spec_check", t0).is_ok());
        assert!(limits.take("ann", "spec_check", t0).is_ok());
        let wait = limits.take("ann", "spec_check", t0 + Duration::from_secs(600));
        assert_eq!(wait, Err(Duration::from_secs(3000)));
        assert!(limits.take("bob", "spec_check", t0).is_ok());
        assert!(limits.take("ann", "spec_check", t0 + HOUR).is_ok());
        for _ in 0..10 {
            assert!(limits.take("ann", "free", t0).is_ok());
        }
    }

    #[test]
    fn only_a_read_is_read_only_and_only_a_change_is_destructive() {
        assert_eq!(Effect::Read.annotations()["readOnlyHint"], true);
        assert_eq!(Effect::Write.annotations()["readOnlyHint"], false);
        assert_eq!(Effect::Write.annotations()["destructiveHint"], false);
        assert_eq!(Effect::Destructive.annotations()["destructiveHint"], true);
    }

    #[test]
    fn a_refusal_says_what_the_route_said() {
        assert_eq!(
            refusal(400, r#"{"title":"Bad","detail":"type `x` is unknown"}"#),
            "Studio answered 400: type `x` is unknown"
        );
        assert_eq!(
            refusal(502, "gateway down"),
            "Studio answered 502: gateway down"
        );
        assert_eq!(refusal(500, ""), "Studio answered 500: no detail");
    }

    #[test]
    fn a_type_not_installed_says_its_code_and_kit_and_a_dormant_one_its_violation() {
        let body = serde_json::json!({
            "title": "Not Found",
            "detail": "`report` comes with kit `org-reports`, which is not installed in this organization",
            "context": {"resource_type": "DOMAIN_TYPE_NOT_INSTALLED:org-reports"}
        });
        assert_eq!(
            refusal(404, &body.to_string()),
            "Studio answered 404: DOMAIN_TYPE_NOT_INSTALLED (kit org-reports): `report` comes with \
             kit `org-reports`, which is not installed in this organization"
        );
        let dormant = serde_json::json!({
            "detail": "Operation precondition not met",
            "context": {"violations": [{"type": "DOMAIN_TYPE_DORMANT", "subject": "org-reports",
                "description": "`report` was left by kit `org-reports`"}]}
        });
        assert_eq!(
            refusal(400, &dormant.to_string()),
            "Studio answered 400: DOMAIN_TYPE_DORMANT: `report` was left by kit `org-reports`"
        );
    }

    #[test]
    fn a_failed_precondition_says_its_violations_not_the_generic_detail() {
        let body = serde_json::json!({
            "title": "Failed Precondition",
            "detail": "Operation precondition not met",
            "context": {"violations": [
                {"type": "ENVIRONMENT_RESEARCH_UNREACHABLE", "subject": "environment",
                 "description": "Constructor Research cannot be reached"},
                {"subject": "x", "description": " "}
            ]}
        });
        assert_eq!(
            refusal(400, &body.to_string()),
            "Studio answered 400: ENVIRONMENT_RESEARCH_UNREACHABLE: Constructor Research cannot be reached"
        );
        let empty = serde_json::json!({"detail": "Operation precondition not met",
            "context": {"violations": []}});
        assert_eq!(
            refusal(400, &empty.to_string()),
            "Studio answered 400: Operation precondition not met"
        );
    }
}
