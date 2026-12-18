//! How the server logs in to one container registry, what a registry holds,
//! and copying between registries by digest (ADR-0048 §1, ADR-0062): the
//! client the core's registry connector tests a connection with and the
//! delivery kit pushes, lists, copies and deletes images through.
//!
//! Moved from the core (`connectors::registry`), which re-exports each item,
//! so both check a registry's address with the one URL guard
//! ([`crate::url_guard`]) and read a connection's credential the same way:
//! `username:token`, or a bare token that logs in as `studio`.

use anyhow::{Context, anyhow, bail};
use base64::Engine;

use crate::connectors::HostRule;
use crate::url_guard::check_url;

// What a registry holds, and copying between registries by digest (ADR-0062).
#[path = "registry_oci.rs"]
mod oci;
pub use oci::{
    CatalogVersion, Oci, RegistryCatalog, TokenScopes, catalog_for, token_scopes, too_broad,
};

/// The username a bare token logs in as.
const DEFAULT_USERNAME: &str = "studio";

/// A `Bearer` challenge's `realm` and `service`.
#[derive(Debug, PartialEq, Eq)]
pub struct Challenge {
    pub realm: String,
    pub service: Option<String>,
}

/// `Bearer realm="https://ghcr.io/token",service="ghcr.io",scope="…"`.
pub fn bearer_challenge(header: &str) -> Option<Challenge> {
    let rest = header
        .trim()
        .strip_prefix("Bearer ")
        .or_else(|| header.trim().strip_prefix("bearer "))?;
    let mut realm = None;
    let mut service = None;
    for part in rest.split(',') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let v = v.trim().trim_matches('"').to_owned();
        match k.trim() {
            "realm" => realm = Some(v),
            "service" => service = Some(v),
            _ => {}
        }
    }
    Some(Challenge {
        realm: realm?,
        service,
    })
}

/// How the server logs in to one registry.
#[derive(Clone)]
pub struct RegistryAccess {
    /// `ghcr.io`, `harbor.acme.example:8443`: what image references start with.
    pub host: String,
    /// `https`, or `http` for a stand's registry the guard let through.
    scheme: String,
    username: String,
    password: String,
}

impl std::fmt::Debug for RegistryAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistryAccess")
            .field("host", &self.host)
            .field("scheme", &self.scheme)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl RegistryAccess {
    /// The access a connection's address and credential give.
    pub fn parse(base_url: &str, credential: &str) -> anyhow::Result<Self> {
        let url = check_url(base_url, "the registry address", HostRule::Registry)?;
        Self::from_checked(&url, credential)
    }

    /// The access of an address the guard already let through.
    pub fn from_checked(url: &reqwest::Url, credential: &str) -> anyhow::Result<Self> {
        let host = match url.port() {
            Some(p) => format!("{}:{p}", url.host_str().unwrap_or_default()),
            None => url.host_str().unwrap_or_default().to_owned(),
        };
        let credential = credential.trim();
        if credential.is_empty() {
            bail!("a registry connection needs a credential: username:token, or a token");
        }
        let (username, password) = match credential.split_once(':') {
            Some((u, p)) if !u.trim().is_empty() && !p.trim().is_empty() => {
                (u.trim().to_owned(), p.trim().to_owned())
            }
            Some(_) => bail!("write the credential as username:token"),
            None => (DEFAULT_USERNAME.to_owned(), credential.to_owned()),
        };
        Ok(Self {
            host,
            scheme: url.scheme().to_owned(),
            username,
            password,
        })
    }

    /// The username the registry is logged in to as.
    pub fn username(&self) -> &str {
        &self.username
    }

    /// The login's token. Secret: handed only to the registry itself.
    pub fn password(&self) -> &str {
        &self.password
    }

    /// Whether the registry is a stand's, reached over plain http.
    pub fn plain_http(&self) -> bool {
        self.scheme == "http"
    }

    /// `path` on the registry, checked by the guard as the address was.
    pub fn url(&self, path: &str) -> anyhow::Result<reqwest::Url> {
        let base = check_url(
            &format!("{}://{}", self.scheme, self.host),
            "the registry address",
            HostRule::Registry,
        )?;
        Ok(base.join(path)?)
    }

    /// Whether `prefix` (`ghcr.io/acme`, no scheme) is on this registry.
    pub fn holds(&self, prefix: &str) -> bool {
        prefix
            .strip_prefix(&self.host)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    /// A Docker config holding exactly this login: the body of a
    /// `kubernetes.io/dockerconfigjson` secret, and a registry config helm
    /// reads. Secret: written only where the server alone reads it.
    pub fn docker_config_json(&self) -> String {
        let auth = base64::engine::general_purpose::STANDARD
            .encode(format!("{}:{}", self.username, self.password));
        serde_json::json!({
            "auths": {
                &self.host: {
                    "username": self.username,
                    "password": self.password,
                    "auth": auth,
                }
            }
        })
        .to_string()
    }
}

impl RegistryAccess {
    /// A Docker config holding a registry's bearer token, not the login: what
    /// a build pushes with when Studio minted a token scoped to the images
    /// it pushes (ADR-0062 §2). BuildKit and helm both send `registrytoken`
    /// as it is.
    pub fn docker_config_with_token(&self, token: &str) -> String {
        serde_json::json!({ "auths": { &self.host: { "registrytoken": token } } }).to_string()
    }
}

impl RegistryAccess {
    /// A token from the registry's token service that may pull and push
    /// `paths` (`acme/gbx-api`) and nothing else, and how long it lasts. A
    /// registry with no token service cannot scope one, so it is refused:
    /// handing out its login would hand out everything it reaches.
    pub async fn push_token(
        &self,
        http: &reqwest::Client,
        paths: &[String],
    ) -> anyhow::Result<(String, Option<u64>)> {
        let res = http
            .get(self.url("/v2/")?)
            .send()
            .await
            .map_err(|e| anyhow!("the registry did not answer: {e}"))?;
        let challenge = res
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok())
            .and_then(bearer_challenge)
            .ok_or_else(|| {
                anyhow!(
                    "{} has no token service, so Studio cannot give out a push-only token: \
                     push with your own login",
                    self.host
                )
            })?;
        let mut url = check_url(
            &challenge.realm,
            "the registry's token service",
            HostRule::Registry,
        )?;
        {
            let mut q = url.query_pairs_mut();
            if let Some(service) = &challenge.service {
                q.append_pair("service", service);
            }
            for p in paths {
                q.append_pair("scope", &format!("repository:{p}:pull,push"));
            }
        }
        let res = http
            .get(url)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await
            .map_err(|e| anyhow!("the registry's token service did not answer: {e}"))?;
        if !res.status().is_success() {
            bail!("the registry refused a push token ({})", res.status());
        }
        let body: serde_json::Value = res.json().await?;
        let token = body
            .get("token")
            .or_else(|| body.get("access_token"))
            .and_then(|t| t.as_str())
            .filter(|t| !t.is_empty())
            .ok_or_else(|| anyhow!("the registry's token service answered without a token"))?;
        Ok((
            token.to_owned(),
            body.get("expires_in").and_then(|v| v.as_u64()),
        ))
    }
}

