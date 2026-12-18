//! `GET /studio-assembly/v1/manifest` — what this backend is made of — and
//! `GET /studio-assembly/v1/versions` — what is deployed.

use std::sync::Arc;

use axum::{Extension, Router};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};

use super::Snapshot;
use super::versions::{self, Chart, Deployed};

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// What this backend was built from.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyBuildDto {
    /// The commit CI built the binary from (full SHA). Null for a local build,
    /// which has no commit worth naming: its tree may not be one.
    pub commit: Option<String>,
    /// The branch or tag CI built (`main`, `v0.4.0`). Null for a local build.
    pub source_ref: Option<String>,
    /// When CI built the binary, RFC 3339. Null for a local build.
    pub built_at: Option<String>,
    /// The backend's own version (`cf-studio-backend`), the one a kit's
    /// `studio` range is held against.
    pub version: String,
    /// The cargo features that decide what is linked (`llm`, `graph`,
    /// `theia-bridge`, `theia-event-broker`). A release image builds without
    /// `llm`, so it has no `mini-chat` or `oagw`; `studio-llm-proxy` is in
    /// every build (ADR-0039).
    pub features: Vec<String>,
}

/// One gear linked into this process.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyGearDto {
    pub name: String,
    /// `studio`: written in this repository. `platform`: a gears-rust crate.
    pub origin: String,
    /// `system` (the platform's runtime), `plugin` (an implementation another
    /// gear selects) or `gear`.
    pub role: String,
    /// For a plugin, the gear whose extension point it fills — read off the
    /// plugin's name, so null when the name does not say (the IdP plugins of
    /// account-management).
    pub extends: Option<String>,
    /// The gears this one declares it needs; they start before it.
    pub depends_on: Vec<String>,
    /// For a Studio gear, the other Studio gears it uses, read from its code
    /// at build time. The toolkit's `depends_on` cannot name them: it lists
    /// crates, and every Studio gear lives in one crate.
    pub uses: Vec<AssemblyUseDto>,
    /// The toolkit registry's labels: `rest`, `db`, `stateful`, `system`,
    /// `rest_host`, `grpc`, `grpc_hub`.
    pub capabilities: Vec<String>,
    /// Position in the order the runtime starts gears, from 0. A gear always
    /// comes after everything in `depends_on`.
    pub order: u32,
    /// What the gear is for: the first paragraph of its design, for a Studio
    /// gear that has one. Plain text.
    pub purpose: Option<String>,
    /// Repository path of that design (`docs/design/<name>.md`), to be read at
    /// `build.commit`.
    pub design_doc: Option<String>,
}

/// One Studio gear another one uses.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyUseDto {
    pub gear: String,
    /// `port`: through the other gear's `port` or `sdk` module, as intended.
    /// `surface`: an item its `mod.rs` exports at the top. `internal`: one of
    /// its private modules, a boundary to fix. The worst of the ways used.
    pub via: String,
    /// The first segment of each name used there, e.g. `registry`, `TaskQueue`.
    pub items: Vec<String>,
}

/// The backend as it is running: its build and its gears.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyManifestDto {
    pub build: AssemblyBuildDto,
    /// Whether this backend starts IDE sessions at all.
    pub sessions_enabled: bool,
    /// The IDE image a session is started from, as configured. Null when
    /// sessions are off.
    pub session_image: Option<String>,
    /// Every linked gear, in start order.
    pub gears: Vec<AssemblyGearDto>,
    /// Where each gear keeps its records, as this process runs (ADR-0066
    /// §8a): its storage settings and the model types it holds.
    pub data: Vec<AssemblyDataDto>,
}

/// One gear's records.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyDataDto {
    pub gear: String,
    /// Each kind of its records and where it lives now.
    pub stores: Vec<AssemblyStoreDto>,
    /// The domain-model types only this gear writes, listed as it writes
    /// them after the process starts.
    pub types: Vec<String>,
}

/// One kind of a gear's records and its `storage.<kind>` setting.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyStoreDto {
    pub kind: String,
    /// `model` (domain objects), or the store it was kept in before:
    /// `tables`, `metadata`, `graph`, `sources`.
    pub store: String,
}

