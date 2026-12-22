use std::sync::Arc;

use anyhow::{Result, anyhow, ensure};
use axum::{Extension, Router};
use credstore_sdk::{CredStoreClientV1, SecretRef, SecretValue, SharingMode, WritePrecondition};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;
use studio_kit_ports::mcp::{Effect, Run, Tool, ToolError, ToolSet, object, required_text};
use studio_kit_ports::org::OrgAuthority;
use studio_kit_ports::runtime::{GEAR, KitFunction, KitHost, KitRoutes, Refusal};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::settings::{Provider, Settings};

const PATH: &str = "/studio-kits/v1/session-settings";

inventory::submit! {
    KitFunction {
        kit: "vm-sessions",
        order: 85,
        start: |host: &KitHost| Ok(Arc::new(Admin {
            hub: host.hub.clone(),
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
                description: "Set the standby target for one size. Restart the backend to apply changes.",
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
                name: "ide_session_settings",
                description: "Read platform VM settings and whether an application credential is set.",
                input_schema: || object(json!({}), &[]),
                effect: Effect::Read,
                experimental: true,
                run: Run::Custom(|api, _| Box::pin(async move { api.get(PATH, &[]).await })),
            },
            Tool {
                name: "ide_session_settings_set",
                description: "Replace the platform VM settings. Omit the credential to retain it for the same project and identity endpoint.",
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
struct Admin {
    hub: Arc<ClientHub>,
    refused: fn(Refusal) -> CanonicalError,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Stored {
    pub settings: Settings,
    pub credential: Option<(String, String)>,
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

fn view(record: Option<&Stored>) -> View {
    View {
        settings: record.map(|r| json!(r.settings)),
        credential_set: record.is_some_and(|r| r.credential.is_some()),
    }
}

pub(crate) struct Vault {
    client: Arc<dyn CredStoreClientV1>,
    ctx: SecurityContext,
}

impl Vault {
    pub async fn remove(&self, name: &str) -> Result<()> {
        let key = SecretRef::new(name).map_err(|_| anyhow!("invalid storage key"))?;
        self.client
            .delete(&self.ctx, &key, WritePrecondition::Exists)
            .await
            .map_err(|_| anyhow!("cannot remove launch data"))?;
        Ok(())
    }

    pub fn new(hub: &ClientHub) -> Result<Self> {
        let ctx = SecurityContext::builder()
            .subject_id(Uuid::from_u128(0x4268_7602_7b66_4a40_8e45_9646_9d14_dc54))
            .subject_type("service")
            .subject_tenant_id(PLATFORM_ROOT_TENANT)
            .token_scopes(vec!["*".to_owned()])
            .build()
            .map_err(|_| anyhow!("session service identity unavailable"))?;
        Ok(Self {
            client: hub
                .get::<dyn CredStoreClientV1>()
                .map_err(|_| anyhow!("credential storage unavailable"))?,
            ctx,
        })
    }

    pub async fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let key = SecretRef::new(name).map_err(|_| anyhow!("invalid storage key"))?;
        let Some(secret) = self
            .client
            .get(&self.ctx, &key)
            .await
            .map_err(|_| anyhow!("session settings unavailable"))?
        else {
            return Ok(None);
        };
        ensure!(
            secret.sharing == SharingMode::Private,
            "unexpected sharing mode"
        );
        Ok(Some(
            serde_json::from_slice(secret.value.as_bytes())
                .map_err(|_| anyhow!("unreadable session settings"))?,
        ))
    }

    pub async fn write<T: Serialize>(&self, name: &str, value: &T, replace: bool) -> Result<()> {
        let key = SecretRef::new(name).map_err(|_| anyhow!("invalid storage key"))?;
        let data = SecretValue::new(serde_json::to_vec(value)?);
        if replace {
            self.client
                .put(
                    &self.ctx,
                    &key,
                    data,
                    SharingMode::Private,
                    WritePrecondition::Exists,
                )
                .await
                .map_err(|_| anyhow!("cannot replace session settings"))?;
        } else {
            self.client
                .create(&self.ctx, &key, data, SharingMode::Private)
                .await
                .map_err(|_| anyhow!("cannot create session settings"))?;
        }
        Ok(())
    }
}

pub(crate) const CONFIG: &str = "studio-vm-settings";

impl Admin {
    async fn authorize(&self, ctx: &SecurityContext) -> Result<Vault, CanonicalError> {
        let denied = || (self.refused)(Refusal::Forbidden("PLATFORM_ADMIN_REQUIRED"));
        let authority = self.hub.get::<dyn OrgAuthority>().map_err(|_| denied())?;
        if !authority.may_administer_platform(ctx).await {
            return Err(denied());
        }
        Vault::new(&self.hub).map_err(|e| (self.refused)(e.into()))
    }
}

async fn get(
    Extension(ctx): Extension<SecurityContext>,
    Extension(admin): Extension<Admin>,
) -> ApiResult<JsonBody<View>> {
    let vault = admin.authorize(&ctx).await?;
    let current = vault
        .read(CONFIG)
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
    let current: Option<Stored> = vault
        .read(CONFIG)
        .await
        .map_err(|e| (admin.refused)(e.into()))?;
    let replace = current.is_some();
    let credential = match (
        &settings.provider,
        body.application_credential_id,
        body.application_credential_secret,
    ) {
        (Provider::KubeVirt { .. }, None, None) => None,
        (Provider::OpenStack { .. }, Some(id), Some(secret))
            if !id.trim().is_empty() && !secret.trim().is_empty() =>
        {
            Some((id, secret))
        }
        (
            Provider::OpenStack {
                auth_url, project, ..
            },
            None,
            None,
        ) => {
            let old = current.ok_or_else(invalid)?;
            if !matches!(old.settings.provider, Provider::OpenStack { auth_url: ref url, project: ref id, .. } if url == auth_url && id == project)
            {
                return Err(invalid());
            }
            Some(old.credential.ok_or_else(invalid)?)
        }
        _ => return Err(invalid()),
    };
    let record = Stored {
        settings,
        credential,
    };
    vault
        .write(CONFIG, &record, replace)
        .await
        .map_err(|e| (admin.refused)(e.into()))?;
    Ok(Json(view(Some(&record))))
}

struct License;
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
        OperationBuilder::put("/studio-kits/v1/session-settings")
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
            .register(router, openapi)
            .layer(Extension(self.clone()))
    }
}

#[tokio::test]
async fn settings_get_and_registered_mcp_tools_only_disclose_credential_presence() {
    use studio_kit_ports::mcp::Api;
    let stored = Stored {
        settings: crate::fake::settings(),
        credential: Some(Default::default()),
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
