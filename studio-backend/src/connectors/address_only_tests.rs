//! A kit's driver reached by its address alone (a SIEM's syslog receiver over
//! TLS) stores and tests a connection without a credential, and a probe runs
//! with the options the form would save (a SIEM webhook's `auth`, `format`).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Mutex;

use async_trait::async_trait;
use studio_kit_ports::connectors::ProviderDriver;

use super::oauth_flow_tests::{Catalogues, Secrets};
use super::*;
use crate::connectors::driver::ConnectorCategory;
use crate::connectors::plugin::KitDriver;

const ORG: Uuid = Uuid::from_u128(0x0a);

fn caller() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x3e))
        .subject_type("user")
        .subject_tenant_id(ORG)
        .build()
        .unwrap()
}

/// A SIEM-shaped kit driver: an address, an optional `format`, and a
/// credential only when `keyed`. Remembers what each test was given.
struct Receiver {
    provider: &'static str,
    keyed: bool,
    seen: Mutex<Vec<(String, BTreeMap<String, String>)>>,
}

impl Receiver {
    fn new(provider: &'static str, keyed: bool) -> Arc<Self> {
        Arc::new(Self {
            provider,
            keyed,
            seen: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl ProviderDriver for Receiver {
    fn provider(&self) -> &'static str {
        self.provider
    }
    fn display_name(&self) -> &'static str {
        "Receiver"
    }
    fn default_base_url(&self) -> &'static str {
        ""
    }
    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::Siem
    }
    fn token_optional(&self) -> bool {
        !self.keyed
    }
    fn check_options(
        &self,
        _base_url: &str,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        match options.keys().find(|k| k.as_str() != "format") {
            Some(k) => Err(anyhow!("no option `{k}`")),
            None => Ok(options
                .iter()
                .map(|(k, v)| (k.clone(), v.trim().to_owned()))
                .collect()),
        }
    }
    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        self.test_with_options(auth, &BTreeMap::new()).await
    }
    async fn test_with_options(
        &self,
        auth: &ConnectionAuth,
        options: &BTreeMap<String, String>,
    ) -> anyhow::Result<DriverIdentity> {
        self.seen
            .lock()
            .unwrap()
            .push((auth.token.clone(), options.clone()));
        Ok(DriverIdentity {
            avatar_url: None,
            account: "siem.example.com".into(),
            display_name: None,
            checks: Vec::new(),
        })
    }
}

fn service(driver: Arc<Receiver>) -> Arc<ConnectorService> {
    let driver: Arc<dyn ConnectorDriver> = Arc::new(KitDriver(driver));
    ConnectorService::new(
        Arc::new(Catalogues::default()),
        Arc::new(Secrets::default()),
        vec![("siem-instance".into(), driver)],
    )
}

fn connection<'a>(provider: &'a str, token: &'a str) -> NewConnection<'a> {
    NewConnection {
        owner_tenant: ORG,
        provider,
        label: "SIEM",
        base_url: Some("https://siem.example.com:6514"),
        token,
        scope: "workspace",
        options: BTreeMap::new(),
    }
}

#[tokio::test]
async fn an_address_only_driver_is_connected_and_probed_without_a_credential() {
    let syslog = Receiver::new("siem-syslog", false);
    let svc = service(syslog.clone());
    assert!(KitDriver(syslog.clone()).token_optional());

    svc.create(&caller(), None, connection("siem-syslog", ""))
        .await
        .unwrap();
    svc.probe(
        "siem-syslog",
        Some("https://siem.example.com:6514"),
        "",
        &BTreeMap::new(),
    )
    .await
    .unwrap();
    let seen = syslog.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|(token, _)| token.is_empty()));
}

#[tokio::test]
async fn a_keyed_driver_still_needs_its_credential() {
    let webhook = Receiver::new("siem-webhook", true);
    let svc = service(webhook.clone());
    assert!(!KitDriver(webhook.clone()).token_optional());

    let e = svc
        .create(&caller(), None, connection("siem-webhook", ""))
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("token is required"), "{e:#}");
    let e = svc
        .probe(
            "siem-webhook",
            Some("https://siem.example.com"),
            "",
            &BTreeMap::new(),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("token is required"), "{e:#}");
    assert!(webhook.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_probe_runs_with_the_options_the_form_would_save() {
    let webhook = Receiver::new("siem-webhook", true);
    let svc = service(webhook.clone());
    let options = BTreeMap::from([("format".to_owned(), " cef ".to_owned())]);
    svc.probe(
        "siem-webhook",
        Some("https://siem.example.com"),
        "tok",
        &options,
    )
    .await
    .unwrap();
    // Checked as on save: trimmed.
    assert_eq!(
        webhook.seen.lock().unwrap().last().unwrap().1,
        BTreeMap::from([("format".to_owned(), "cef".to_owned())])
    );
    // An option the driver refuses fails the probe before any test.
    let bad = BTreeMap::from([("auth".to_owned(), "x".to_owned())]);
    assert!(
        svc.probe(
            "siem-webhook",
            Some("https://siem.example.com"),
            "tok",
            &bad
        )
        .await
        .is_err()
    );
    assert_eq!(webhook.seen.lock().unwrap().len(), 1);
}