/// The access an image reference's host needs, checked to be `access`'s.
pub fn same_registry(access: &RegistryAccess, reference: &str) -> anyhow::Result<()> {
    let bare = reference.strip_prefix("oci://").unwrap_or(reference);
    if access.holds(bare) {
        Ok(())
    } else {
        Err(anyhow!(
            "'{reference}' is not on the registry {}",
            access.host
        ))
        .context("a chart is pulled only from the environment's registry")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_credential_is_a_username_and_a_token_or_a_token_alone() {
        let a = RegistryAccess::parse("https://ghcr.io", "acme-bot:ghp_x").unwrap();
        assert_eq!(
            (a.host.as_str(), a.username.as_str()),
            ("ghcr.io", "acme-bot")
        );
        let b = RegistryAccess::parse("https://harbor.acme.example:8443/", " tok ").unwrap();
        assert_eq!(b.host, "harbor.acme.example:8443");
        assert_eq!(b.username, DEFAULT_USERNAME);
        assert!(RegistryAccess::parse("https://ghcr.io", ":tok").is_err());
        assert!(RegistryAccess::parse("https://ghcr.io", "").is_err());
        assert!(RegistryAccess::parse("http://ghcr.io", "tok").is_err());
        assert!(
            format!("{a:?}").find("ghp_x").is_none(),
            "Debug must not print the token"
        );
    }

    #[test]
    fn a_stand_registry_the_guard_let_through_is_reached_over_its_scheme() {
        let url = reqwest::Url::parse("http://kind-registry:5000").unwrap();
        let a = RegistryAccess::from_checked(&url, "studio:local").unwrap();
        assert_eq!(a.host, "kind-registry:5000");
        assert!(a.plain_http());
        assert!(a.holds("kind-registry:5000/glasshouse"));
        let b = RegistryAccess::parse("https://ghcr.io", "u:p").unwrap();
        assert!(!b.plain_http());
        // Unlisted, a plain-http registry stays refused (the guard's list is
        // empty in tests).
        assert!(RegistryAccess::parse("http://kind-registry:5000", "studio:local").is_err());
    }

    #[test]
    fn the_docker_config_logs_in_to_the_registry_only() {
        let a = RegistryAccess::parse("https://ghcr.io", "u:p").unwrap();
        let v: serde_json::Value = serde_json::from_str(&a.docker_config_json()).unwrap();
        assert_eq!(v["auths"]["ghcr.io"]["auth"], "dTpw");
        assert_eq!(v["auths"].as_object().unwrap().len(), 1);
    }

    #[test]
    fn a_minted_token_is_written_without_the_login() {
        let a = RegistryAccess::parse("https://ghcr.io", "u:secret-login").unwrap();
        let text = a.docker_config_with_token("tok");
        assert!(!text.contains("secret-login"));
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["auths"]["ghcr.io"]["registrytoken"], "tok");
    }

    #[test]
    fn a_prefix_or_a_chart_is_on_the_registry_or_refused() {
        let a = RegistryAccess::parse("https://ghcr.io", "u:p").unwrap();
        assert!(a.holds("ghcr.io/acme"));
        assert!(a.holds("ghcr.io"));
        assert!(!a.holds("ghcr.io.evil.example/acme"));
        assert!(same_registry(&a, "oci://ghcr.io/acme/charts/shop").is_ok());
        assert!(same_registry(&a, "oci://registry.example/acme/shop").is_err());
    }

    #[test]
    fn a_bearer_challenge_names_its_token_service() {
        assert_eq!(
            bearer_challenge(
                r#"Bearer realm="https://ghcr.io/token",service="ghcr.io",scope="repository:user/image:pull""#
            ),
            Some(Challenge {
                realm: "https://ghcr.io/token".into(),
                service: Some("ghcr.io".into()),
            })
        );
        assert_eq!(bearer_challenge(r#"Basic realm="Registry""#), None);
    }
}
