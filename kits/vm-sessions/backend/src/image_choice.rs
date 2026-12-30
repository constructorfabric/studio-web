//! Which guest image sessions boot (docs/design/vm-sessions.md §9.3): the
//! images an administrator may choose from, and the choice itself.
//!
//! `GET /studio-kits/v1/session-images` lists this repository's Studio guest
//! images in the cloud's Glance (their release from the `cf_studio_*`
//! properties) and the administrator's own image the settings name, each
//! marked: this Studio version's, the chosen one, the last good one, the one
//! launches boot now. `PUT /studio-kits/v1/session-images/choice` sets
//! `image_mode`: `follow_release` (the default), or `pinned` with an image it
//! checks first: active in Glance, with a SHA-512, and for a Studio guest
//! image that SHA-512 the build's own, read from the registry where it can
//! be. Platform administrators only; the MCP tools `vm_images` and
//! `vm_image_choose` call the same routes.
use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Result, anyhow, ensure};
use axum::{Extension, Router};
use reqwest::StatusCode;
use serde_json::{Value, json};
use studio_kit_ports::mcp::{Effect, Run, Tool, ToolError, ToolSet, object};
use studio_kit_ports::org::{IDENTITY_INSTANCE_ID, OrgAuthority};
use studio_kit_ports::runtime::{GEAR, KitFunction, KitHost, KitRoutes, Refusal};
use studio_kit_ports::session::{CredentialChange, SettingsStore};
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::{
    Cloud, ImageSync, License, Reference, Registry, cloud_key, cloud_settings, guest_image,
    import_volume, installation, lacks_boot_hints, lower_hex, studio_image,
};
use crate::settings::{GuestImage, ImageMode, Settings, release_name};

/// Where the list lives; claimed in kit.json.
pub const IMAGES_PATH: &str = "/studio-kits/v1/session-images";
/// Where the choice is set; claimed in kit.json.
pub const CHOICE_PATH: &str = "/studio-kits/v1/session-images/choice";

/// One guest image an administrator may choose.
#[toolkit_macros::api_dto(response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmGuestImage {
    /// The Glance image id.
    pub id: String,
    pub name: String,
    /// The Studio release it belongs to, for a person (`sha-<12 hex>`);
    /// absent for an image Studio did not make.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    /// The release's commit (`cf_studio_revision`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The containerDisk it was made from (`cf_studio_artifact`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<String>,
    /// When Glance created it (ISO 8601).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// Bytes Glance stores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_format: Option<String>,
    /// Glance's status: `active` is the only one a session boots.
    pub status: String,
    /// It asks for UEFI on a q35 machine (`hw_firmware_type`,
    /// `hw_machine_type`), as every image Studio publishes now does.
    pub firmware_hints: bool,
    /// A Studio guest image of this repository; `false`: the
    /// administrator's own image.
    pub studio: bool,
    /// This Studio version's own image.
    pub this_release: bool,
    /// The image `pinned` mode boots.
    pub chosen: bool,
    /// The last image Studio synced and verified (the fallback).
    pub last_good: bool,
    /// What a launch boots now.
    pub booted: bool,
}

/// The images to choose from and the choice.
#[toolkit_macros::api_dto(response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmGuestImagesView {
    /// `follow_release` or `pinned`.
    pub image_mode: String,
    /// The chosen image's id, in either mode (it boots only in `pinned`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_image: Option<String>,
    /// The last good image's id and release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_good_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_good_release: Option<String>,
    /// What a launch boots now; absent: no image yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_image: Option<String>,
    /// This Studio version's release (`sha-<commit>`), where the backend can
    /// name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    /// The images, newest first.
    pub items: Vec<VmGuestImage>,
    /// How many there are: the list is never paged.
    pub total: u32,
    /// Why the images could not be listed, if they could not (the choice is
    /// answered all the same).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// How the image just chosen was checked: `registry` (Glance's SHA-512
    /// is its build's) or `glance` (active with Glance's own SHA-512; the
    /// build could not be read, or it is not a Studio image).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_by: Option<String>,
}

/// `PUT .../choice`.
#[toolkit_macros::api_dto(request)]
pub struct VmGuestImageChoice {
    /// `follow_release` or `pinned`.
    pub mode: String,
    /// The Glance image to boot, for `pinned`; omitted, the chosen one is
    /// checked again.
    #[serde(default)]
    pub image_id: Option<String>,
}

