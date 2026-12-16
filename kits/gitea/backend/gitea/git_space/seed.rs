//! The installation Git, connected from the deployment's Secret at every
//! start (the chart's `backend.installationGit`): one platform connection,
//! marked as the installation Git, and the admin-scoped token provisioning
//! uses. Nobody types it in.
//!
//! The Secret's values come as environment variables ([`SeedConfig::from_env`]).
//! A hash of them is kept in the ledger, never a value: a start whose Secret
//! did not change leaves everything as it is; a changed one replaces the
//! connection's token and address and mints the provisioning token again.
//!
//! The provisioning token: Gitea's admin API (users, organizations, teams)
//! needs `write:admin`, which the connection's own token does not carry. When
//! the Secret holds an admin-scoped token (`adminToken`) it is used as it is;
//! otherwise the administrator's user name and password sign in to Gitea once
//! (basic auth, the only way Gitea makes a token) to make `studio-provisioner`,
//! replacing the one of that name. The token goes to credstore; the password
//! is never kept anywhere but the Secret.

use std::time::Duration;

use sha2::{Digest, Sha256};
use toolkit::client_hub::ClientHub;
use tracing::{info, warn};
use uuid::Uuid;

use super::PROVISIONER_SECRET_REF;
use super::gitea_admin::{GiteaAdmin, PROVISIONER_TOKEN_SCOPES};
use super::model::{Installation, SOURCE_DEPLOYMENT_SECRET};
use super::service::{GitSpaceService, PROVIDER};
use crate::connectors::sdk::ConnectorService;

/// The seeded connection's id: the same at every start, so a start replaces
/// it rather than adding another.
pub const SEEDED_CONNECTION_ID: Uuid = Uuid::from_u128(0x6175_0e9a_17e0_4c3b_9d21_0000_0000_617e);
/// Its label.
pub const SEEDED_LABEL: &str = "Installation Git";
/// The name of the token minted for provisioning.
pub const PROVISIONER_TOKEN_NAME: &str = "studio-provisioner";

/// The environment the chart fills from the Secret.
pub const ENV_KIND: &str = "STUDIO_INSTALLATION_GIT_KIND";
pub const ENV_URL: &str = "STUDIO_INSTALLATION_GIT_URL";
pub const ENV_TOKEN: &str = "STUDIO_INSTALLATION_GIT_TOKEN";
pub const ENV_USERNAME: &str = "STUDIO_INSTALLATION_GIT_USERNAME";
pub const ENV_PASSWORD: &str = "STUDIO_INSTALLATION_GIT_PASSWORD";
pub const ENV_ADMIN_TOKEN: &str = "STUDIO_INSTALLATION_GIT_ADMIN_TOKEN";
pub const ENV_ORG: &str = "STUDIO_INSTALLATION_GIT_ORG";

/// What the Secret said. `Debug` names no secret.
#[derive(Clone, PartialEq, Eq)]
pub struct SeedConfig {
    pub kind: String,
    pub url: String,
    pub token: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub admin_token: Option<String>,
    pub org: Option<String>,
}

impl std::fmt::Debug for SeedConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SeedConfig")
            .field("kind", &self.kind)
            .field("url", &self.url)
            .field("org", &self.org)
            .finish_non_exhaustive()
    }
}

