//! Sending the audit to an organization's SIEM (ADR-0092 D13): the formats an
//! event is written in, and the two ways it is delivered.
//!
//! - **Formats.** `ocsf` (OCSF 1.1 API Activity, class 6003), `json` (the
//!   event as the chain keeps it, its `schema` saying which version, with the
//!   chain's hash beside it) and `cef` (ArcSight CEF, for syslog). Every
//!   format carries the event's id, its organization, its `seq` and its
//!   chain hash, so a receiver deduplicates by id and can check the chain.
//! - **Webhook** (`siem-webhook`): an HTTPS `POST` of a batch of JSON lines,
//!   signed (`X-Studio-Signature: sha256=<HMAC-SHA256 of the body, keyed by
//!   the connection's token>`) and authorized with the token as a bearer, or
//!   as Splunk HEC's `Splunk <token>` with each line wrapped as an HEC event.
//! - **Syslog** (`siem-syslog`): RFC 5424 messages over TLS (RFC 5425,
//!   octet-counted framing) to the receiver's host and port.
//!
//! What a receiver answers decides what the export does next ([`SendError`]):
//! a refusal of the payload itself is the event's (it is set aside, D13's
//! dead letter); anything else (the receiver down, slow, or refusing the
//! credential) is retried with backoff and shows as lag, never as data lost.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use studio_kit_ports::connectors::ConnectionAuth;
use studio_kit_ports::connectors::HostRule;
use studio_kit_ports::url_guard::check_url;
use tokio::io::AsyncWriteExt;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::{self, ClientConfig, RootCertStore, pki_types::ServerName};

/// The webhook driver's provider key.
pub const WEBHOOK: &str = "siem-webhook";
/// The syslog driver's provider key.
pub const SYSLOG: &str = "siem-syslog";
/// The connection option naming the format.
pub const FORMAT_OPTION: &str = "format";
/// The webhook's option naming how the token is sent: `bearer` or `splunk`.
pub const AUTH_OPTION: &str = "auth";
/// The port a syslog receiver listens on over TLS when its address names
/// none (RFC 5425).
pub const SYSLOG_TLS_PORT: u16 = 6514;

/// How long one delivery may take.
const SEND_TIMEOUT: Duration = Duration::from_secs(20);

/// How an event is written for the receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Ocsf,
    Json,
    Cef,
}

impl Format {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ocsf" => Some(Self::Ocsf),
            "json" => Some(Self::Json),
            "cef" => Some(Self::Cef),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ocsf => "ocsf",
            Self::Json => "json",
            Self::Cef => "cef",
        }
    }

    /// The formats `provider` writes, its default first.
    pub fn offered(provider: &str) -> &'static [Format] {
        match provider {
            SYSLOG => &[Self::Cef, Self::Json, Self::Ocsf],
            _ => &[Self::Ocsf, Self::Json],
        }
    }
}

/// One event of a chain, as the export reads it: its place, its hash and the
/// record as kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub seq: i64,
    pub hash: String,
    pub record: Value,
}

impl Entry {
    fn text(&self, key: &str) -> Option<&str> {
        self.record.get(key).and_then(Value::as_str)
    }

    /// The event's id, as the chain keeps it.
    pub fn id(&self) -> &str {
        self.text("id").unwrap_or_default()
    }
}

/// `entry` written as `format`: one line, no line break in it.
pub fn render(format: Format, entry: &Entry) -> String {
    match format {
        Format::Json => {
            let mut record = entry.record.clone();
            if let Value::Object(map) = &mut record {
                map.insert("chain_hash".into(), Value::String(entry.hash.clone()));
            }
            record.to_string()
        }
        Format::Ocsf => ocsf(entry).to_string(),
        Format::Cef => cef(entry),
    }
}

