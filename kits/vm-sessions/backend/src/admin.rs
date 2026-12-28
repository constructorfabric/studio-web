use std::sync::Arc;

use axum::{Extension, Router};
use serde_json::{Value, json};
use studio_kit_ports::mcp::{Effect, Run, Tool, ToolError, ToolSet, object, required_text};
use studio_kit_ports::org::{IDENTITY_INSTANCE_ID, OrgAuthority};
use studio_kit_ports::runtime::{GEAR, KitFunction, KitHost, KitRoutes, Refusal};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;

use crate::settings::{Provider, Settings};
use studio_kit_ports::session::{CredentialChange, PlatformSettings, SettingsStore};

const PATH: &str = "/studio-kits/v1/session-settings";

inventory::submit! {
    KitFunction {
        kit: "vm-sessions",
        order: 85,
        start: |host: &KitHost| Ok(Arc::new(Admin {
            hub: host.hub.clone(),
            storage: host.settings.clone().ok_or_else(|| anyhow::anyhow!("platform settings unavailable"))?,
            refused: host.refused,
        })),
    }
}

inventory::submit! {
    ToolSet {
        gear: GEAR,
        order: 152,
        tools: || vec![
            Tool {
                name: "ide_session_pools",
                description: "Read the configured number of Linux standby machines per size.",
                input_schema: || object(json!({}), &[]),
                effect: Effect::Read,
                experimental: true,
                run: Run::Custom(|api,_|Box::pin(async move {
                    let view=api.get(PATH,&[]).await?;
                    Ok(pool_targets(&view))
                })),
            },
            Tool {
                name: "ide_session_pool_set",
                description: "Set the standby target for one size. Applies at the next session launch or size listing.",
                input_schema: || object(json!({"size":{"type":"string"},"ready":{"type":"integer","minimum":0,"maximum":65535}}), &["size","ready"]),
                effect: Effect::Destructive,
                experimental: true,
                run: Run::Custom(|api,args|Box::pin(async move {
                    let id=required_text(&args,"size")?;
                    let ready=args.get("ready").and_then(Value::as_u64).and_then(|n|u16::try_from(n).ok()).ok_or_else(||ToolError::new("Invalid pool target"))?;
                    let mut view=api.get(PATH,&[]).await?;
                    let size=view["settings"]["sizes"].get_mut(&id).ok_or_else(||ToolError::new("Unknown size"))?;
                    size["warm"]=json!(ready);
                    let saved=api.put(PATH,&[],&json!({"settings":view["settings"]})).await?;
                    Ok(pool_targets(&saved))
                })),
            },
            Tool {
                name: "ide_session_runtime_set",
                description: "Choose where the platform runs IDE sessions: pods (default), vms, or both (each size names its runtime; the person opening a session picks a size). Running sessions stay where they started. Applies at the next launch, no restart.",
                input_schema: || object(json!({"runtime":{"type":"string","enum":["pods","vms","both"]}}), &["runtime"]),
                effect: Effect::Destructive,
                experimental: true,
                run: Run::Custom(|api,args|Box::pin(async move {
                    let runtime=required_text(&args,"runtime")?;
                    if !matches!(runtime.as_str(),"pods"|"vms"|"both") {
                        return Err(ToolError::new("runtime must be pods, vms or both"));
                    }
                    let mut view=api.get(PATH,&[]).await?;
                    if !view["settings"].is_object() {
                        return Err(ToolError::new("Configure the virtual machine settings first (ide_session_settings_set); without them sessions run as Pods"));
                    }
                    view["settings"]["runtime"]=json!(runtime);
                    let saved=api.put(PATH,&[],&json!({"settings":view["settings"]})).await?;
                    Ok(json!({"runtime": saved["settings"]["runtime"].clone()}))
                })),
            },
            Tool {
                name: "ide_session_settings",
                description: "Read platform VM settings (settings.runtime: where sessions run, pods/vms/both) and whether an application credential is set.",
                input_schema: || object(json!({}), &[]),
                effect: Effect::Read,
                experimental: true,
                run: Run::Custom(|api, _| Box::pin(async move { api.get(PATH, &[]).await })),
            },
            Tool {
                name: "ide_session_settings_set",
                description: "Replace the platform VM settings. settings.runtime is where sessions run: pods (default), vms or both. settings.gateway_url is the base URL a VM reaches Studio's session API on (required where session egress is closed). Omit the credential to retain it for the same project and identity endpoint.",
                input_schema: || object(json!({
                    "settings": {"type":"object"},
                    "application_credential_id": {"type":"string"},
                    "application_credential_secret": {"type":"string", "writeOnly":true}
                }), &["settings"]),
                effect: Effect::Destructive,
                experimental: true,
                run: Run::Custom(|api, args| Box::pin(async move { api.put(PATH, &[], &Value::Object(args)).await })),
            },
        ],
    }
}

