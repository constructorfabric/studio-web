//! The layer every gear's API passes through, as a kit's gear puts it on its
//! router: the installation's trusted-device check, and the request's facts
//! the audit reads.
//!
//! Where the installation requires its own desktop browser everywhere, the
//! core refuses an API call from any other browser. A kit's gear puts the
//! same check on its router as the last thing its `register_rest` does:
//! `Ok(studio_kit_ports::gate::gate_api(router))`. The check is the core's
//! (studio-session), submitted here once ([`ApiGate`]); a build that links
//! no core sets the request's facts only.
//!
//! The same layer sets the request's facts ([`request_facts`]): the channel
//! and tool it says, its correlation id, the client's address and the route,
//! which the audit's handle reads for every event the request writes
//! (ADR-0092 D6).

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;

use crate::audit::RequestFacts;

/// The core's gate, submitted once, by the core:
/// `inventory::submit! { ApiGate { gate } }`.
pub struct ApiGate {
    /// `router` behind the check when the installation has it on, and the
    /// request's facts set.
    pub gate: fn(axum::Router) -> axum::Router,
}

inventory::collect!(ApiGate);

/// `router` behind the installation's trusted-device check when it has it on,
/// and with the request's facts set ([`request_facts`]).
pub fn gate_api(router: axum::Router) -> axum::Router {
    match inventory::iter::<ApiGate>.into_iter().next() {
        Some(core) => (core.gate)(router),
        None => router.layer(axum::middleware::from_fn(request_facts)),
    }
}

/// Set the request's facts for what it runs ([`RequestFacts`]), once: each
/// gear's router wraps every route registered before it, so a request passes
/// this layer more than once and the outermost one's facts stand.
pub async fn request_facts(request: Request, next: Next) -> Response {
    if RequestFacts::is_set() {
        return next.run(request).await;
    }
    let route = request.extensions().get::<MatchedPath>().map(|path| {
        let path = path.as_str();
        // As the router sees it, with or without the gateway's prefix.
        let path = match path.strip_prefix("/cf") {
            Some(rest) if rest.starts_with('/') => rest,
            _ => path,
        };
        format!("{} {path}", request.method())
    });
    let facts = RequestFacts::from_request(request.headers(), route);
    facts.scope(next.run(request)).await
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::routing::post;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    async fn said() -> String {
        let f = RequestFacts::current().unwrap();
        format!(
            "said:{}|{}|{}",
            f.channel.as_str(),
            f.route.unwrap_or_default(),
            f.correlation.unwrap_or_default()
        )
    }

    #[tokio::test]
    async fn a_request_through_the_layer_carries_its_facts_once() {
        let router = Router::new().route("/cf/studio-test/v1/things/{id}", post(said));
        // Twice, as two gears' layers wrap it; the outer one's facts stand.
        let router = router
            .layer(axum::middleware::from_fn(request_facts))
            .layer(axum::middleware::from_fn(request_facts));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let request = "POST /cf/studio-test/v1/things/7 HTTP/1.1\r\nHost: localhost\r\n\
                       x-studio-channel: ui\r\nx-request-id: req-9\r\n\
                       Content-Length: 0\r\nConnection: close\r\n\r\n";
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        server.abort();
        assert!(
            response.contains("said:ui|POST /studio-test/v1/things/{id}|req-9"),
            "{response}"
        );
    }
}
