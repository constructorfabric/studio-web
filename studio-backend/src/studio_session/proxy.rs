//! Browser → session reverse proxy for the Kubernetes driver.
//!
//! A k8s session Pod is a ClusterIP Service with no ingress of its own. The
//! browser reaches it only through here: the frontend nginx forwards
//! `/studio/{id}/…` to the backend, and this handler proxies HTTP *and the
//! WebSocket upgrade* on to the session's Service. Authentication is the
//! session container's own gate (the 256-bit `STUDIO_SESSION_TOKEN`, passed as
//! `?token=` on the first navigation and swapped for an HttpOnly cookie) —
//! exactly as in the Docker path, so this stays a straight passthrough. An
//! unknown id (or a Loopback/Docker session, which the browser opens directly)
//! is a 404.
//!
//! With `require_construct_browser` on, every request here (the page, each
//! asset, the WebSocket upgrade) must come from Construct Browser, or it is a
//! 403 `DEVICE_NOT_TRUSTED` before the session is even looked up — so a session
//! link copied into another browser does not open the IDE. A demo-grade check:
//! the User-Agent is spoofable (see `device.rs`).
//!
//! One request is let past that check: `GET webview/service-worker.js`
//! ([`device_check_exempt`]). Android WebView — what the mobile Construct
//! Browser is — sends the app's `Construct/<version>` User-Agent only for
//! requests of a page; a service worker has no WebView of its own, so its
//! script is fetched with the system's default User-Agent, which carries no
//! such token. Refusing it here left every Theia webview (the OpenChamber chat
//! among them) waiting forever on a worker that never registered. The file is
//! Theia's own static shell, the same bytes in every session and public in the
//! npm package, and the session's gate still decides whether it is served.
//!
//! ## A shared session's people
//!
//! A shared session's gate token is every person's it was handed to, so a
//! shared session is also served only to a request carrying a person ticket
//! (`persons.rs`): `?studio_person=` on the first navigation, which this
//! proxy turns into an HttpOnly cookie of its own, scoped to the session. A
//! request without a good one is a 403 `PERSON_TICKET_REQUIRED`. Each
//! websocket upgrade asks again whether the person reaches the project and
//! holds `session.open` there, and each open websocket is kept under its
//! person, so a person whose access goes is disconnected alone and refused
//! back while the others keep working (#1311). A personal session is the
//! owner's alone and passes on its gate token, as before.
//!
//! ## Connections
//!
//! Every request goes out on one pooled client ([`upstream_client`]), so a page
//! load's hundreds of assets and socket.io's polls reuse kept-alive
//! connections to the session instead of opening one each. A websocket is
//! spliced by [`splice`]: when either side fails, or no byte moves for
//! `ide_proxy_ws_idle_secs`, or one side stops reading for that long, both
//! sides are closed. Each request and open websocket is also recorded in the
//! session's [`super::presence::BrowserPresence`], which the reaper reads.

use std::io;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Extension, Path, Request};
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioTimer};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;
use uuid::Uuid;

use super::driver::SessionAddress;
use super::rest::Sessions;

/// Hop-by-hop headers must not be forwarded by a proxy (RFC 7230 §6.1). The
/// upgrade dance re-adds `Connection`/`Upgrade` on the synthesized 101.
const HOP_BY_HOP: [&str; 8] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

pub(super) fn strip_hop_by_hop(headers: &mut header::HeaderMap) {
    for name in HOP_BY_HOP {
        headers.remove(name);
    }
}

/// How long a kept-alive connection to a session waits in the pool. Under the
/// session gate's own keep-alive (Node's default, 5 s), so the pool lets go of
/// a connection before the gate closes it under a request.
const POOL_IDLE: Duration = Duration::from_secs(4);

/// The one client every proxied request goes out on, for its connection pool.
/// A client per request (as before) opened a new TCP connection for every
/// asset and every socket.io poll.
fn upstream_client() -> &'static Client<HttpConnector, Body> {
    static CLIENT: LazyLock<Client<HttpConnector, Body>> = LazyLock::new(|| {
        Client::builder(TokioExecutor::new())
            .pool_timer(TokioTimer::new())
            .pool_idle_timeout(POOL_IDLE)
            .build_http()
    });
    &CLIENT
}

/// `/studio-session/v1/ide/{id}` — the workspace root (empty rest).
pub async fn ide_proxy_root(
    ext: Extension<Sessions>,
    Path(id): Path<Uuid>,
    req: Request,
) -> Response {
    proxy(ext, id, String::new(), req).await
}

