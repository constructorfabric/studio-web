//! A checked image pushed from its OCI layout (#1306): what `publish` does
//! under build protection once every image passed its check, so that what
//! reaches the registry is exactly what was checked and nothing of a refused
//! image does.
//!
//! The distribution API's push, and only it: each blob (layers, config) once
//! (a `HEAD` first, then a monolithic upload streamed from the file), each
//! child manifest by its digest, then the top manifest under the build's
//! tag. The login is the Job's registry config: the push token Studio minted
//! for exactly these repositories (`registrytoken`), or the connection's
//! login, answered with a token when the registry challenges it.

use std::path::Path;

use anyhow::{Context, anyhow, bail};
use reqwest::{Method, StatusCode, header};
use serde_json::Value;

/// How the Job is logged in to the registry.
enum Login {
    Bearer(String),
    Basic(String, String),
}

struct Registry {
    http: reqwest::Client,
    base: String,
    login: Login,
    /// A token the registry gave for the scope, once challenged.
    token: Option<String>,
}

/// Push the image in the OCI `layout` to `<prefix>/<name>`, tagged `tag`,
/// logged in as `registry_config` says; the digest of the manifest pushed.
pub fn push_layout(
    layout: &Path,
    prefix: &str,
    name: &str,
    tag: &str,
    registry_config: &Path,
) -> anyhow::Result<String> {
    let layout = layout.to_path_buf();
    let (prefix, name, tag) = (prefix.to_owned(), name.to_owned(), tag.to_owned());
    let config = registry_config.to_path_buf();
    blocking(async move { push(&layout, &prefix, &name, &tag, &config).await })
}

/// `f` run to its end from the build step's synchronous code.
fn blocking<T>(f: impl std::future::Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(f)),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(f),
    }
}

async fn push(
    layout: &Path,
    prefix: &str,
    name: &str,
    tag: &str,
    config: &Path,
) -> anyhow::Result<String> {
    let (host, path) = prefix
        .split_once('/')
        .ok_or_else(|| anyhow!("`{prefix}` names no registry path"))?;
    let repo = format!("{path}/{name}");
    let mut registry = Registry {
        http: reqwest::Client::builder()
            .user_agent("constructor-studio")
            .timeout(std::time::Duration::from_secs(30 * 60))
            .build()?,
        base: format!("https://{host}"),
        login: login_for(config, host)?,
        token: None,
    };
    let top: Value = serde_json::from_slice(&std::fs::read(layout.join("index.json"))?)?;
    let first = top
        .get("manifests")
        .and_then(Value::as_array)
        .and_then(|m| m.first())
        .ok_or_else(|| anyhow!("the image's layout names no manifest"))?;
    let digest = text(first, "digest")?;
    let media = text(first, "mediaType")?;
    push_manifest(&mut registry, layout, &repo, &digest, &media, 0).await?;
    let body = std::fs::read(blob(layout, &digest)?)?;
    put_manifest(&mut registry, &repo, tag, &media, body).await?;
    println!("pushed {prefix}/{name}:{tag}@{digest}");
    Ok(digest)
}

fn text(v: &Value, key: &str) -> anyhow::Result<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("a descriptor has no {key}"))
}

fn blob(layout: &Path, digest: &str) -> anyhow::Result<std::path::PathBuf> {
    let (alg, hex) = digest
        .split_once(':')
        .ok_or_else(|| anyhow!("`{digest}` is not a digest"))?;
    if !matches!(alg, "sha256" | "sha512") || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("`{digest}` is not a digest");
    }
    Ok(layout.join("blobs").join(alg).join(hex))
}

/// A manifest's blobs (or an index's manifests), then the manifest itself
/// by its digest.
fn push_manifest<'a>(
    registry: &'a mut Registry,
    layout: &'a Path,
    repo: &'a str,
    digest: &'a str,
    media: &'a str,
    depth: u8,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send + 'a>> {
    Box::pin(async move {
        if depth > 2 {
            bail!("the image's manifests nest too deep");
        }
        let body = std::fs::read(blob(layout, digest)?)?;
        let doc: Value = serde_json::from_slice(&body)?;
        if let Some(children) = doc.get("manifests").and_then(Value::as_array) {
            for c in children {
                let (d, m) = (text(c, "digest")?, text(c, "mediaType")?);
                push_manifest(registry, layout, repo, &d, &m, depth + 1).await?;
            }
        } else {
            let config = doc.get("config").into_iter();
            let layers = doc
                .get("layers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            for d in config.chain(layers) {
                push_blob(registry, layout, repo, &text(d, "digest")?).await?;
            }
        }
        put_manifest(registry, repo, digest, media, body).await
    })
}

