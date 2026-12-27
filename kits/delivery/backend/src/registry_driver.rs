//! Registry driver: an OCI registry an organization's products are pushed to
//! and its clusters pull from (ADR-0048 §1).
//!
//! A connection of this kind holds the registry's address (`https://ghcr.io`,
//! a Harbor, a GitLab registry) and, as its credential, `username:token`. A
//! registry wants both for a login, and keeping them in one credstore value
//! keeps the pair together: the username of a robot account is half its
//! secret. A bare token logs in as `studio`, which a registry that only reads
//! the token (ghcr.io with a PAT) accepts.
//!
//! A local stand's anonymous registry is reached over plain http when the
//! stand lists it in `STUDIO_PLAIN_HTTP_REGISTRIES` (`url_guard`,
//! [`HostRule::Registry`]); any credential then logs in, since it is not
//! asked for.
//!
//! The credential is used by the server only: a deploy writes it into the
//! project's namespace as the pull secret, and pulls the chart with it. A
//! member's machine never holds it (ADR-0027).
//!
//! This kit's, not the core's (ADR-0079, wave 11): only its deploys read a
//! registry connection, so a deployment without the kit offers none.

use anyhow::{anyhow, bail};
use async_trait::async_trait;
use reqwest::StatusCode;

use studio_kit_ports::connectors::{
    ConnectionAuth, ConnectorCategory, DriverCheck, DriverIdentity, DriverSlot, HostRule,
    ProviderDriver,
};
use studio_kit_ports::url_guard::check_url;

/// The driver's instance id under studio-connector's plugin contract.
pub const REGISTRY_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.registry_connector.v1";

inventory::submit! { DriverSlot { instance_id: REGISTRY_INSTANCE_ID, source_host: false } }

// How the server logs in to a registry and what its token may do: the ports'
// (`studio_kit_ports::registry`, moved there for the delivery kit's crate,
// #1201), which the delivery kit pushes, lists and copies images through.
use studio_kit_ports::registry::{
    RegistryAccess, TokenScopes, bearer_challenge, token_scopes, too_broad,
};

pub struct RegistryDriver {
    http: reqwest::Client,
}

impl RegistryDriver {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }
}

#[async_trait]
impl ProviderDriver for RegistryDriver {
    fn provider(&self) -> &'static str {
        "registry"
    }

    fn display_name(&self) -> &'static str {
        "Container registry"
    }

    fn default_base_url(&self) -> &'static str {
        "https://ghcr.io"
    }

    fn category(&self) -> ConnectorCategory {
        ConnectorCategory::Registry
    }

    /// Any public host, and a local stand's own registry over plain http.
    fn base_url_rule(&self) -> HostRule {
        HostRule::Registry
    }

    fn credential_label(&self) -> &'static str {
        "username:token"
    }

    fn credential_hint(&self) -> &'static str {
        "robot$acme+deployer:… or a token alone"
    }

    /// Log in the way a container runtime does: `/v2/` with the credential,
    /// and when the registry answers with a token challenge, ask its token
    /// service. A refused login is a refused credential.
    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity> {
        let access = RegistryAccess::parse(&auth.base_url, &auth.token)?;
        let v2 = access.url("/v2/")?;
        let res = self
            .http
            .get(v2.clone())
            .basic_auth(access.username(), Some(access.password()))
            .send()
            .await
            .map_err(|e| anyhow!("the registry did not answer: {e}"))?;
        match res.status() {
            s if s.is_success() => {}
            StatusCode::UNAUTHORIZED => {
                let challenge = res
                    .headers()
                    .get(reqwest::header::WWW_AUTHENTICATE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                let Some(realm) = bearer_challenge(&challenge) else {
                    bail!("the registry refused the credential (401 at {v2})");
                };
                // The realm is the registry's own answer, still a URL the
                // server is about to send a credential to: the same guard.
                let mut url = check_url(
                    &realm.realm,
                    "the registry's token service",
                    HostRule::Registry,
                )?;
                if let Some(service) = &realm.service {
                    url.query_pairs_mut().append_pair("service", service);
                }
                let res = self
                    .http
                    .get(url)
                    .basic_auth(access.username(), Some(access.password()))
                    .send()
                    .await
                    .map_err(|e| anyhow!("the registry's token service did not answer: {e}"))?;
                if !res.status().is_success() {
                    bail!(
                        "the registry refused the credential ({} from its token service)",
                        res.status()
                    );
                }
            }
            s => bail!("the registry answered {s} at {v2}"),
        }
        // What the token may do (ADR-0062 §2): a server build refuses one
        // that reaches past pushing and pulling. Reported, never failed here.
        let checks = vec![scope_check(token_scopes(&self.http, &access).await)];
        Ok(DriverIdentity {
            avatar_url: None,
            checks,
            account: access.username().to_owned(),
            display_name: Some(access.host.clone()),
        })
    }
}

/// A connection test's line for the token's scopes.
fn scope_check(scopes: anyhow::Result<TokenScopes>) -> DriverCheck {
    match scopes {
        Ok(TokenScopes::Known(list)) => {
            let broad = too_broad(&list);
            DriverCheck {
                name: format!("token scopes: {}", list.join(", ")),
                ok: broad.is_empty(),
                detail: if broad.is_empty() {
                    String::new()
                } else {
                    format!(
                        "the token may also {}: a build Studio runs refuses it \
                         (REGISTRY_TOKEN_TOO_BROAD). Use a token with write:packages and \
                         read:packages only, and a read-only one for pulls",
                        broad.join(", ")
                    )
                },
            }
        }
        Ok(TokenScopes::Unknown) => DriverCheck {
            name: "token scopes: not said by the registry".into(),
            ok: true,
            detail: String::new(),
        },
        Err(e) => DriverCheck {
            name: "token scopes".into(),
            ok: false,
            detail: format!("the registry did not say ({e:#})"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_kit_ports::connectors::Holder;

    /// Only the organization holds a registry: the server uses it alone.
    #[test]
    fn a_registry_is_the_organizations() {
        let driver = RegistryDriver::new(reqwest::Client::new());
        assert_eq!(driver.holder(), Holder::Organization);
        assert!(!driver.holder_fixed());
        assert_eq!(driver.provider(), "registry");
    }
}
