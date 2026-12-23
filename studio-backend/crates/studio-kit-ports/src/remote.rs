//! A kit gear out of process (studio-kits §3.23 step 3; ADR-0077 §5 and
//! Amendment 4): the kit-runtime port's [`KitObjects`] and [`ProjectAccess`]
//! answered by Studio over REST ([`crate::runtime_api`]), so a kit's function
//! runs beside Studio as it runs inside it. Feature `remote`.
//!
//! **Proofs out of process.** Inside Studio a [`Reached`] or a [`KitScope`] is
//! made by the core only, with the process's one [`Voucher`]. A gear's process
//! has one voucher too: [`crate::oop::run`] takes it before the kit's code
//! runs and does not start when something took it first, so the kit's code
//! cannot make a proof here either. `run` hands it to this module, which
//! makes a proof only from Studio's answer: [`RemoteAccess`] asks Studio's
//! reach route as the caller, checks that the answer names the tenant and
//! the subject it asked about, and only then vouches. A gear's proof is never
//! for a tenant Studio did not confirm for that caller.
//!
//! **Studio is the authority, not the proof.** A proof here is the kit code's
//! convenience. Every call that acts in a tenant sends the caller's own token
//! and the ids, never the proof, and Studio's route proves again that the
//! caller reaches the tenant before it acts. The gear's platform-plane token
//! goes with every call too, and Studio holds it to the gear's kit
//! ([`crate::runtime_api::KitGearCheck`]). A gear that forged a proof, or
//! replayed its caller's token with ids of its own choosing, would reach
//! nothing its caller does not, and act for no kit but its own.
//!
//! **The gear's token** is read from a file, the projected service-account
//! token its deployment mounts ([`DEFAULT_GEAR_TOKEN_FILE`], re-read as the
//! kubelet rotates it), or from an environment variable. Reading it needs no
//! Kubernetes client, so this crate does not link the toolkit's `k8s-auth`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::Method;
use secrecy::ExposeSecret;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use toolkit::api::canonical_prelude::*;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::claims::KIT_NOT_INSTALLED;
use crate::model::{DOMAIN_TYPE_DORMANT, DOMAIN_TYPE_NOT_INSTALLED, TypeAbsence};
use crate::reach::{NotReached, Reached, Voucher};
use crate::runtime::{
    DOMAIN_EDIT_REQUIRED, KitHost, KitObject, KitObjects, KitScope, ProjectAccess, Refusal,
};
use crate::runtime_api::{
    ANY_OF_SEPARATOR, GEAR_TOKEN_HEADER, KitRuntimeObjectDto, KitRuntimeObjectListDto,
    KitRuntimeProjectListDto, KitRuntimeReachDto, KitRuntimeScopeDto, OBJECTS_PATH,
    PROJECT_OBJECT_PATH, PROJECTS_PATH, REACH_PATH, SCOPE_PATH,
};

/// The resource a kit gear's refusals name: studio-kits', as a kit
/// function's refusals inside Studio do.
#[resource_error(gts_id!("cf.studio.kits.registry.v1~"))]
pub struct KitRuntimeError;

/// Where a gear's deployment mounts its projected platform-plane token.
pub const DEFAULT_GEAR_TOKEN_FILE: &str = "/var/run/secrets/studio/platform-plane/token";
/// Studio's REST API, with the gateway's prefix ([`RemoteConfig::api_url`]).
pub const API_URL_ENV: &str = "STUDIO_API_URL";
/// A file holding the gear's platform-plane token, in place of
/// [`DEFAULT_GEAR_TOKEN_FILE`].
pub const GEAR_TOKEN_FILE_ENV: &str = "STUDIO_KIT_GEAR_TOKEN_FILE";
/// The gear's platform-plane token itself; when set, it is read in place of
/// any file.
pub const GEAR_TOKEN_ENV: &str = "STUDIO_KIT_GEAR_TOKEN";

/// How long a token read from a file is used before the file is read again.
const REREAD: Duration = Duration::from_secs(60);
const DEFAULT_TIMEOUT_SECS: u64 = 10;