/// OCSF's activity for an action, from its past-tense verb.
fn ocsf_activity(action: &str) -> (u8, &'static str) {
    let verb = action.rsplit('.').next().unwrap_or(action);
    let has = |words: &[&str]| {
        words
            .iter()
            .any(|w| verb.ends_with(w) || verb.starts_with(w))
    };
    if has(&[
        "created",
        "added",
        "started",
        "invited",
        "requested",
        "shared",
        "published",
    ]) {
        (1, "Create")
    } else if has(&[
        "read",
        "viewed",
        "opened",
        "asked",
        "listed",
        "exported",
        "downloaded",
    ]) {
        (2, "Read")
    } else if has(&[
        "updated", "changed", "saved", "set", "narrowed", "accepted", "decided", "moved",
    ]) {
        (3, "Update")
    } else if has(&["deleted", "removed", "revoked", "declined", "dropped"]) {
        (4, "Delete")
    } else {
        (99, "Other")
    }
}

fn epoch_ms(record: &Value) -> i64 {
    record
        .get("at")
        .and_then(Value::as_str)
        .and_then(|at| {
            time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339).ok()
        })
        .map_or(0, |t| (t.unix_timestamp_nanos() / 1_000_000) as i64)
}

/// The event as OCSF 1.1 API Activity (class 6003). What OCSF has no field
/// for is under `unmapped`, as the profile allows.
pub fn ocsf(entry: &Entry) -> Value {
    let r = &entry.record;
    let action = entry.text("action").unwrap_or_default();
    let outcome = entry.text("outcome").unwrap_or_default();
    let (activity_id, activity) = ocsf_activity(action);
    let (status_id, status) = match outcome {
        "done" => (1, "Success"),
        "refused" | "failed" => (2, "Failure"),
        _ => (0, "Unknown"),
    };
    let severity_id = match outcome {
        "refused" | "failed" => 3,
        _ => 1,
    };
    let mut user = Map::new();
    user.insert("uid".into(), r.get("actor").cloned().unwrap_or(Value::Null));
    if let Some(person) = entry.text("person") {
        user.insert("uid_alt".into(), Value::String(person.to_owned()));
    }
    let mut out = json!({
        "class_uid": 6003,
        "class_name": "API Activity",
        "category_uid": 6,
        "category_name": "Application Activity",
        "activity_id": activity_id,
        "activity_name": activity,
        "type_uid": 6003 * 100 + u32::from(activity_id),
        "time": epoch_ms(r),
        "severity_id": severity_id,
        "status_id": status_id,
        "status": status,
        "actor": { "user": Value::Object(user) },
        "api": {
            "operation": action,
            "service": { "name": r.get("gear").cloned().unwrap_or(Value::Null) },
        },
        "metadata": {
            "version": "1.1.0",
            "uid": r.get("id").cloned().unwrap_or(Value::Null),
            "correlation_uid": r.get("correlation").cloned().unwrap_or(Value::Null),
            "log_name": "audit",
            "sequence": entry.seq,
            "product": { "name": "Constructor Studio", "vendor_name": "Constructor" },
        },
        "unmapped": {
            "organization": r.get("organization").cloned().unwrap_or(Value::Null),
            "tenant": r.get("tenant").cloned().unwrap_or(Value::Null),
            "parties": r.get("parties").cloned().unwrap_or(Value::Null),
            "outcome": outcome,
            "channel": r.get("channel").cloned().unwrap_or(Value::Null),
            "tool": r.get("tool").cloned().unwrap_or(Value::Null),
            "session": r.get("session").cloned().unwrap_or(Value::Null),
            "subject": r.get("subject").cloned().unwrap_or(Value::Null),
            "on_behalf_of": r.get("on_behalf_of").cloned().unwrap_or(Value::Null),
            "refers_to": r.get("refers_to").cloned().unwrap_or(Value::Null),
            "detail": r.get("detail").cloned().unwrap_or(Value::Null),
            "schema": r.get("schema").cloned().unwrap_or(Value::Null),
            "chain_hash": entry.hash,
        },
    });
    if let Some(client) = entry.text("client") {
        out["src_endpoint"] = json!({ "ip": client });
    }
    if let Some(label) = entry.text("client_label") {
        out["http_request"] = json!({ "user_agent": label });
    }
    if let Some(route) = entry.text("route") {
        out["api"]["request"] =
            json!({ "uid": r.get("correlation").cloned().unwrap_or(Value::Null) });
        out["unmapped"]["route"] = Value::String(route.to_owned());
    }
    out
}