/// The images of `settings`' cloud an administrator may choose, marked.
pub(super) async fn list(
    sync: &ImageSync,
    settings: &Settings,
    credential: &(String, String),
) -> Result<VmGuestImagesView> {
    let cloud = sync
        .cloud_of(settings)
        .ok_or_else(|| anyhow!("guest images are chosen for OpenStack clouds"))?;
    let key = cloud_key(&cloud);
    let mut view = summary(sync, settings);
    let env = sync.env().unwrap_or_default();
    let reference = Reference::parse(&env.reference).ok();
    let repo = reference.as_ref().map(Reference::repo);
    view.release = reference.as_ref().map(super::release_label);
    let api = Cloud::open(&cloud, credential, &env).await?;
    let release = if reference.is_some() {
        sync.release_artifact(&env).await.ok().map(|a| a.artifact)
    } else {
        None
    };
    let mut seen = HashSet::new();
    let mut found: Vec<(Value, bool)> = vec![];
    for info in api.images(&[("visibility", "private")]).await? {
        if repo.as_deref().is_some_and(|r| studio_image(&info, r))
            && let Ok(id) = super::uuid(&info["id"])
            && seen.insert(id)
        {
            found.push((info, true));
        }
    }
    // The administrator's own image the settings name, and a chosen one
    // that is not this repository's (or not private).
    let named = cloud_settings(settings)
        .and_then(|c| c.explicit)
        .map(|(id, _)| id);
    for id in named
        .into_iter()
        .chain(settings.pinned_image.as_ref().map(|p| p.image))
    {
        if seen.insert(id)
            && let Some(info) = api.image(id).await?
        {
            let studio = repo.as_deref().is_some_and(|r| studio_image(&info, r));
            found.push((info, studio));
        }
    }
    let chosen = settings.pinned_image.as_ref().map(|p| p.image);
    let good = super::last_good(settings, &key).map(|g| g.image);
    let booted = sync.effective(settings).map(|(id, _)| id);
    let mut images: Vec<VmGuestImage> = found
        .into_iter()
        .filter_map(|(info, studio)| {
            let id = super::uuid(&info["id"]).ok()?;
            let text = |k: &str| {
                info[k]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
            };
            let (revision, artifact) = (text("cf_studio_revision"), text("cf_studio_artifact"));
            Some(VmGuestImage {
                id: id.to_string(),
                name: text("name").unwrap_or_default(),
                release: if studio {
                    release_name(revision.as_deref(), artifact.as_deref())
                } else {
                    None
                },
                this_release: release.is_some() && artifact == release,
                revision,
                artifact,
                created_at: text("created_at"),
                size: info["size"].as_u64(),
                disk_format: text("disk_format"),
                status: text("status").unwrap_or_default(),
                firmware_hints: !lacks_boot_hints(&info),
                studio,
                chosen: chosen == Some(id),
                last_good: good == Some(id),
                booted: booted == Some(id),
            })
        })
        .collect();
    images.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    view.total = u32::try_from(images.len()).unwrap_or(u32::MAX);
    view.items = images;
    Ok(view)
}

/// The view's settings part, without asking the cloud.
fn summary(sync: &ImageSync, settings: &Settings) -> VmGuestImagesView {
    let good = settings.last_good_image.as_ref();
    VmGuestImagesView {
        image_mode: match settings.image_mode {
            ImageMode::FollowRelease => "follow_release",
            ImageMode::Pinned => "pinned",
        }
        .into(),
        pinned_image: settings.pinned_image.as_ref().map(|p| p.image.to_string()),
        last_good_image: good.map(|g| g.image.to_string()),
        last_good_release: good.map(GuestImage::release),
        effective_image: sync.effective(settings).map(|(id, _)| id.to_string()),
        release: None,
        items: vec![],
        total: 0,
        error: None,
        verified_by: None,
    }
}

/// Image `id` checked for booting: active in Glance with a SHA-512; for a
/// Studio guest image, that SHA-512 is the build's (read from the registry
/// by the image's `cf_studio_artifact`), where the registry answers. The
/// second value says how it was checked (`registry` or `glance`).
pub(super) async fn verify(
    sync: &ImageSync,
    settings: &Settings,
    credential: &(String, String),
    id: Uuid,
) -> Result<(GuestImage, &'static str)> {
    let cloud = sync
        .cloud_of(settings)
        .ok_or_else(|| anyhow!("guest images are chosen for OpenStack clouds"))?;
    let key = cloud_key(&cloud);
    let env = sync.env().unwrap_or_default();
    let api = Cloud::open(&cloud, credential, &env).await?;
    let info = api
        .image(id)
        .await?
        .ok_or_else(|| anyhow!("Glance has no image {id} in this project"))?;
    let status = info["status"].as_str().unwrap_or_default();
    ensure!(
        status == "active",
        "image {id} is {status}, not active: a session cannot boot it"
    );
    let sum = info["os_hash_value"].as_str().unwrap_or_default();
    ensure!(
        info["os_hash_algo"] == "sha512" && sum.len() == 128 && sum.bytes().all(lower_hex),
        "Glance records no SHA-512 for image {id}, which launches check"
    );
    let repo = Reference::parse(&env.reference).ok().map(|r| r.repo());
    let mut by = "glance";
    if repo.as_deref().is_some_and(|r| studio_image(&info, r))
        && let Some(artifact) = info["cf_studio_artifact"].as_str()
        && let Ok(reference) = Reference::parse(artifact)
        && let Ok(mut registry) = Registry::new(&reference, env.registry_auth.as_deref())
        && let Ok(art) = registry.resolve(&reference).await
    {
        ensure!(
            super::hash_matches(&info, &art.sha512)
                || import_volume::reusable(&info, &art).is_some(),
            "image {id}'s SHA-512 is not the one its build ({artifact}) records: it is not \
             that release's disk"
        );
        by = "registry";
    }
    Ok((guest_image(id, sum, &info, &key), by))
}