fn pool_targets(view: &Value) -> Value {
    Value::Object(
        view["settings"]["sizes"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(id, size)| (id.clone(), size["warm"].clone()))
            .collect(),
    )
}

#[derive(Clone)]
pub(crate) struct Admin {
    hub: Arc<ClientHub>,
    storage: Arc<dyn SettingsStore>,
    pub(crate) refused: fn(Refusal) -> CanonicalError,
}

#[toolkit_macros::api_dto(request)]
struct Update {
    settings: Value,
    application_credential_id: Option<String>,
    application_credential_secret: Option<String>,
}

#[toolkit_macros::api_dto(response)]
struct View {
    settings: Option<Value>,
    credential_set: bool,
}

fn view(record: Option<&PlatformSettings>) -> View {
    View {
        settings: record.map(|r| json!(r.settings)),
        credential_set: record.is_some_and(|r| r.credential_set),
    }
}

impl Admin {
    pub(crate) async fn authorize(
        &self,
        ctx: &SecurityContext,
    ) -> Result<&dyn SettingsStore, CanonicalError> {
        let denied = || (self.refused)(Refusal::Forbidden("PLATFORM_ADMIN_REQUIRED"));
        // Registered under the identity service's scope, as every other kit
        // looks it up; unscoped, the lookup failed and refused everybody.
        let authority = self
            .hub
            .get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))
            .map_err(|_| denied())?;
        if !authority.may_administer_platform(ctx).await {
            return Err(denied());
        }
        Ok(self.storage.as_ref())
    }
}

async fn get(
    Extension(ctx): Extension<SecurityContext>,
    Extension(admin): Extension<Admin>,
) -> ApiResult<JsonBody<View>> {
    let vault = admin.authorize(&ctx).await?;
    let current = vault
        .current(&ctx)
        .await
        .map_err(|e| (admin.refused)(e.into()))?;
    Ok(Json(view(current.as_ref())))
}

async fn put(
    Extension(ctx): Extension<SecurityContext>,
    Extension(admin): Extension<Admin>,
    Json(body): Json<Update>,
) -> ApiResult<JsonBody<View>> {
    let vault = admin.authorize(&ctx).await?;
    let invalid = || {
        (admin.refused)(Refusal::Invalid(
            "Invalid settings or missing application credential".into(),
        ))
    };
    let settings: Settings = serde_json::from_value(body.settings).map_err(|_| invalid())?;
    settings
        .validate()
        .map_err(|e| (admin.refused)(Refusal::Invalid(e.to_string())))?;
    // Where closed session egress is guaranteed, a gateway URL the guests
    // could not reach is refused now rather than at every launch. Unset, it
    // saves: a launch says what is missing.
    if settings.gateway_url.is_some()
        && studio_kit_ports::composition::guaranteed(
            studio_kit_ports::session::EGRESS_CLOSED_GUARANTEE,
        )
    {
        settings
            .guest_gateway(true)
            .map_err(|e| (admin.refused)(Refusal::Invalid(e.to_string())))?;
    }
    let current: Option<PlatformSettings> = vault
        .current(&ctx)
        .await
        .map_err(|e| (admin.refused)(e.into()))?;
    let credential = match (
        &settings.provider,
        body.application_credential_id,
        body.application_credential_secret,
    ) {
        (Provider::KubeVirt { .. }, None, None) => CredentialChange::Clear,
        (Provider::OpenStack { .. }, Some(id), Some(secret))
            if !id.trim().is_empty() && !secret.trim().is_empty() =>
        {
            CredentialChange::Replace(id, secret)
        }
        (
            Provider::OpenStack {
                auth_url, project, ..
            },
            None,
            None,
        ) => {
            let old = current.ok_or_else(invalid)?;
            let previous: Settings =
                serde_json::from_value(old.settings.clone()).map_err(|_| invalid())?;
            if !old.credential_set
                || !matches!(previous.provider, Provider::OpenStack { auth_url: ref url, project: ref id, .. } if url == auth_url && id == project)
            {
                return Err(invalid());
            }
            CredentialChange::Retain(old.settings)
        }
        _ => return Err(invalid()),
    };
    let record = vault
        .save(&ctx, json!(settings), credential)
        .await
        .map_err(|e| (admin.refused)(e.into()))?;
    Ok(Json(view(Some(&record))))
}

pub(crate) struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

