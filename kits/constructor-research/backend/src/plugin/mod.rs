//! The Constructor Research kit's connector plugin gear: the Research
//! driver under studio-connector's plugin point (ADR-0049 §1), through the
//! connector-driver port.

use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use studio_kit_ports::connectors::{ProviderDriver, register_driver};
use studio_kit_ports::oauth::OAuthClient;
use toolkit::Gear;
use toolkit::context::GearCtx;
use tracing::info;

use super::driver::ResearchDriver;
use super::{INSTANCE_ID, http_client};

/// This driver's section. Beside the vendor and priority every driver has, the
/// client Studio is registered as with the Constructor identity provider and
/// where Research's public API is (ADR-0049 §1, §6).
///
/// A deployment without `api_url` does not offer Constructor Research at all.
/// One that has it but no client yet (`client_id` empty) offers it key-only:
/// a member pastes an `rk-` access key made in Research, and there is no
/// sign-in to fail. With the client, both ways are offered.
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default = "default_vendor")]
    pub vendor: String,
    #[serde(default = "default_priority")]
    pub priority: i16,
    /// The identity provider's root, `https://<host>/idp`; its OpenID Connect
    /// endpoints are `connect/authorize` and `connect/token` under it.
    #[serde(default)]
    pub issuer: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub client_secret: String,
    /// What the client asks for: `user platform` are the scopes Research's
    /// API is called with. No `offline_access`: the sign-in is used once, to
    /// make the member's access key.
    #[serde(default = "default_scope")]
    pub scope: String,
    /// The portal's callback page, or several, comma-separated, when more
    /// than one portal signs in (the portal and its prototype). The first is
    /// the default; a sign-in comes back to the one its portal names, and the
    /// identity provider's client must allow every one.
    #[serde(default)]
    pub redirect_uri: String,
    /// Research's account API, `https://<stand>/api/platform-account/v1`: the
    /// default address of a connection. Its files (`/api/platform-storage`)
    /// and logs (`/api/platform-keeper`) are found on the same origin.
    #[serde(default)]
    pub api_url: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            vendor: default_vendor(),
            priority: default_priority(),
            issuer: String::new(),
            client_id: String::new(),
            client_secret: String::new(),
            scope: default_scope(),
            redirect_uri: String::new(),
            api_url: String::new(),
        }
    }
}

fn default_vendor() -> String {
    "constructorfabric".into()
}
fn default_priority() -> i16 {
    100
}
fn default_scope() -> String {
    "openid profile user platform".into()
}

impl Config {
    /// The driver this section describes: none without `api_url`, key-only
    /// without a complete client.
    fn driver(&self, http: reqwest::Client) -> Option<ResearchDriver> {
        let api_url = self.api_url.trim().trim_end_matches('/');
        if api_url.is_empty() {
            return None;
        }
        let oauth = match self.client() {
            Ok(client) => Some(client),
            Err(missing) => {
                info!(
                    "research-connector-plugin: `{missing}` is not configured, so \
                     Constructor Research takes pasted access keys only"
                );
                None
            }
        };
        Some(ResearchDriver::new(http, oauth, api_url.to_owned()))
    }

    /// The client, or what is missing for one.
    fn client(&self) -> Result<OAuthClient, &'static str> {
        let issuer = self.issuer.trim().trim_end_matches('/');
        for (value, name) in [
            (issuer, "issuer"),
            (self.client_id.trim(), "client_id"),
            (self.client_secret.trim(), "client_secret"),
            (self.redirect_uri.trim(), "redirect_uri"),
        ] {
            if value.is_empty() {
                return Err(name);
            }
        }
        Ok(OAuthClient {
            authorize_url: format!("{issuer}/connect/authorize"),
            token_url: format!("{issuer}/connect/token"),
            client_id: self.client_id.trim().to_owned(),
            client_secret: self.client_secret.trim().to_owned(),
            scope: self.scope.trim().to_owned(),
            redirect_uris: self
                .redirect_uri
                .split(',')
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }
}

#[toolkit::gear(name = "research-connector-plugin", deps = [types_registry])]
#[derive(Default)]
pub struct ResearchConnectorPlugin {}

#[async_trait]
impl Gear for ResearchConnectorPlugin {
    async fn init(&self, ctx: &GearCtx) -> anyhow::Result<()> {
        // Its kit is switched off in this deployment: the gear does not start,
        // and Constructor Research is not offered.
        if studio_kit_ports::composition::stands_down(Self::MODULE_NAME) {
            return Ok(());
        }
        let cfg: Config = ctx.config_or_default()?;
        let Some(driver) = cfg.driver(http_client()?) else {
            info!(
                "research-connector-plugin: `api_url` is not configured, so \
                 Constructor Research is not offered"
            );
            return Ok(());
        };
        let driver: Arc<dyn ProviderDriver> = Arc::new(driver);
        register_driver(ctx, INSTANCE_ID, &cfg.vendor, cfg.priority, driver).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured() -> Config {
        Config {
            issuer: "https://idp.example.com/idp/".into(),
            client_id: "constructor-studio".into(),
            client_secret: "s".into(),
            redirect_uri: "https://studio.example.com/connections/oauth/callback".into(),
            api_url: "https://research.example.com/api/platform-account/v1".into(),
            ..Config::default()
        }
    }

    #[test]
    fn the_endpoints_are_the_identity_providers_connect_routes() {
        let c = configured().client().unwrap();
        assert_eq!(
            c.authorize_url,
            "https://idp.example.com/idp/connect/authorize"
        );
        assert_eq!(c.token_url, "https://idp.example.com/idp/connect/token");
        assert_eq!(c.scope, "openid profile user platform");
    }

    #[test]
    fn several_callbacks_are_comma_separated_and_the_first_is_the_default() {
        let mut cfg = configured();
        cfg.redirect_uri = " https://a.example.com/cb , https://b.example.com/cb,".into();
        let c = cfg.client().unwrap();
        assert_eq!(
            c.redirect_uris,
            ["https://a.example.com/cb", "https://b.example.com/cb"]
        );
        assert_eq!(c.redirect_uri(None).unwrap(), "https://a.example.com/cb");
    }

    #[test]
    fn without_a_client_the_driver_is_key_only() {
        let cfg = Config {
            api_url: "https://training.example.com/api/platform-account/v1/".into(),
            ..Config::default()
        };
        let d = cfg.driver(reqwest::Client::new()).unwrap();
        assert!(!d.signs_in());
        assert!(d.takes_pasted_key());
        assert_eq!(
            d.default_base_url(),
            "https://training.example.com/api/platform-account/v1"
        );
    }

    #[test]
    fn with_a_client_the_driver_signs_in_too() {
        let d = configured().driver(reqwest::Client::new()).unwrap();
        assert!(d.signs_in());
        assert!(d.takes_pasted_key());
    }

    #[test]
    fn without_an_api_url_research_is_not_offered() {
        let mut c = configured();
        c.api_url = " ".into();
        assert!(c.driver(reqwest::Client::new()).is_none());
    }

    #[test]
    fn an_unconfigured_client_names_what_is_missing() {
        assert_eq!(Config::default().client().unwrap_err(), "issuer");
        let mut c = configured();
        c.client_secret = "  ".into();
        assert_eq!(c.client().unwrap_err(), "client_secret");
    }
}