/// A CEF header field: `\` and `|` escaped.
fn cef_header(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
}

/// A CEF extension value: `\`, `=` and line breaks escaped.
fn cef_value(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('=', "\\=")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}

/// The event as one ArcSight CEF line.
pub fn cef(entry: &Entry) -> String {
    let action = entry.text("action").unwrap_or_default();
    let outcome = entry.text("outcome").unwrap_or_default();
    let severity = match outcome {
        "refused" | "failed" => 6,
        "attempted" => 4,
        _ => 3,
    };
    let mut ext: Vec<(&str, String)> = vec![("rt", epoch_ms(&entry.record).to_string())];
    let mut put = |k: &'static str, v: Option<&str>| {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            ext.push((k, cef_value(v)));
        }
    };
    put("act", Some(action));
    put("outcome", Some(outcome));
    put("suid", entry.text("actor"));
    put("suser", entry.text("person"));
    put("src", entry.text("client"));
    put("requestClientApplication", entry.text("client_label"));
    put("externalId", Some(entry.id()));
    put("cs1", entry.text("organization"));
    put("cs2", entry.text("session"));
    put("cs3", Some(&entry.hash));
    put("cs4", entry.text("subject"));
    put("cs5", entry.text("channel"));
    let mut line = format!(
        "CEF:0|Constructor|Studio|1|{}|{}|{severity}|",
        cef_header(action),
        cef_header(action),
    );
    let mut parts: Vec<String> = ext.into_iter().map(|(k, v)| format!("{k}={v}")).collect();
    parts.push(format!("cn1={}", entry.seq));
    parts.push("cn1Label=seq cs1Label=organization cs2Label=session cs3Label=chain_hash cs4Label=subject cs5Label=channel".into());
    line.push_str(&parts.join(" "));
    line
}

/// HMAC-SHA256 (RFC 2104) of `body` under `key`, in hex.
pub fn sign(key: &[u8], body: &[u8]) -> String {
    const BLOCK: usize = 64;
    let mut k = if key.len() > BLOCK {
        Sha256::digest(key).to_vec()
    } else {
        key.to_vec()
    };
    k.resize(BLOCK, 0);
    let mut inner = Sha256::new();
    inner.update(k.iter().map(|b| b ^ 0x36).collect::<Vec<u8>>());
    inner.update(body);
    let mut outer = Sha256::new();
    outer.update(k.iter().map(|b| b ^ 0x5c).collect::<Vec<u8>>());
    outer.update(inner.finalize());
    hex::encode(outer.finalize())
}

/// Why a delivery did not land.
#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    /// The receiver refused the payload itself (400, 413, 415, 422): sending
    /// it again will not change the answer.
    Rejected(String),
    /// Anything else: tried again later.
    Transient(String),
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected(e) => write!(f, "refused by the receiver: {e}"),
            Self::Transient(e) => f.write_str(e),
        }
    }
}

/// What a webhook's status says about its batch.
pub fn classify(status: u16) -> Result<(), SendError> {
    match status {
        200..=299 => Ok(()),
        400 | 413 | 415 | 422 => Err(SendError::Rejected(format!("HTTP {status}"))),
        401 | 403 => Err(SendError::Transient(format!(
            "HTTP {status}: the receiver refused the connection's token"
        ))),
        _ => Err(SendError::Transient(format!("HTTP {status}"))),
    }
}

/// How the webhook sends its token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebhookAuth {
    Bearer,
    Splunk,
}