/// `/studio-session/v1/ide/{id}/{*rest}` — every asset/WS path under it.
pub async fn ide_proxy_rest(
    ext: Extension<Sessions>,
    Path((id, rest)): Path<(Uuid, String)>,
    req: Request,
) -> Response {
    proxy(ext, id, rest, req).await
}

/// Whether a request under an IDE session skips the Construct Browser check:
/// only the script of Theia's webview service worker, which Android WebView
/// fetches without the app's User-Agent (see the module's documentation).
/// `rest` is the path under `/studio-session/v1/ide/{id}/`, without a query.
fn device_check_exempt(method: &axum::http::Method, rest: &str) -> bool {
    method == axum::http::Method::GET && rest == "webview/service-worker.js"
}

async fn proxy(
    Extension(sessions): Extension<Sessions>,
    id: Uuid,
    rest: String,
    mut req: Request,
) -> Response {
    let Some(svc) = sessions.service.as_ref() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "IDE sessions disabled").into_response();
    };
    if !device_check_exempt(req.method(), &rest)
        && let Err(refused) = super::rest::check_device(svc, req.headers())
    {
        return refused.into_response();
    }
    // Only Kubernetes (Service) sessions are proxied; a Docker (Loopback)
    // session is opened directly by the portal and never reaches here.
    let Some(session) = svc.proxy_session(id).await else {
        return (StatusCode::NOT_FOUND, "no such IDE session").into_response();
    };
    let (host, port) = match &session.address {
        SessionAddress::Service { host, port } => (host.clone(), *port),
        SessionAddress::Loopback { .. } => {
            return (StatusCode::NOT_FOUND, "no such IDE session").into_response();
        }
    };
    let is_upgrade = req.headers().contains_key(header::UPGRADE);
    // A shared session: whose request is this (see the module's
    // documentation)?
    let mut person = None;
    let mut set_cookie = None;
    if session.owner.is_none() && !session.session_token.is_empty() {
        let carried = super::persons::carried(id, req.uri().query(), req.headers());
        let named = carried
            .as_ref()
            .and_then(|(ticket, _)| super::persons::verify(&session.session_token, id, ticket));
        let Some(who) = named else {
            return person_refused("PERSON_TICKET_REQUIRED");
        };
        if svc.persons().is_cut_off(id, who) {
            return person_refused("PERSON_CUT_OFF");
        }
        if is_upgrade && !svc.person_may_connect(who, session.workspace_id).await {
            svc.persons().cut_off(id, &[who]);
            return person_refused("PERSON_CUT_OFF");
        }
        if let Some((ticket, true)) = carried {
            set_cookie = Some(format!(
                "{}={ticket}; Path=/; HttpOnly; SameSite=Lax",
                super::persons::cookie_name(id)
            ));
        }
        person = Some(who);
    }
    // Where transfers are reviewed (#1305), the IDE's own download paths are
    // refused here and its upload paths recorded: outside the session, where
    // its user cannot undo it.
    let mut upload = None;
    if super::transfers::reviewed() {
        let declared = req
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());
        let audit = crate::audit::Audit::new(std::sync::Arc::clone(&sessions.hub));
        let method = req.method().clone();
        let (parts, body) = req.into_parts();
        let body =
            match super::transfers::hold(&audit, &session, &method, &rest, declared, body).await {
                super::transfers::Verdict::Pass(body) => body,
                super::transfers::Verdict::Refused(answer) => return answer,
                super::transfers::Verdict::Upload(held, body) => {
                    upload = Some(held);
                    body
                }
            };
        req = Request::from_parts(parts, body);
    }
    // A browser is on this session: the reaper does not stop it as idle.
    let presence = std::sync::Arc::clone(svc.presence());
    presence.touch(id, super::service::now_secs());
    let ws_idle = svc.proxy_ws_idle();

    let query = req
        .uri()
        .query()
        .map(super::persons::without_ticket)
        .filter(|q| !q.is_empty())
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    // Resolve the Kubernetes Service explicitly before handing the request to
    // hyper.  The backend's Tokio resolver already drives the readiness probe;
    // using it here avoids relying on hyper's per-request DNS connector, which
    // can reject otherwise reachable `*.svc.cluster.local` names in minimal
    // runtime images. `SocketAddr` also formats IPv6 addresses with brackets,
    // so the resulting URI remains valid for either address family.
    let resolved = match tokio::net::lookup_host((host.as_str(), port)).await {
        Ok(mut addresses) => match addresses.next() {
            Some(address) => address,
            None => {
                tracing::warn!(%host, port, "studio-session: IDE service DNS returned no addresses");
                return (StatusCode::BAD_GATEWAY, "session service has no address").into_response();
            }
        },
        Err(error) => {
            tracing::warn!(%host, port, %error, "studio-session: IDE service DNS lookup failed");
            return (StatusCode::BAD_GATEWAY, "session service lookup failed").into_response();
        }
    };
    let upstream: Uri = match format!("http://{resolved}/{rest}{query}").parse() {
        Ok(u) => u,
        Err(e) => {
            return (StatusCode::BAD_GATEWAY, format!("bad upstream uri: {e}")).into_response();
        }
    };

    // The client (browser-facing) upgrade future must be taken BEFORE the
    // request is consumed by the upstream call.
    let client_on_upgrade = if is_upgrade {
        Some(hyper::upgrade::on(&mut req))
    } else {
        None
    };
    let upgrade_hdr = req.headers().get(header::UPGRADE).cloned();

    // Rebuild the request for the upstream: same method, upstream uri, headers
    // minus hop-by-hop, original body.
    let (mut parts, body) = req.into_parts();
    parts.uri = upstream;
    strip_hop_by_hop(&mut parts.headers);
    if is_upgrade {
        // Re-assert the upgrade intent on the forwarded request so hyper opens
        // the upstream connection in upgrade mode.
        parts.headers.insert(
            header::CONNECTION,
            header::HeaderValue::from_static("upgrade"),
        );
        if let Some(u) = &upgrade_hdr {
            parts.headers.insert(header::UPGRADE, u.clone());
        }
    }
    let forwarded = Request::from_parts(parts, body);

    let answered = upstream_client().request(forwarded).await;
    if let Some(upload) = upload {
        let status = answered
            .as_ref()
            .map_or(StatusCode::BAD_GATEWAY, hyper::Response::status);
        upload.close(status).await;
    }
    let mut upstream_resp = match answered {
        Ok(r) => r.map(Body::new),
        Err(_e) => {
            // Do not log the URI: the first IDE navigation carries the
            // per-session gate token in its query string.
            tracing::warn!(
                %host,
                port,
                "studio-session: IDE upstream request failed"
            );
            return (StatusCode::BAD_GATEWAY, "session upstream unreachable").into_response();
        }
    };

    if upstream_resp.status() == StatusCode::SWITCHING_PROTOCOLS {
        // Splice the two upgraded connections together and stream bytes both
        // ways until both sides close, either fails, or the pair stalls.
        let upstream_on_upgrade = hyper::upgrade::on(&mut upstream_resp);
        if let Some(client_on_upgrade) = client_on_upgrade {
            // A shared session's socket is kept under its person, so their
            // access going closes it (`persons.rs`).
            let persons = std::sync::Arc::clone(svc.persons());
            let conn = persons.next_id();
            let kept = std::sync::Arc::clone(&persons);
            let task = tokio::spawn(async move {
                match tokio::try_join!(client_on_upgrade, upstream_on_upgrade) {
                    Ok((client_io, upstream_io)) => {
                        let _attached = presence.attach(id, super::service::now_secs());
                        let client_io = hyper_util::rt::TokioIo::new(client_io);
                        let upstream_io = hyper_util::rt::TokioIo::new(upstream_io);
                        if let Err(e) = splice(client_io, upstream_io, ws_idle).await {
                            tracing::debug!(%id, "studio-session: IDE ws proxy closed: {e}");
                        }
                    }
                    Err(e) => tracing::warn!("studio-session: IDE ws upgrade failed: {e}"),
                }
                if let Some(who) = person {
                    kept.disconnected(id, who, conn);
                }
            });
            if let Some(who) = person {
                persons.connected(id, who, conn, task.abort_handle());
            }
        }
        // Hand the 101 (with the upstream's headers) back to the browser; the
        // spawned task owns the bytes from here.
        let mut resp = Response::builder().status(StatusCode::SWITCHING_PROTOCOLS);
        if let Some(h) = resp.headers_mut() {
            *h = upstream_resp.headers().clone();
            append_cookie(h, set_cookie.as_deref());
        }
        return resp.body(Body::empty()).unwrap_or_else(|_| {
            (StatusCode::INTERNAL_SERVER_ERROR, "proxy 101 build failed").into_response()
        });
    }

    // Plain HTTP: strip hop-by-hop from the response and pass it through.
    strip_hop_by_hop(upstream_resp.headers_mut());
    append_cookie(upstream_resp.headers_mut(), set_cookie.as_deref());
    upstream_resp.into_response()
}

