//! What organizations' CI runners are provisioned with (ADR-0090 §5): the
//! cluster their namespaces are made on (its API server, CA and the bootstrap
//! deployer's token) and the two images, the runner's and each job's.
//!
//! A platform administrator sets them in Studio (Admin › Git spaces,
//! `ci_runner_settings_set`, `PUT /studio-gitea/v1/runner-settings`): the
//! address, the CA and the images in the Git space ledger, the token in
//! credstore, write-only. While none are stored, the deployment's
//! `STUDIO_RUNNER_*` variables are read, as before they could be stored.
//!
//! Stored settings win as a whole: no variable is mixed into them, so the
//! deployment's token never goes to an address typed in Studio, and stored
//! settings whose token was never set refuse to provision rather than borrow
//! one. Clearing them makes the variables count again. Each provisioning
//! call reads them afresh.

use anyhow::{Context, Result, anyhow};

use super::model::RunnerSettings;

/// The deployment's variables, read while no settings are stored.
pub const ENV_CLUSTER_URL: &str = "STUDIO_RUNNER_CLUSTER_URL";
pub const ENV_CLUSTER_CA_FILE: &str = "STUDIO_RUNNER_CLUSTER_CA_FILE";
pub const ENV_CLUSTER_TOKEN_FILE: &str = "STUDIO_RUNNER_CLUSTER_TOKEN_FILE";
pub const ENV_RUNNER_IMAGE: &str = "STUDIO_RUNNER_IMAGE";
pub const ENV_JOB_IMAGE: &str = "STUDIO_RUNNER_JOB_IMAGE";

/// Where provisioning reads its settings now: stored in Studio, ...
pub const SOURCE_STORED: &str = "stored";
/// ... the deployment's variables, ...
pub const SOURCE_ENVIRONMENT: &str = "environment";
/// ... or nowhere: a runner cannot be provisioned.
pub const SOURCE_NONE: &str = "none";

const MAX_URL: usize = 2048;
const MAX_CA: usize = 64 * 1024;
const MAX_TOKEN: usize = 16 * 1024;
const MAX_IMAGE: usize = 512;

/// The cluster as provisioning reaches it.
pub struct ClusterAccess {
    /// The API server, `https://`, with no trailing `/`.
    pub url: String,
    /// Its CA, PEM.
    pub ca: Vec<u8>,
    /// The bootstrap deployer's token.
    pub token: String,
}

/// The settings a provisioning call runs with.
pub enum RunnerConfig {
    /// Stored by a platform administrator; the token as credstore keeps it.
    Stored {
        settings: RunnerSettings,
        token: Option<String>,
    },
    /// None stored: the deployment's variables.
    Environment,
}

impl RunnerConfig {
    /// The cluster's address, CA and token.
    pub fn cluster(&self) -> Result<ClusterAccess> {
        match self {
            Self::Stored { settings, token } => Ok(ClusterAccess {
                url: checked_url(&settings.cluster_url).map_err(|why| anyhow!(why))?,
                ca: settings.cluster_ca.as_bytes().to_vec(),
                token: token.clone().ok_or_else(|| {
                    anyhow!(
                        "the runner cluster's token is not set: set it in Admin › Git spaces \
                         (ci_runner_settings_set)"
                    )
                })?,
            }),
            Self::Environment => {
                let url = env(ENV_CLUSTER_URL)?;
                let ca_file = env(ENV_CLUSTER_CA_FILE)?;
                let token_file = env(ENV_CLUSTER_TOKEN_FILE)?;
                Ok(ClusterAccess {
                    url: checked_url(&url).map_err(|why| anyhow!("{ENV_CLUSTER_URL}: {why}"))?,
                    ca: std::fs::read(&ca_file)
                        .with_context(|| format!("{ENV_CLUSTER_CA_FILE} cannot be read"))?,
                    token: std::fs::read_to_string(&token_file)
                        .with_context(|| format!("{ENV_CLUSTER_TOKEN_FILE} cannot be read"))?
                        .trim()
                        .to_owned(),
                })
            }
        }
    }