impl KitRoutes for Admin {
    fn register_rest(&self, router: Router, openapi: &dyn OpenApiRegistry) -> Router {
        let router = OperationBuilder::get("/studio-kits/v1/session-settings")
            .operation_id("studio_kits.get_session_settings")
            .summary("Read virtual machine settings")
            .description("Platform administrators only. Credentials are never returned.")
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .handler(get)
            .json_response_with_schema::<View>(openapi, StatusCode::OK, "Settings")
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi);
        let router = OperationBuilder::put("/studio-kits/v1/session-settings")
            .operation_id("studio_kits.update_session_settings")
            .summary("Replace virtual machine settings")
            .description("Platform administrators only. The application credential is write-only.")
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .json_request::<Update>(openapi, "Settings and optional credential")
            .handler(put)
            .json_response_with_schema::<View>(openapi, StatusCode::OK, "Settings")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi);
        crate::probe::register(router, openapi).layer(Extension(self.clone()))
    }
}

#[tokio::test]
async fn settings_get_and_registered_mcp_tools_only_disclose_credential_presence() {
    use studio_kit_ports::mcp::Api;
    let stored = PlatformSettings {
        settings: json!(crate::fake::settings()),
        credential_set: true,
    };
    let expected = json!({"settings":stored.settings,"credential_set":true});
    assert_eq!(json!(view(Some(&stored))), expected);
    assert_eq!(
        json!(view(None)),
        json!({"settings":null,"credential_set":false})
    );
    let stored = Arc::new(stored);
    let router = Router::new().route(
        PATH,
        axum::routing::get(move || {
            let stored = stored.clone();
            async move { Json(view(Some(&stored))) }
        })
        .put({
            let response = expected.clone();
            move || {
                let response = response.clone();
                async move { Json(response) }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let api = Api::new(crate::driver::client().build().unwrap(), &base, None);
    assert_eq!(api.get(PATH, &[]).await.unwrap(), expected);
    for name in ["ide_session_settings", "ide_session_settings_set"] {
        let tool = inventory::iter::<ToolSet>
            .into_iter()
            .flat_map(|set| (set.tools)())
            .find(|t| t.name == name)
            .unwrap();
        let Run::Custom(run) = tool.run else {
            panic!("expected custom settings tool")
        };
        let mut args = serde_json::Map::new();
        if name.ends_with("_set") {
            args.insert("settings".into(), expected["settings"].clone());
        }
        assert_eq!(run(api.clone(), args).await.unwrap(), expected);
    }
}

/// Every route the kit's function serves is one its `kit.json` claims: a read
/// `permissions.reads` names, or a write its claim on studio-kits lists. The
/// claimed-route gate refuses the whole REST registration otherwise, and the
/// backend does not start (2026-12-23 on Dev and Test).
#[test]
fn every_route_the_function_serves_is_claimed_in_the_kit_json() {
    struct Unread;
    #[async_trait::async_trait]
    impl SettingsStore for Unread {
        async fn current(&self, _: &SecurityContext) -> anyhow::Result<Option<PlatformSettings>> {
            unreachable!("no route is called here")
        }
        async fn save(
            &self,
            _: &SecurityContext,
            _: Value,
            _: CredentialChange,
        ) -> anyhow::Result<PlatformSettings> {
            unreachable!("no route is called here")
        }
    }
    fn unanswered(r: Refusal) -> CanonicalError {
        unreachable!("no route is called here: {r:?}")
    }
    let admin = Admin {
        hub: Arc::new(ClientHub::new()),
        storage: Arc::new(Unread),
        refused: unanswered,
    };
    let openapi = toolkit::api::OpenApiRegistryImpl::new();
    let _router = admin.register_rest(Router::new(), &openapi);

    let kit: Value = serde_json::from_str(include_str!("../../kit.json")).unwrap();
    let listed = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str().map(str::to_owned))
            .collect()
    };
    let reads = listed(&kit["permissions"]["reads"]);
    let writes: Vec<String> = kit["gears"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["gear"] == GEAR)
        .flat_map(|c| listed(&c["routes"]))
        .collect();
    let served: Vec<String> = openapi
        .operation_specs
        .iter()
        .map(|e| format!("{} {}", e.value().method.as_str(), e.value().path))
        .collect();
    assert!(!served.is_empty(), "the function serves routes");
    let unclaimed: Vec<&String> = served
        .iter()
        .filter(|r| {
            if r.starts_with("GET ") {
                !reads.contains(r)
            } else {
                !writes.contains(r)
            }
        })
        .collect();
    assert!(
        unclaimed.is_empty(),
        "routes the kit.json does not claim: {unclaimed:?}"
    );
}
