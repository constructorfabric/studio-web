//! The Git smart-HTTP relay the gear corpus is cloned through (ADR-0027):
//! a request authenticated as a member, sent upstream with the corpus's own
//! token and streamed back. The same plumbing as the Project Git kit's
//! `studio-git` remote, kept here so this gear names no kit's crate
//! (ADR-0079); a fix to one is a fix to the other.

use authn_resolver_sdk::AuthNResolverClient;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use base64::Engine;
use toolkit_security::SecurityContext;

/// The two Git services the smart-HTTP protocol names in `info/refs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    UploadPack,
    ReceivePack,
}

impl Service {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "git-upload-pack" => Some(Self::UploadPack),
            "git-receive-pack" => Some(Self::ReceivePack),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::UploadPack => "git-upload-pack",
            Self::ReceivePack => "git-receive-pack",
        }
    }
}

/// The upstream URL for one protocol request: the source's clone URL with the
/// protocol path appended, exactly as `git` itself would build it.
///
/// Only `http(s)` is served. An `ssh://` or `git@host:` source cannot be
/// proxied over HTTP, and a `file://` one would let a workspace setting read
/// the backend's own disk.
pub fn upstream_url(clone_url: &str, protocol_path: &str) -> Option<String> {
    let base = clone_url.trim().trim_end_matches('/');
    let lower = base.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return None;
    }
    Some(format!("{base}/{protocol_path}"))
}

/// The Studio token a Git request carries: the password of Basic credentials
/// (what a credential helper hands `git`), or a Bearer token (what
/// `http.extraHeader` sends). The Basic user name is ignored.
pub fn presented_token(authorization: Option<&str>) -> Option<String> {
    let value = authorization?.trim();
    if let Some(token) = value.strip_prefix("Bearer ") {
        let token = token.trim();
        return (!token.is_empty()).then(|| token.to_owned());
    }
    let encoded = value.strip_prefix("Basic ")?.trim();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (_, password) = decoded.split_once(':')?;
    (!password.is_empty()).then(|| password.to_owned())
}

/// Basic credentials for the source host: the token as the password, the way
/// the session container's credential helper presents it.
pub fn upstream_authorization(token: &str) -> String {
    let pair = format!("oauth2:{token}");
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(pair)
    )
}

/// Request headers the Git protocol needs upstream. Everything else — the
/// caller's own `Authorization` first of all — stays here.
const FORWARD_REQUEST: [header::HeaderName; 5] = [
    header::CONTENT_TYPE,
    header::CONTENT_ENCODING,
    header::ACCEPT,
    header::USER_AGENT,
    header::HeaderName::from_static("git-protocol"),
];

/// Response headers passed back to `git`.
const FORWARD_RESPONSE: [header::HeaderName; 5] = [
    header::CONTENT_TYPE,
    header::CONTENT_ENCODING,
    header::CACHE_CONTROL,
    header::EXPIRES,
    header::PRAGMA,
];

/// A plain-text protocol failure. `git` prints the body to the user, so it says
/// what to do rather than what went wrong inside.
pub fn refuse(status: StatusCode, message: &str) -> Response {
    let mut response = Response::new(Body::from(format!("{message}\n")));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    if status == StatusCode::UNAUTHORIZED {
        // Without the challenge `git` never asks its credential helper.
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"Constructor Studio\""),
        );
    }
    response
}

/// The member a Git request comes from: the Studio token it carries (see
/// [`presented_token`]), resolved like any API token. A refusal is
/// already the answer `git` needs, 401 with the Basic challenge.
pub async fn authenticate_member(
    authn: &dyn AuthNResolverClient,
    headers: &HeaderMap,
) -> Result<SecurityContext, Response> {
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let Some(token) = presented_token(presented) else {
        return Err(refuse(
            StatusCode::UNAUTHORIZED,
            "Sign in to Constructor Studio: this remote takes your Studio token.",
        ));
    };
    match authn.authenticate(&token).await {
        Ok(result) => Ok(result.security_context),
        Err(error) => {
            tracing::debug!(%error, "studio-product: token refused");
            Err(refuse(
                StatusCode::UNAUTHORIZED,
                "Your Studio sign-in is not valid any more; sign in again.",
            ))
        }
    }
}

/// Send one smart-HTTP request to `url` (the source's `…/info/refs` or
/// `…/git-*-pack`), with `token` as the upstream credential, and hand back the
/// answer's status, a response carrying its protocol headers, and the answer
/// to stream. A source host that refuses the token is answered 403 with
/// `refused`: passing its 401 through would make `git` ask for credentials to
/// *this* host again, which cannot help.
pub async fn send_upstream(
    client: &reqwest::Client,
    url: &str,
    protocol_path: &str,
    service: Service,
    token: Option<&str>,
    request: Request,
    refused: &str,
) -> Result<(u16, axum::http::response::Builder, reqwest::Response), Response> {
    let (parts, body) = request.into_parts();
    let method = if parts.method == axum::http::Method::POST {
        reqwest::Method::POST
    } else {
        reqwest::Method::GET
    };
    let query = if protocol_path == "info/refs" {
        format!("?service={}", service.as_str())
    } else {
        String::new()
    };
    let mut upstream = client.request(method, format!("{url}{query}"));
    for name in &FORWARD_REQUEST {
        if let Some(value) = parts.headers.get(name) {
            upstream = upstream.header(name.as_str(), value.as_bytes());
        }
    }
    if let Some(token) = token {
        upstream = upstream.header(
            reqwest::header::AUTHORIZATION,
            upstream_authorization(token),
        );
    }
    if parts.method == axum::http::Method::POST {
        upstream = upstream.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }

    let answer = match upstream.send().await {
        Ok(answer) => answer,
        Err(error) => {
            // The URL is not logged: a source URL may embed credentials of its own.
            tracing::warn!(error = %error.without_url(), "studio-product: upstream unreachable");
            return Err(refuse(
                StatusCode::BAD_GATEWAY,
                "The source host could not be reached.",
            ));
        }
    };
    let status = answer.status().as_u16();
    if status == 401 || status == 403 {
        tracing::warn!(
            status,
            "studio-product: the source host refused the stored token"
        );
        return Err(refuse(StatusCode::FORBIDDEN, refused));
    }
    let mut response =
        Response::builder().status(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY));
    for name in &FORWARD_RESPONSE {
        if let Some(value) = answer.headers().get(name.as_str()) {
            response = response.header(name, value.as_bytes());
        }
    }
    Ok((status, response, answer))
}

/// The upstream answer streamed back as it arrives, nothing buffered.
pub fn stream_back(response: axum::http::response::Builder, answer: reqwest::Response) -> Response {
    response
        .body(Body::from_stream(answer.bytes_stream()))
        .unwrap_or_else(|_| {
            refuse(
                StatusCode::BAD_GATEWAY,
                "The source host sent an unreadable answer.",
            )
        })
}
