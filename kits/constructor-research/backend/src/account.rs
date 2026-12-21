//! The two calls the Research connector makes of Research's public API
//! itself (ADR-0049 §1, §6): who a credential is (`GET /auth/session`, the
//! connection's test) and a new access key made with a sign-in's token
//! (`POST /access-keys`).
//!
//! Studio's full Research client -- desks, builds, applications, services --
//! is the delivery kit's (`kits/delivery/backend`, `research_api`), the gear
//! that builds and runs on Research. The connector driver keeps only these
//! two, so neither kit's crate depends on the other's; they speak to
//! Research the same way: the same roots, the same `X-Research-AccessKey`
//! header for a key, the same words for a refusal.

use anyhow::{anyhow, bail};
use serde::Deserialize;

/// What an access key starts with: one Research made for a member.
pub const ACCESS_KEY_PREFIX: &str = "rk-";

/// The header a key goes in; an IDP token is a plain bearer.
const ACCESS_KEY_HEADER: &str = "X-Research-AccessKey";

/// How long one call may take.
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// What to do when Research refuses a key with 403: the licence every `rk-`
/// key call needs.
const NEEDS_LICENCE: &str = "an access key works only for a Research account whose \
    organization holds the Research licence (Research.Full or Research.API): ask your Research \
    administrator to grant it, or connect a Research account that has it";

/// `GET /auth/session`: the member the token is.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Me {
    pub id: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
}

impl Me {
    pub fn display_name(&self) -> Option<String> {
        let name = [&self.first_name, &self.last_name]
            .into_iter()
            .flatten()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if name.is_empty() {
            self.email.clone()
        } else {
            Some(name)
        }
    }
}

/// `POST /access-keys`: a member's key and its id.
#[derive(Clone, Deserialize)]
pub struct AccessKey {
    pub id: String,
    pub key: String,
}

impl std::fmt::Debug for AccessKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccessKey")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Research's account API as the connector calls it, with one token.
pub struct ResearchAccount {
    http: reqwest::Client,
    /// `https://<stand>/api/platform-account/v1`.
    account: String,
    token: String,
}

impl ResearchAccount {
    pub fn new(http: reqwest::Client, api_url: &str, token: String) -> Self {
        let t = api_url.trim().trim_end_matches('/');
        let account = if t.ends_with("/api/platform-account") {
            format!("{t}/v1")
        } else {
            t.to_owned()
        };
        Self {
            http,
            account,
            token,
        }
    }

    fn authorized(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if self.token.starts_with(ACCESS_KEY_PREFIX) {
            req.header(ACCESS_KEY_HEADER, format!("Bearer {}", self.token))
        } else {
            req.bearer_auth(&self.token)
        }
    }

    /// The member the token is.
    pub async fn me(&self) -> anyhow::Result<Me> {
        /// The session carries the member under `user`; the bare shape is
        /// accepted too.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Session {
            Of { user: Me },
            Bare(Me),
        }
        let what = "who is signed in";
        let res = self
            .authorized(self.http.get(format!("{}/auth/session", self.account)))
            .timeout(CALL_TIMEOUT)
            .send()
            .await
            .map_err(|e| unreachable(what, &e))?;
        if !res.status().is_success() {
            return Err(refused(res, what).await);
        }
        let session: Session = res.json().await.map_err(|e| {
            anyhow!("Constructor Research's answer to {what} is not what Studio expects: {e}")
        })?;
        Ok(match session {
            Session::Of { user } | Session::Bare(user) => user,
        })
    }

    /// A new access key of the member's, made with the IDP token of a
    /// sign-in (a key cannot make keys). Research shows the key only in this
    /// answer.
    pub async fn create_access_key(
        &self,
        name: &str,
        expires_at: &str,
    ) -> anyhow::Result<AccessKey> {
        // `/access-keys` sits on the account API's root, not under `/v1`.
        let root = self.account.strip_suffix("/v1").unwrap_or(&self.account);
        let what = "making an access key";
        let res = self
            .authorized(self.http.post(format!("{root}/access-keys")))
            .json(&serde_json::json!({ "name": name, "expires_at": expires_at }))
            .timeout(CALL_TIMEOUT)
            .send()
            .await
            .map_err(|e| unreachable(what, &e))?;
        if !res.status().is_success() {
            return Err(refused(res, what).await);
        }
        let key: AccessKey = res.json().await.map_err(|e| {
            anyhow!("Constructor Research's answer to {what} is not what Studio expects: {e}")
        })?;
        if !key.key.starts_with(ACCESS_KEY_PREFIX) {
            bail!("Constructor Research made no access key");
        }
        Ok(key)
    }
}

fn unreachable(what: &str, e: &reqwest::Error) -> anyhow::Error {
    anyhow!("Constructor Research could not be reached ({what}): {e}")
}

/// Research's own words for a refusal, and the licence it needs on a 403.
async fn refused(res: reqwest::Response, what: &str) -> anyhow::Error {
    let status = res.status();
    let body = res.text().await.unwrap_or_default();
    let json: Option<serde_json::Value> = serde_json::from_str(&body).ok();
    let said = json
        .as_ref()
        .and_then(|v| {
            let text = |v: &serde_json::Value| v.as_str().map(str::to_owned);
            let detail = v.get("detail");
            detail
                .and_then(|d| d.get("msg"))
                .and_then(text)
                .or_else(|| detail.and_then(text))
                .or_else(|| v.get("message").and_then(text))
                .or_else(|| v.get("msg").and_then(text))
        })
        .unwrap_or_else(|| {
            let folded = body.split_whitespace().collect::<Vec<_>>().join(" ");
            let short: String = folded.chars().take(200).collect();
            if short.is_empty() {
                status.to_string()
            } else {
                format!("{status}: {short}")
            }
        });
    if status == reqwest::StatusCode::FORBIDDEN || said.to_lowercase().contains("licensed feature")
    {
        let said = said.trim_end_matches('.');
        return anyhow!("Constructor Research refused {what}: {said}; {NEEDS_LICENCE}");
    }
    anyhow!("Constructor Research refused {what}: {said}")
}