impl WebhookAuth {
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        match raw.map(str::trim).unwrap_or("bearer") {
            "" | "bearer" => Some(Self::Bearer),
            "splunk" => Some(Self::Splunk),
            _ => None,
        }
    }
}

/// The webhook's body for `lines`: JSON lines, or for Splunk HEC each line
/// wrapped as an HEC event.
pub fn webhook_body(auth: WebhookAuth, lines: &[(i64, String)]) -> String {
    let mut body = String::new();
    for (time_ms, line) in lines {
        match auth {
            WebhookAuth::Bearer => body.push_str(line),
            WebhookAuth::Splunk => {
                let event: Value =
                    serde_json::from_str(line).unwrap_or(Value::String(line.clone()));
                body.push_str(
                    &json!({
                        "time": *time_ms as f64 / 1000.0,
                        "sourcetype": "cf:studio:audit",
                        "source": "studio-audit",
                        "event": event,
                    })
                    .to_string(),
                );
            }
        }
        body.push('\n');
    }
    body
}

/// RFC 5424's MSGID: printable US-ASCII, 32 characters at most.
fn msgid(action: &str) -> String {
    let id: String = action
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .take(32)
        .collect();
    if id.is_empty() { "-".into() } else { id }
}

/// One RFC 5424 message for `entry`, its body `payload`, framed by octet
/// count (RFC 5425 §4.3).
pub fn syslog_frame(entry: &Entry, payload: &str) -> String {
    // Facility 13, log audit.
    let severity = match entry.text("outcome").unwrap_or_default() {
        "refused" | "failed" => 4,
        "attempted" => 5,
        _ => 6,
    };
    let at = entry.text("at").unwrap_or("-");
    let message = format!(
        "<{}>1 {at} cf-studio studio-audit - {} - \u{feff}{payload}",
        13 * 8 + severity,
        msgid(entry.text("action").unwrap_or_default()),
    );
    format!("{} {message}", message.len())
}