/// What is deployed here: the build of every component this backend can
/// name. Nothing secret and no host: an image is its name, tag and digest.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyVersionsDto {
    /// This backend's build.
    pub backend: AssemblyBuildDto,
    /// The Helm chart that deployed it. Null where no chart did (compose, a
    /// local run) or its file does not read.
    pub chart: Option<AssemblyChartDto>,
    /// The edition this deployment runs: `studio` or `glasshouse`.
    pub edition: String,
    /// The kits this deployment runs, strongest level first.
    pub kits: Vec<AssemblyKitDto>,
    /// The images the deployment runs: `backend`, `frontend` and
    /// `keycloak` as the chart deployed them, `session` as this backend
    /// starts it. An image the deployment does not name is not listed.
    pub images: Vec<AssemblyImageDto>,
    /// The platform release this backend was built against
    /// (`platform-release.toml`): `gears-rust`, `toolkit`, `gearbox`.
    pub upstreams: Vec<AssemblyUpstreamDto>,
}

/// The Helm chart a deployment came from.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyChartDto {
    pub name: Option<String>,
    /// The chart's `version` (`Chart.yaml`).
    pub version: Option<String>,
    /// The chart's `appVersion`.
    pub app_version: Option<String>,
    /// The Helm release's revision: one more with every upgrade.
    pub revision: Option<u32>,
}

/// One kit this deployment runs.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyKitDto {
    pub slug: String,
    /// The kit's version, from its `kit.json`.
    pub version: Option<String>,
    /// Its level in the edition: `required`, `default` or `optional`.
    pub level: String,
}

/// One image a deployment runs, without the registry it is pulled from.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyImageDto {
    /// `backend`, `frontend`, `session` (the IDE image a session starts
    /// from) or `keycloak`.
    pub component: String,
    /// For `session`: the IDE runtime (`theia`, `vscode`). Null otherwise.
    pub runtime: Option<String>,
    /// The image's name: the last segment of its repository path.
    pub name: String,
    pub tag: Option<String>,
    /// `sha256:…`, when the reference pins one.
    pub digest: Option<String>,
}

/// One pin of the platform release.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AssemblyUpstreamDto {
    pub name: String,
    pub version: Option<String>,
    pub commit: Option<String>,
}