/// Where the gear's platform-plane token comes from.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GearTokenSource {
    /// A file holding it, read again every minute; a failed read keeps the
    /// token read before.
    File(PathBuf),
    /// An environment variable holding it, read at each call.
    Env(String),
}

/// How a gear reaches Studio.
#[derive(Clone, Debug, Deserialize)]
pub struct RemoteConfig {
    /// Studio's REST API, with the gateway's prefix and without a trailing
    /// slash: `http://<studio backend>:<port>/cf`.
    pub api_url: String,
    /// Where the gear's platform-plane token is read.
    #[serde(default = "default_gear_token")]
    pub gear_token: GearTokenSource,
    /// How long one call to Studio may take, in seconds.
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_gear_token() -> GearTokenSource {
    GearTokenSource::File(PathBuf::from(DEFAULT_GEAR_TOKEN_FILE))
}

fn default_timeout_secs() -> u64 {
    DEFAULT_TIMEOUT_SECS
}

impl RemoteConfig {
    pub fn new(api_url: impl Into<String>, gear_token: GearTokenSource) -> Self {
        Self {
            api_url: api_url.into(),
            gear_token,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }

    /// From the environment: [`API_URL_ENV`], and the token from
    /// [`GEAR_TOKEN_ENV`] when it is set, else the file [`GEAR_TOKEN_FILE_ENV`]
    /// names, else [`DEFAULT_GEAR_TOKEN_FILE`].
    pub fn from_env() -> anyhow::Result<Self> {
        let api_url = std::env::var(API_URL_ENV).map_err(|_| {
            anyhow::anyhow!("{API_URL_ENV} is not set: the gear cannot tell where Studio is")
        })?;
        let gear_token = if std::env::var_os(GEAR_TOKEN_ENV).is_some() {
            GearTokenSource::Env(GEAR_TOKEN_ENV.to_owned())
        } else {
            GearTokenSource::File(
                std::env::var_os(GEAR_TOKEN_FILE_ENV)
                    .map_or_else(|| PathBuf::from(DEFAULT_GEAR_TOKEN_FILE), PathBuf::from),
            )
        };
        Ok(Self::new(api_url, gear_token))
    }
}

/// The gear's platform-plane token, as its source has it now.
#[derive(Clone)]
struct GearToken {
    source: GearTokenSource,
    read: Arc<Mutex<Option<(Instant, String)>>>,
}

impl GearToken {
    fn new(source: GearTokenSource) -> Self {
        Self {
            source,
            read: Arc::default(),
        }
    }

    fn current(&self) -> Result<String, String> {
        match &self.source {
            GearTokenSource::Env(var) => std::env::var(var)
                .ok()
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .ok_or_else(|| format!("{var} holds no platform-plane token")),
            GearTokenSource::File(path) => {
                let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some((at, token)) = read.as_ref()
                    && at.elapsed() < REREAD
                {
                    return Ok(token.clone());
                }
                match std::fs::read_to_string(path) {
                    Ok(text) if !text.trim().is_empty() => {
                        let token = text.trim().to_owned();
                        *read = Some((Instant::now(), token.clone()));
                        Ok(token)
                    }
                    // A failed or empty read keeps the token read before, as
                    // the toolkit's own reader of a projected token does.
                    _ => read.as_ref().map(|(_, t)| t.clone()).ok_or_else(|| {
                        format!(
                            "no platform-plane token could be read from {}",
                            path.display()
                        )
                    }),
                }
            }
        }
    }
}

/// Why a call did not reach an answer.
#[derive(Debug)]
enum Failure {
    /// The caller's context carries no token to send on.
    NoCallerToken,
    /// The gear's own token could not be read.
    NoGearToken(String),
    /// Studio did not answer.
    Unreachable(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoCallerToken => f.write_str("the caller's context carries no token to send on"),
            Self::NoGearToken(why) => write!(f, "the gear's platform-plane token: {why}"),
            Self::Unreachable(why) => write!(f, "Studio did not answer: {why}"),
        }
    }
}

/// Studio's answer: its status and its body as JSON.
#[derive(Debug)]
struct Answer {
    status: u16,
    body: Value,
}

impl Answer {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    fn detail(&self) -> String {
        self.body
            .get("detail")
            .and_then(Value::as_str)
            .map_or_else(|| self.body.to_string(), str::to_owned)
    }