/// 403 for a shared session's request whose person is not admitted.
fn person_refused(reason: &'static str) -> Response {
    (
        StatusCode::FORBIDDEN,
        format!(
            "{reason}: this shared IDE session is opened from Studio by a person who may open \
             the project's sessions"
        ),
    )
        .into_response()
}

/// Add the person cookie, beside the session gate's own.
fn append_cookie(headers: &mut header::HeaderMap, cookie: Option<&str>) {
    if let Some(value) = cookie.and_then(|c| header::HeaderValue::from_str(c).ok()) {
        headers.append(header::SET_COOKIE, value);
    }
}

/// Stamps the moment bytes last moved, in milliseconds since `start`.
fn stamp(moved: &AtomicU64, start: Instant) {
    let elapsed = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    moved.fetch_max(elapsed, Ordering::Relaxed);
}

/// One direction of a spliced pair: read, write it on, until end of stream.
/// A write that stays blocked for `idle` (the far side stopped reading) is an
/// error, which closes the pair.
async fn pump<R, W>(
    mut from: R,
    mut to: W,
    idle: Option<Duration>,
    moved: &AtomicU64,
    start: Instant,
) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = from.read(&mut buf).await?;
        if n == 0 {
            // Half-close, as `copy_bidirectional` does: the other direction
            // may still have bytes to deliver.
            let _ = to.shutdown().await;
            return Ok(());
        }
        stamp(moved, start);
        let write = async {
            to.write_all(&buf[..n]).await?;
            to.flush().await
        };
        match idle {
            Some(limit) => tokio::time::timeout(limit, write).await.map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "the peer stopped reading")
            })??,
            None => write.await?,
        }
        stamp(moved, start);
    }
}

