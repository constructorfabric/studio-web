//! The form each driver says a connection is made with: what `GET /providers`
//! hands a client so it draws the form with no code per provider.

use super::assembly_service::AssemblyServiceDriver;
use std::sync::Arc;

use super::driver::{ConnectionAuth, ConnectorCategory, ConnectorDriver, DriverIdentity};
use super::driver::{FieldKind, FormField, Holder};
use super::github::GitHubDriver;
use super::plugin::KitDriver;
use super::registry::RegistryDriver;
use super::rest::FormFieldDto;
use super::slack::SlackWebhookDriver;

fn http() -> reqwest::Client {
    reqwest::Client::new()
}

fn names(driver: &dyn ConnectorDriver) -> Vec<String> {
    driver.form_fields().into_iter().map(|f| f.name).collect()
}

/// A source host: its address, optional with a default, then its token.
#[test]
fn a_pasted_provider_asks_for_its_address_and_its_token() {
    let driver = GitHubDriver::new(http());
    let fields = driver.form_fields();
    assert_eq!(names(&driver), [FormField::BASE_URL, FormField::TOKEN]);
    assert_eq!(fields[0].kind, FieldKind::Url);
    assert_eq!(fields[0].placeholder, driver.default_base_url());
    assert!(!fields[0].required);
    assert_eq!(fields[1].kind, FieldKind::Secret);
    assert_eq!(fields[1].label, "Personal Access Token (PAT)");
    assert_eq!(fields[1].placeholder, "ghp_…");
    assert!(fields[1].required);
    assert_eq!(driver.holder(), Holder::Any);
    assert!(!driver.holder_fixed());
}

/// A webhook's URL is its whole address: no address field beside it.
#[test]
fn a_webhook_asks_only_for_its_url() {
    let driver = SlackWebhookDriver::new(http());
    assert_eq!(names(&driver), [FormField::TOKEN]);
}

/// A kit's driver whose address is the deployment's and whose account is a
/// person's own, signed in to or its key pasted, as the Constructor Research
/// kit's is.
struct SignedInKitDriver;

#[async_trait::async_trait]
impl studio_kit_ports::connectors::ProviderDriver for SignedInKitDriver {
    fn provider(&self) -> &'static str {
        "kit-compute"
    }
    fn display_name(&self) -> &'static str {
        "A kit's compute"
    }
    fn default_base_url(&self) -> &'static str {
        "https://compute.example.com/api"
    }
    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::Compute
    }
    fn form_fields(&self) -> Vec<FormField> {
        vec![FormField::token("Paste an access key", "ak-…", true).hint("Make one and paste it.")]
    }
    fn holder(&self) -> Holder {
        Holder::Personal
    }
    fn signs_in(&self) -> bool {
        true
    }
    fn takes_pasted_key(&self) -> bool {
        true
    }
    fn check_pasted_key(&self, token: &str) -> anyhow::Result<()> {
        if token.starts_with("ak-") {
            Ok(())
        } else {
            Err(anyhow::anyhow!("an access key starts with `ak-`"))
        }
    }
    async fn test(&self, _auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        unreachable!("the form is read, nothing is tested")
    }
}

/// What a kit's driver says of its form, its holder and its sign-in reaches
/// studio-connector as it says it (the connector-driver port): a member
/// pastes only a key, and the account is their own.
#[test]
fn a_kit_s_signed_in_driver_says_its_own_form_holder_and_sign_in() {
    let driver = KitDriver(Arc::new(SignedInKitDriver));
    let fields = driver.form_fields();
    assert_eq!(names(&driver), [FormField::TOKEN]);
    assert_eq!(fields[0].placeholder, "ak-…");
    assert!(!fields[0].hint.is_empty());
    assert_eq!(driver.holder(), Holder::Personal);
    assert!(driver.signs_in());
    assert!(driver.takes_pasted_key());
    driver.check_pasted_key("ak-1").unwrap();
    assert!(driver.check_pasted_key("x").is_err());
}

/// A kit's driver that says nothing of signing in is pasted, as the core's
/// own drivers are, and its holder follows its category.
#[test]
fn a_kit_s_pasted_driver_keeps_the_core_s_defaults() {
    struct Pasted;
    #[async_trait::async_trait]
    impl studio_kit_ports::connectors::ProviderDriver for Pasted {
        fn provider(&self) -> &'static str {
            "kit-cluster"
        }
        fn display_name(&self) -> &'static str {
            "A kit's cluster"
        }
        fn default_base_url(&self) -> &'static str {
            ""
        }
        fn category(&self) -> ConnectorCategory {
            ConnectorCategory::Cluster
        }
        async fn test(&self, _auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
            unreachable!("the form is read, nothing is tested")
        }
    }
    let driver = KitDriver(Arc::new(Pasted));
    assert!(!driver.signs_in());
    assert!(driver.takes_pasted_key());
    assert_eq!(driver.holder(), Holder::Organization);
    let err = driver
        .sign_in_url("s", &super::oauth::Pkce::new(), None)
        .unwrap_err();
    assert!(err.to_string().contains("is not signed in to"), "{err}");
}

/// Only the organization holds a registry (a cluster's form is the delivery
/// kit's driver's: `environments::cluster_driver`).
#[test]
fn a_registry_is_the_organizations() {
    assert_eq!(RegistryDriver::new(http()).holder(), Holder::Organization);
}

/// An assembly service: the strategy, a required address (there is no
/// default) and the secret; only the organization, with no choice.
#[test]
fn an_assembly_service_names_its_strategy_and_has_one_holder() {
    let driver = AssemblyServiceDriver::new(http());
    let fields = driver.form_fields();
    assert_eq!(
        names(&driver),
        ["strategy", FormField::BASE_URL, FormField::TOKEN]
    );
    let strategy = &fields[0];
    assert_eq!(strategy.kind, FieldKind::Text);
    assert!(strategy.required);
    assert_eq!(strategy.max_length, Some(40));
    let pattern = strategy.pattern.expect("a strategy id has a shape");
    assert_eq!(pattern, "^[a-z][a-z0-9_]{0,39}$");
    assert!(fields[1].required, "no default address, so one is typed");
    assert_eq!(driver.holder(), Holder::Organization);
    assert!(driver.holder_fixed());
}

/// The wire form keeps every word of the driver's.
#[test]
fn a_field_goes_out_as_the_driver_said_it() {
    let dto = FormFieldDto::from(
        FormField::token("Service-account token or kubeconfig", "eyJhbGciOi…", true)
            .format("kubeconfig"),
    );
    assert_eq!(dto.name, "token");
    assert_eq!(dto.kind, "secret");
    assert_eq!(dto.format.as_deref(), Some("kubeconfig"));
    assert!(dto.required);
    assert!(dto.choices.is_empty());
    assert_eq!(dto.pattern, None);
}