    fn context(&self, key: &str) -> Option<String> {
        self.body
            .pointer(&format!("/context/{key}"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    fn decode<T: DeserializeOwned>(self) -> Result<T, String> {
        serde_json::from_value(self.body)
            .map_err(|e| format!("Studio's answer does not read as expected: {e}"))
    }
}

/// Studio's REST API, as a kit gear calls it: every call as a caller, with
/// the caller's token and the gear's own.
#[derive(Clone)]
pub struct StudioApi {
    client: reqwest::Client,
    base: String,
    gear: GearToken,
}

impl StudioApi {
    /// The API `config` names. Refused when its URL is not an `http` or
    /// `https` URL, or the client cannot be built.
    pub fn new(config: &RemoteConfig) -> anyhow::Result<Self> {
        let base = config.api_url.trim().trim_end_matches('/').to_owned();
        let url = reqwest::Url::parse(&base)
            .map_err(|e| anyhow::anyhow!("Studio's API URL `{base}` does not read: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            anyhow::bail!("Studio's API URL `{base}` is not an http or https URL with a host");
        }
        // No redirects: the gear's token is in a header of Studio's own,
        // which a redirect to another host would carry along.
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(config.timeout_secs.max(1)))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            client,
            base,
            gear: GearToken::new(config.gear_token.clone()),
        })
    }

    async fn call(
        &self,
        caller: &SecurityContext,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<Answer, Failure> {
        let bearer = caller
            .bearer_token()
            .map(|t| t.expose_secret().to_owned())
            .filter(|t| !t.is_empty())
            .ok_or(Failure::NoCallerToken)?;
        let gear = self.gear.current().map_err(Failure::NoGearToken)?;
        let mut req = self
            .client
            .request(method, format!("{}{path}", self.base))
            .query(query)
            .bearer_auth(bearer)
            .header(GEAR_TOKEN_HEADER, gear);
        if let Some(body) = body {
            req = req.json(&body);
        }
        let res = req
            .send()
            .await
            .map_err(|e| Failure::Unreachable(e.to_string()))?;
        let status = res.status().as_u16();
        let text = res
            .text()
            .await
            .map_err(|e| Failure::Unreachable(e.to_string()))?;
        let body = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        Ok(Answer { status, body })
    }

    /// A call whose refusal is the kit function's [`Refusal`].
    async fn send(
        &self,
        caller: &SecurityContext,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<Answer, Refusal> {
        let answer = self
            .call(caller, method, path, query, body)
            .await
            .map_err(failed)?;
        if answer.ok() {
            Ok(answer)
        } else {
            Err(refusal_of(&answer))
        }
    }
}

/// A call that reached no answer, as a kit function's refusal.
fn failed(failure: Failure) -> Refusal {
    match failure {
        Failure::NoCallerToken => Refusal::Internal(anyhow::anyhow!("{failure}")),
        Failure::NoGearToken(_) | Failure::Unreachable(_) => Refusal::Answered(
            CanonicalError::service_unavailable()
                .with_detail(failure.to_string())
                .create(),
        ),
    }
}

/// Studio's refusal as the kit function's. The two a function branches on
/// stay themselves (a write the PDP refused, `DOMAIN_EDIT_REQUIRED`; a kit
/// not installed, `KIT_NOT_INSTALLED`); anything else is answered as Studio
/// answered it, its problem read back into the canonical error it was. An
/// answer that is no canonical problem (a proxy's page) is answered by its
/// status alone.
fn refusal_of(answer: &Answer) -> Refusal {
    if answer.status == 403 && answer.context("reason").as_deref() == Some(DOMAIN_EDIT_REQUIRED) {
        return Refusal::Forbidden(DOMAIN_EDIT_REQUIRED);
    }
    if answer.status == 400
        && let Some([only]) = answer
            .body
            .pointer("/context/violations")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        && only.get("type").and_then(Value::as_str) == Some(KIT_NOT_INSTALLED)
        && let Some(kit) = only.get("subject").and_then(Value::as_str)
    {
        return Refusal::KitNotInstalled(kit.to_owned());
    }
    let canonical = serde_json::from_value::<Problem>(answer.body.clone())
        .ok()
        .and_then(|problem| CanonicalError::try_from(problem).ok());
    if let Some(error) = canonical {
        return Refusal::Answered(error);
    }
    let detail = answer.detail();
    match answer.status {
        400 => Refusal::Invalid(detail),
        401 => Refusal::Answered(
            CanonicalError::unauthenticated()
                .with_reason("UNAUTHENTICATED")
                .create(),
        ),
        403 => Refusal::Answered(
            KitRuntimeError::permission_denied()
                .with_reason("PERMISSION_DENIED")
                .create(),
        ),
        404 => Refusal::NotFound(String::new(), detail),
        429 | 502..=504 => Refusal::Answered(
            CanonicalError::service_unavailable()
                .with_detail(format!("Studio answered {}: {detail}", answer.status))
                .create(),
        ),
        status => Refusal::Internal(anyhow::anyhow!("Studio answered {status}: {detail}")),
    }
}

/// A kit function's refusal over REST, as a kit gear answers it: the codes
/// studio-kits answers inside Studio (`KIT_NOT_INSTALLED`,
/// `DOMAIN_EDIT_REQUIRED`, `DOMAIN_TYPE_*`, ...). What [`host`] gives the
/// function as [`KitHost::refused`].
pub fn refused(refusal: Refusal) -> CanonicalError {
    match refusal {
        Refusal::Forbidden(reason) => KitRuntimeError::permission_denied()
            .with_reason(reason)
            .create(),
        Refusal::Invalid(detail) => KitRuntimeError::invalid_argument()
            .with_constraint(detail)
            .create(),
        Refusal::NotFound(resource, detail) => KitRuntimeError::not_found(detail)
            .with_resource(resource)
            .create(),
        Refusal::KitNotInstalled(kit) => KitRuntimeError::failed_precondition()
            .with_precondition_violation(
                kit.clone(),
                format!(
                    "the kit `{kit}` is not installed where this call acts: install it for the \
                     project or its organization"
                ),
                KIT_NOT_INSTALLED,
            )
            .create(),
        Refusal::Precondition(subject, detail, kind) => KitRuntimeError::failed_precondition()
            .with_precondition_violation(subject, detail, kind)
            .create(),
        Refusal::TypeAbsent(absence) => match &absence {
            TypeAbsence::Dormant { kit, .. } => KitRuntimeError::failed_precondition()
                .with_precondition_violation(kit.clone(), absence.to_string(), DOMAIN_TYPE_DORMANT)
                .create(),
            TypeAbsence::NotInstalled { kit, .. } => {
                KitRuntimeError::not_found(absence.to_string())
                    .with_resource(format!("{DOMAIN_TYPE_NOT_INSTALLED}:{kit}"))
                    .create()
            }
        },
        Refusal::Answered(error) => error,
        Refusal::Internal(error) => {
            tracing::error!(error = %format!("{error:#}"), "a kit function failed");
            CanonicalError::internal(format!("kit function failed: {error:#}")).create()
        }
    }
}

fn internal(why: impl std::fmt::Display) -> Refusal {
    Refusal::Internal(anyhow::anyhow!("{why}"))
}

/// Whether a caller reaches a tenant, as Studio answers it: the remote
/// [`ProjectAccess`].
pub struct RemoteAccess {
    api: StudioApi,
    voucher: &'static Voucher,
}

impl RemoteAccess {
    /// Over `api`, making proofs with `voucher` (the gear's, which
    /// [`crate::oop::run`] took).
    pub fn new(api: StudioApi, voucher: &'static Voucher) -> Self {
        Self { api, voucher }
    }

    /// The proof that `ctx` reaches `tenant`, made once Studio confirmed it
    /// for this caller and this tenant. Refused when Studio refused it (or
    /// the caller has no token to ask with); unavailable when Studio could
    /// not be asked, or answered about another tenant or subject.
    pub async fn reached(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> Result<Reached, NotReached> {
        let answer = match self
            .api
            .call(
                ctx,
                Method::GET,
                REACH_PATH,
                &[("tenant_id", tenant.to_string())],
                None,
            )
            .await
        {
            Ok(answer) => answer,
            Err(Failure::NoCallerToken) => return Err(NotReached::Refused(tenant)),
            Err(failure) => return Err(NotReached::Unavailable(failure.to_string())),
        };
        match answer.status {
            200..=299 => {}
            401 | 403 | 404 => return Err(NotReached::Refused(tenant)),
            status => {
                return Err(NotReached::Unavailable(format!(
                    "Studio answered {status}: {}",
                    answer.detail()
                )));
            }
        }
        let said: KitRuntimeReachDto = answer.decode().map_err(NotReached::Unavailable)?;
        if said.tenant_id != tenant.to_string() || said.subject_id != ctx.subject_id().to_string() {
            return Err(NotReached::Unavailable(
                "Studio's answer names another tenant or subject than the one asked about"
                    .to_owned(),
            ));
        }
        Reached::vouch(self.voucher, ctx, tenant)
            .map_err(|e| NotReached::Unavailable(e.to_string()))
    }
}

#[async_trait]
impl ProjectAccess for RemoteAccess {
    async fn reach(&self, ctx: &SecurityContext, project: Uuid) -> Result<Reached, CanonicalError> {
        self.reached(ctx, project)
            .await
            .map_err(|refusal| match refusal {
                // One answer for "not yours" and "not there", as inside Studio.
                NotReached::Refused(tenant) => KitRuntimeError::not_found(format!(
                    "there is no project or organization {tenant} for this caller"
                ))
                .with_resource(tenant.to_string())
                .create(),
                NotReached::Unavailable(why) => CanonicalError::service_unavailable()
                    .with_detail(format!("whether the caller reaches it is unknown: {why}"))
                    .create(),
            })
    }
}

/// A kit's state in a project, as Studio keeps it: the remote [`KitObjects`].
pub struct RemoteObjects {
    api: StudioApi,
    voucher: &'static Voucher,
}

impl RemoteObjects {
    /// Over `api`, making scopes with `voucher` (the gear's, which
    /// [`crate::oop::run`] took).
    pub fn new(api: StudioApi, voucher: &'static Voucher) -> Self {
        Self { api, voucher }
    }
}

fn in_scope(scope: &KitScope) -> Vec<(&'static str, String)> {
    vec![
        ("kit", scope.kit().to_owned()),
        ("project_id", scope.project().to_string()),
    ]
}

#[async_trait]
impl KitObjects for RemoteObjects {
    async fn applies(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kit: &str,
    ) -> Result<Option<KitScope>, Refusal> {
        let query = [("kit", kit.to_owned()), ("project_id", project.to_string())];
        let said: KitRuntimeScopeDto = self
            .api
            .send(ctx, Method::GET, SCOPE_PATH, &query, None)
            .await?
            .decode()
            .map_err(internal)?;
        if !said.applies {
            return Ok(None);
        }
        if said.kit != kit || said.project_id != project.to_string() {
            return Err(internal(
                "Studio's scope names another kit or project than the one asked about",
            ));
        }
        let organization: Uuid = said
            .organization_id
            .as_deref()
            .and_then(|o| o.parse().ok())
            .ok_or_else(|| internal("Studio's scope names no organization"))?;
        // The caller acting in the organization Studio named for this
        // project: what every later call sends on, and Studio checks again.
        let caller = Reached::vouch(self.voucher, ctx, organization)
            .map_err(internal)?
            .acting()
            .clone();
        Ok(Some(KitScope::new(
            self.voucher,
            kit,
            organization,
            project,
            caller,
        )))
    }

    async fn project_object(&self, scope: &KitScope) -> Result<Option<Value>, Refusal> {
        let said: KitRuntimeObjectDto = self
            .api
            .send(
                scope.caller(),
                Method::GET,
                PROJECT_OBJECT_PATH,
                &in_scope(scope),
                None,
            )
            .await?
            .decode()
            .map_err(internal)?;
        Ok(said.payload)
    }

    async fn put_project_object(&self, scope: &KitScope, payload: Value) -> Result<(), Refusal> {
        self.api
            .send(
                scope.caller(),
                Method::PUT,
                PROJECT_OBJECT_PATH,
                &in_scope(scope),
                Some(json!({ "payload": payload })),
            )
            .await
            .map(|_| ())
    }

    async fn list(&self, scope: &KitScope, type_name: &str) -> Result<Vec<KitObject>, Refusal> {
        let mut query = in_scope(scope);
        query.push(("type_name", type_name.to_owned()));
        let said: KitRuntimeObjectListDto = self
            .api
            .send(scope.caller(), Method::GET, OBJECTS_PATH, &query, None)
            .await?
            .decode()
            .map_err(internal)?;
        Ok(said
            .items
            .into_iter()
            .map(|o| KitObject {
                instance_id: o.instance_id,
                payload: o.payload,
            })
            .collect())
    }

    async fn upsert(
        &self,
        scope: &KitScope,
        type_name: &str,
        key: &str,
        payload: Value,
    ) -> Result<(), Refusal> {
        let mut query = in_scope(scope);
        query.push(("type_name", type_name.to_owned()));
        query.push(("key", key.to_owned()));
        self.api
            .send(
                scope.caller(),
                Method::PUT,
                OBJECTS_PATH,
                &query,
                Some(json!({ "payload": payload })),
            )
            .await
            .map(|_| ())
    }

    async fn delete(&self, scope: &KitScope, instance_id: &str) -> Result<(), Refusal> {
        let mut query = in_scope(scope);
        query.push(("instance_id", instance_id.to_owned()));
        self.api
            .send(scope.caller(), Method::DELETE, OBJECTS_PATH, &query, None)
            .await
            .map(|_| ())
    }

    async fn projects_where(
        &self,
        reached: &Reached,
        kit: &str,
        field: &str,
        any_of: &[String],
    ) -> Result<Option<Vec<Value>>, Refusal> {
        if let Some(value) = any_of.iter().find(|v| v.contains(ANY_OF_SEPARATOR)) {
            return Err(Refusal::Invalid(format!(
                "`{value}` holds `{ANY_OF_SEPARATOR}`, which a value Studio is asked for may not"
            )));
        }
        let query = [
            ("kit", kit.to_owned()),
            ("organization_id", reached.tenant().to_string()),
            ("field", field.to_owned()),
            ("any_of", any_of.join(&ANY_OF_SEPARATOR.to_string())),
        ];
        let said: KitRuntimeProjectListDto = self
            .api
            .send(reached.caller(), Method::GET, PROJECTS_PATH, &query, None)
            .await?
            .decode()
            .map_err(internal)?;
        Ok(said.applies.then_some(said.items))
    }
}

/// What a kit's function is started with in a gear out of process: the
/// remote ports [`crate::oop::run`] put on the gear's ClientHub, the hub, and
/// [`refused`]. The same `start` a kit's function has inside Studio takes it.
pub fn host(hub: &Arc<ClientHub>) -> anyhow::Result<KitHost> {
    let objects = hub.get::<dyn KitObjects>().map_err(|_| {
        anyhow::anyhow!(
            "the kit-runtime port is not on this gear's ClientHub: start the gear with \
             studio_kit_ports::oop::run"
        )
    })?;
    let access = hub.get::<dyn ProjectAccess>().map_err(|_| {
        anyhow::anyhow!(
            "the project access port is not on this gear's ClientHub: start the gear with \
             studio_kit_ports::oop::run"
        )
    })?;
    Ok(KitHost {
        settings: None,
        objects,
        access,
        hub: Arc::clone(hub),
        refused,
    })
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;
