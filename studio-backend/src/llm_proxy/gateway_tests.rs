//! A model gateway (an installation's own LLM endpoint) end to end against
//! a fake one: its key test lists the gateway's models, its addresses are
//! the installation's, and
//! a call on its key goes to the gateway in the flavour it speaks, held to
//! the allow-list.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode, header};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::connector_drivers::{LLM_GATEWAY_INSTANCE_ID, LlmGatewayDriver, ProviderLink};
use super::gateway;
use super::port::{KeyHeader, ModelProviders};
use super::providers::{KeySource, ProviderConfig, ProviderKey, Providers, default_providers};
use crate::connectors::sdk::drivers::{ConnectionAuth, ConnectorDriver, resolve_base_url};
use crate::studio_session::sdk::WorkspaceAccess;
use crate::usage::port::Payer;
use crate::usage::sdk::Usage;

/// What the fake gateway saw: method, path, `x-api-key`, `authorization`,
/// body.
type Seen = Arc<Mutex<Vec<(String, String, Option<String>, Option<String>, String)>>>;

/// A gateway at `/anthropic` (Anthropic's API) and `/openai/v1` (OpenAI's),
/// listing two models in each, answering every call with `{}`.
async fn fake_gateway(seen: Seen) -> String {
    let app = axum::Router::new().fallback(move |request: Request| {
        let seen = seen.clone();
        async move {
            let (parts, body) = request.into_parts();
            let body = axum::body::to_bytes(body, 1 << 20)
                .await
                .unwrap_or_default();
            let h = |n: &str| {
                parts
                    .headers
                    .get(n)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            let path = parts.uri.path().to_owned();
            seen.lock().unwrap().push((
                parts.method.to_string(),
                path.clone(),
                h("x-api-key"),
                h("authorization"),
                String::from_utf8_lossy(&body).into_owned(),
            ));
            let answer = if path.ends_with("/v1/models") {
                r#"{"data":[{"id":"model-a"},{"id":"model-b"}]}"#
            } else {
                "{}"
            };
            ([(header::CONTENT_TYPE, "application/json")], answer)
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

/// Keys by proxy provider, the same for every caller.
struct Keys(HashMap<&'static str, ProviderKey>);

#[async_trait]
impl KeySource for Keys {
    async fn key_for(
        &self,
        _: &SecurityContext,
        provider: &ProviderConfig,
        _: Option<Uuid>,
    ) -> anyhow::Result<Option<ProviderKey>> {
        Ok(self.0.get(provider.name.as_str()).cloned())
    }
}

struct Everyone;

#[async_trait]
impl WorkspaceAccess for Everyone {
    async fn may_reach(&self, _: &SecurityContext, _: Uuid) -> bool {
        true
    }
}

fn providers(keys: HashMap<&'static str, ProviderKey>) -> Arc<Providers> {
    Arc::new(Providers {
        client: reqwest::Client::new(),
        insecure_client: None,
        list: default_providers(),
        keys: Arc::new(Keys(keys)),
        access: Arc::new(Everyone),
        usage: Usage::none(),
    })
}

fn link(to: Arc<Providers>) -> ProviderLink {
    Arc::new(move || Ok(to.clone() as Arc<dyn ModelProviders>))
}

fn driver(to: Arc<Providers>) -> LlmGatewayDriver {
    LlmGatewayDriver::new(link(to), vec!["tf.example.com".into()], "Token Factory")
        .expect("a host is configured")
}

fn options(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn person() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x7A5))
        .subject_type("user")
        .subject_tenant_id(Uuid::from_u128(0x0C))
        .build()
        .expect("security context")
}

/// A gateway key in `flavour` at the fake gateway, allowed `models`.
fn gateway_key(base: &str, flavour: &str, models: &str) -> ProviderKey {
    let route = gateway::route(
        &format!("{base}/{flavour}"),
        &options(&[
            (gateway::OPTION_FLAVOUR, flavour),
            (gateway::OPTION_MODELS, models),
        ]),
    )
    .expect("a flavour");
    ProviderKey {
        value: format!("tf-{flavour}"),
        payer: Payer::Organization,
        route: Some(route),
        model: None,
    }
}

/// The key test asks the gateway's model list in the flavour the connection
/// names, with the key as that flavour carries it -- or as the connection
/// says -- and reports what the allow-list lets through.
#[tokio::test]
async fn a_key_test_lists_the_gateways_models() {
    let seen: Seen = Arc::default();
    let base = fake_gateway(seen.clone()).await;
    let driver = driver(providers(HashMap::new()));
    let auth = |path: &str| ConnectionAuth {
        base_url: format!("{base}/{path}"),
        token: "tf-key".into(),
    };

    let who = driver
        .test_with_options(
            &auth("anthropic"),
            &options(&[(gateway::OPTION_FLAVOUR, "anthropic")]),
        )
        .await
        .expect("the gateway lists models");
    assert_eq!(who.account, "Token Factory key accepted (anthropic API)");
    assert_eq!(who.display_name.as_deref(), Some("2 models · e.g. model-a"));

    let who = driver
        .test_with_options(
            &auth("openai/v1"),
            &options(&[
                (gateway::OPTION_FLAVOUR, "openai"),
                (gateway::OPTION_MODELS, "model-b,model-z"),
            ]),
        )
        .await
        .expect("one allowed model is listed");
    assert_eq!(who.display_name.as_deref(), Some("1 models · e.g. model-b"));
    assert_eq!(
        who.checks
            .iter()
            .map(|c| (c.name.as_str(), c.ok))
            .collect::<Vec<_>>(),
        [("model-b", true), ("model-z", false)]
    );

    let refused = driver
        .test_with_options(
            &auth("anthropic"),
            &options(&[
                (gateway::OPTION_FLAVOUR, "anthropic"),
                (gateway::OPTION_MODELS, "model-z"),
                (gateway::OPTION_AUTH_HEADER, "bearer"),
            ]),
        )
        .await
        .expect_err("no allowed model is listed");
    assert!(
        refused.to_string().contains("none of the allowed models"),
        "{refused}"
    );

    let seen = seen.lock().unwrap().clone();
    let asked: Vec<(&str, Option<&str>, Option<&str>)> = seen
        .iter()
        .map(|(_, path, api_key, bearer, _)| (path.as_str(), api_key.as_deref(), bearer.as_deref()))
        .collect();
    assert_eq!(
        asked,
        [
            ("/anthropic/v1/models", Some("tf-key"), None),
            ("/openai/v1/models", None, Some("Bearer tf-key")),
            ("/anthropic/v1/models", None, Some("Bearer tf-key")),
        ]
    );
}

/// A test with no flavour yet (before saving) finds the one that answers.
#[tokio::test]
async fn a_test_without_a_flavour_tries_both() {
    let seen: Seen = Arc::default();
    let base = fake_gateway(seen).await;
    let who = driver(providers(HashMap::new()))
        .test(&ConnectionAuth {
            base_url: format!("{base}/anthropic"),
            token: "tf-key".into(),
        })
        .await
        .expect("Anthropic's API answers");
    assert!(who.account.contains("anthropic API"), "{}", who.account);
}

/// The gateway's addresses are the installation's: anything else -- the
/// providers themselves, a look-alike, plain HTTP, an internal address -- is
/// refused, and with no host configured there is no driver at all.
#[test]
fn a_gateway_is_pinned_to_the_installations_hosts() {
    let none: ProviderLink = Arc::new(|| anyhow::bail!("not in this test"));
    let driver = LlmGatewayDriver::new(
        none.clone(),
        gateway::hosts(&[], Some("tf.example.com")),
        "Token Factory",
    )
    .unwrap();
    assert_eq!(
        resolve_base_url(&driver, None).unwrap(),
        "https://tf.example.com"
    );
    assert!(resolve_base_url(&driver, Some("https://tf.example.com/anthropic")).is_ok());
    assert!(resolve_base_url(&driver, Some("https://eu.tf.example.com/openai/v1")).is_ok());
    for refused in [
        "https://api.anthropic.com",
        "https://tf.example.com.attacker.org",
        "http://tf.example.com",
        "https://10.0.0.5/v1",
        "https://tf.svc.cluster.local",
    ] {
        assert!(
            resolve_base_url(&driver, Some(refused)).is_err(),
            "{refused} was accepted"
        );
    }
    assert!(LlmGatewayDriver::new(none, gateway::hosts(&[], None), "Token Factory").is_none());
}

/// The form asks for the flavour as a choice, and its options are checked.
#[test]
fn the_form_asks_which_api_the_gateway_speaks() {
    use crate::connectors::sdk::drivers::{FieldKind, FormField};
    let none: ProviderLink = Arc::new(|| anyhow::bail!("not in this test"));
    let driver =
        LlmGatewayDriver::new(none, vec!["tf.example.com".into()], "Token Factory").unwrap();
    let fields = driver.form_fields();
    assert_eq!(
        fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
        [
            FormField::BASE_URL,
            FormField::TOKEN,
            gateway::OPTION_FLAVOUR,
            gateway::OPTION_MODELS,
            gateway::OPTION_AUTH_HEADER
        ]
    );
    let flavour = &fields[2];
    assert_eq!(flavour.kind, FieldKind::Select);
    assert!(flavour.required);
    assert_eq!(
        flavour
            .choices
            .iter()
            .map(|(v, _)| v.as_str())
            .collect::<Vec<_>>(),
        ["anthropic", "openai"]
    );
    assert!(
        driver
            .check_options("https://tf.example.com", &options(&[]))
            .is_err()
    );
    assert_eq!(driver.provider(), gateway::PROVIDER);
    assert!(crate::connectors::sdk::drivers::slots().contains(&LLM_GATEWAY_INSTANCE_ID));
}

/// THE POINT: Claude Code's call (the session's `ANTHROPIC_BASE_URL`, the
/// proxy's `anthropic`) on a gateway key goes to the gateway's Anthropic API
/// with the gateway's key; Codex's (`openai`) to its OpenAI API as a bearer.
/// A model outside the allow-list is refused before anything leaves.
#[tokio::test]
async fn a_call_goes_to_the_gateway_in_its_flavour() {
    let seen: Seen = Arc::default();
    let base = fake_gateway(seen.clone()).await;
    let proxy = providers(HashMap::from([
        ("anthropic", gateway_key(&base, "anthropic", "model-a")),
        ("openai", gateway_key(&base, "openai", "")),
    ]));
    let post = |body: &'static str| {
        Request::builder()
            .method("POST")
            .header(header::AUTHORIZATION, "Bearer the-members-studio-token")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap()
    };

    let answer = proxy
        .forward(
            &person(),
            None,
            "anthropic",
            "v1/messages",
            post(r#"{"model":"model-a"}"#),
        )
        .await;
    assert_eq!(answer.status(), StatusCode::OK);
    let refused = proxy
        .forward(
            &person(),
            None,
            "anthropic",
            "v1/messages",
            post(r#"{"model":"model-z"}"#),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let text = axum::body::to_bytes(refused.into_body(), 1 << 16)
        .await
        .unwrap();
    assert!(
        String::from_utf8_lossy(&text).contains("model-a"),
        "{text:?}"
    );
    let answer = proxy
        .forward(
            &person(),
            None,
            "openai",
            "responses",
            post(r#"{"model":"anything"}"#),
        )
        .await;
    assert_eq!(answer.status(), StatusCode::OK);

    let seen = seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        [
            (
                "POST".to_owned(),
                "/anthropic/v1/messages".to_owned(),
                Some("tf-anthropic".to_owned()),
                None,
                r#"{"model":"model-a"}"#.to_owned()
            ),
            (
                "POST".to_owned(),
                "/openai/v1/responses".to_owned(),
                None,
                Some("Bearer tf-openai".to_owned()),
                r#"{"model":"anything"}"#.to_owned()
            ),
        ]
    );
}

/// The IDE's chat on a gateway that does not offer the provider's chat model
/// uses the first one it does offer, at the gateway.
#[tokio::test]
async fn the_chat_uses_a_model_the_gateway_offers() {
    let seen: Seen = Arc::default();
    let base = fake_gateway(seen.clone()).await;
    let proxy = providers(HashMap::from([(
        "anthropic",
        gateway_key(&base, "anthropic", "model-b, model-a"),
    )]));
    let settings = proxy.client_config(&person(), None).await;
    assert_eq!(settings.provider.as_deref(), Some("anthropic"));
    assert_eq!(settings.model.as_deref(), Some("model-b"));

    let answer = proxy
        .chat(
            &person(),
            None,
            &HeaderMap::new(),
            r#"{"messages":[]}"#.into(),
        )
        .await;
    assert_eq!(answer.status(), StatusCode::OK);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen[0].1, "/anthropic/v1/chat/completions");
    assert_eq!(seen[0].2.as_deref(), Some("tf-anthropic"));
    assert!(seen[0].4.contains(r#""model":"model-b""#), "{}", seen[0].4);
}

/// A direct key is unchanged by all this: no route, every model.
#[test]
fn a_direct_key_has_no_route() {
    let key = ProviderKey::direct("sk".into(), Payer::Personal);
    let anthropic = &default_providers()[0];
    assert_eq!(key.base_url(anthropic), "https://api.anthropic.com");
    assert_eq!(key.key_header(anthropic), &KeyHeader::XApiKey);
    assert_eq!(key.chat_key_header(), &KeyHeader::Bearer);
    assert!(key.allows("any"));
}
