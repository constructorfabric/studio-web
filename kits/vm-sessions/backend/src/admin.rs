use std::sync::Arc;

use axum::{Extension, Router};
use reqwest::Client;
use serde_json::{Value, json};
use studio_kit_ports::mcp::{Effect, Run, Tool, ToolError, ToolSet, object, required_text};
use studio_kit_ports::org::{IDENTITY_INSTANCE_ID, OrgAuthority};
use studio_kit_ports::runtime::{GEAR, KitFunction, KitHost, KitRoutes, Refusal};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;

use crate::discovery::{VmCloudDiscovery, derive, discover};
use crate::openstack::sign_in;
use crate::readiness::{self, VmReadinessReport};
use crate::settings::{
    DEFAULT_BOOT_GIB, DEFAULT_WORKSPACE_GIB, ImageMode, Provider, SessionRuntime, Settings,
};
use studio_kit_ports::session::{CredentialChange, PlatformSettings, SettingsStore};

const PATH: &str = "/studio-kits/v1/session-settings";
const DISCOVERY: &str = "/studio-kits/v1/session-settings/discovery";
const CONNECT: &str = "/studio-kits/v1/session-settings/connect";
const READINESS: &str = "/studio-kits/v1/session-settings/readiness";

/// Errors of the Virtual machines settings: `409` with a fixed reason when
/// the runtime choice is refused ([`readiness::guard`]).
#[resource_error(gts_id!("cf.studio._.vm_sessions.v1~"))]
pub struct VmSessionsError;

