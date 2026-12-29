//! Where a release a cluster deploy installed answers: "Open the product".
//!
//! Studio learns the address from the release's Ingresses and Gateway API
//! HTTPRoutes (`gateway.networking.k8s.io/v1`) once helm is done, by one
//! convention a product's chart can follow:
//!
//! - the annotation [`URL_ANNOTATION`] (`studio.constructor.tech/url`) on an
//!   Ingress or an HTTPRoute names the address people open, verbatim (a chart
//!   sets it from its own value, e.g. `studio.url`, when TLS is terminated in
//!   front of the cluster or the entry page is not the first path);
//! - without it, an Ingress's first rule with a host, as
//!   `https://<host><path>`, else an HTTPRoute's first hostname with its
//!   first path match.
//!
//! HTTPRoutes are read where the cluster serves them and the connection may
//! list them; a 403 or 404 (no Gateway API, no RBAC) leaves the Ingresses.
//!
//! The address is written into the deploy's outcome after [`MARK`], so a
//! deploy recorded before keeps reading as it did, and the path's Running
//! step and the deployment's `public_url` read it back ([`in_outcome`]).

use std::time::Duration;

use k8s_openapi::api::networking::v1::Ingress;
use kube::api::{ApiResource, DynamicObject, GroupVersionKind, ListParams};
use tracing::warn;

/// The annotation a product's chart puts on its Ingress to say where it opens.
pub const URL_ANNOTATION: &str = "studio.constructor.tech/url";

/// What precedes the address in a deploy's outcome.
pub const MARK: &str = "; runs at ";