// ---------------------------------------------------------------- REST + MCP

inventory::submit! {
    KitFunction {
        kit: "vm-sessions",
        order: 88,
        start: |host: &KitHost| Ok(Arc::new(ChoiceRoutes {
            hub: host.hub.clone(),
            storage: host.settings.clone().ok_or_else(|| anyhow!("platform settings unavailable"))?,
            refused: host.refused,
        })),
    }
}

inventory::submit! {
    ToolSet {
        gear: GEAR,
        order: 154,
        tools: || vec![
            Tool {
                name: "vm_images",
                description: "List the VM guest images an administrator may choose for sessions (OpenStack): this Studio repository's guest images in the cloud's Glance (items, newest first), with release, created_at, size, disk_format, status and firmware_hints, plus the administrator's own image the settings name. Each is marked this_release, chosen, last_good (the image launches fall back to while a release's image syncs or is missing) and booted (what a launch boots now). image_mode says how sessions pick: follow_release (default) or pinned.",
                input_schema: || object(json!({}), &[]),
                effect: Effect::Read,
                experimental: true,
                run: Run::Custom(|api, _| Box::pin(async move { api.get(IMAGES_PATH, &[]).await })),
            },
            Tool {
                name: "vm_image_choose",
                description: "Choose which guest image VM sessions boot. mode follow_release (default): this Studio version's image once synced, the last good image until then. mode pinned with image_id (a Glance id from vm_images): every launch boots that image whatever the release; Studio checks it first (active, with a SHA-512, a Studio image's the build's own). The release sync may go on in the background; it does not change what pinned sessions boot. Running sessions keep their image; applies at the next launch.",
                input_schema: || object(json!({
                    "mode": {"type": "string", "enum": ["follow_release", "pinned"]},
                    "image_id": {"type": "string", "format": "uuid", "description": "For pinned: the Glance image to boot. Omitted, the chosen one is checked again."}
                }), &["mode"]),
                effect: Effect::Write,
                experimental: true,
                run: Run::Custom(|api, args| Box::pin(async move {
                    let mode = args.get("mode").and_then(Value::as_str).unwrap_or_default();
                    if !matches!(mode, "follow_release" | "pinned") {
                        return Err(ToolError::new("mode must be follow_release or pinned"));
                    }
                    api.put(CHOICE_PATH, &[], &Value::Object(args)).await
                })),
            },
        ],
    }
}

#[derive(Clone)]
pub(super) struct ChoiceRoutes {
    pub(super) hub: Arc<ClientHub>,
    pub(super) storage: Arc<dyn SettingsStore>,
    pub(super) refused: fn(Refusal) -> CanonicalError,
}

impl ChoiceRoutes {
    async fn authorize(&self, ctx: &SecurityContext) -> Result<(), CanonicalError> {
        let denied = || (self.refused)(Refusal::Forbidden("PLATFORM_ADMIN_REQUIRED"));
        let authority = self
            .hub
            .get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID))
            .map_err(|_| denied())?;
        if !authority.may_administer_platform(ctx).await {
            return Err(denied());
        }
        Ok(())
    }

    fn missing(&self, detail: impl Into<String>) -> CanonicalError {
        (self.refused)(Refusal::Precondition(
            "vm_settings",
            detail.into(),
            "VM_SETTINGS_MISSING",
        ))
    }

    /// The stored settings and credential, as a choice needs them.
    async fn stored(
        &self,
        ctx: &SecurityContext,
    ) -> Result<(Value, Settings, (String, String)), CanonicalError> {
        let current = self
            .storage
            .current(ctx)
            .await
            .map_err(|e| (self.refused)(e.into()))?
            .ok_or_else(|| self.missing("connect the cloud first (vm_connect)"))?;
        let settings: Settings = serde_json::from_value(current.settings.clone())
            .map_err(|_| self.missing("the stored VM settings do not load; save them again"))?;
        let credential = self
            .storage
            .credential(ctx)
            .await
            .ok()
            .flatten()
            .ok_or_else(|| self.missing("no application credential is stored (vm_connect)"))?;
        Ok((current.settings, settings, credential))
    }
}

