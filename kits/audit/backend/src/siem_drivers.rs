//! The audit kit's connection drivers (ADR-0092 D13): an organization's SIEM
//! is a connection of kind `siem`, its secret in the credstore like every
//! connection's, made with the core's connection form. Two drivers, under one
//! plugin instance ([`SIEM_INSTANCE_ID`]): the webhook and syslog over TLS.
//!
//! A test sends one event, `audit_export.tested`, in the connection's format:
//! the receiver's answer is what the form shows.

use std::collections::BTreeMap;

use anyhow::{anyhow, bail};
use async_trait::async_trait;
use serde_json::json;
use studio_kit_ports::connectors::HostRule;
use studio_kit_ports::connectors::{
    ConnectionAuth, ConnectorCategory, DriverIdentity, DriverSlot, FieldKind, FormField, Holder,
    ProviderDriver,
};
use studio_kit_ports::url_guard::check_url;

use crate::siem::{self, AUTH_OPTION, Entry, FORMAT_OPTION, Format, Sender, WebhookAuth};

/// The provider ids a [`SiemDriver`] answers with (its `provider` is data):
/// read by the frontend's names ratchet, so a core string naming one fails it.
#[allow(dead_code)]
const CONFIGURED_PROVIDERS: &[&str] = &[siem::WEBHOOK, siem::SYSLOG];

/// The drivers' instance id under studio-connector's plugin contract.
pub const SIEM_INSTANCE_ID: &str =
    "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.siem_connector.v1";

inventory::submit! { DriverSlot { instance_id: SIEM_INSTANCE_ID, source_host: false } }

/// One of the two SIEM drivers.
pub struct SiemDriver {
    provider: &'static str,
    http: reqwest::Client,
}

impl SiemDriver {
    pub fn webhook(http: reqwest::Client) -> Self {
        Self {
            provider: siem::WEBHOOK,
            http,
        }
    }

    pub fn syslog(http: reqwest::Client) -> Self {
        Self {
            provider: siem::SYSLOG,
            http,
        }
    }

    fn format_choices(&self) -> Vec<(&'static str, &'static str)> {
        Format::offered(self.provider)
            .iter()
            .map(|f| match f {
                Format::Ocsf => ("ocsf", "OCSF 1.1 (API Activity)"),
                Format::Json => ("json", "Studio's audit event (JSON)"),
                Format::Cef => ("cef", "CEF"),
            })
            .collect()
    }
}

/// The event a connection test sends.
fn test_entry() -> Entry {
    let at = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    Entry {
        seq: 0,
        hash: String::new(),
        record: json!({
            "schema": studio_kit_ports::audit::SCHEMA,
            "id": uuid::Uuid::now_v7().to_string(),
            "at": at,
            "gear": crate::GEAR,
            "action": "audit_export.tested",
            "outcome": "done",
            "detail": { "test": true },
        }),
    }
}

#[async_trait]
impl ProviderDriver for SiemDriver {
    fn provider(&self) -> &'static str {
        self.provider
    }

    fn display_name(&self) -> &'static str {
        match self.provider {
            siem::WEBHOOK => "SIEM webhook (HTTPS)",
            _ => "SIEM syslog (TLS)",
        }
    }

    fn default_base_url(&self) -> &'static str {
        ""
    }

    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::Siem
    }

    fn holder(&self) -> Holder {
        Holder::Organization
    }

    fn holder_fixed(&self) -> bool {
        true
    }

    fn credential_hint(&self) -> &'static str {
        match self.provider {
            siem::WEBHOOK => "the receiver's token (also the key the body is signed with)",
            _ => "",
        }
    }

    /// A syslog receiver is reached by its address alone: its form has no
    /// credential, so a connection of it is stored and tested without one.
    fn token_optional(&self) -> bool {
        self.provider != siem::WEBHOOK
    }

    fn form_fields(&self) -> Vec<FormField> {
        let mut fields = vec![match self.provider {
            siem::WEBHOOK => FormField::base_url("")
                .hint("The HTTPS address that takes batches of JSON lines, e.g. a Splunk HEC endpoint.")
                .placeholder("https://siem.example.com/services/collector"),
            _ => FormField::base_url("")
                .hint("The syslog receiver's host and port over TLS (RFC 5425), written as https://host:port; port 6514 when none is given.")
                .placeholder("https://siem.example.com:6514"),
        }];
        if self.provider == siem::WEBHOOK {
            fields.push(FormField::token("Token", self.credential_hint(), true));
            fields.push(
                FormField::option(AUTH_OPTION, "How the token is sent", FieldKind::Select).choices(
                    &[
                        ("bearer", "Authorization: Bearer"),
                        ("splunk", "Splunk HEC (Authorization: Splunk)"),
                    ],
                ),
            );
        }
        fields.push(
            FormField::option(FORMAT_OPTION, "Format", FieldKind::Select)
                .choices(&self.format_choices()),
        );
        fields
    }

    fn check_options(
        &self,
        base_url: &str,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let mut kept = BTreeMap::new();
        for (k, v) in options {
            match k.as_str() {
                FORMAT_OPTION => {
                    let format = siem::format_of(self.provider, options)?;
                    kept.insert(k.clone(), format.as_str().to_owned());
                }
                AUTH_OPTION if self.provider == siem::WEBHOOK => {
                    WebhookAuth::parse(Some(v))
                        .ok_or_else(|| anyhow!("`auth` is `bearer` or `splunk`"))?;
                    kept.insert(k.clone(), v.trim().to_owned());
                }
                other => bail!(
                    "a {} connection takes no option `{other}`",
                    self.display_name()
                ),
            }
        }
        match self.provider {
            siem::WEBHOOK => {
                check_url(base_url, "The SIEM's webhook", HostRule::AnyPublic)?;
            }
            _ => {
                siem::syslog_target(base_url)?;
            }
        }
        Ok(kept)
    }

    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        self.test_with_options(auth, &BTreeMap::new()).await
    }

    async fn test_with_options(
        &self,
        auth: &ConnectionAuth,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<DriverIdentity> {
        let sender = Sender::new(self.provider, auth.clone(), options, self.http.clone())?;
        sender
            .send(&[test_entry()])
            .await
            .map_err(|e| anyhow!("the SIEM did not take a test event: {e}"))?;
        let host = check_url(auth.root(), "The SIEM's address", HostRule::AnyPublic)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        Ok(DriverIdentity {
            account: host,
            display_name: Some(format!("took a test event ({})", sender.format().as_str())),
            avatar_url: None,
            checks: Vec::new(),
        })
    }
}
