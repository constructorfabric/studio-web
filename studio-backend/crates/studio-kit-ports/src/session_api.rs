//! The Studio routes an IDE session may call through its `/studio-api`
//! bridge, where the edition guarantees closed session egress (#1330).
//!
//! A session's gate forwards `/studio-api/<gear path>` to Studio with the
//! person's bearer token, and the agent in the session calls the models with
//! the same token. Where the edition guarantees
//! [`crate::session::EGRESS_CLOSED_GUARANTEE`], the core's studio-session
//! serves those calls on a listener of their own, the only port of the
//! backend a session's network reaches, and lets a request on to the API only
//! when its method and route are on this allow-list. Anything else is refused
//! with [`SESSION_ROUTE_NOT_ALLOWED`] and noted in the organization's audit.
//!
//! The list is declared where the routes are served: the core declares its
//! own, each kit declares the routes of its gears a session needs, in its own
//! crate:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::session_api::SessionApiRoutes {
//!         kit: Some("assistant"),
//!         routes: &[
//!             "POST /studio-llm/v1/workspaces/{workspace_id}/providers/{provider}/{*rest}",
//!         ],
//!     }
//! }
//! ```
//!
//! The edition is the ceiling: a kit's routes count only where the kit runs
//! ([`crate::composition::kit_on`]), and a kit runs only where the edition
//! lists it. A route that moves files out of the installation (a connector's
//! file publishing, file storage) belongs on no list.
//!
//! A route is `METHOD /path`, the path as the gear registers it: a literal
//! segment, `{name}` for one segment, and a last `{*name}` for one or more.
//! The request's path is matched as it came, case-sensitive like the router;
//! a path with an empty, `.` or `..` segment, a backslash or an encoded `.`,
//! `/` or `\` is on no list.

/// The refusal's machine-readable reason (`context.reason` of the 403).
pub const SESSION_ROUTE_NOT_ALLOWED: &str = "SESSION_ROUTE_NOT_ALLOWED";

/// Routes a session may call, declared by whoever serves them.
#[derive(Debug)]
pub struct SessionApiRoutes {
    /// The kit whose gears serve the routes (its slug), or `None` for the
    /// core's own.
    pub kit: Option<&'static str>,
    /// `METHOD /path`, as the module's documentation says.
    pub routes: &'static [&'static str],
}

inventory::collect!(SessionApiRoutes);

/// Whether a session may call `method` `path` (the gear path, without the
/// gateway's prefix and without the query), by every declaration of a kit
/// that runs here and the core's.
pub fn allowed(method: &str, path: &str) -> bool {
    allowed_where(method, path, crate::composition::kit_on)
}

/// [`allowed`], with whether a kit runs given.
pub fn allowed_where(method: &str, path: &str, kit_on: impl Fn(&str) -> bool) -> bool {
    if !plain(path) {
        return false;
    }
    inventory::iter::<SessionApiRoutes>
        .into_iter()
        .filter(|d| d.kit.is_none_or(&kit_on))
        .flat_map(|d| d.routes.iter())
        .any(|route| matches(route, method, path))
}

/// Every route declared, with the kit that declared it: for a reader of the
/// list (the docs, a test).
pub fn declared() -> impl Iterator<Item = (Option<&'static str>, &'static str)> {
    inventory::iter::<SessionApiRoutes>
        .into_iter()
        .flat_map(|d| d.routes.iter().map(move |r| (d.kit, *r)))
}

/// Whether `path` is one a router routes as written: rooted, no empty, `.`
/// or `..` segment, no backslash, no encoded `.`, `/` or `\`.
fn plain(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    let lower = rest.to_ascii_lowercase();
    if lower.contains('\\')
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
    {
        return false;
    }
    rest.split('/')
        .all(|s| !s.is_empty() && s != "." && s != "..")
}

/// Whether `route` (`METHOD /path`) admits `method` `path`.
fn matches(route: &str, method: &str, path: &str) -> bool {
    let Some((want, pattern)) = route.split_once(' ') else {
        return false;
    };
    if !want.eq_ignore_ascii_case(method) {
        return false;
    }
    let mut asked = path.trim_start_matches('/').split('/');
    let mut wanted = pattern.trim_start_matches('/').split('/').peekable();
    while let Some(w) = wanted.next() {
        if w.starts_with("{*") && w.ends_with('}') && wanted.peek().is_none() {
            // One or more segments: the rest, whatever it is.
            return asked.next().is_some();
        }
        let Some(a) = asked.next() else {
            return false;
        };
        let param = w.starts_with('{') && w.ends_with('}');
        if !param && w != a {
            return false;
        }
    }
    asked.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    inventory::submit! {
        SessionApiRoutes {
            kit: Some("test-kit"),
            routes: &[
                "POST /studio-test/v1/workspaces/{workspace_id}/providers/{provider}/{*rest}",
                "GET /studio-test/v1/things/{id}",
            ],
        }
    }

    inventory::submit! {
        SessionApiRoutes {
            kit: None,
            routes: &["GET /studio-core-test/v1/me"],
        }
    }

    #[test]
    fn a_route_is_matched_as_the_router_would() {
        let on = |_: &str| true;
        let at = |m, p| allowed_where(m, p, on);
        assert!(at(
            "POST",
            "/studio-test/v1/workspaces/w/providers/openai/chat/completions"
        ));
        assert!(at(
            "POST",
            "/studio-test/v1/workspaces/w/providers/openai/x"
        ));
        assert!(!at("POST", "/studio-test/v1/workspaces/w/providers/openai"));
        assert!(!at(
            "GET",
            "/studio-test/v1/workspaces/w/providers/openai/x"
        ));
        assert!(at("get", "/studio-test/v1/things/7"));
        assert!(!at("GET", "/studio-test/v1/things/7/more"));
        assert!(!at("GET", "/studio-test/v1/things"));
        assert!(!at("GET", "/Studio-test/v1/things/7"));
        assert!(at("GET", "/studio-core-test/v1/me"));
    }

    #[test]
    fn a_path_a_router_would_rewrite_is_on_no_list() {
        let at = |p| allowed_where("GET", p, |_| true);
        assert!(!at("/studio-test/v1/things/../things/7"));
        assert!(!at("/studio-test/v1/things//7"));
        assert!(!at("/studio-test/v1/./things/7"));
        assert!(!at("/studio-test/v1/things/%2e%2e"));
        assert!(!at("/studio-test/v1/things/a%2Fb"));
        assert!(!at("studio-test/v1/things/7"));
        assert!(!at("/studio-test/v1/things/7/"));
    }

    #[test]
    fn a_kit_that_does_not_run_adds_nothing() {
        let off = |slug: &str| slug != "test-kit";
        assert!(!allowed_where("GET", "/studio-test/v1/things/7", off));
        assert!(allowed_where("GET", "/studio-core-test/v1/me", off));
    }
}