fn build_of(snapshot: &Snapshot) -> AssemblyBuildDto {
    AssemblyBuildDto {
        commit: snapshot.commit.clone(),
        source_ref: snapshot.source_ref.clone(),
        built_at: snapshot.built_at.clone(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        features: snapshot.features.clone(),
    }
}

fn image_dto(deployed: Deployed) -> AssemblyImageDto {
    AssemblyImageDto {
        component: deployed.component,
        runtime: deployed.runtime,
        name: deployed.image.name,
        tag: deployed.image.tag,
        digest: deployed.image.digest,
    }
}

/// The answer, from the snapshot and the chart's facts as read now.
fn versions_of(snapshot: &Snapshot, chart: Option<(Chart, Vec<Deployed>)>) -> AssemblyVersionsDto {
    let (chart, mut images) = match chart {
        Some((chart, images)) => (Some(chart), images),
        None => (None, Vec::new()),
    };
    // The session image as this backend starts it, after the chart's backend
    // and frontend: the chart does not name it apart from the backend's.
    let at = images
        .iter()
        .position(|d| d.component != "backend" && d.component != "frontend")
        .unwrap_or(images.len());
    if let Some(session) = snapshot.session.clone() {
        images.insert(at, session);
    }
    AssemblyVersionsDto {
        backend: build_of(snapshot),
        chart: chart.map(|c| AssemblyChartDto {
            name: c.name,
            version: c.version,
            app_version: c.app_version,
            revision: c.revision,
        }),
        edition: snapshot.edition.clone(),
        kits: snapshot
            .kits
            .iter()
            .map(|k| AssemblyKitDto {
                slug: k.slug.clone(),
                version: k.version.clone(),
                level: k.level.clone(),
            })
            .collect(),
        images: images.into_iter().map(image_dto).collect(),
        upstreams: versions::upstreams()
            .into_iter()
            .map(|u| AssemblyUpstreamDto {
                name: u.name.to_owned(),
                version: u.version.map(str::to_owned),
                commit: u.commit.map(str::to_owned),
            })
            .collect(),
    }
}

async fn get_versions(
    Extension(snapshot): Extension<Arc<Snapshot>>,
) -> ApiResult<JsonBody<AssemblyVersionsDto>> {
    let chart = versions::read_chart(snapshot.deployed_file.as_deref()).await;
    Ok(Json(versions_of(&snapshot, chart)))
}

fn manifest_of(snapshot: &Snapshot) -> AssemblyManifestDto {
    AssemblyManifestDto {
        build: build_of(snapshot),
        sessions_enabled: snapshot.sessions_enabled,
        session_image: snapshot.session_image.clone(),
        gears: gears_of(&snapshot.gears),
        data: crate::data_places::snapshot()
            .into_iter()
            .map(|d| AssemblyDataDto {
                gear: d.gear,
                stores: d
                    .stores
                    .into_iter()
                    .map(|(kind, store)| AssemblyStoreDto { kind, store })
                    .collect(),
                types: d.types,
            })
            .collect(),
    }
}

/// The gears as the answer carries them.
pub fn gears_of(gears: &[super::Described]) -> Vec<AssemblyGearDto> {
    gears
        .iter()
        .map(|g| AssemblyGearDto {
            name: g.name.clone(),
            origin: g.origin.as_str().to_owned(),
            role: g.role.as_str().to_owned(),
            extends: g.extends.clone(),
            depends_on: g.depends_on.clone(),
            uses: g
                .uses
                .iter()
                .map(|u| AssemblyUseDto {
                    gear: u.gear.clone(),
                    via: u.via.to_owned(),
                    items: u.items.clone(),
                })
                .collect(),
            capabilities: g.capabilities.clone(),
            order: g.order,
            purpose: g.purpose.clone(),
            design_doc: g.design_doc.clone(),
        })
        .collect()
}

async fn get_manifest(
    Extension(snapshot): Extension<Arc<Snapshot>>,
) -> ApiResult<JsonBody<AssemblyManifestDto>> {
    Ok(Json(manifest_of(&snapshot)))
}

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    snapshot: Arc<Snapshot>,
) -> Router {
    let router = OperationBuilder::get("/studio-assembly/v1/manifest")
        .operation_id("studio_assembly.get_manifest")
        .summary("What this backend is: the commit it was built from and every gear in it")
        .description(
            "Read from the running process, not from a document: the gears the \
             toolkit registry linked, in the order it starts them, with their \
             dependencies, whether each is Studio's or the platform's, which \
             are plugins and of what, and a Studio gear's purpose from its \
             design. Also the build commit (null for a local build), the cargo \
             features and the IDE session image. Fixed at start, so two calls \
             to one process always agree. Which REST paths a gear serves is in \
             /openapi.json, under the gear's name.",
        )
        .tag("StudioAssembly")
        .authenticated()
        .require_license_features::<License>([])
        .handler(get_manifest)
        .json_response_with_schema::<AssemblyManifestDto>(
            openapi,
            StatusCode::OK,
            "The build and the gears",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);
    let router = OperationBuilder::get("/studio-assembly/v1/versions")
        .operation_id("studio_assembly.get_versions")
        .summary("What is deployed here: the build of every component")
        .description(
            "Any signed-in user; for a bug report and a look at a stand. The \
             backend's build (commit, branch or tag, build time, version, cargo \
             features); the Helm chart that deployed it (version, app version, \
             release revision; null without one); the edition and the kits that \
             run, each with its kit.json version and level; the images the \
             deployment runs (backend, frontend and keycloak as the chart \
             deployed them, the IDE image a session starts from), each as its \
             name, tag and digest without the registry host; and the platform \
             release the backend was built against (gears-rust, toolkit, \
             gearbox). The portal reports its own build in /version.json. The \
             chart's facts are read per request, so a frontend or Keycloak \
             deploy shows here without a backend restart, within a minute or \
             so of the rollout.",
        )
        .tag("StudioAssembly")
        .authenticated()
        .require_license_features::<License>([])
        .handler(get_versions)
        .json_response_with_schema::<AssemblyVersionsDto>(
            openapi,
            StatusCode::OK,
            "The build of every component",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router.layer(Extension(snapshot))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembly::manifest::{Linked, describe};
    use crate::assembly::versions::{Image, Kit};

    fn snapshot(gears: Vec<crate::assembly::Described>) -> Snapshot {
        Snapshot {
            commit: Some("abc".into()),
            source_ref: Some("main".into()),
            built_at: None,
            features: vec!["graph".into()],
            sessions_enabled: false,
            session_image: None,
            gears,
            edition: "studio".into(),
            kits: vec![Kit {
                slug: "a-kit".into(),
                version: Some("0.1.0".into()),
                level: "default".into(),
            }],
            session: Some(Deployed {
                component: "session".into(),
                runtime: Some("theia".into()),
                image: Image {
                    name: "cf-studio-theia".into(),
                    tag: Some("sha-abc".into()),
                    digest: None,
                },
            }),
            deployed_file: None,
        }
    }

    /// The chart's images first, the session image after the backend and
    /// the frontend; no chart, and only the session image is named.
    #[test]
    fn the_versions_carry_every_component_the_backend_can_name() {
        let chart = versions::chart_facts(
            r#"{"chart": {"name": "studio-web", "version": "0.1.0"}, "revision": 3,
                "images": {"backend": "example.org/acme/studio-backend:sha-abc",
                           "frontend": "example.org/acme/studio-frontend:sha-abc",
                           "keycloak": "example.org/acme/cf-studio-keycloak:infra-v1"}}"#,
        );
        let json =
            serde_json::to_value(versions_of(&snapshot(Vec::new()), chart)).expect("serializes");
        assert_eq!(json["backend"]["commit"], "abc");
        assert_eq!(json["backend"]["source_ref"], "main");
        assert_eq!(json["chart"]["revision"], 3);
        assert_eq!(json["edition"], "studio");
        assert_eq!(json["kits"][0]["slug"], "a-kit");
        let components: Vec<&str> = json["images"]
            .as_array()
            .expect("a list")
            .iter()
            .map(|i| i["component"].as_str().expect("named"))
            .collect();
        assert_eq!(components, ["backend", "frontend", "session", "keycloak"]);
        assert_eq!(json["images"][2]["runtime"], "theia");
        assert_eq!(json["images"][0]["name"], "studio-backend");

        let json =
            serde_json::to_value(versions_of(&snapshot(Vec::new()), None)).expect("serializes");
        assert!(json["chart"].is_null());
        assert_eq!(json["images"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn the_answer_carries_every_gear_in_start_order() {
        let gears = describe(&[
            Linked {
                name: "types-registry".into(),
                deps: vec![],
                capabilities: vec!["system".into()],
            },
            Linked {
                name: "studio-presence".into(),
                deps: vec![],
                capabilities: vec!["rest".into()],
            },
        ]);
        let dto = manifest_of(&snapshot(gears));
        let json = serde_json::to_value(&dto).expect("serializes");
        assert_eq!(json["build"]["commit"], "abc");
        assert!(json["data"].is_array());
        assert_eq!(json["gears"][0]["name"], "types-registry");
        assert_eq!(json["gears"][0]["role"], "system");
        assert_eq!(json["gears"][1]["origin"], "studio");
        assert_eq!(json["gears"][1]["order"], 1);
        assert!(
            json["gears"][1]["purpose"]
                .as_str()
                .is_some_and(|p| p.contains("Studio")),
            "studio-presence's purpose comes from its design: {}",
            json["gears"][1]["purpose"]
        );
        assert_eq!(
            json["gears"][1]["design_doc"],
            "docs/design/studio-presence.md"
        );
    }
}