    /// The runner's image and the job image, each pinned by digest.
    pub fn images(&self) -> Result<(String, String)> {
        let (runner, job) = match self {
            Self::Stored { settings, .. } => {
                (settings.runner_image.clone(), settings.job_image.clone())
            }
            Self::Environment => (env(ENV_RUNNER_IMAGE)?, env(ENV_JOB_IMAGE)?),
        };
        Ok((
            checked_image(&runner).map_err(|why| anyhow!(why))?,
            checked_image(&job).map_err(|why| anyhow!(why))?,
        ))
    }
}

fn env(name: &str) -> Result<String> {
    std::env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            anyhow!(
                "no runner settings are stored and {name} is not set: a platform administrator \
                 sets them in Admin › Git spaces (ci_runner_settings_set)"
            )
        })
}

/// Whether the deployment's variables name a cluster: the fallback while no
/// settings are stored.
pub fn environment_set() -> bool {
    [ENV_CLUSTER_URL, ENV_CLUSTER_CA_FILE, ENV_CLUSTER_TOKEN_FILE]
        .iter()
        .all(|name| std::env::var(name).is_ok_and(|v| !v.trim().is_empty()))
}

/// Where provisioning reads its settings: [`SOURCE_STORED`],
/// [`SOURCE_ENVIRONMENT`] or [`SOURCE_NONE`].
pub fn source(stored: bool, environment: bool) -> &'static str {
    if stored {
        SOURCE_STORED
    } else if environment {
        SOURCE_ENVIRONMENT
    } else {
        SOURCE_NONE
    }
}

/// The cluster's API server: an `https://` URL with a host and no
/// credentials, query or fragment; answered with no trailing `/`.
pub fn checked_url(raw: &str) -> Result<String, &'static str> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > MAX_URL {
        return Err("the runner cluster's URL is required, at most 2048 characters");
    }
    let url = reqwest::Url::parse(raw).map_err(|_| "the runner cluster's URL is not a URL")?;
    if url.scheme() != "https" {
        return Err("the runner cluster requires HTTPS");
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err("the runner cluster's URL names no host");
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("the runner cluster's URL carries no credentials, query or fragment");
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// The cluster's CA: one or more PEM certificates a client trusts.
pub fn checked_ca(raw: &str) -> Result<String, &'static str> {
    let pem = raw.trim();
    if pem.is_empty() || pem.len() > MAX_CA {
        return Err("the runner cluster's CA is required, a PEM of at most 64 KiB");
    }
    cluster_client(pem.as_bytes())
        .map_err(|_| "the runner cluster's CA is not a PEM certificate")?;
    Ok(format!("{pem}\n"))
}

/// The cluster's token: printable ASCII with no spaces, as a bearer token is.
pub fn checked_token(raw: &str) -> Result<String, &'static str> {
    let token = raw.trim();
    if token.is_empty() || token.len() > MAX_TOKEN {
        return Err("the runner cluster's token is required, at most 16 KiB");
    }
    if !token.chars().all(|c| c.is_ascii_graphic()) {
        return Err("the runner cluster's token is printable ASCII with no spaces");
    }
    Ok(token.to_owned())
}