impl SeedConfig {
    /// From the process environment; `None` when no installation Git is set
    /// (no address or no token).
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<Self>> {
        let read = |k: &str| {
            get(k)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let (Some(url), Some(token)) = (read(ENV_URL), read(ENV_TOKEN)) else {
            return Ok(None);
        };
        let kind = read(ENV_KIND).unwrap_or_else(|| PROVIDER.to_owned());
        if kind != PROVIDER {
            anyhow::bail!("the installation Git is `{kind}`; this Studio provisions only `gitea`");
        }
        Ok(Some(Self {
            kind,
            url,
            token,
            username: read(ENV_USERNAME),
            password: get(ENV_PASSWORD).filter(|v| !v.is_empty()),
            admin_token: read(ENV_ADMIN_TOKEN),
            org: read(ENV_ORG),
        }))
    }

    /// The hash the ledger keeps of these values.
    pub fn hash(&self) -> String {
        let mut h = Sha256::new();
        for part in [
            Some(self.kind.as_str()),
            Some(self.url.as_str()),
            Some(self.token.as_str()),
            self.username.as_deref(),
            self.password.as_deref(),
            self.admin_token.as_deref(),
            self.org.as_deref(),
        ] {
            h.update(part.unwrap_or("\u{1}").as_bytes());
            h.update([0u8]);
        }
        hex::encode(h.finalize())
    }

    /// Whether provisioning gets a token of its own from these values.
    pub fn has_provisioner(&self) -> bool {
        self.admin_token.is_some() || (self.username.is_some() && self.password.is_some())
    }
}

/// The provisioning token: the Secret's admin token, or one minted as the
/// administrator (the `studio-provisioner` of that name replaced).
pub async fn provisioner_token(
    http: &reqwest::Client,
    cfg: &SeedConfig,
) -> anyhow::Result<Option<String>> {
    if let Some(t) = &cfg.admin_token {
        return Ok(Some(t.clone()));
    }
    let (Some(user), Some(password)) = (&cfg.username, &cfg.password) else {
        return Ok(None);
    };
    let gitea = GiteaAdmin::new(http.clone(), &cfg.url, "");
    let token = gitea
        .issue_token(
            user,
            password,
            PROVISIONER_TOKEN_NAME,
            &PROVISIONER_TOKEN_SCOPES,
        )
        .await
        .map_err(|e| anyhow::anyhow!("cannot make the provisioning token as `{user}`: {e:#}"))?;
    Ok(Some(token))
}

/// What a start did.
#[derive(Debug, PartialEq, Eq)]
pub enum Seeded {
    Unchanged,
    Applied,
}

/// Apply the Secret once.
pub async fn seed_once(
    connectors: &ConnectorService,
    git_spaces: &GitSpaceService,
    http: &reqwest::Client,
    cfg: &SeedConfig,
) -> anyhow::Result<Seeded> {
    let hash = cfg.hash();
    let current = git_spaces.installation_setting().await?;
    let present = connectors
        .platform_connections()
        .await?
        .iter()
        .any(|c| c.id == SEEDED_CONNECTION_ID);
    let provisioner_kept = !cfg.has_provisioner()
        || connectors
            .platform_secret(PROVISIONER_SECRET_REF)
            .await
            .ok()
            .flatten()
            .is_some();
    if present
        && provisioner_kept
        && current.as_ref().is_some_and(|i| {
            i.connection_id == SEEDED_CONNECTION_ID && i.seed_hash.as_deref() == Some(hash.as_str())
        })
    {
        return Ok(Seeded::Unchanged);
    }
    connectors
        .upsert_platform_connection(
            SEEDED_CONNECTION_ID,
            PROVIDER,
            SEEDED_LABEL,
            &cfg.url,
            &cfg.token,
        )
        .await?;
    let provisioner = match provisioner_token(http, cfg).await? {
        Some(token) => {
            connectors
                .keep_platform_secret(PROVISIONER_SECRET_REF, &token)
                .await?;
            true
        }
        None => false,
    };
    git_spaces
        .record_installation(Installation {
            connection_id: SEEDED_CONNECTION_ID,
            source: SOURCE_DEPLOYMENT_SECRET.to_owned(),
            seed_hash: Some(hash),
            org: cfg.org.clone(),
            provisioner,
            updated_at: None,
        })
        .await?;
    Ok(Seeded::Applied)
}

/// Apply the Secret at start, retried while what it needs (studio-connector's
/// catalogue, credstore, Gitea) is not up yet. The kit's gear starts before
/// studio-connector does, so the catalogue is resolved from the ClientHub at
/// each attempt.
pub fn spawn(hub: std::sync::Arc<ClientHub>, git_spaces: std::sync::Arc<GitSpaceService>) {
    let cfg = match SeedConfig::from_env() {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            info!("gitea kit: no installation Git in this deployment's environment");
            return;
        }
        Err(e) => {
            warn!("gitea kit: the installation Git is not seeded: {e:#}");
            return;
        }
    };
    tokio::spawn(async move {
        let http = match super::gitea_admin::http_client() {
            Ok(h) => h,
            Err(e) => {
                warn!("gitea kit: no HTTP client for the installation Git: {e:#}");
                return;
            }
        };
        const ATTEMPTS: u32 = 30;
        for attempt in 1..=ATTEMPTS {
            let attempt_result = match hub.get::<ConnectorService>() {
                Ok(connectors) => seed_once(&connectors, &git_spaces, &http, &cfg).await,
                Err(_) => Err(anyhow::anyhow!("studio-connector has not started")),
            };
            match attempt_result {
                Ok(Seeded::Applied) => {
                    info!(url = %cfg.url, "gitea kit: installation Git connected from the deployment's Secret");
                    return;
                }
                Ok(_) => {
                    info!("gitea kit: installation Git unchanged");
                    return;
                }
                Err(e) if attempt < ATTEMPTS => {
                    warn!(attempt, "gitea kit: installation Git not seeded yet: {e:#}");
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
                Err(e) => {
                    warn!("gitea kit: installation Git not seeded: {e:#}");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn nothing_is_seeded_without_an_address_and_a_token() {
        assert_eq!(SeedConfig::from_lookup(env(&[])).unwrap(), None);
        assert_eq!(
            SeedConfig::from_lookup(env(&[(ENV_URL, "https://git.example.org")])).unwrap(),
            None
        );
        assert_eq!(
            SeedConfig::from_lookup(env(&[(ENV_URL, " "), (ENV_TOKEN, "t")])).unwrap(),
            None
        );
    }

    #[test]
    fn only_gitea_is_provisioned() {
        let e = SeedConfig::from_lookup(env(&[
            (ENV_KIND, "gitlab"),
            (ENV_URL, "https://git.example.org"),
            (ENV_TOKEN, "t"),
        ]))
        .unwrap_err();
        assert!(e.to_string().contains("only `gitea`"), "{e}");
    }

    #[test]
    fn the_hash_moves_with_any_value_and_debug_names_no_secret() {
        let base = [
            (ENV_URL, "https://git.example.org"),
            (ENV_TOKEN, "tok-123"),
            (ENV_USERNAME, "root"),
            (ENV_PASSWORD, "pw-456"),
        ];
        let a = SeedConfig::from_lookup(env(&base)).unwrap().unwrap();
        assert!(a.has_provisioner());
        let mut changed = base;
        changed[3] = (ENV_PASSWORD, "pw-789");
        let b = SeedConfig::from_lookup(env(&changed)).unwrap().unwrap();
        assert_ne!(a.hash(), b.hash());
        assert_eq!(a.hash(), a.clone().hash());
        let shown = format!("{a:?}");
        assert!(
            !shown.contains("tok-123") && !shown.contains("pw-456"),
            "{shown}"
        );
        assert!(!a.hash().contains("tok-123"));
    }

    #[test]
    fn without_credentials_there_is_no_provisioner() {
        let c =
            SeedConfig::from_lookup(env(&[(ENV_URL, "https://g.example.org"), (ENV_TOKEN, "t")]))
                .unwrap()
                .unwrap();
        assert!(!c.has_provisioner());
    }
}
