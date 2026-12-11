//! Where a release a cluster deploy installed answers: "Open the product".
//!
//! Studio learns the address from the release's Ingresses once helm is done,
//! by one convention a product's chart can follow:
//!
//! - the annotation [`URL_ANNOTATION`] (`studio.constructor.tech/url`) on an
//!   Ingress names the address people open, verbatim (a chart sets it from
//!   its own value, e.g. `studio.url`, when TLS is terminated in front of the
//!   cluster or the entry page is not the Ingress's first path);
//! - without it, the first rule with a host, as `https://<host><path>`.
//!
//! The address is written into the deploy's outcome after [`MARK`], so a
//! deploy recorded before keeps reading as it did, and the path's Running
//! step and the deployment's `public_url` read it back ([`in_outcome`]).

use std::time::Duration;

use k8s_openapi::api::networking::v1::Ingress;
use kube::api::ListParams;
use tracing::warn;

/// The annotation a product's chart puts on its Ingress to say where it opens.
pub const URL_ANNOTATION: &str = "studio.constructor.tech/url";

/// What precedes the address in a deploy's outcome.
pub const MARK: &str = "; runs at ";

fn is_http(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

/// The address of the first Ingress that names one, else of the first rule
/// with a host. `None` for a release with no Ingress (an internal service).
pub fn of_ingresses(ingresses: &[Ingress]) -> Option<String> {
    let annotated = ingresses.iter().find_map(|i| {
        i.metadata
            .annotations
            .as_ref()
            .and_then(|a| a.get(URL_ANNOTATION))
            .map(|v| v.trim())
            .filter(|v| is_http(v) && !v.contains(char::is_whitespace))
            .map(str::to_owned)
    });
    annotated.or_else(|| {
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

/// Read the release's Ingresses (labelled with the release, else every one in
/// its namespace, which is the release's own). Best effort: a cluster that
/// does not answer leaves the deploy without an address, not failed.
pub async fn read(client: &kube::Client, namespace: &str, release: &str) -> Option<String> {
    let api: kube::Api<Ingress> = kube::Api::namespaced(client.clone(), namespace);
    let selector = format!("app.kubernetes.io/instance={release}");
    let list = async {
        let mut items = api
            .list(&ListParams::default().labels(&selector))
            .await?
            .items;
        if items.is_empty() {
            items = api.list(&ListParams::default()).await?.items;
        }
        Ok::<_, kube::Error>(items)
    };
    match tokio::time::timeout(Duration::from_secs(15), list).await {
        Ok(Ok(items)) => of_ingresses(&items),
        Ok(Err(e)) => {
            warn!(error = %e, namespace, "studio-environments: the release's Ingresses could not be read");
            None
        }
        Err(_) => {
            warn!(
                namespace,
                "studio-environments: the cluster did not list the Ingresses in 15 s"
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
            of_ingresses(&both).as_deref(),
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
            of_ingresses(&plain).as_deref(),
            Some("https://shop.example/learn")
        );
        let no_path = [ingress("web", None, Some("shop.example"), None)];
        assert_eq!(
            of_ingresses(&no_path).as_deref(),
            Some("https://shop.example/")
        );
    }

    #[test]
    fn a_bad_annotation_a_wildcard_or_no_ingress_says_nothing() {
        assert_eq!(of_ingresses(&[]), None);
        assert_eq!(
            of_ingresses(&[ingress("w", None, Some("*.shop.example"), None)]),
            None
        );
        // Not an address: the host is used instead.
        let odd = [ingress(
            "w",
            Some("shop.example"),
            Some("shop.example"),
            Some("/"),
        )];
        assert_eq!(of_ingresses(&odd).as_deref(), Some("https://shop.example/"));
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
            crate::environments::failure::public_url(&outcome).as_deref(),
            Some("https://shop.example/learn")
        );
    }
}