fn is_http(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

/// The address [`URL_ANNOTATION`] names on an object, when it is one.
fn annotated(meta: &kube::api::ObjectMeta) -> Option<String> {
    meta.annotations
        .as_ref()
        .and_then(|a| a.get(URL_ANNOTATION))
        .map(|v| v.trim())
        .filter(|v| is_http(v) && !v.contains(char::is_whitespace))
        .map(str::to_owned)
}

/// The address of the release from its Ingresses and HTTPRoutes: the first
/// that names one with [`URL_ANNOTATION`] (Ingresses first), else an
/// Ingress's first rule with a host, else an HTTPRoute's first hostname.
/// `None` for a release with neither (an internal service).
pub fn of_routes(ingresses: &[Ingress], routes: &[DynamicObject]) -> Option<String> {
    let annotated = ingresses
        .iter()
        .find_map(|i| annotated(&i.metadata))
        .or_else(|| routes.iter().find_map(|r| annotated(&r.metadata)));
    annotated
        .or_else(|| of_ingress_hosts(ingresses))
        .or_else(|| of_route_hosts(routes))
}

/// An HTTPRoute's first concrete hostname, with its first rule's first
/// path match.
fn of_route_hosts(routes: &[DynamicObject]) -> Option<String> {
    routes.iter().find_map(|r| {
        let spec = r.data.get("spec")?;
        let host = spec
            .get("hostnames")?
            .as_array()?
            .iter()
            .filter_map(|h| h.as_str())
            .find(|h| !h.is_empty() && !h.contains('*'))?;
        let path = spec
            .get("rules")
            .and_then(|r| r.as_array())
            .and_then(|r| r.first())
            .and_then(|r| r.get("matches"))
            .and_then(|m| m.as_array())
            .and_then(|m| m.first())
            .and_then(|m| m.pointer("/path/value"))
            .and_then(|v| v.as_str())
            .filter(|p| p.starts_with('/'))
            .unwrap_or("/");
        Some(format!("https://{host}{path}"))
    })
}

/// An Ingress's first rule with a concrete host, with its first path.
fn of_ingress_hosts(ingresses: &[Ingress]) -> Option<String> {
    ingresses
        .iter()
        .filter_map(|i| i.spec.as_ref())
        .flat_map(|s| s.rules.iter().flatten())
        .find_map(|r| {
            let host = r
                .host
                .as_deref()
                .filter(|h| !h.is_empty() && !h.contains('*'))?;
            let path = r
                .http
                .as_ref()
                .and_then(|h| h.paths.first())
                .and_then(|p| p.path.as_deref())
                .filter(|p| p.starts_with('/'))
                .unwrap_or("/");
            Some(format!("https://{host}{path}"))
        })
}

/// The address a deploy's outcome names after [`MARK`].
pub fn in_outcome(outcome: &str) -> Option<String> {
    let rest = &outcome[outcome.find(MARK)? + MARK.len()..];
    let url = rest
        .split(|c: char| c.is_whitespace() || c == ';' || c == ',')
        .next()
        .filter(|u| is_http(u))?;
    Some(url.to_owned())
}

/// The Gateway API's HTTPRoute, read as a dynamic object: Studio's types
/// do not carry it.
fn http_route() -> ApiResource {
    ApiResource::from_gvk_with_plural(
        &GroupVersionKind::gvk("gateway.networking.k8s.io", "v1", "HTTPRoute"),
        "httproutes",
    )
}

/// Whether a list failed only because the cluster has no such kind or the
/// connection may not list it: the release is then read without it.
fn not_served(e: &kube::Error) -> bool {
    matches!(e, kube::Error::Api(s) if s.code == 403 || s.code == 404)
}

/// The objects of one kind labelled with the release, else every one in its
/// namespace, which is the release's own.
async fn release_objects<K>(api: &kube::Api<K>, release: &str) -> Result<Vec<K>, kube::Error>
where
    K: Clone + serde::de::DeserializeOwned + std::fmt::Debug,
{
    let selector = format!("app.kubernetes.io/instance={release}");
    let mut items = api
        .list(&ListParams::default().labels(&selector))
        .await?
        .items;
    if items.is_empty() {
        items = api.list(&ListParams::default()).await?.items;
    }
    Ok(items)
}

/// Read the release's Ingresses and HTTPRoutes (labelled with the release,
/// else every one in its namespace, which is the release's own). Best
/// effort: a cluster that does not answer leaves the deploy without an
/// address, not failed; HTTPRoutes it does not serve or lets Studio list
/// leave the Ingresses alone.
pub async fn read(client: &kube::Client, namespace: &str, release: &str) -> Option<String> {
    let ingresses: kube::Api<Ingress> = kube::Api::namespaced(client.clone(), namespace);
    let routes: kube::Api<DynamicObject> =
        kube::Api::namespaced_with(client.clone(), namespace, &http_route());
    let list = async {
        let ingresses = release_objects(&ingresses, release).await?;
        let routes = match release_objects(&routes, release).await {
            Ok(routes) => routes,
            Err(e) if not_served(&e) => Vec::new(),
            Err(e) => {
                warn!(error = %e, namespace, "studio-environments: the release's HTTPRoutes could not be read");
                Vec::new()
            }
        };
        Ok::<_, kube::Error>((ingresses, routes))
    };
    match tokio::time::timeout(Duration::from_secs(15), list).await {
        Ok(Ok((ingresses, routes))) => of_routes(&ingresses, &routes),
        Ok(Err(e)) => {
            warn!(error = %e, namespace, "studio-environments: the release's Ingresses could not be read");
            None
        }
        Err(_) => {
            warn!(
                namespace,
                "studio-environments: the cluster did not list the release's routes in 15 s"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::networking::v1::{
        HTTPIngressPath, HTTPIngressRuleValue, IngressBackend, IngressRule, IngressSpec,
    };
    use kube::api::ObjectMeta;

    fn ingress(
        name: &str,
        annotation: Option<&str>,
        host: Option<&str>,
        path: Option<&str>,
    ) -> Ingress {
        Ingress {
            metadata: ObjectMeta {
                name: Some(name.into()),
                annotations: annotation.map(|a| [(URL_ANNOTATION.to_owned(), a.to_owned())].into()),
                ..Default::default()
            },
            spec: Some(IngressSpec {
                rules: Some(vec![IngressRule {
                    host: host.map(str::to_owned),
                    http: Some(HTTPIngressRuleValue {
                        paths: vec![HTTPIngressPath {
                            path: path.map(str::to_owned),
                            path_type: "Prefix".into(),
                            backend: IngressBackend::default(),
                        }],
                    }),
                }]),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn the_annotation_names_the_address_before_any_host() {
        let both = [
            ingress("api", None, Some("api.shop.example"), Some("/api")),
            ingress(
                "web",
                Some(" https://shop.example/learn/ "),
                Some("shop.example"),
                Some("/"),
            ),
        ];
        assert_eq!(
            of_routes(&both, &[]).as_deref(),
            Some("https://shop.example/learn/")
        );
    }

    #[test]
    fn without_it_the_first_host_and_its_path() {
        let plain = [
            ingress("internal", None, None, Some("/")),
            ingress("web", None, Some("shop.example"), Some("/learn")),
        ];
        assert_eq!(
            of_routes(&plain, &[]).as_deref(),
            Some("https://shop.example/learn")
        );
        let no_path = [ingress("web", None, Some("shop.example"), None)];
        assert_eq!(
            of_routes(&no_path, &[]).as_deref(),
            Some("https://shop.example/")
        );
    }

    #[test]
    fn a_bad_annotation_a_wildcard_or_no_ingress_says_nothing() {
        assert_eq!(of_routes(&[], &[]), None);
        assert_eq!(
            of_routes(&[ingress("w", None, Some("*.shop.example"), None)], &[]),
            None
        );
        // Not an address: the host is used instead.
        let odd = [ingress(
            "w",
            Some("shop.example"),
            Some("shop.example"),
            Some("/"),
        )];
        assert_eq!(
            of_routes(&odd, &[]).as_deref(),
            Some("https://shop.example/")
        );
    }

    fn route(annotation: Option<&str>, hostnames: &[&str], path: Option<&str>) -> DynamicObject {
        let mut r = DynamicObject::new("web", &http_route()).data(serde_json::json!({
            "spec": {
                "hostnames": hostnames,
                "rules": [{ "matches": path.map(|p| vec![serde_json::json!({
                    "path": { "type": "PathPrefix", "value": p }
                })]).unwrap_or_default() }]
            }
        }));
        r.metadata.annotations =
            annotation.map(|a| [(URL_ANNOTATION.to_owned(), a.to_owned())].into());
        r
    }

    #[test]
    fn an_httproute_names_the_address_too() {
        let annotated = [route(
            Some("https://shop.example/learn/"),
            &["shop.example"],
            None,
        )];
        assert_eq!(
            of_routes(&[], &annotated).as_deref(),
            Some("https://shop.example/learn/")
        );
        // Its annotation is read before an Ingress's host.
        let plain = [ingress("api", None, Some("api.shop.example"), Some("/api"))];
        assert_eq!(
            of_routes(&plain, &annotated).as_deref(),
            Some("https://shop.example/learn/")
        );
        // Without one, its first concrete hostname and first path.
        let hosts = [route(
            None,
            &["*.shop.example", "shop.example"],
            Some("/learn"),
        )];
        assert_eq!(
            of_routes(&[], &hosts).as_deref(),
            Some("https://shop.example/learn")
        );
        assert_eq!(
            of_routes(&[], &[route(None, &["shop.example"], None)]).as_deref(),
            Some("https://shop.example/")
        );
        // An Ingress's host still comes before an HTTPRoute's.
        assert_eq!(
            of_routes(&plain, &hosts).as_deref(),
            Some("https://api.shop.example/api")
        );
        assert_eq!(of_routes(&[], &[route(None, &[], None)]), None);
    }

    #[test]
    fn httproutes_the_cluster_does_not_serve_are_left_out() {
        let status = |code: u16| {
            kube::Error::Api(Box::new(kube::core::Status {
                code,
                ..Default::default()
            }))
        };
        assert!(not_served(&status(403)));
        assert!(not_served(&status(404)));
        assert!(!not_served(&status(500)));
    }

    #[test]
    fn the_outcome_gives_the_address_back() {
        let outcome = format!(
            "shop installed into shop-dev{MARK}https://shop.example/learn; warning: x http://y"
        );
        assert_eq!(
            in_outcome(&outcome).as_deref(),
            Some("https://shop.example/learn")
        );
        assert_eq!(
            in_outcome("shop installed into shop-dev; warning: see https://docs"),
            None
        );
        // The first address in the text is the product's too (path.rs reads it so).
        assert_eq!(
            crate::failure::public_url(&outcome).as_deref(),
            Some("https://shop.example/learn")
        );
    }
}