/// Bytes both ways between the browser's and the session's halves of one
/// upgraded connection, until both ends have closed.
///
/// Returns early, closing BOTH sides (they are dropped with the returned
/// future), when either direction fails, when one side does not take a write
/// for `idle`, or when no byte moves either way for `idle`. `copy_bidirectional`
/// did none of that: a browser that stopped reading left the pair open with
/// megabytes queued and the session's FIN stuck behind them. `None` never
/// times out.
async fn splice<A, B>(a: A, b: B, idle: Option<Duration>) -> io::Result<()>
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    let (a_read, a_write) = tokio::io::split(a);
    let (b_read, b_write) = tokio::io::split(b);
    let start = Instant::now();
    let moved = AtomicU64::new(0);
    let there = pump(a_read, b_write, idle, &moved, start);
    let back = pump(b_read, a_write, idle, &moved, start);
    tokio::pin!(there, back);
    let (mut there_done, mut back_done) = (false, false);
    while !(there_done && back_done) {
        let quiet = async {
            let Some(limit) = idle else {
                return std::future::pending::<()>().await;
            };
            loop {
                let deadline = start + Duration::from_millis(moved.load(Ordering::Relaxed)) + limit;
                if Instant::now() >= deadline {
                    return;
                }
                tokio::time::sleep_until(deadline).await;
            }
        };
        tokio::select! {
            done = &mut there, if !there_done => {
                done?;
                there_done = true;
            }
            done = &mut back, if !back_done => {
                done?;
                back_done = true;
            }
            () = quiet => {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "no traffic either way"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{device_check_exempt, splice, upstream_client};
    use axum::http::Method;
    use std::io;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll};
    use std::time::Duration;
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf, duplex};

    const IDLE: Option<Duration> = Some(Duration::from_millis(200));
    const LONG: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn bytes_pass_both_ways_until_both_ends_close() {
        let (mut browser, a) = duplex(64 * 1024);
        let (b, mut session) = duplex(64 * 1024);
        let pair = tokio::spawn(splice(a, b, IDLE));

        browser.write_all(b"ping").await.unwrap();
        let mut got = [0u8; 4];
        session.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ping");
        session.write_all(b"pong").await.unwrap();
        browser.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"pong");

        // The browser closes first; the session still gets to answer.
        browser.shutdown().await.unwrap();
        let mut rest = Vec::new();
        assert_eq!(
            session.read_to_end(&mut rest).await.unwrap(),
            0,
            "the half-close arrives"
        );
        session.write_all(b"bye").await.unwrap();
        drop(session);
        let mut tail = Vec::new();
        browser.read_to_end(&mut tail).await.unwrap();
        assert_eq!(tail, b"bye");
        let done = tokio::time::timeout(LONG, pair).await.unwrap().unwrap();
        assert!(done.is_ok(), "{done:?}");
    }

    /// The stand's case: the browser stops reading, the session keeps writing.
    #[tokio::test]
    async fn a_side_that_stops_reading_closes_both() {
        let (mut browser, a) = duplex(4 * 1024);
        let (b, mut session) = duplex(4 * 1024);
        let pair = tokio::spawn(splice(a, b, IDLE));
        let writer = tokio::spawn(async move {
            let chunk = [7u8; 1024];
            while session.write_all(&chunk).await.is_ok() {
                // Keeps the session side busy, as Theia was.
            }
        });

        let done = tokio::time::timeout(LONG, pair).await.unwrap().unwrap();
        assert_eq!(done.unwrap_err().kind(), io::ErrorKind::TimedOut);
        tokio::time::timeout(LONG, writer)
            .await
            .expect("the session side is closed too")
            .unwrap();
        let mut drained = Vec::new();
        tokio::time::timeout(LONG, browser.read_to_end(&mut drained))
            .await
            .expect("the browser side reaches its end")
            .unwrap();
    }

    // The idle tests run on tokio's paused clock (the splice's clock is
    // tokio's): time moves only when every task waits, so a timer slip on a
    // saturated runner cannot close a pair that is talking, and the waits
    // take no real time.
    #[tokio::test(start_paused = true)]
    async fn a_pair_quiet_for_too_long_is_closed() {
        let (mut browser, a) = duplex(1024);
        let (b, mut session) = duplex(1024);
        let pair = tokio::spawn(splice(a, b, IDLE));
        let done = tokio::time::timeout(LONG, pair).await.unwrap().unwrap();
        assert_eq!(done.unwrap_err().kind(), io::ErrorKind::TimedOut);
        let mut buf = [0u8; 1];
        assert_eq!(browser.read(&mut buf).await.unwrap(), 0);
        assert_eq!(session.read(&mut buf).await.unwrap(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn traffic_keeps_a_pair_open_past_the_idle_limit() {
        let (mut browser, a) = duplex(1024);
        let (b, mut session) = duplex(1024);
        let pair = tokio::spawn(splice(a, b, IDLE));
        for _ in 0..6 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            browser.write_all(b"2").await.unwrap();
            let mut got = [0u8; 1];
            session.read_exact(&mut got).await.unwrap();
        }
        assert!(
            !pair.is_finished(),
            "600 ms of pings outlast a 200 ms limit"
        );
        pair.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn no_limit_never_times_out() {
        let (_browser, a) = duplex(1024);
        let (b, _session) = duplex(1024);
        let pair = tokio::spawn(splice(a, b, None));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(!pair.is_finished());
        pair.abort();
    }

    /// A socket that fails on its first read (a reset), and takes any write.
    struct Reset;

    impl AsyncRead for Reset {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()))
        }
    }

    impl AsyncWrite for Reset {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Ok(buf.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn an_error_on_one_side_closes_the_other() {
        let (b, mut session) = duplex(1024);
        let done = tokio::time::timeout(LONG, splice(Reset, b, None))
            .await
            .unwrap();
        assert_eq!(done.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
        let mut buf = [0u8; 1];
        assert_eq!(
            session.read(&mut buf).await.unwrap(),
            0,
            "the session side is closed"
        );
    }

    /// Two requests in a row reuse one connection to the session.
    #[tokio::test]
    async fn requests_share_a_pooled_connection() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut seen = Vec::new();
                    let mut buf = [0u8; 1024];
                    loop {
                        let Ok(n) = socket.read(&mut buf).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        seen.extend_from_slice(&buf[..n]);
                        while let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") {
                            seen.drain(..end + 4);
                            let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                            if socket.write_all(reply).await.is_err() {
                                return;
                            }
                        }
                    }
                });
            }
        });

        for _ in 0..3 {
            let req = axum::http::Request::get(format!("http://{addr}/asset"))
                .body(axum::body::Body::empty())
                .unwrap();
            let resp = upstream_client().request(req).await.unwrap();
            assert_eq!(resp.status(), 200);
            let body = http_body_util::BodyExt::collect(resp.into_body())
                .await
                .unwrap();
            assert_eq!(&body.to_bytes()[..], b"ok");
            // The finished connection goes back to the pool on its own task.
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            accepted.load(Ordering::SeqCst),
            1,
            "one connection for three requests"
        );
    }

    #[test]
    fn only_the_webview_worker_script_skips_the_device_check() {
        let worker = "webview/service-worker.js";
        assert!(device_check_exempt(&Method::GET, worker));
        assert!(!device_check_exempt(&Method::POST, worker));
        for rest in [
            "",
            "webview/index.html",
            "webview/theia-resource/etc/passwd",
            "x/webview/service-worker.js",
            "webview/service-worker.js/x",
        ] {
            assert!(!device_check_exempt(&Method::GET, rest), "{rest}");
        }
    }
}