inventory::submit! {
    KitFunction {
        kit: "vm-sessions",
        order: 85,
        start: |host: &KitHost| Ok(Arc::new(Admin {
            hub: host.hub.clone(),
            storage: host.settings.clone().ok_or_else(|| anyhow::anyhow!("platform settings unavailable"))?,
            refused: host.refused,
            http: crate::driver::client().https_only(true).build()?,
            checks: readiness::registered,
            running: Default::default(),
            phase: Default::default(),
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
                description: "Choose where the platform runs IDE sessions: pods (default), vms, or both (each size names its runtime; the person opening a session picks a size). vms and both are refused (409) unless the last readiness check (vm_check) has no blocking failure for the current settings (a warning, such as a slow probe boot, does not block); vms also needs that check under 30 minutes old and confirm_vms_only: true, because containers then no longer start. Running sessions stay where they started. Applies at the next launch, no restart.",
                input_schema: || object(json!({
                    "runtime":{"type":"string","enum":["pods","vms","both"]},
                    "confirm_vms_only":{"type":"boolean","description":"Required true for vms: every new session runs in a VM and containers no longer start."}
                }), &["runtime"]),
                effect: Effect::Destructive,
                experimental: true,
                run: Run::Custom(|api,args|Box::pin(async move {
                    let runtime=required_text(&args,"runtime")?;
                    if !matches!(runtime.as_str(),"pods"|"vms"|"both") {
                        return Err(ToolError::new("runtime must be pods, vms or both"));
                    }
                    let mut view=api.get(PATH,&[]).await?;
                    if !view["settings"].is_object() {
                        return Err(ToolError::new("Configure the virtual machine settings first (vm_connect, or ide_session_settings_set); without them sessions run as Pods"));
                    }
                    view["settings"]["runtime"]=json!(runtime);
                    let confirm=args.get("confirm_vms_only").and_then(Value::as_bool).unwrap_or(false);
                    let saved=api.put(PATH,&[],&json!({"settings":view["settings"],"confirm_vms_only":confirm})).await?;
                    Ok(json!({"runtime": saved["settings"]["runtime"].clone()}))
                })),
            },
            Tool {
                name: "ide_session_settings",
                description: "Read platform VM settings (settings.runtime: where sessions run, pods/vms/both; settings.readiness: the last readiness check) and whether an application credential is set.",
                input_schema: || object(json!({}), &[]),
                effect: Effect::Read,
                experimental: true,
                run: Run::Custom(|api, _| Box::pin(async move { api.get(PATH, &[]).await })),
            },
            Tool {
                name: "ide_session_settings_set",
                description: "Replace the platform VM settings. Prefer vm_connect for the cloud and vm_check for what Studio manages. settings.runtime is where sessions run: pods (default), vms or both (guarded as in ide_session_runtime_set; pass confirm_vms_only for vms). Values Studio derives (project, security_group, image, sha512, backend_ip, gateway_url) keep their stored value when omitted. Omit the credential to retain it for the same project and identity endpoint.",
                input_schema: || object(json!({
                    "settings": {"type":"object"},
                    "application_credential_id": {"type":"string"},
                    "application_credential_secret": {"type":"string", "writeOnly":true},
                    "confirm_vms_only": {"type":"boolean"}
                }), &["settings"]),
                effect: Effect::Destructive,
                experimental: true,
                run: Run::Custom(|api, args| Box::pin(async move { api.put(PATH, &[], &Value::Object(args)).await })),
            },
            Tool {
                name: "vm_setup_status",
                description: "Where VM session setup stands: whether the cloud is connected (and its project), where sessions run, and the last readiness check with each check's fix. Start here.",
                input_schema: || object(json!({}), &[]),
                effect: Effect::Read,
                experimental: true,
                run: Run::Custom(|api, _| Box::pin(async move {
                    let view = api.get(PATH, &[]).await?;
                    let readiness = api.get(READINESS, &[]).await?;
                    Ok(setup_status(&view, &readiness))
                })),
            },
            Tool {
                name: "vm_discover",
                description: "List what the connected OpenStack project offers, with the stored application credential: the project, networks with subnets, flavors (vCPU, memory, disk; boot_from_volume marks zero-disk flavors, fine here), volume types with quota left (default marks the cloud's default; types with none left are not offered), and quotas.",
                input_schema: || object(json!({}), &[]),
                effect: Effect::Read,
                experimental: true,
                run: Run::Custom(|api, _| Box::pin(async move { api.get(DISCOVERY, &[]).await })),
            },
            Tool {
                name: "vm_connect",
                description: "Connect VM sessions to an OpenStack project: the identity URL and an application credential (omit the credential to reuse the stored one for the same URL). Studio signs in, discovers the project, picks a single network, a volume type with quota left (the only one, else the cloud default, else one named standard, else the first by name), proposes sizes from the flavors, and saves. Sessions keep running where they run; follow with vm_check.",
                input_schema: || object(json!({
                    "auth_url": {"type":"string","format":"uri"},
                    "application_credential_id": {"type":"string"},
                    "application_credential_secret": {"type":"string", "writeOnly":true}
                }), &["auth_url"]),
                effect: Effect::Write,
                experimental: true,
                run: Run::Custom(|api, args| Box::pin(async move {
                    let saved = api.post(CONNECT, &[], &Value::Object(args)).await?;
                    Ok(json!({
                        "project": saved["discovery"]["project"].clone(),
                        "settings": saved["settings"].clone(),
                        "credential_set": saved["credential_set"].clone(),
                        "networks": saved["discovery"]["networks"].clone(),
                        "flavors": saved["discovery"]["flavors"].clone(),
                        "volume_types": saved["discovery"]["volume_types"].clone(),
                    }))
                })),
            },
            Tool {
                name: "vm_check",
                description: "Run the VM readiness check: the cloud sign-in, a volume type with quota left (picked when unset), the guest image of this release in Glance (a missing one starts syncing), the Studio-managed security group, the network paths a short-lived probe VM tests (backend to VM on 3003, VM to Studio's gateway, each egress entry) and whether every value a launch needs is set. Saves what passed checks derive (image, security group, backend_ip) and the report; each failing check carries its fix, and request is a text for the infrastructure team. A check with warning: true (the probe VM did not finish booting in time: a slow cloud, not a broken network) does not block choosing vms or both. The probe boots a VM, so the check runs in the background (its wait grows with the image it boots, up to 30 minutes; phase says where it is): this waits up to 90 s, then answers running: true; call again with result_only to read it.",
                input_schema: || object(json!({
                    "result_only": {"type": "boolean", "description": "Only wait for and read the latest check; start none."}
                }), &[]),
                effect: Effect::Write,
                experimental: true,
                run: Run::Custom(|api, args| Box::pin(async move {
                    let result_only = args.get("result_only").and_then(Value::as_bool).unwrap_or(false);
                    let mut answer = if result_only {
                        api.get(READINESS, &[]).await?
                    } else {
                        api.post(READINESS, &[], &json!({})).await?
                    };
                    for _ in 0..18 {
                        if answer["running"] != true {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                        answer = api.get(READINESS, &[]).await?;
                    }
                    Ok(answer)
                })),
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

/// `vm_setup_status`: the settings view and the readiness answer, folded.
fn setup_status(view: &Value, readiness: &Value) -> Value {
    let settings = &view["settings"];
    let report = &readiness["report"];
    // Warnings (a slow probe boot) never block the runtime choice.
    let usable = report["checks"].as_array().is_some_and(|checks| {
        !checks.is_empty()
            && checks
                .iter()
                .all(|c| c["ok"] == true || c["warning"] == true)
    });
    json!({
        "usable": usable,
        "phase": readiness["phase"].clone(),
        "configured": settings.is_object(),
        "provider": settings["provider"]["driver"].clone(),
        "credential_set": view["credential_set"].clone(),
        "project": settings["provider"]["project"].clone(),
        "runtime": settings.get("runtime").cloned().unwrap_or_else(|| json!("pods")),
        "ready": report["ok"] == true,
        "checking": readiness["running"] == true,
        "readiness": report.clone(),
    })
}

#[derive(Clone)]
pub(crate) struct Admin {
    hub: Arc<ClientHub>,
    storage: Arc<dyn SettingsStore>,
    pub(crate) refused: fn(Refusal) -> CanonicalError,
    /// The provider's APIs: https only outside tests.
    pub(crate) http: Client,
    /// The readiness checks a run takes ([`readiness::registered`]).
    checks: fn() -> Vec<&'static readiness::Registration>,
    /// The readiness run on this replica: a run boots a probe server and
    /// outlasts an HTTP call.
    running: Arc<std::sync::Mutex<RunState>>,
    /// Where the running check is ([`readiness::Progress`]).
    phase: readiness::Progress,
}

#[derive(Default)]
struct RunState {
    /// When the run in progress started, if one is.
    started_at: Option<u64>,
    /// Why the last run's report could not be saved.
    error: Option<String>,
}

#[toolkit_macros::api_dto(request)]
struct Update {
    settings: Value,
    application_credential_id: Option<String>,
    application_credential_secret: Option<String>,
    /// Required `true` to choose `vms` ([`readiness::guard`]).
    #[serde(default)]
    confirm_vms_only: Option<bool>,
}

#[toolkit_macros::api_dto(response)]
struct View {
    settings: Option<Value>,
    credential_set: bool,
}

/// `POST .../connect`: the cloud, as the administrator gives it.
#[toolkit_macros::api_dto(request)]
struct VmConnectRequest {
    auth_url: String,
    application_credential_id: Option<String>,
    application_credential_secret: Option<String>,
}

#[toolkit_macros::api_dto(response)]
struct VmConnectView {
    settings: Value,
    credential_set: bool,
    discovery: VmCloudDiscovery,
}

#[toolkit_macros::api_dto(response)]
struct VmReadinessView {
    /// The last finished readiness check; absent before the first.
    report: Option<VmReadinessReport>,
    /// A check is running on this backend (it boots a probe server, a few
    /// minutes); `report` is still the previous one.
    running: bool,
    /// When the running check started, seconds since the epoch.
    started_at: Option<u64>,
    /// Where the running check is, for a person: `creating the probe VM's
    /// boot volume from a 16 GiB image (waiting up to 13 min)`.
    phase: Option<String>,
    /// Why the last check's report could not be saved, if it could not.
    error: Option<String>,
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
    fn invalid(&self, detail: impl Into<String>) -> CanonicalError {
        (self.refused)(Refusal::Invalid(detail.into()))
    }
    fn internal(&self, e: anyhow::Error) -> CanonicalError {
        (self.refused)(e.into())
    }
}

/// The stored settings, as the kit reads them (`None` when none or when
/// they no longer parse).
fn parsed(current: Option<&PlatformSettings>) -> Option<Settings> {
    current.and_then(|c| serde_json::from_value(c.settings.clone()).ok())
}

/// The stored runtime choice, read as the host reads it (even from settings
/// that no longer parse).
fn stored_runtime(current: Option<&PlatformSettings>) -> SessionRuntime {
    current
        .and_then(|c| c.settings.get("runtime"))
        .and_then(|r| serde_json::from_value(r.clone()).ok())
        .unwrap_or_default()
}

fn same_cloud(a: &Provider, b: &Provider) -> bool {
    matches!((a, b), (
        Provider::OpenStack { auth_url: url_a, project: project_a, .. },
        Provider::OpenStack { auth_url: url_b, project: project_b, .. },
    ) if url_a == url_b && (project_a.is_none() || project_b.is_none() || project_a == project_b))
}

/// An administrator's save keeps what only Studio writes: the readiness
/// report always, and each derived value the request leaves out (the
/// project, security group, image and checksum of the same cloud; the
/// backend address and gateway URL). The backend network is the
/// administrator's own but kept the same way, so a form that does not show
/// it leaves it be; an empty one clears it.
fn keep_derived(next: &mut Settings, previous: &Settings) {
    next.readiness = previous.readiness.clone();
    if next.backend_ip.is_none() {
        next.backend_ip = previous.backend_ip;
    }
    match next.backend_cidr.as_deref() {
        None => next.backend_cidr = previous.backend_cidr.clone(),
        Some("") => next.backend_cidr = None,
        Some(_) => {}
    }
    if next.gateway_url.is_none() {
        next.gateway_url = previous.gateway_url.clone();
    }
    if !same_cloud(&next.provider, &previous.provider) {
        // Another cloud's images do not boot here.
        next.image_mode = ImageMode::FollowRelease;
        next.pinned_image = None;
        next.last_good_image = None;
        return;
    }
    // The image choice is the choice route's to change, which checks the
    // image first; the last good image is the sync's record.
    next.image_mode = previous.image_mode;
    next.pinned_image = previous.pinned_image.clone();
    next.last_good_image = previous.last_good_image.clone();
    if let (
        Provider::OpenStack {
            project,
            security_group,
            image,
            sha512,
            ..
        },
        Provider::OpenStack {
            project: old_project,
            security_group: old_group,
            image: old_image,
            sha512: old_sha512,
            ..
        },
    ) = (&mut next.provider, &previous.provider)
    {
        if project.is_none() {
            *project = *old_project;
        }
        if security_group.is_none() {
            *security_group = *old_group;
        }
        if image.is_none() && sha512.is_none() {
            *image = *old_image;
            *sha512 = old_sha512.clone();
        }
    }
}

fn guard(previous: SessionRuntime, next: &Settings, confirm: bool) -> Result<(), CanonicalError> {
    readiness::guard(previous, next, confirm, readiness::now()).map_err(|refused| {
        VmSessionsError::aborted(refused.detail)
            .with_reason(refused.reason)
            .create()
    })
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
    let mut settings: Settings = serde_json::from_value(body.settings).map_err(|_| invalid())?;
    let current: Option<PlatformSettings> = vault
        .current(&ctx)
        .await
        .map_err(|e| (admin.refused)(e.into()))?;
    let previous = parsed(current.as_ref());
    match &previous {
        Some(previous) => keep_derived(&mut settings, previous),
        None => settings.readiness = None,
    }
    if settings.backend_cidr.as_deref() == Some("") {
        settings.backend_cidr = None;
    }
    // A size naming a flavor without its numbers takes them from the cloud,
    // when Studio can sign in (the new credential, or the stored one).
    let needs_flavors = settings
        .sizes
        .values()
        .any(|s| s.flavor.is_some() && (s.vcpus == 0 || s.memory_gib == 0));
    if needs_flavors && let Provider::OpenStack { auth_url, .. } = &settings.provider {
        let credential = match (
            &body.application_credential_id,
            &body.application_credential_secret,
        ) {
            (Some(id), Some(secret)) => Some((id.clone(), secret.clone())),
            _ => vault.credential(&ctx).await.ok().flatten(),
        };
        if let Some(credential) = credential
            && let Ok(cloud) = sign_in(&admin.http, auth_url, &credential).await
            && let Ok(found) = discover(&cloud).await
        {
            found.fill_sizes(&mut settings.sizes);
        }
    }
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
    guard(
        stored_runtime(current.as_ref()),
        &settings,
        body.confirm_vms_only.unwrap_or(false),
    )?;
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
        (Provider::OpenStack { .. }, None, None) => {
            let old = current.ok_or_else(invalid)?;
            if !old.credential_set
                || !previous
                    .as_ref()
                    .is_some_and(|p| same_cloud(&p.provider, &settings.provider))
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

/// Settings for a cloud connected for the first time: Studio derives the
/// rest ([`derive`], the readiness check).
fn fresh(auth_url: &str, previous: Option<Settings>) -> Settings {
    let provider = Provider::OpenStack {
        auth_url: auth_url.to_owned(),
        project: None,
        network: None,
        security_group: None,
        image: None,
        sha512: None,
        boot_gib: DEFAULT_BOOT_GIB,
        volume_type: None,
    };
    match previous {
        // Another provider or cloud: what was derived for it does not apply.
        Some(mut kept) => {
            kept.provider = provider;
            kept.sizes.clear();
            kept.readiness = None;
            kept.backend_ip = None;
            kept.image_mode = ImageMode::FollowRelease;
            kept.pinned_image = None;
            kept.last_good_image = None;
            kept
        }
        None => Settings {
            backend_ip: None,
            backend_cidr: None,
            default_size: "standard".into(),
            sizes: Default::default(),
            gpu_organizations: Default::default(),
            workspace_gib: DEFAULT_WORKSPACE_GIB,
            provider,
            egress_allow: None,
            gateway_url: None,
            runtime: SessionRuntime::Pods,
            readiness: None,
            image_mode: ImageMode::FollowRelease,
            pinned_image: None,
            last_good_image: None,
        },
    }
}

async fn connect(
    Extension(ctx): Extension<SecurityContext>,
    Extension(admin): Extension<Admin>,
    Json(body): Json<VmConnectRequest>,
) -> ApiResult<JsonBody<VmConnectView>> {
    let vault = admin.authorize(&ctx).await?;
    let auth_url = body.auth_url.trim().to_owned();
    let current = vault.current(&ctx).await.map_err(|e| admin.internal(e))?;
    let previous = parsed(current.as_ref());
    let same_url = previous.as_ref().is_some_and(
        |p| matches!(&p.provider, Provider::OpenStack { auth_url: url, .. } if *url == auth_url),
    );
    let (credential, change) = match (
        body.application_credential_id.map(|s| s.trim().to_owned()),
        body.application_credential_secret,
    ) {
        (Some(id), Some(secret)) if !id.is_empty() && !secret.trim().is_empty() => (
            (id.clone(), secret.clone()),
            CredentialChange::Replace(id, secret),
        ),
        (None, None) if same_url && current.as_ref().is_some_and(|c| c.credential_set) => {
            let stored = vault
                .credential(&ctx)
                .await
                .map_err(|e| admin.internal(e))?
                .ok_or_else(|| admin.invalid("No application credential is stored"))?;
            let expected = current
                .as_ref()
                .map(|c| c.settings.clone())
                .unwrap_or_default();
            (stored, CredentialChange::Retain(expected))
        }
        _ => {
            return Err(admin.invalid(
                "Give the application credential id and secret (or the identity URL the stored \
                 credential is for)",
            ));
        }
    };
    let cloud = sign_in(&admin.http, &auth_url, &credential)
        .await
        .map_err(|e| admin.invalid(format!("Cannot sign in to the cloud: {e:#}")))?;
    let found = discover(&cloud)
        .await
        .map_err(|e| admin.invalid(format!("Signed in, but cannot read the project: {e:#}")))?;
    let project = found.project.id.parse().ok();
    let mut settings = match previous {
        Some(p)
            if same_url
                && matches!(&p.provider, Provider::OpenStack { project: old, .. } if old.is_none() || *old == project) =>
        {
            p
        }
        other => fresh(&auth_url, other),
    };
    derive(&mut settings.provider, &mut settings.sizes, &found);
    if !settings.sizes.contains_key(&settings.default_size)
        && let Some(first) = settings.sizes.keys().next()
    {
        settings.default_size = first.clone();
    }
    settings
        .validate()
        .map_err(|e| admin.invalid(format!("{e:#}")))?;
    let record = vault
        .save(&ctx, json!(settings), change)
        .await
        .map_err(|e| admin.internal(e))?;
    Ok(Json(VmConnectView {
        settings: record.settings,
        credential_set: record.credential_set,
        discovery: found,
    }))
}

async fn discovery(
    Extension(ctx): Extension<SecurityContext>,
    Extension(admin): Extension<Admin>,
) -> ApiResult<JsonBody<VmCloudDiscovery>> {
    let vault = admin.authorize(&ctx).await?;
    let current = vault.current(&ctx).await.map_err(|e| admin.internal(e))?;
    let Some(Provider::OpenStack {
        auth_url, project, ..
    }) = parsed(current.as_ref()).map(|s| s.provider)
    else {
        return Err(admin.invalid("Connect an OpenStack cloud first (vm_connect)"));
    };
    let credential = vault
        .credential(&ctx)
        .await
        .map_err(|e| admin.internal(e))?
        .ok_or_else(|| admin.invalid("No application credential is stored (vm_connect)"))?;
    let cloud = sign_in(&admin.http, &auth_url, &credential)
        .await
        .map_err(|e| admin.invalid(format!("Cannot sign in to the cloud: {e:#}")))?;
    if project.is_some_and(|id| id != cloud.project.0) {
        return Err(admin.invalid("The stored credential belongs to another project"));
    }
    let found = discover(&cloud)
        .await
        .map_err(|e| admin.invalid(format!("Cannot read the project: {e:#}")))?;
    Ok(Json(found))
}

impl Admin {
    fn readiness_view(&self, current: Option<&PlatformSettings>) -> VmReadinessView {
        let (started_at, error) = self
            .running
            .lock()
            .map(|r| (r.started_at, r.error.clone()))
            .unwrap_or_default();
        VmReadinessView {
            report: readiness::stored(current.map(|c| &c.settings)),
            running: started_at.is_some(),
            started_at,
            phase: started_at.and(self.phase.get()),
            error,
        }
    }
}

async fn readiness_get(
    Extension(ctx): Extension<SecurityContext>,
    Extension(admin): Extension<Admin>,
) -> ApiResult<JsonBody<VmReadinessView>> {
    let vault = admin.authorize(&ctx).await?;
    let current = vault.current(&ctx).await.map_err(|e| admin.internal(e))?;
    Ok(Json(admin.readiness_view(current.as_ref())))
}

/// Clears the running mark however the run ends.
struct RunMark(Arc<std::sync::Mutex<RunState>>);
impl Drop for RunMark {
    fn drop(&mut self) {
        if let Ok(mut running) = self.0.lock() {
            running.started_at = None;
        }
    }
}

/// Save what a readiness run produced. Settings changed while it ran (an
/// administrator's save) keep their values and get only the report, which
/// is then outdated for them ([`readiness::guard`]).
async fn save_checked(
    admin: &Admin,
    ctx: &SecurityContext,
    started: PlatformSettings,
    checked: Settings,
) -> anyhow::Result<()> {
    let change = |record: &PlatformSettings| {
        if record.credential_set {
            CredentialChange::Retain(record.settings.clone())
        } else {
            CredentialChange::Clear
        }
    };
    let vault = admin.storage.as_ref();
    let now = vault.current(ctx).await?;
    match now {
        Some(now) if now.settings == started.settings => {
            vault.save(ctx, json!(checked), change(&now)).await?;
        }
        Some(now) => {
            let mut settings = now.settings.clone();
            settings["readiness"] = json!(checked.readiness);
            vault.save(ctx, settings, change(&now)).await?;
        }
        None => {}
    }
    Ok(())
}

async fn readiness_run(
    Extension(ctx): Extension<SecurityContext>,
    Extension(admin): Extension<Admin>,
) -> ApiResult<JsonBody<VmReadinessView>> {
    let vault = admin.authorize(&ctx).await?;
    let current = vault
        .current(&ctx)
        .await
        .map_err(|e| admin.internal(e))?
        .ok_or_else(|| admin.invalid("Configure virtual machines first (vm_connect)"))?;
    let settings: Settings = serde_json::from_value(current.settings.clone())
        .map_err(|_| admin.invalid("The stored settings no longer load; save them again"))?;
    let credential = match settings.provider {
        Provider::OpenStack { .. } if current.credential_set => vault
            .credential(&ctx)
            .await
            .map_err(|e| admin.internal(e))?,
        _ => None,
    };
    {
        let mut running = admin
            .running
            .lock()
            .map_err(|_| admin.internal(anyhow::anyhow!("readiness state poisoned")))?;
        if running.started_at.is_some() {
            drop(running);
            return Ok(Json(admin.readiness_view(Some(&current))));
        }
        *running = RunState {
            started_at: Some(readiness::now()),
            error: None,
        };
        admin.phase.set("starting");
    }
    let mark = RunMark(admin.running.clone());
    let view = admin.readiness_view(Some(&current));
    let checks = (admin.checks)();
    let task = admin.clone();
    tokio::spawn(async move {
        let _mark = mark;
        let checked = readiness::run_reporting(
            &checks,
            settings,
            credential,
            task.http.clone(),
            task.phase.clone(),
        )
        .await;
        if let Err(e) = save_checked(&task, &ctx, current, checked).await
            && let Ok(mut running) = task.running.lock()
        {
            running.error = Some(format!("the report could not be saved: {e:#}"));
        }
    });
    Ok(Json(view))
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
            .description(
                "Platform administrators only. The application credential is write-only. \
                 Choosing vms or both needs a readiness check without a blocking failure for \
                 these settings (409 otherwise; warnings do not block); vms also a check under 30 minutes old and confirm_vms_only.",
            )
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .json_request::<Update>(openapi, "Settings and optional credential")
            .handler(put)
            .json_response_with_schema::<View>(openapi, StatusCode::OK, "Settings")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_409(openapi)
            .error_500(openapi)
            .register(router, openapi);
        let router = OperationBuilder::get("/studio-kits/v1/session-settings/discovery")
            .operation_id("studio_kits.get_session_cloud")
            .summary("What the connected cloud project offers")
            .description(
                "Platform administrators only. Networks, flavors, volume types and quotas, read \
                 with the stored application credential.",
            )
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .handler(discovery)
            .json_response_with_schema::<VmCloudDiscovery>(openapi, StatusCode::OK, "Discovery")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi);
        let router = OperationBuilder::post("/studio-kits/v1/session-settings/connect")
            .operation_id("studio_kits.upsert_session_cloud")
            .summary("Connect virtual machine sessions to a cloud")
            .description(
                "Platform administrators only. Signs in with the application credential, \
                 discovers the project and saves the settings with what has a single answer.",
            )
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .json_request::<VmConnectRequest>(openapi, "Identity URL and application credential")
            .handler(connect)
            .json_response_with_schema::<VmConnectView>(openapi, StatusCode::OK, "Connected")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi);
        let router = OperationBuilder::get("/studio-kits/v1/session-settings/readiness")
            .operation_id("studio_kits.get_session_readiness")
            .summary("The last virtual machine readiness check")
            .description(
                "Platform administrators only. The stored report of the last finished check, \
                 with each check's fix (absent before the first), and whether a check is running \
                 now. Running one is the POST.",
            )
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .handler(readiness_get)
            .json_response_with_schema::<VmReadinessView>(openapi, StatusCode::OK, "Readiness")
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi);
        OperationBuilder::post("/studio-kits/v1/session-settings/readiness")
            .operation_id("studio_kits.run_session_readiness")
            .summary("Run the virtual machine readiness check")
            .description(
                "Platform administrators only. Starts the check in the background (a probe \
                 server boots, a few minutes) or answers the one running; the GET reads it. \
                 Saves what the passed checks derive and the report.",
            )
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .handler(readiness_run)
            .json_response_with_schema::<VmReadinessView>(openapi, StatusCode::OK, "Readiness")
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
        http: Client::new(),
        checks: readiness::registered,
        running: Default::default(),
        phase: Default::default(),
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

#[cfg(test)]
fn cloud_settings() -> Settings {
    serde_json::from_value(json!({
        "backend_ip": "10.0.0.1", "default_size": "standard", "workspace_gib": 20,
        "gpu_organizations": [],
        "sizes": {"standard": {"vcpus": 4, "memory_gib": 8, "gpus": 0, "warm": 0, "flavor": "m1"}},
        "provider": {"driver": "openstack", "auth_url": "https://keystone.example.com/v3",
            "project": uuid::Uuid::from_u128(1), "network": uuid::Uuid::from_u128(2),
            "security_group": uuid::Uuid::from_u128(3), "image": uuid::Uuid::from_u128(4),
            "sha512": "a".repeat(128)}
    }))
    .unwrap()
}

#[test]
fn a_save_keeps_the_image_choice_and_the_last_good_image() {
    use crate::settings::GuestImage;
    let image = |n: u128| GuestImage {
        image: uuid::Uuid::from_u128(n),
        sha512: "b".repeat(128),
        artifact: None,
        revision: None,
        cloud: None,
    };
    let mut previous = cloud_settings();
    previous.image_mode = ImageMode::Pinned;
    previous.pinned_image = Some(image(7));
    previous.last_good_image = Some(image(8));
    // A form, or an agent's settings, naming another image: not taken; the
    // choice route checks an image before it is booted.
    let mut next = cloud_settings();
    next.image_mode = ImageMode::FollowRelease;
    next.pinned_image = Some(image(9));
    keep_derived(&mut next, &previous);
    assert_eq!(next.image_mode, ImageMode::Pinned);
    assert_eq!(next.pinned_image, Some(image(7)));
    assert_eq!(next.last_good_image, Some(image(8)));
    // The last good image is Studio's record, not a setting.
    let mut synced = next.clone();
    synced.last_good_image = Some(image(10));
    assert_eq!(synced.fingerprint(), next.fingerprint());
}

#[test]
fn a_save_keeps_what_studio_derived_and_the_stored_report() {
    let mut previous = cloud_settings();
    previous.gateway_url = Some("http://192.0.2.10:8091/cf".into());
    previous.backend_cidr = Some("10.0.0.0/23".into());
    previous.readiness = Some(readiness::Report {
        checked_at: 1,
        ok: true,
        fingerprint: previous.fingerprint(),
        checks: vec![],
        request: None,
    });
    // The screen sends only what the administrator edits.
    let mut next: Settings = serde_json::from_value(json!({
        "default_size": "standard",
        "sizes": {"standard": {"vcpus": 4, "memory_gib": 8, "flavor": "m1"}},
        "provider": {"driver": "openstack", "auth_url": "https://keystone.example.com/v3",
            "network": uuid::Uuid::from_u128(2)},
        "runtime": "both",
        // A forged report is never taken.
        "readiness": {"checked_at": 9, "ok": true, "fingerprint": "x", "checks": []}
    }))
    .unwrap();
    keep_derived(&mut next, &previous);
    assert_eq!(next.backend_ip, previous.backend_ip);
    assert_eq!(next.gateway_url, previous.gateway_url);
    assert_eq!(next.backend_cidr, previous.backend_cidr);
    assert_eq!(next.readiness, previous.readiness);
    assert!(matches!(
        next.provider,
        Provider::OpenStack { image: Some(id), .. } if id == uuid::Uuid::from_u128(4)
    ));
    assert_eq!(next.fingerprint(), previous.fingerprint());
    next.launchable().unwrap();
    // Another cloud: nothing derived for the old one carries over.
    let mut other = next.clone();
    other.provider = serde_json::from_value(
        json!({"driver": "openstack", "auth_url": "https://other.example.com/v3"}),
    )
    .unwrap();
    keep_derived(&mut other, &previous);
    assert!(other.provider.cloud().is_err());
    assert!(other.pinned_image.is_none() && other.last_good_image.is_none());
    // An empty backend network clears it.
    let mut cleared = next.clone();
    cleared.backend_cidr = Some(String::new());
    keep_derived(&mut cleared, &previous);
    assert_eq!(cleared.backend_cidr, None);
}

#[test]
fn a_first_connection_starts_from_discovery_and_another_provider_loses_its_sizes() {
    let first = fresh("https://keystone.example.com/v3", None);
    assert!(first.sizes.is_empty());
    assert_eq!(first.runtime, SessionRuntime::Pods);
    let mut kubevirt = crate::fake::settings();
    kubevirt.runtime = SessionRuntime::Both;
    let switched = fresh("https://keystone.example.com/v3", Some(kubevirt));
    assert!(switched.sizes.is_empty() && switched.backend_ip.is_none());
    assert!(matches!(switched.provider, Provider::OpenStack { .. }));
}

#[test]
fn setup_status_folds_settings_and_readiness() {
    let view = json!({"settings": {"runtime": "both", "provider": {"driver": "openstack",
        "project": "p"}}, "credential_set": true});
    let status = setup_status(&view, &json!({"report": {"ok": true, "checks": []}}));
    assert_eq!(status["runtime"], "both");
    assert_eq!(status["ready"], true);
    assert_eq!(status["project"], "p");
    let none = setup_status(
        &json!({"settings": null, "credential_set": false}),
        &json!({"report": null}),
    );
    assert_eq!(none["configured"], false);
    assert_eq!(none["runtime"], "pods");
    assert_eq!(none["ready"], false);
    assert_eq!(none["usable"], false);
    // A slow probe boot: not green, but usable; the phase passes through.
    let warned = setup_status(
        &view,
        &json!({"running": true, "phase": "the probe VM is booting", "report": {"ok": false,
            "checks": [{"id": "cloud", "ok": true, "detail": "connected"},
                {"id": "backend_path", "ok": false, "warning": true, "detail": "slow"}]}}),
    );
    assert_eq!(warned["ready"], false);
    assert_eq!(warned["usable"], true);
    assert_eq!(warned["phase"], "the probe VM is booting");
    let blocked = setup_status(
        &view,
        &json!({"report": {"ok": false, "checks": [
            {"id": "backend_path", "ok": false, "detail": "no route"}]}}),
    );
    assert_eq!(blocked["usable"], false);
}

#[test]
fn a_refused_runtime_is_a_409_with_its_reason() {
    let mut settings = cloud_settings();
    settings.runtime = SessionRuntime::Vms;
    let refused = guard(SessionRuntime::Pods, &settings, true).unwrap_err();
    let body = format!("{refused:?}");
    assert!(body.contains("VM_READINESS_REQUIRED"), "{body}");
    settings.runtime = SessionRuntime::Pods;
    guard(SessionRuntime::Vms, &settings, false).unwrap();
}

#[cfg(test)]
mod flow_tests {
    use super::*;
    use std::sync::Mutex;

    struct PlatformAdmin;
    #[async_trait::async_trait]
    impl OrgAuthority for PlatformAdmin {
        async fn may_administer(&self, _: &SecurityContext, _: uuid::Uuid, _: &str) -> bool {
            false
        }
        async fn may_dispose(&self, _: &SecurityContext, _: uuid::Uuid) -> bool {
            false
        }
        async fn may_administer_platform(&self, _: &SecurityContext) -> bool {
            true
        }
    }

    /// The host's store, in memory: settings and the credential.
    type Credential = Option<(String, String)>;
    #[derive(Default)]
    struct Memory(Mutex<Option<(Value, Credential)>>);
    #[async_trait::async_trait]
    impl SettingsStore for Memory {
        async fn current(&self, _: &SecurityContext) -> anyhow::Result<Option<PlatformSettings>> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .as_ref()
                .map(|(s, c)| PlatformSettings {
                    settings: s.clone(),
                    credential_set: c.is_some(),
                }))
        }
        async fn save(
            &self,
            _: &SecurityContext,
            settings: Value,
            change: CredentialChange,
        ) -> anyhow::Result<PlatformSettings> {
            let mut kept = self.0.lock().unwrap();
            let credential = match change {
                CredentialChange::Clear => None,
                CredentialChange::Replace(id, secret) => Some((id, secret)),
                CredentialChange::Retain(expected) => {
                    let (old, credential) = kept.clone().unwrap();
                    anyhow::ensure!(old == expected, "settings changed");
                    credential
                }
            };
            *kept = Some((settings.clone(), credential.clone()));
            Ok(PlatformSettings {
                settings,
                credential_set: credential.is_some(),
            })
        }
        async fn credential(
            &self,
            _: &SecurityContext,
        ) -> anyhow::Result<Option<(String, String)>> {
            Ok(self.0.lock().unwrap().as_ref().and_then(|(_, c)| c.clone()))
        }
    }

    fn refused(r: Refusal) -> CanonicalError {
        CanonicalError::internal(format!("{r:?}")).create()
    }

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(uuid::Uuid::from_u128(9))
            .subject_type("user")
            .subject_tenant_id(uuid::Uuid::from_u128(10))
            .token_scopes(Vec::new())
            .build()
            .unwrap()
    }

    /// A readiness run, started and waited for: it runs in the background.
    async fn run_check(admin: &Admin) -> VmReadinessView {
        let Json(started) = readiness_run(Extension(ctx()), Extension(admin.clone()))
            .await
            .unwrap();
        assert!(started.running && started.started_at.is_some());
        for _ in 0..500 {
            let Json(view) = readiness_get(Extension(ctx()), Extension(admin.clone()))
                .await
                .unwrap();
            if !view.running {
                assert_eq!(view.error, None);
                return view;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the readiness run did not finish");
    }

    #[tokio::test]
    async fn connect_discovers_saves_and_the_runtime_waits_for_a_green_check() {
        let (local, _) = crate::fake::server().await;
        let hub = Arc::new(ClientHub::new());
        hub.register_scoped::<dyn OrgAuthority>(
            ClientScope::gts_id(IDENTITY_INSTANCE_ID),
            Arc::new(PlatformAdmin),
        );
        let store = Arc::new(Memory::default());
        let admin = Admin {
            hub,
            storage: store.clone(),
            refused,
            http: crate::driver::client().build().unwrap(),
            // The kit's own checks: what B and C manage is faked below.
            checks: || {
                readiness::registered()
                    .into_iter()
                    .filter(|r| matches!(r.probe.id(), "cloud" | "settings"))
                    .collect()
            },
            running: Default::default(),
            phase: Default::default(),
        };
        let auth_url = format!("{local}/v3");
        // A rejected credential saves nothing.
        let rejected = connect(
            Extension(ctx()),
            Extension(admin.clone()),
            Json(VmConnectRequest {
                auth_url: auth_url.clone(),
                application_credential_id: Some("rejected".into()),
                application_credential_secret: Some("s".into()),
            }),
        )
        .await;
        assert!(rejected.is_err());
        assert!(store.0.lock().unwrap().is_none());
        let Json(connected) = connect(
            Extension(ctx()),
            Extension(admin.clone()),
            Json(VmConnectRequest {
                auth_url: auth_url.clone(),
                application_credential_id: Some("id".into()),
                application_credential_secret: Some("secret".into()),
            }),
        )
        .await
        .unwrap();
        assert!(connected.credential_set);
        assert_eq!(connected.discovery.project.name, "studio");
        let saved: Settings = serde_json::from_value(connected.settings.clone()).unwrap();
        let Provider::OpenStack {
            project,
            network,
            volume_type,
            ..
        } = &saved.provider
        else {
            unreachable!()
        };
        assert_eq!(*project, Some(crate::fake::PROJECT));
        assert_eq!(*network, Some(uuid::Uuid::from_u128(0x61)));
        assert_eq!(volume_type.as_deref(), Some("ssd"));
        assert_eq!(saved.sizes["standard"].flavor.as_deref(), Some("f2"));
        assert_eq!(saved.sizes["large"].flavor.as_deref(), Some("f3"));
        assert_eq!(saved.runtime, SessionRuntime::Pods);
        // Discovery afterwards reads with the stored credential.
        let Json(found) = discovery(Extension(ctx()), Extension(admin.clone()))
            .await
            .unwrap();
        assert_eq!(found, connected.discovery);
        // Connecting again without a credential keeps the stored one.
        let _ = connect(
            Extension(ctx()),
            Extension(admin.clone()),
            Json(VmConnectRequest {
                auth_url: auth_url.clone(),
                application_credential_id: None,
                application_credential_secret: None,
            }),
        )
        .await
        .unwrap();
        assert!(store.credential(&ctx()).await.unwrap().is_some());

        let put_runtime = |runtime: &str, confirm: bool| {
            let admin = admin.clone();
            let store = store.clone();
            let runtime = runtime.to_owned();
            async move {
                let (mut settings, _) = store.0.lock().unwrap().clone().unwrap();
                settings["runtime"] = json!(runtime);
                put(
                    Extension(ctx()),
                    Extension(admin),
                    Json(Update {
                        settings,
                        application_credential_id: None,
                        application_credential_secret: None,
                        confirm_vms_only: Some(confirm),
                    }),
                )
                .await
            }
        };
        // No check yet: both is refused.
        let refused = put_runtime("both", false).await.err().unwrap();
        assert!(format!("{refused:?}").contains("VM_READINESS_REQUIRED"));
        // The check runs: signed in, but what B and C manage is not there.
        let checked = run_check(&admin).await;
        let report = checked.report.unwrap();
        assert!(!report.ok);
        assert!(report.checks.iter().any(|c| c.id == "cloud" && c.ok));
        let settings_check = report.checks.iter().find(|c| c.id == "settings").unwrap();
        assert!(!settings_check.ok && settings_check.fix.is_some());
        let Json(stored) = readiness_get(Extension(ctx()), Extension(admin.clone()))
            .await
            .unwrap();
        assert_eq!(stored.report.as_ref(), Some(&report));
        let refused = put_runtime("both", false).await.err().unwrap();
        assert!(format!("{refused:?}").contains("VM_READINESS_FAILED"));
        // What B and C would derive, then a green check.
        {
            let mut kept = store.0.lock().unwrap();
            let (settings, _) = kept.as_mut().unwrap();
            settings["backend_ip"] = json!("10.0.0.1");
            settings["provider"]["security_group"] = json!(uuid::Uuid::from_u128(3));
            settings["provider"]["image"] = json!(uuid::Uuid::from_u128(4));
            settings["provider"]["sha512"] = json!("a".repeat(128));
        }
        let checked = run_check(&admin).await;
        assert!(checked.report.unwrap().ok);
        let _ = put_runtime("both", false).await.unwrap();
        let refused = put_runtime("vms", false).await.err().unwrap();
        assert!(format!("{refused:?}").contains("VM_CONFIRMATION_REQUIRED"));
        let Json(saved) = put_runtime("vms", true).await.unwrap();
        assert_eq!(saved.settings.unwrap()["runtime"], "vms");
    }
}