async fn push_blob(
    registry: &mut Registry,
    layout: &Path,
    repo: &str,
    digest: &str,
) -> anyhow::Result<()> {
    let head = registry
        .send(
            Method::HEAD,
            &format!("/v2/{repo}/blobs/{digest}"),
            repo,
            None,
        )
        .await?;
    if head.status().is_success() {
        return Ok(());
    }
    let start = registry
        .send(
            Method::POST,
            &format!("/v2/{repo}/blobs/uploads/"),
            repo,
            None,
        )
        .await?;
    if !start.status().is_success() {
        bail!(
            "the registry refused an upload to {repo} ({})",
            start.status()
        );
    }
    let location = start
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| anyhow!("the registry started an upload without a location"))?
        .to_owned();
    let mut url = if location.starts_with("https://") || location.starts_with("http://") {
        reqwest::Url::parse(&location)?
    } else {
        reqwest::Url::parse(&registry.base)?.join(&location)?
    };
    url.query_pairs_mut().append_pair("digest", digest);
    let path = blob(layout, digest)?;
    let len = std::fs::metadata(&path)?.len();
    let file = tokio::fs::File::open(&path).await?;
    let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file));
    let req = registry
        .authorized(registry.http.put(url))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, len)
        .body(body);
    let res = req
        .send()
        .await
        .with_context(|| format!("the registry did not take blob {digest}"))?;
    if !res.status().is_success() {
        bail!("the registry refused blob {digest} ({})", res.status());
    }
    Ok(())
}

async fn put_manifest(
    registry: &mut Registry,
    repo: &str,
    reference: &str,
    media: &str,
    body: Vec<u8>,
) -> anyhow::Result<()> {
    let res = registry
        .send(
            Method::PUT,
            &format!("/v2/{repo}/manifests/{reference}"),
            repo,
            Some((media, body)),
        )
        .await?;
    if !res.status().is_success() {
        bail!(
            "the registry refused the manifest {repo}:{reference} ({})",
            res.status()
        );
    }
    Ok(())
}

impl Registry {
    fn authorized(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match (&self.token, &self.login) {
            (Some(t), _) | (None, Login::Bearer(t)) => req.bearer_auth(t),
            (None, Login::Basic(u, p)) => req.basic_auth(u, Some(p)),
        }
    }

    /// `method path`, logged in; on a token challenge to a login, once more
    /// with the token the registry's token service gives for `repo`.
    async fn send(
        &mut self,
        method: Method,
        path: &str,
        repo: &str,
        body: Option<(&str, Vec<u8>)>,
    ) -> anyhow::Result<reqwest::Response> {
        let url = format!("{}{path}", self.base);
        let build = |this: &Self| {
            let mut req = this.authorized(this.http.request(method.clone(), &url));
            req = match &body {
                Some((media, bytes)) => {
                    req.header(header::CONTENT_TYPE, *media).body(bytes.clone())
                }
                None => req.header(header::CONTENT_LENGTH, "0"),
            };
            req
        };
        let first = build(self)
            .send()
            .await
            .map_err(|e| anyhow!("the registry did not answer: {e}"))?;
        if first.status() != StatusCode::UNAUTHORIZED || self.token.is_some() {
            return Ok(first);
        }
        let Login::Basic(user, pass) = &self.login else {
            return Ok(first);
        };
        let Some((realm, service)) = first
            .headers()
            .get(header::WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok())
            .and_then(challenge)
        else {
            return Ok(first);
        };
        let mut token_url = reqwest::Url::parse(&realm)?;
        {
            let mut q = token_url.query_pairs_mut();
            if let Some(s) = &service {
                q.append_pair("service", s);
            }
            q.append_pair("scope", &format!("repository:{repo}:pull,push"));
        }
        let answer: Value = self
            .http
            .get(token_url)
            .basic_auth(user, Some(pass))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        self.token = answer
            .get("token")
            .or_else(|| answer.get("access_token"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        if self.token.is_none() {
            bail!("the registry's token service gave no token");
        }
        build(self)
            .send()
            .await
            .map_err(|e| anyhow!("the registry did not answer: {e}"))
    }
}

/// `Bearer realm="…",service="…"`: the realm and the service.
fn challenge(h: &str) -> Option<(String, Option<String>)> {
    let rest = h.trim().strip_prefix("Bearer ")?;
    let mut realm = None;
    let mut service = None;
    for part in rest.split(',') {
        let (k, v) = part.trim().split_once('=')?;
        let v = v.trim_matches('"').to_owned();
        match k {
            "realm" => realm = Some(v),
            "service" => service = Some(v),
            _ => {}
        }
    }
    Some((realm?, service))
}

/// The login the Job's registry config holds for `host`.
fn login_for(config: &Path, host: &str) -> anyhow::Result<Login> {
    let doc: Value = serde_json::from_slice(
        &std::fs::read(config).context("the registry config could not be read")?,
    )?;
    let entry = doc
        .pointer(&format!(
            "/auths/{}",
            host.replace('~', "~0").replace('/', "~1")
        ))
        .ok_or_else(|| anyhow!("the registry config holds no login for {host}"))?;
    if let Some(t) = entry.get("registrytoken").and_then(Value::as_str) {
        return Ok(Login::Bearer(t.to_owned()));
    }
    if let (Some(u), Some(p)) = (
        entry.get("username").and_then(Value::as_str),
        entry.get("password").and_then(Value::as_str),
    ) {
        return Ok(Login::Basic(u.to_owned(), p.to_owned()));
    }
    let auth = entry
        .get("auth")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("the registry config's login for {host} is empty"))?;
    use base64::Engine as _;
    let decoded = base64::engine::general_purpose::STANDARD.decode(auth)?;
    let text = String::from_utf8(decoded)?;
    let (u, p) = text
        .split_once(':')
        .ok_or_else(|| anyhow!("the registry config's login for {host} is not user:password"))?;
    Ok(Login::Basic(u.to_owned(), p.to_owned()))
}