/// The list, or the settings' part with the reason it could not be listed.
async fn listed(settings: &Settings, credential: &(String, String)) -> VmGuestImagesView {
    let sync = installation();
    match list(sync, settings, credential).await {
        Ok(view) => view,
        Err(e) => VmGuestImagesView {
            error: Some(format!("{e:#}")),
            ..summary(sync, settings)
        },
    }
}

async fn get_images(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<ChoiceRoutes>,
) -> ApiResult<JsonBody<VmGuestImagesView>> {
    routes.authorize(&ctx).await?;
    let (_, settings, credential) = routes.stored(&ctx).await?;
    Ok(Json(listed(&settings, &credential).await))
}

/// `settings` with the choice applied: what `PUT .../choice` saves.
pub(super) async fn chosen(
    sync: &ImageSync,
    mut settings: Settings,
    credential: &(String, String),
    choice: &VmGuestImageChoice,
) -> Result<(Settings, Option<&'static str>)> {
    match choice.mode.as_str() {
        "follow_release" => {
            settings.image_mode = ImageMode::FollowRelease;
            settings.pinned_image = None;
            Ok((settings, None))
        }
        "pinned" => {
            let id = match choice.image_id.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => text
                    .parse::<Uuid>()
                    .map_err(|_| anyhow!("image_id must be a Glance image id"))?,
                _ => {
                    settings
                        .pinned_image
                        .as_ref()
                        .ok_or_else(|| anyhow!("pinned needs image_id: the image to boot"))?
                        .image
                }
            };
            let (image, by) = verify(sync, &settings, credential, id).await?;
            settings.image_mode = ImageMode::Pinned;
            settings.pinned_image = Some(image);
            settings.validate()?;
            Ok((settings, Some(by)))
        }
        _ => Err(anyhow!("mode must be follow_release or pinned")),
    }
}

async fn put_choice(
    Extension(ctx): Extension<SecurityContext>,
    Extension(routes): Extension<ChoiceRoutes>,
    Json(body): Json<VmGuestImageChoice>,
) -> ApiResult<JsonBody<VmGuestImagesView>> {
    routes.authorize(&ctx).await?;
    let (raw, settings, credential) = routes.stored(&ctx).await?;
    let sync = installation();
    let (settings, by) = chosen(sync, settings, &credential, &body)
        .await
        .map_err(|e| (routes.refused)(Refusal::Invalid(format!("{e:#}"))))?;
    // Only over the settings just read: a save in between is not overwritten.
    routes
        .storage
        .save(&ctx, json!(settings), CredentialChange::Retain(raw))
        .await
        .map_err(|e| (routes.refused)(e.into()))?;
    let mut view = listed(&settings, &credential).await;
    view.verified_by = by.map(str::to_owned);
    Ok(Json(view))
}

impl KitRoutes for ChoiceRoutes {
    fn register_rest(&self, router: Router, openapi: &dyn OpenApiRegistry) -> Router {
        let router = OperationBuilder::get("/studio-kits/v1/session-images")
            .operation_id("studio_kits.list_session_images")
            .summary("List the VM guest images sessions may boot")
            .description(
                "Platform administrators only. This repository's Studio guest images in the \
                 cloud's Glance and the administrator's own image, each marked this_release, \
                 chosen, last_good and booted; image_mode says how sessions pick.",
            )
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .handler(get_images)
            .json_response_with_schema::<VmGuestImagesView>(openapi, StatusCode::OK, "Images")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi);
        OperationBuilder::put("/studio-kits/v1/session-images/choice")
            .operation_id("studio_kits.update_session_image_choice")
            .summary("Choose which VM guest image sessions boot")
            .description(
                "Platform administrators only. follow_release boots this Studio version's \
                 image once synced, the last good one until then; pinned boots image_id, \
                 checked first (active, with a SHA-512, a Studio image's the build's own).",
            )
            .tag("StudioKits")
            .authenticated()
            .require_license_features::<License>([])
            .json_request::<VmGuestImageChoice>(openapi, "The choice")
            .handler(put_choice)
            .json_response_with_schema::<VmGuestImagesView>(openapi, StatusCode::OK, "Images")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_500(openapi)
            .register(router, openapi)
            .layer(Extension(self.clone()))
    }
}