/// An image pinned by digest, `<name>@sha256:<64 hex>`, with no space or
/// comma: it goes into the runner's label list.
pub fn checked_image(raw: &str) -> Result<String, &'static str> {
    let image = raw.trim();
    let pinned = image.len() <= MAX_IMAGE
        && image.split_once("@sha256:").is_some_and(|(name, digest)| {
            !name.is_empty()
                && digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        && !image.contains(|c: char| c == ',' || c.is_whitespace() || c.is_control());
    if pinned {
        Ok(image.to_owned())
    } else {
        Err("pin runner images by digest: <image>@sha256:<64 lowercase hex digits>")
    }
}

/// The client the cluster is called with: the CA's certificates trusted, no
/// redirect followed, 30 seconds a call.
pub fn cluster_client(ca: &[u8]) -> Result<reqwest::Client> {
    let certificates = reqwest::Certificate::from_pem_bundle(ca)?;
    anyhow::ensure!(
        !certificates.is_empty(),
        "the runner cluster's CA holds no certificate"
    );
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30));
    for certificate in certificates {
        builder = builder.add_root_certificate(certificate);
    }
    Ok(builder.build()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CA: &str = include_str!("../testdata/runner_cluster_ca.pem");
    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn the_url_is_https_with_a_host_and_nothing_else() {
        assert_eq!(
            checked_url(" https://cluster.example.com:6443/ ").unwrap(),
            "https://cluster.example.com:6443"
        );
        assert_eq!(
            checked_url("https://proxy.example.com/k8s/clusters/c-1").unwrap(),
            "https://proxy.example.com/k8s/clusters/c-1"
        );
        for bad in [
            "",
            "http://cluster.example.com",
            "cluster.example.com",
            "https://user:pass@cluster.example.com",
            "https://cluster.example.com/?a=b",
            "https://cluster.example.com/#x",
        ] {
            assert!(checked_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_ca_is_a_pem_certificate() {
        assert!(
            checked_ca(CA)
                .unwrap()
                .ends_with("-----END CERTIFICATE-----\n")
        );
        assert!(checked_ca("").is_err());
        assert!(checked_ca("not a certificate").is_err());
        assert!(
            checked_ca("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----").is_err()
        );
    }

    #[test]
    fn the_token_is_one_printable_word() {
        assert_eq!(checked_token(" eyJ.abc-_ \n").unwrap(), "eyJ.abc-_");
        assert!(checked_token("").is_err());
        assert!(checked_token("two words").is_err());
        assert!(checked_token("line\nbreak").is_err());
    }

    #[test]
    fn an_image_is_pinned_by_digest() {
        let image = format!("registry.example.com/ci/runner@sha256:{DIGEST}");
        assert_eq!(checked_image(&format!(" {image} ")).unwrap(), image);
        for bad in [
            "registry.example.com/ci/runner:latest".to_owned(),
            format!("@sha256:{DIGEST}"),
            format!("runner@sha256:{}", &DIGEST[..63]),
            format!("runner@sha256:{}", DIGEST.to_uppercase()),
            format!("runner,other@sha256:{DIGEST}"),
            format!("run ner@sha256:{DIGEST}"),
        ] {
            assert!(checked_image(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn stored_settings_need_their_own_token() {
        let settings = RunnerSettings {
            cluster_url: "https://cluster.example.com".into(),
            cluster_ca: CA.into(),
            runner_image: format!("runner@sha256:{DIGEST}"),
            job_image: format!("job@sha256:{DIGEST}"),
            updated_at: None,
            updated_by: None,
        };
        let without = RunnerConfig::Stored {
            settings: settings.clone(),
            token: None,
        };
        let why = without.cluster().err().unwrap().to_string();
        assert!(why.contains("token is not set"), "{why}");
        let with = RunnerConfig::Stored {
            settings,
            token: Some("t".into()),
        };
        let access = with.cluster().unwrap();
        assert_eq!(access.url, "https://cluster.example.com");
        assert_eq!(access.token, "t");
        assert!(cluster_client(&access.ca).is_ok());
        assert_eq!(with.images().unwrap().0, format!("runner@sha256:{DIGEST}"));
    }

    #[test]
    fn the_source_prefers_what_is_stored() {
        assert_eq!(source(true, true), SOURCE_STORED);
        assert_eq!(source(false, true), SOURCE_ENVIRONMENT);
        assert_eq!(source(false, false), SOURCE_NONE);
    }
}