/// A connection's format: the option, or the provider's default.
pub fn format_of(provider: &str, options: &BTreeMap<String, String>) -> anyhow::Result<Format> {
    let offered = Format::offered(provider);
    match options
        .get(FORMAT_OPTION)
        .map(String::as_str)
        .filter(|f| !f.is_empty())
    {
        None => Ok(offered[0]),
        Some(raw) => Format::parse(raw)
            .filter(|f| offered.contains(f))
            .ok_or_else(|| {
                anyhow!(
                    "format `{raw}` is not one of {}",
                    offered
                        .iter()
                        .map(|f| f.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }),
    }
}

/// Where a syslog connection sends: its host and port.
pub fn syslog_target(base_url: &str) -> anyhow::Result<(String, u16)> {
    let url = check_url(
        base_url,
        "The syslog receiver's address",
        HostRule::AnyPublic,
    )?;
    let host = url
        .host_str()
        .ok_or_else(|| anyhow!("the syslog receiver's address names no host"))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    Ok((host, url.port().unwrap_or(SYSLOG_TLS_PORT)))
}

/// A delivery to one connection, made from its provider, address,
/// credential and options.
pub struct Sender {
    provider: &'static str,
    format: Format,
    auth: ConnectionAuth,
    webhook_auth: WebhookAuth,
    http: reqwest::Client,
}

impl Sender {
    pub fn new(
        provider: &str,
        auth: ConnectionAuth,
        options: &BTreeMap<String, String>,
        http: reqwest::Client,
    ) -> anyhow::Result<Self> {
        let provider = match provider {
            WEBHOOK => WEBHOOK,
            SYSLOG => SYSLOG,
            other => bail!("`{other}` is not a SIEM connection"),
        };
        let webhook_auth = WebhookAuth::parse(options.get(AUTH_OPTION).map(String::as_str))
            .ok_or_else(|| anyhow!("`auth` is `bearer` or `splunk`"))?;
        Ok(Self {
            provider,
            format: format_of(provider, options)?,
            auth,
            webhook_auth,
            http,
        })
    }

    pub fn format(&self) -> Format {
        self.format
    }

    /// Send `entries`, in order, as one batch: all of them land, or none is
    /// counted as landed.
    pub async fn send(&self, entries: &[Entry]) -> Result<(), SendError> {
        if entries.is_empty() {
            return Ok(());
        }
        match self.provider {
            WEBHOOK => self.post(entries).await,
            _ => self.syslog(entries).await,
        }
    }

    async fn post(&self, entries: &[Entry]) -> Result<(), SendError> {
        let lines: Vec<(i64, String)> = entries
            .iter()
            .map(|e| (epoch_ms(&e.record), render(self.format, e)))
            .collect();
        let body = webhook_body(self.webhook_auth, &lines);
        let url = check_url(self.auth.root(), "The SIEM's webhook", HostRule::AnyPublic)
            .map_err(|e| SendError::Transient(format!("{e:#}")))?;
        let mut req = self
            .http
            .post(url)
            .timeout(SEND_TIMEOUT)
            .header(
                reqwest::header::CONTENT_TYPE,
                match self.webhook_auth {
                    WebhookAuth::Bearer => "application/x-ndjson",
                    WebhookAuth::Splunk => "application/json",
                },
            )
            .header(
                "x-studio-batch",
                format!(
                    "{}-{}",
                    entries.first().map_or(0, |e| e.seq),
                    entries.last().map_or(0, |e| e.seq)
                ),
            );
        if !self.auth.token.is_empty() {
            req = req
                .header(
                    "x-studio-signature",
                    format!(
                        "sha256={}",
                        sign(self.auth.token.as_bytes(), body.as_bytes())
                    ),
                )
                .header(
                    reqwest::header::AUTHORIZATION,
                    match self.webhook_auth {
                        WebhookAuth::Bearer => format!("Bearer {}", self.auth.token),
                        WebhookAuth::Splunk => format!("Splunk {}", self.auth.token),
                    },
                );
        }
        let answer = req
            .body(body)
            .send()
            .await
            .map_err(|e| SendError::Transient(format!("the webhook did not answer: {e}")))?;
        classify(answer.status().as_u16())
    }

    async fn syslog(&self, entries: &[Entry]) -> Result<(), SendError> {
        let mut frames = String::new();
        for e in entries {
            frames.push_str(&syslog_frame(e, &render(self.format, e)));
        }
        tokio::time::timeout(
            SEND_TIMEOUT,
            write_tls(&self.auth.base_url, frames.as_bytes()),
        )
        .await
        .map_err(|_| SendError::Transient("the syslog receiver did not answer in time".into()))?
        .map_err(|e| SendError::Transient(format!("{e:#}")))
    }
}

/// The roots a syslog receiver's certificate is checked against: the
/// system's (where a deployment adds its own CA), else the public ones.
fn roots() -> RootCertStore {
    let mut roots = RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    for cert in native.certs {
        let _ = roots.add(cert);
    }
    if roots.is_empty() {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    }
    roots
}

/// Connect to the syslog receiver over TLS and write `bytes`.
async fn write_tls(base_url: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let (host, port) = syslog_target(base_url)?;
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .ok_or_else(|| anyhow!("no TLS provider is installed in this process"))?;
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .context("TLS versions")?
        .with_root_certificates(roots())
        .with_no_client_auth();
    let name = ServerName::try_from(host.clone()).context("the receiver's host name")?;
    let tcp = tokio::net::TcpStream::connect((host.as_str(), port))
        .await
        .with_context(|| format!("cannot reach the syslog receiver at {host}:{port}"))?;
    let mut tls = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .context("the TLS handshake with the syslog receiver failed")?;
    tls.write_all(bytes)
        .await
        .context("writing to the syslog receiver")?;
    tls.flush().await?;
    tls.shutdown().await.ok();
    Ok(())
}

#[cfg(test)]
#[path = "siem_tests.rs"]
mod tests;
