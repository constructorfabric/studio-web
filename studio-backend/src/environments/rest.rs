//! REST surface of `studio-environments` (ADR-0043).
//!
//! An organization's environments are addressed through `?organization_id=`
//! (the `OrgCtx` extractor), a project's bindings and deploys through
//! `?project_id=`: a scope never goes in the path (`api_contract`, rule C).

use std::sync::Arc;

use axum::extract::{Path, Query};
use axum::{Extension, Router};
use serde::Deserialize;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::deploy::Rollout;
use super::model::{
    Binding, DatabaseMode, DeployImage, Deployment, DeploymentAction, Environment,
    EnvironmentInput, EnvironmentKind, ResearchTarget,
};
use super::service::{DeployRequest, EnvironmentService, PreviewAsk, Refusal};
use crate::org_scope::OrgCtx;

#[path = "rest_images.rs"]
mod images_routes;

#[path = "rest_infra.rs"]
mod infra_routes;

#[path = "rest_pipeline.rs"]
mod pipeline_routes;

#[path = "rest_path.rs"]
mod path_routes;
pub use path_routes::FailureCauseDto;

/// Errors attributable to an environment or a deployment as a resource.
#[resource_error(gts_id!("cf.studio.environments.environment.v1~"))]
pub struct StudioEnvironmentsError;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

#[derive(Clone)]
pub struct Environments(pub Arc<EnvironmentService>);

/// [`super::port::ProjectDeployments`]: the deployments page, in process.
pub struct DeploymentsPort(pub Arc<EnvironmentService>);

#[async_trait::async_trait]
impl super::port::ProjectDeployments for DeploymentsPort {
    async fn deployments_page(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> anyhow::Result<serde_json::Value> {
        let org = self
            .0
            .organization_of_project(ctx, project)
            .await
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let items = self
            .0
            .deployments(ctx, org, Some(project), None)
            .await
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(serde_json::to_value(DeploymentListDto {
            total: total(items.len()),
            items: items.into_iter().map(deployment_dto).collect(),
        })?)
    }
}

fn problem(r: Refusal) -> CanonicalError {
    match r {
        Refusal::Forbidden(reason) => StudioEnvironmentsError::permission_denied()
            .with_reason(reason)
            .create(),
        Refusal::NotFound(id, detail) => StudioEnvironmentsError::not_found(detail)
            .with_resource(id)
            .create(),
        Refusal::Invalid(detail) => StudioEnvironmentsError::invalid_argument()
            .with_constraint(detail)
            .create(),
        Refusal::Precondition(kind, detail) => StudioEnvironmentsError::failed_precondition()
            .with_precondition_violation("environment", detail, kind)
            .create(),
        Refusal::Conflict(reason, detail) => StudioEnvironmentsError::aborted(detail)
            .with_reason(reason)
            .create(),
        Refusal::Unavailable(detail) => CanonicalError::service_unavailable()
            .with_detail(detail)
            .create(),
        Refusal::Internal(detail) => CanonicalError::internal(detail).create(),
        Refusal::Kit(refusal) => refusal.problem(),
    }
}

/* ── DTOs ── */

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct EnvironmentDto {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub name: String,
    pub description: String,
    /// `kubernetes` | `research` (ADR-0049).
    pub kind: String,
    /// The `kubernetes` connection the cluster is reached through, or the
    /// `research` connection Constructor Research is signed in with.
    #[schema(value_type = String)]
    pub connection_id: Uuid,
    /// The Research project a `research` environment runs products in.
    pub research_project: Option<String>,
    /// The Research hardware configuration its services run on.
    pub research_hardware: Option<String>,
    /// Image registry prefix (`ghcr.io/acme`); empty for images as generated.
    pub registry: String,
    /// The `registry` connection the cluster pulls with and a published
    /// chart is fetched with (ADR-0048); absent for none.
    #[schema(value_type = Option<String>)]
    pub registry_connection_id: Option<Uuid>,
    pub namespace_pattern: String,
    /// `none` | `shared` | `namespace` | `off` (no database).
    pub database: String,
    /// The image of a `namespace` database; absent for the default.
    pub database_image: Option<String>,
    /// Whether a deploy waits for an organization administrator's approval.
    pub protected: bool,
    /// How strictly a product is checked for it (ADR-0060 §5): `dev` or
    /// `prod`, as set or as its protection makes it.
    pub strictness: String,
    /// The environment a release must have succeeded in first; absent for
    /// none (ADR-0048 §5).
    #[schema(value_type = Option<String>)]
    pub promote_from: Option<Uuid>,
    /// The projects that may deploy here; absent for all of them.
    #[schema(value_type = Option<Vec<String>>)]
    pub projects: Option<Vec<Uuid>>,
    /// The project that keeps it (ADR-0054); absent for one of the
    /// organization's.
    #[schema(value_type = Option<String>)]
    pub project_id: Option<Uuid>,
    /// Whether projects may preview a build here, and how (ADR-0055);
    /// absent: no previews.
    pub previews: Option<PreviewSettingsDto>,
    /// The organization's mirror of the builder image, by digest; absent:
    /// the platform's (ADR-0062 §1).
    pub builder_image: Option<String>,
    #[schema(value_type = Option<String>)]
    pub builder_registry_connection_id: Option<Uuid>,
    /// The read-only connection the cluster pulls with; absent: the
    /// registry connection (ADR-0062 §2).
    #[schema(value_type = Option<String>)]
    pub registry_pull_connection_id: Option<Uuid>,
    /// The build namespace pattern; absent: `{project}-build`.
    pub build_namespace: Option<String>,
    /// The namespaces the cluster gives when Studio may not make its own.
    pub namespaces: Option<Vec<String>>,
    pub allow_broad_registry_token: bool,
    /// Where a product's infra services run here (ADR-0064 §3); absent:
    /// with the product.
    pub infra: Option<infra_routes::InfraPlacementDto>,
    /// What should be fixed but does not stop a build or a deploy, e.g. "the
    /// cluster gets a credential that can write".
    pub warnings: Vec<String>,
    /// The code of each of `warnings`, in its order: `PULL_USES_PUSH_LOGIN`
    /// while the cluster pulls with the push login. Ignored in a request.
    #[serde(default)]
    pub warning_codes: Vec<String>,
    pub updated_by: String,
    pub updated_at: String,
}

/// What an environment says of previews (ADR-0055).
#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct PreviewSettingsDto {
    /// A domain with a wildcard DNS record to the cluster's ingress
    /// controller: a preview answers at `<namespace>.<domain>`. Empty: no
    /// address.
    #[serde(default)]
    pub domain: String,
    /// The Ingress class to ask for; absent for the cluster's default.
    #[serde(default)]
    pub ingress_class: Option<String>,
    /// How long a preview lives, and the most a person may ask for; default
    /// 72, at most 336.
    #[serde(default)]
    pub ttl_hours: Option<u32>,
    /// How many previews a project keeps here at once; default 3, at most 20.
    #[serde(default)]
    pub max_live: Option<u32>,
}

fn preview_settings_dto(p: super::model::PreviewSettings) -> PreviewSettingsDto {
    PreviewSettingsDto {
        domain: p.domain,
        ingress_class: p.ingress_class,
        ttl_hours: Some(p.ttl_hours),
        max_live: Some(p.max_live),
    }
}

fn preview_settings(p: PreviewSettingsDto) -> super::model::PreviewSettings {
    super::model::PreviewSettings {
        domain: p.domain,
        ingress_class: p.ingress_class,
        ttl_hours: p.ttl_hours.unwrap_or(super::model::PREVIEW_TTL_HOURS),
        max_live: p.max_live.unwrap_or(super::model::PREVIEW_MAX_LIVE),
    }
}

fn database_str(d: DatabaseMode) -> &'static str {
    match d {
        DatabaseMode::None => "none",
        DatabaseMode::Shared => "shared",
        DatabaseMode::Namespace => "namespace",
        DatabaseMode::Off => "off",
    }
}

fn kind_str(k: EnvironmentKind) -> &'static str {
    match k {
        EnvironmentKind::Kubernetes => "kubernetes",
        EnvironmentKind::Research => "research",
    }
}

fn env_dto(e: Environment) -> EnvironmentDto {
    let strictness = e.strictness().as_str().to_owned();
    let warnings = e.warnings();
    let warning_codes = e.warning_codes();
    let b = e.boundaries;
    EnvironmentDto {
        builder_image: b.builder_image,
        builder_registry_connection_id: b.builder_registry_connection_id,
        registry_pull_connection_id: b.registry_pull_connection_id,
        build_namespace: b.build_namespace,
        namespaces: b.namespaces,
        allow_broad_registry_token: b.allow_broad_registry_token,
        infra: infra_routes::placement_dto(b.infra),
        warnings,
        warning_codes,
        id: e.id,
        name: e.name,
        description: e.description,
        kind: kind_str(e.kind).to_owned(),
        connection_id: e.connection_id,
        research_project: e.research.as_ref().map(|r| r.project.clone()),
        research_hardware: e.research.and_then(|r| r.hardware),
        registry: e.registry,
        registry_connection_id: e.registry_connection_id,
        namespace_pattern: e.namespace_pattern,
        database: database_str(e.database).to_owned(),
        database_image: e.database_image,
        protected: e.protected,
        strictness,
        promote_from: e.promote_from,
        projects: e.projects,
        project_id: e.project_id,
        previews: e.previews.map(preview_settings_dto),
        updated_by: e.updated_by,
        updated_at: e.updated_at,
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct EnvironmentListDto {
    pub items: Vec<EnvironmentDto>,
    pub total: u32,
    /// Whether the caller may change them and decide about deploys.
    pub may_manage: bool,
    /// The clusters the organization's projects may put environments of
    /// their own on (ADR-0054 §2).
    pub open_clusters: OpenClustersDto,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectEnvironmentListDto {
    /// The project's own environments.
    pub items: Vec<EnvironmentDto>,
    pub total: u32,
    /// The organization's clusters it may put one on; besides them, any
    /// cluster the project holds itself.
    pub open_clusters: OpenClustersDto,
}

/// How a project builds (ADR-0054 §7).
/// A list or map a client sends as `null` reads as empty, as when absent.
fn null_as_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + serde::Deserialize<'de>,
{
    Ok(<Option<T> as serde::Deserialize>::deserialize(d)?.unwrap_or_default())
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct ProjectBuildDto {
    /// `gears`: from its product description; `own`: the repository's own
    /// Dockerfiles and Helm chart.
    pub kind: String,
    /// For `own`: one image per Dockerfile.
    #[serde(default, deserialize_with = "null_as_default")]
    pub images: Vec<OwnImageDto>,
    /// For `own`: the chart's folder in the repository. Absent: Studio's
    /// default chart runs the one image as a web app (Deployment, Service,
    /// Ingress at the binding's `host`), as `web` says.
    #[serde(default)]
    pub chart: Option<String>,
    /// For `own` without `chart`: how the default chart runs the image.
    #[serde(default)]
    pub web: Option<WebAppDto>,
    /// For `own`: the build's components, one per repository of the project
    /// it builds from, in order. Each builds its images from its repository
    /// and publishes one chart, which a deploy installs as a release of its
    /// own. When given (not empty) it is the whole build and `images`,
    /// `chart` and `web` are not read; an answer always lists every
    /// component and repeats the first one's in `images`, `chart` and `web`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub components: Vec<OwnComponentDto>,
    /// For `own`: keep BuildKit's state on a claim in the build namespace
    /// between builds (layers and `RUN --mount=type=cache`); absent, each
    /// build starts cold.
    #[serde(default)]
    pub cache: Option<BuildCacheDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct WebAppDto {
    /// The port the container listens on; `8080` by default.
    #[serde(default)]
    pub port: Option<u32>,
    /// The path the probes `GET`; `/` by default.
    #[serde(default)]
    pub health_path: Option<String>,
    /// Folders the container writes, each an `emptyDir` (`/data`).
    #[serde(default, deserialize_with = "null_as_default")]
    pub writable_paths: Vec<String>,
    /// The user and group it runs as, never 0; the image's when absent.
    #[serde(default)]
    pub run_as_user: Option<u32>,
    /// Mount the image's filesystem read-only.
    #[serde(default)]
    pub read_only_root_filesystem: Option<bool>,
    /// Requests and limits, Kubernetes quantities; `50m`/`64Mi` asked,
    /// `500m`/`256Mi` at most by default.
    #[serde(default)]
    pub resources: Option<WebResourcesDto>,
    /// Plain environment variables; secrets are configuration secrets.
    #[serde(default, deserialize_with = "null_as_default")]
    pub env: std::collections::BTreeMap<String, String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct WebResourcesDto {
    #[serde(default)]
    pub cpu_request: Option<String>,
    #[serde(default)]
    pub memory_request: Option<String>,
    #[serde(default)]
    pub cpu_limit: Option<String>,
    #[serde(default)]
    pub memory_limit: Option<String>,
}

fn web_dto(w: super::default_chart::WebApp) -> WebAppDto {
    WebAppDto {
        port: Some(w.port),
        health_path: Some(w.health_path),
        writable_paths: w.writable_paths,
        run_as_user: w.run_as_user,
        read_only_root_filesystem: Some(w.read_only_root_filesystem),
        resources: Some(WebResourcesDto {
            cpu_request: Some(w.resources.cpu_request),
            memory_request: Some(w.resources.memory_request),
            cpu_limit: Some(w.resources.cpu_limit),
            memory_limit: Some(w.resources.memory_limit),
        }),
        env: w.env,
    }
}

fn web_app(w: WebAppDto) -> super::default_chart::WebApp {
    let d = super::default_chart::WebApp::default();
    let given =
        |v: Option<String>, default: String| v.filter(|s| !s.trim().is_empty()).unwrap_or(default);
    let r = w.resources.unwrap_or(WebResourcesDto {
        cpu_request: None,
        memory_request: None,
        cpu_limit: None,
        memory_limit: None,
    });
    super::default_chart::WebApp {
        port: w.port.unwrap_or(d.port),
        health_path: given(w.health_path, d.health_path),
        writable_paths: w.writable_paths,
        run_as_user: w.run_as_user,
        read_only_root_filesystem: w
            .read_only_root_filesystem
            .unwrap_or(d.read_only_root_filesystem),
        resources: super::default_chart::WebResources {
            cpu_request: given(r.cpu_request, d.resources.cpu_request),
            memory_request: given(r.memory_request, d.resources.memory_request),
            cpu_limit: given(r.cpu_limit, d.resources.cpu_limit),
            memory_limit: given(r.memory_limit, d.resources.memory_limit),
        },
        env: w.env,
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct BuildCacheDto {
    /// Whole gibibytes, `10Gi`..`500Gi`; default `50Gi`.
    #[serde(default)]
    pub size: Option<String>,
    /// The claim's storage class; the cluster's default when absent.
    #[serde(default)]
    pub storage_class: Option<String>,
}

/// One component of an own build: a repository of the project, its images
/// and its chart.
#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct OwnComponentDto {
    /// `full_path` of one of the project's repositories; absent, the home
    /// repository (the one the product's description travels with).
    #[serde(default)]
    pub source: Option<String>,
    /// One image per Dockerfile, paths from this repository's root.
    #[serde(default, deserialize_with = "null_as_default")]
    pub images: Vec<OwnImageDto>,
    /// The chart's folder in this repository; absent, Studio's default
    /// chart runs the component's one image, as `web` says.
    #[serde(default)]
    pub chart: Option<String>,
    #[serde(default)]
    pub web: Option<WebAppDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct OwnImageDto {
    /// The application: by default a deploy sets `<app>.image.repository`
    /// and `.tag`, `<app>.existingSecret` and `.secretKeys`.
    pub app: String,
    /// The image's name under the environment's registry.
    pub name: String,
    /// From the repository's root.
    pub dockerfile: String,
    /// From the repository's root; `.` by default.
    #[serde(default)]
    pub context: Option<String>,
    /// The values path the chart reads the image's repository at
    /// (`backend.image.repository`); default `<app>.image.repository`.
    #[serde(default)]
    pub repository_path: Option<String>,
    /// The values path of its tag; default `<app>.image.tag`.
    #[serde(default)]
    pub tag_path: Option<String>,
    /// For a chart that reads the image as one string: its values path, in
    /// place of `repository_path` and `tag_path`.
    #[serde(default)]
    pub image_path: Option<String>,
    /// The values path of the configuration secret's name; default
    /// `<app>.existingSecret`.
    #[serde(default)]
    pub secret_name_path: Option<String>,
    /// The values path of the configuration secret's keys; default
    /// `<app>.secretKeys`.
    #[serde(default)]
    pub secret_keys_path: Option<String>,
    /// The Dockerfile's `ARG`s (`GEAR: simple-user-settings`), passed as
    /// `--opt build-arg:K=V`: names `[A-Z0-9_]`, values on one line.
    #[serde(default, deserialize_with = "null_as_default")]
    pub build_args: std::collections::BTreeMap<String, String>,
    /// The stage of a multi-stage Dockerfile to build (`--opt target=`);
    /// the last stage when absent.
    #[serde(default)]
    pub target: Option<String>,
    /// Secrets the Dockerfile reads while it builds (`RUN
    /// --mount=type=secret,id=npmrc`): id -> the key of a configuration
    /// secret of the project in the environment built in (`npmrc: NPMRC`).
    /// Only the key is named here; the value stays in credstore and reaches
    /// BuildKit alone, as `--secret id=<id>,src=<file>`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub build_secrets: std::collections::BTreeMap<String, String>,
}

/// The project's Build tab (`GET /build-setup`, ADR-0089): what is built
/// from which repository and where it goes, derived from the repositories,
/// and the build configuration its members chose.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildSetupDto {
    /// Every deployable part found, the configuration laid on it.
    pub parts: Vec<BuildPartDto>,
    /// What the members chose: where builds run and publish, per-part changes.
    pub configuration: BuildConfigurationDto,
    /// Parts the configuration names that the repositories no longer have.
    pub stale_parts: Vec<String>,
    /// Questions a part needs answered before it builds.
    pub open_questions: Vec<OpenQuestionDto>,
    /// The own build the included parts add up to; absent when none is.
    pub build: Option<ProjectBuildDto>,
    /// How a published image is named: `{registry}/{project}/{image}:sha-{commit12}`.
    pub image_reference: String,
    /// The `build_on` kind the configuration starts from while `build_on` is
    /// not chosen: the organization's CI's (ADR-0090 §4) -- `environment`
    /// (Studio's own CI) or `ci` (the repository's CI, under Gitea Actions).
    pub build_on_default: String,
    /// What could not be read, in words.
    pub notes: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildPartDto {
    /// Stable across readings of the same files: `<repository>:<path>`.
    pub id: String,
    /// `owner/name`.
    pub repository: String,
    /// The component's `source`; absent for the project's home repository.
    pub source: Option<String>,
    /// Its folder in the repository (`.` for the root).
    pub dir: String,
    /// `dockerfile`, `static-web`, `dotnet-service`, `node-service`,
    /// `go-service`, `rust-service`, `python-service`.
    pub recipe: String,
    /// Studio can build it as planned.
    pub supported: bool,
    /// Why it cannot, when it cannot.
    pub reason: Option<String>,
    /// `high`, `medium` or `low`.
    pub confidence: String,
    /// Built, unless the configuration leaves it out.
    pub included: bool,
    /// What the plan rests on: file and what it says.
    pub evidence: Vec<BuildEvidenceDto>,
    pub questions: Vec<BuildQuestionDto>,
    pub notes: Vec<String>,
    /// The workspace filter that builds it, in a workspace.
    pub filter: Option<String>,
    /// What builds it: tool and version.
    pub toolchain: Vec<BuildToolDto>,
    /// How it is built, in plain words.
    pub steps: Vec<String>,
    /// What it makes.
    pub output: BuildOutputDto,
    /// What deploys or runs it: the chart, a compose file, a CI pipeline.
    pub consumers: Vec<BuildEvidenceDto>,
    /// The Dockerfile from the repository's root; for a generated one, where
    /// a pull request would put it.
    pub dockerfile: Option<String>,
    /// The build context from the repository's root.
    pub context: Option<String>,
    /// The Dockerfile target.
    pub target: Option<String>,
    /// The Dockerfile Studio generated, as the configuration leaves it.
    pub generated: Option<GeneratedDockerfileDto>,
    /// Build args, from the configuration.
    pub build_args: std::collections::BTreeMap<String, String>,
    /// The repository's chart that deploys it; else Studio's chart with `web`.
    pub chart: Option<String>,
    pub web: Option<WebAppDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildEvidenceDto {
    pub path: String,
    pub says: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildToolDto {
    pub tool: String,
    pub version: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildOutputDto {
    /// `container-image`, `static-bundle-image` or `none`.
    pub kind: String,
    /// The image's name under the project's path.
    pub image: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildQuestionDto {
    /// A build arg's name, or `health_path`.
    pub key: String,
    /// `build_arg` or `health_path`.
    pub kind: String,
    pub prompt: String,
    pub default: Option<String>,
    pub required: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OpenQuestionDto {
    pub part: String,
    pub key: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct GeneratedDockerfileDto {
    /// The recipe it was generated by.
    pub recipe: String,
    pub dockerfile: String,
    pub dockerignore: Option<String>,
    /// The person changed it.
    pub edited: bool,
    /// The text Studio generated, when `dockerfile` is the person's edit:
    /// what resetting the edit goes back to.
    pub studio_dockerfile: Option<String>,
}

/// The chosen half of a project's build (ADR-0089).
#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct BuildConfigurationDto {
    /// Where builds run; not chosen yet when absent.
    #[serde(default)]
    pub build_on: Option<BuildPlaceDto>,
    /// Where images are published; not chosen yet when absent.
    #[serde(default)]
    pub publish_to: Option<BuildPlaceDto>,
    /// Per part, what the person changed.
    #[serde(default, deserialize_with = "null_as_default")]
    pub parts: Vec<PartOverrideDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct BuildPlaceDto {
    /// `environment` (its cluster, or its registry) or `ci` (build on the
    /// repository's CI).
    pub kind: String,
    #[serde(default)]
    pub environment_id: Option<Uuid>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request, response)]
pub struct PartOverrideDto {
    /// The part's id in the plan.
    pub id: String,
    /// Leave it out of the build.
    #[serde(default)]
    pub exclude: Option<bool>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub build_args: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub health_path: Option<String>,
    /// The generated Dockerfile as edited.
    #[serde(default)]
    pub dockerfile: Option<String>,
}

fn place_dto(p: super::model::BuildPlace) -> BuildPlaceDto {
    BuildPlaceDto {
        kind: p.kind,
        environment_id: p.environment_id,
    }
}

fn configuration_dto(c: super::model::BuildConfiguration) -> BuildConfigurationDto {
    BuildConfigurationDto {
        build_on: c.build_on.map(place_dto),
        publish_to: c.publish_to.map(place_dto),
        parts: c
            .parts
            .into_iter()
            .map(|(id, o)| PartOverrideDto {
                id,
                exclude: o.exclude.then_some(true),
                build_args: o.build_args,
                health_path: o.health_path,
                dockerfile: o.dockerfile,
            })
            .collect(),
    }
}

fn build_configuration(
    c: BuildConfigurationDto,
) -> Result<super::model::BuildConfiguration, CanonicalError> {
    let place = |p: BuildPlaceDto| super::model::BuildPlace {
        kind: p.kind,
        environment_id: p.environment_id,
    };
    let mut parts = std::collections::BTreeMap::new();
    for o in c.parts {
        let id = o.id.trim().to_owned();
        let over = super::model::PartOverride {
            exclude: o.exclude.unwrap_or(false),
            build_args: o.build_args,
            health_path: o.health_path,
            dockerfile: o.dockerfile,
        };
        if parts.insert(id.clone(), over).is_some() {
            return Err(StudioEnvironmentsError::invalid_argument()
                .with_constraint(format!("part {id} is named twice"))
                .create());
        }
    }
    Ok(super::model::BuildConfiguration {
        build_on: c.build_on.map(place),
        publish_to: c.publish_to.map(place),
        parts,
    })
}

fn evidence_dto(e: super::build_recipe::Evidence) -> BuildEvidenceDto {
    BuildEvidenceDto {
        path: e.path,
        says: e.says,
    }
}

fn build_setup_dto(s: super::service::BuildSetup) -> BuildSetupDto {
    let parts = s
        .parts
        .into_iter()
        .map(|p| {
            let image = p.image;
            let studio_dockerfile = p.studio_dockerfile;
            BuildPartDto {
                id: p.id,
                repository: p.repository,
                source: p.source,
                dir: p.dir,
                recipe: p.recipe.as_str().to_owned(),
                supported: p.supported,
                reason: p.reason,
                confidence: p.confidence.as_str().to_owned(),
                included: p.included,
                evidence: p.evidence.into_iter().map(evidence_dto).collect(),
                questions: p
                    .questions
                    .into_iter()
                    .map(|q| BuildQuestionDto {
                        key: q.key,
                        kind: q.kind.as_str().to_owned(),
                        prompt: q.prompt,
                        default: q.default,
                        required: q.required,
                    })
                    .collect(),
                notes: p.notes,
                filter: p.filter,
                toolchain: p
                    .toolchain
                    .into_iter()
                    .map(|(tool, version)| BuildToolDto { tool, version })
                    .collect(),
                steps: p.steps,
                output: BuildOutputDto {
                    kind: p.output.kind.to_owned(),
                    image: p.output.image,
                },
                consumers: p.consumers.into_iter().map(evidence_dto).collect(),
                dockerfile: image.as_ref().map(|i| i.dockerfile.clone()),
                context: image.as_ref().map(|i| i.context.clone()),
                target: image.as_ref().and_then(|i| i.target.clone()),
                generated: image.as_ref().and_then(|i| i.generated.clone()).map(|g| {
                    GeneratedDockerfileDto {
                        recipe: g.recipe,
                        dockerfile: g.dockerfile,
                        dockerignore: g.dockerignore,
                        edited: g.edited,
                        studio_dockerfile: studio_dockerfile.clone(),
                    }
                }),
                build_args: image.map(|i| i.build_args).unwrap_or_default(),
                chart: p.chart,
                web: p.web.map(web_dto),
            }
        })
        .collect();
    BuildSetupDto {
        parts,
        configuration: configuration_dto(s.configuration),
        stale_parts: s.stale,
        open_questions: s
            .open_questions
            .into_iter()
            .map(|(part, key)| OpenQuestionDto { part, key })
            .collect(),
        build: s.build.map(|b| build_dto(Some(b))),
        image_reference: super::build_recipe::IMAGE_REFERENCE.to_owned(),
        notes: s.notes,
        build_on_default: s.build_on_default,
    }
}

/// An own build proposed from the project's repository (`GET
/// /project-build/detected`): nothing is saved.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DetectedBuildDto {
    /// The build proposed, `kind: own`, ready to save once `required_args`
    /// have values; absent when the repository has no Dockerfile.
    pub build: Option<ProjectBuildDto>,
    /// The build args the proposed Dockerfile needs a value for.
    pub required_args: Vec<RequiredArgDto>,
    /// Every Dockerfile found, the proposed one first.
    pub dockerfiles: Vec<DetectedDockerfileDto>,
    /// What could not be read or assumed, in words.
    pub notes: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RequiredArgDto {
    /// The `ARG`'s name (`SITE_ORIGIN`).
    pub name: String,
    /// What the Dockerfile says of it: its error when missing, else a comment.
    pub comment: Option<String>,
    /// The Dockerfile refuses to build without it.
    pub enforced: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DetectedDockerfileDto {
    /// From the repository's root.
    pub path: String,
    /// Its named stages: what `target` can take.
    pub stages: Vec<String>,
    /// The port its last stage exposes.
    pub port: Option<u32>,
    /// Its `USER`, as written.
    pub user: Option<String>,
    /// That user's numeric uid, when the file says it.
    pub run_as_user: Option<u32>,
    /// The path its `HEALTHCHECK` asks for.
    pub health_path: Option<String>,
    /// The build args it needs a value for.
    pub required_args: Vec<RequiredArgDto>,
}

fn required_arg_dto(a: super::build_detect::RequiredArg) -> RequiredArgDto {
    RequiredArgDto {
        name: a.name,
        comment: a.comment,
        enforced: a.enforced,
    }
}

fn detected_dto(d: super::build_detect::Detected) -> DetectedBuildDto {
    DetectedBuildDto {
        build: d.build.map(|b| build_dto(Some(b))),
        required_args: d.required_args.into_iter().map(required_arg_dto).collect(),
        dockerfiles: d
            .dockerfiles
            .into_iter()
            .map(|f| DetectedDockerfileDto {
                path: f.path,
                stages: f.parsed.stages,
                port: f.parsed.port,
                user: f.parsed.user,
                run_as_user: f.parsed.run_as_user,
                health_path: f.parsed.health_path,
                required_args: f
                    .parsed
                    .required_args
                    .into_iter()
                    .map(required_arg_dto)
                    .collect(),
            })
            .collect(),
        notes: d.notes,
    }
}

fn build_dto(b: Option<super::model::OwnBuild>) -> ProjectBuildDto {
    match b {
        None => ProjectBuildDto {
            kind: "gears".into(),
            images: Vec::new(),
            chart: None,
            web: None,
            components: Vec::new(),
            cache: None,
        },
        Some(b) => {
            let first = b.components.first().cloned();
            let components: Vec<OwnComponentDto> = b
                .components
                .into_iter()
                .map(|c| OwnComponentDto {
                    source: c.source,
                    images: c.images.into_iter().map(image_dto).collect(),
                    chart: c.chart,
                    web: c.web.map(web_dto),
                })
                .collect();
            ProjectBuildDto {
                kind: "own".into(),
                images: first
                    .as_ref()
                    .map(|c| c.images.iter().cloned().map(image_dto).collect())
                    .unwrap_or_default(),
                chart: first.as_ref().and_then(|c| c.chart.clone()),
                web: first.and_then(|c| c.web).map(web_dto),
                cache: b.cache.map(|c| BuildCacheDto {
                    size: Some(c.size),
                    storage_class: c.storage_class,
                }),
                components,
            }
        }
    }
}

fn image_dto(i: super::model::OwnImage) -> OwnImageDto {
    OwnImageDto {
        app: i.app,
        name: i.name,
        dockerfile: i.dockerfile,
        context: Some(i.context),
        repository_path: i.values.repository,
        tag_path: i.values.tag,
        image_path: i.values.image,
        secret_name_path: i.values.secret_name,
        secret_keys_path: i.values.secret_keys,
        build_args: i.build_args,
        target: i.target,
        build_secrets: i.build_secrets,
    }
}

fn own_image(i: OwnImageDto) -> super::model::OwnImage {
    super::model::OwnImage {
        app: i.app,
        name: i.name,
        dockerfile: i.dockerfile,
        context: i.context.unwrap_or_else(|| ".".into()),
        values: super::model::ValuesPaths {
            repository: i.repository_path,
            tag: i.tag_path,
            image: i.image_path,
            secret_name: i.secret_name_path,
            secret_keys: i.secret_keys_path,
        },
        build_args: i.build_args,
        target: i.target,
        build_secrets: i.build_secrets,
        // A generated Dockerfile is kept through the Build tab's
        // configuration (ADR-0089), not through this route.
        generated: None,
    }
}

fn own_build(r: ProjectBuildDto) -> Result<Option<super::model::OwnBuild>, CanonicalError> {
    match r.kind.trim() {
        "gears" => Ok(None),
        "own" => {
            let components = if r.components.is_empty() {
                vec![super::model::OwnComponent {
                    source: None,
                    images: r.images.into_iter().map(own_image).collect(),
                    chart: r.chart,
                    web: r.web.map(web_app),
                }]
            } else {
                r.components
                    .into_iter()
                    .map(|c| super::model::OwnComponent {
                        source: c.source,
                        images: c.images.into_iter().map(own_image).collect(),
                        chart: c.chart,
                        web: c.web.map(web_app),
                    })
                    .collect()
            };
            Ok(Some(super::model::OwnBuild {
                components,
                cache: r.cache.map(|c| super::model::BuildCache {
                    size: c
                        .size
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "50Gi".into()),
                    storage_class: c.storage_class,
                }),
            }))
        }
        other => Err(StudioEnvironmentsError::invalid_argument()
            .with_constraint(format!("kind is gears or own, not '{other}'"))
            .create()),
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct OpenClustersRequest {
    /// `kubernetes` connections the organization holds and shares.
    #[schema(value_type = Vec<String>)]
    pub connection_ids: Vec<Uuid>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct OpenClustersDto {
    /// `kubernetes` connection ids.
    #[schema(value_type = Vec<String>)]
    pub connection_ids: Vec<Uuid>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct EnvironmentRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// `kubernetes` (default) | `research`.
    #[serde(default)]
    pub kind: Option<String>,
    #[schema(value_type = String)]
    pub connection_id: Uuid,
    /// For `research`: the Research project products run in.
    #[serde(default)]
    pub research_project: Option<String>,
    /// For `research`: the hardware configuration; default Research's.
    #[serde(default)]
    pub research_hardware: Option<String>,
    #[serde(default)]
    pub registry: String,
    /// A `registry` connection the organization holds, on the prefix's host.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub registry_connection_id: Option<Uuid>,
    /// Default `{project}-{environment}`.
    #[serde(default)]
    pub namespace_pattern: Option<String>,
    /// `none` (default) | `shared` | `namespace`: a Postgres of the
    /// product's own in the project's namespace (ADR-0048 §7); `off`: no
    /// database at all.
    #[serde(default)]
    pub database: Option<String>,
    /// The image of a `namespace` database; default `pgvector/pgvector:pg18`.
    #[serde(default)]
    pub database_image: Option<String>,
    #[serde(default)]
    pub protected: bool,
    /// `dev` or `prod` (ADR-0060 §5); absent: `prod` when protected, else
    /// `dev`.
    #[serde(default)]
    pub strictness: Option<String>,
    /// Another environment of the organization a release must have
    /// succeeded in first.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub promote_from: Option<Uuid>,
    /// Absent: every project of the organization.
    #[schema(value_type = Option<Vec<String>>)]
    #[serde(default)]
    pub projects: Option<Vec<Uuid>>,
    /// Let projects preview builds here (ADR-0055); absent: no previews. Not
    /// on a protected or a Research environment.
    #[serde(default)]
    pub previews: Option<PreviewSettingsDto>,
    /// The image a build's `prepare` and `publish` run in, by digest: an
    /// organization's mirror of the platform's builder (ADR-0062 §1).
    /// Absent: the platform's.
    #[serde(default)]
    pub builder_image: Option<String>,
    /// The `registry` connection that builder image is pulled with, when it
    /// is on another registry than the environment's.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub builder_registry_connection_id: Option<Uuid>,
    /// A read-only `registry` connection the cluster pulls with (ADR-0062
    /// §2). Absent: the registry connection, which can write.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub registry_pull_connection_id: Option<Uuid>,
    /// The pattern of the namespace builds run in; default `{project}-build`.
    #[serde(default)]
    pub build_namespace: Option<String>,
    /// The namespaces the cluster gives Studio when it may not make its own
    /// (namespace-limited); an administrator assigns them to projects.
    #[serde(default)]
    pub namespaces: Option<Vec<String>>,
    /// Let a server build push with a registry token whose scopes reach past
    /// pushing and pulling; default no (`REGISTRY_TOKEN_TOO_BROAD`).
    #[serde(default)]
    pub allow_broad_registry_token: bool,
    /// Where a product's infra services run (ADR-0064 §3): with the product
    /// (default; always in a dev environment), or the organization's shared
    /// place.
    #[serde(default)]
    pub infra: Option<infra_routes::InfraPlacementDto>,
}

fn env_input(r: EnvironmentRequest) -> Result<EnvironmentInput, CanonicalError> {
    let database = match r.database.as_deref().map(str::trim) {
        None | Some("" | "none") => DatabaseMode::None,
        Some("shared") => DatabaseMode::Shared,
        Some("namespace") => DatabaseMode::Namespace,
        Some("off") => DatabaseMode::Off,
        Some(other) => {
            return Err(StudioEnvironmentsError::invalid_argument()
                .with_constraint(format!(
                    "database is none, shared, namespace or off, not '{other}'"
                ))
                .create());
        }
    };
    let kind = match r.kind.as_deref().map(str::trim) {
        None | Some("" | "kubernetes") => EnvironmentKind::Kubernetes,
        Some("research") => EnvironmentKind::Research,
        Some(other) => {
            return Err(StudioEnvironmentsError::invalid_argument()
                .with_constraint(format!("kind is kubernetes or research, not '{other}'"))
                .create());
        }
    };
    let strictness = match r.strictness.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => Some(super::model::Strictness::parse(raw).ok_or_else(|| {
            StudioEnvironmentsError::invalid_argument()
                .with_constraint(format!("strictness is dev or prod, not '{raw}'"))
                .create()
        })?),
    };
    let research = r.research_project.map(|project| ResearchTarget {
        project,
        hardware: r.research_hardware,
    });
    Ok(EnvironmentInput {
        name: r.name,
        description: r.description,
        kind,
        connection_id: r.connection_id,
        research,
        registry: r.registry,
        registry_connection_id: r.registry_connection_id,
        namespace_pattern: r.namespace_pattern,
        database,
        database_image: r.database_image,
        protected: r.protected,
        promote_from: r.promote_from,
        projects: r.projects,
        previews: r.previews.map(preview_settings),
        strictness,
        boundaries: super::model::Boundaries {
            builder_image: r.builder_image,
            builder_registry_connection_id: r.builder_registry_connection_id,
            registry_pull_connection_id: r.registry_pull_connection_id,
            build_namespace: r.build_namespace,
            namespaces: r.namespaces,
            allow_broad_registry_token: r.allow_broad_registry_token,
            infra: infra_routes::placement_of(r.infra)?,
        },
    })
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct EnvironmentTestDto {
    /// What answered, e.g. "https://k8s.acme:6443 answers: Kubernetes v1.32.1".
    pub message: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BindingDto {
    pub profile: String,
    #[schema(value_type = String)]
    pub environment_id: Uuid,
    /// Chart values the release gets in that environment (ADR-0048 §7).
    #[schema(value_type = Option<Object>)]
    pub values: Option<serde_json::Value>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ConfigSecretDto {
    #[schema(value_type = String)]
    pub environment_id: Uuid,
    /// The variable it is read as; the value never comes back.
    pub key: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ConfigSecretRequest {
    /// Kept in credstore; never returned.
    pub value: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct StudioBuildRequest {
    /// The environment whose cluster builds it and whose registry gets it.
    #[schema(value_type = String)]
    pub environment_id: Uuid,
    /// The `kubernetes` profile it builds; absent or blank, the profile the
    /// project binds to the environment, else `prod`.
    #[serde(default)]
    pub profile: Option<String>,
    /// The product's description in the repository; default where the
    /// project's product record says it is (`products/<id>/product.gdl`).
    #[serde(default)]
    pub product_file: Option<String>,
    /// A branch, tag or commit; the repository's branch when absent.
    #[serde(default, rename = "ref")]
    pub git_ref: Option<String>,
    /// A ref per repository of the project, by `full_path`, for a build of
    /// its own Dockerfiles from several repositories (ADR-0054 §7): each
    /// repository is built at its ref here, else its configured branch.
    /// `ref` is the home repository's and wins over its entry here.
    #[serde(default)]
    pub refs: std::collections::BTreeMap<String, String>,
    /// "Build and run in Research": the build deploys itself to the
    /// environment once Research has built every image -- its run starts
    /// the deploy, whoever still watches, and the build's record names the
    /// deployment (`deployment_id`) or why there is none
    /// (`deploy_failure`). What the deploy would refuse, such as a
    /// configuration secret nobody set, refuses the build now. Only for a
    /// Constructor Research environment.
    #[serde(default)]
    pub then_deploy: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct StudioBuildDto {
    /// The build's id, as the project's Builds list names it.
    pub build_id: String,
    #[schema(value_type = String)]
    pub run_id: Uuid,
    /// Where it runs.
    pub namespace: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildRefBranchDto {
    /// `main`, `feature/x`.
    pub name: String,
    /// The full SHA of its tip.
    pub commit: String,
    /// When its tip was committed, RFC 3339.
    pub committed_at: Option<String>,
    /// Its tip's subject line.
    pub subject: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildRefsDto {
    /// `owner/name`.
    pub repository: String,
    /// The branch a build takes when none is asked for.
    pub base_branch: String,
    /// The ref proposed: the branch last pushed (or the one the IDE works
    /// on) when that is not the base, else the base.
    pub suggested: String,
    /// The server's checkout was synced; without one, no branches.
    pub synced: bool,
    /// The repository's branches as the checkout last fetched them, newest
    /// tip first, at most 100.
    pub items: Vec<BuildRefBranchDto>,
    /// How many branches the checkout holds; more than `items` when it
    /// holds over 100.
    pub total: u32,
    /// The project's other repositories, each with its own refs (same
    /// fields, no `sources` of its own): what a build of several
    /// repositories takes from each, asked for in `POST /builds` `refs`.
    /// An object of its own, so this list's collection stays `items` (B1).
    pub sources: SourceRefsListDto,
    /// Asked with `?fetch=true` and the branches could not be fetched from
    /// the provider: why. `items` is then the list as the server last had it.
    pub fetch_warning: Option<String>,
}

/// The project's other repositories and their refs.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SourceRefsListDto {
    pub items: Vec<SourceRefsDto>,
    pub total: u32,
}

/// The refs of one more repository of the project.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct SourceRefsDto {
    /// `full_path`.
    pub repository: String,
    /// The branch its config names, which a build takes when none is asked.
    pub base_branch: String,
    pub suggested: String,
    pub synced: bool,
    pub items: Vec<BuildRefBranchDto>,
    pub total: u32,
    /// As on the project's repository.
    pub fetch_warning: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildStepLogDto {
    /// `prepare`, `build` or `publish`.
    pub step: String,
    /// `waiting`, `running`, `passed` or `failed`.
    pub state: String,
    /// The end of what the step wrote; empty while it has not started.
    pub log: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildLogDto {
    pub build_id: String,
    /// The environment the build runs in.
    pub environment: String,
    pub namespace: String,
    /// In the order they run.
    pub steps: Vec<BuildStepLogDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct BuildWorkflowRequest {
    /// The environment whose registry the workflow publishes to.
    #[schema(value_type = String)]
    pub environment_id: Uuid,
    /// The `kubernetes` profile it builds; absent or blank, the profile the
    /// project binds to the environment, else `prod`.
    #[serde(default)]
    pub profile: Option<String>,
    /// The product's description in the repository; default where the
    /// project's product record says it is (`products/<id>/product.gdl`).
    #[serde(default)]
    pub product_file: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BuildWorkflowDto {
    /// `.github/workflows/studio-build-<product>.yml`.
    pub path: String,
    pub branch: String,
    pub pr_url: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct PushTokenRequest {
    /// Repositories under the environment's registry prefix: `gbx-api`,
    /// `charts/shop`.
    pub repositories: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PushTokenDto {
    /// The registry host the token is for: `ghcr.io`.
    pub registry: String,
    /// Where under it the images go: `ghcr.io/acme`.
    pub prefix: String,
    /// A bearer token that may pull and push the named repositories only.
    pub token: String,
    /// Seconds, when the registry says.
    pub expires_in: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct ConfigSecretQuery {
    pub project_id: Uuid,
    pub environment_id: Uuid,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct BindingListDto {
    pub items: Vec<BindingDto>,
    pub total: u32,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct BindingItem {
    pub profile: String,
    #[schema(value_type = String)]
    pub environment_id: Uuid,
    /// Chart values for the release there, under what a deploy sets.
    #[schema(value_type = Option<Object>)]
    #[serde(default)]
    pub values: Option<serde_json::Value>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct BindingsRequest {
    pub items: Vec<BindingItem>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct TargetDto {
    pub environment: EnvironmentDto,
    /// The namespace this project's release gets in this environment.
    pub namespace: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectTargetsDto {
    #[schema(value_type = String)]
    pub organization_id: Uuid,
    pub project_name: String,
    /// The environments this project may deploy to.
    pub environments: Vec<TargetDto>,
    /// The product profile each of them runs: an environment at most once.
    pub bindings: Vec<BindingDto>,
    /// The secret keys of its configuration, per environment.
    pub secrets: Vec<ConfigSecretDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ImageDto {
    pub app: String,
    pub image: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct EnvironmentDeploymentDto {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = String)]
    pub project_id: Uuid,
    pub project_name: String,
    #[schema(value_type = String)]
    pub environment_id: Uuid,
    pub environment_name: String,
    pub profile: String,
    pub product: String,
    /// `install` | `uninstall`.
    pub action: String,
    /// The earlier deployment this one installs again (a rollback or a
    /// promotion).
    #[schema(value_type = Option<String>)]
    pub redeploy_of: Option<Uuid>,
    pub commit: Option<String>,
    pub lock_hash: Option<String>,
    /// The build it came from (ADR-0045 §4), when the IDE deployed one.
    pub build: Option<String>,
    pub images: Vec<ImageDto>,
    pub namespace: String,
    /// The uploaded chart's sha256; empty for a published one.
    pub chart_sha256: String,
    /// The published chart it installs, `oci://…` (ADR-0048 §3).
    pub chart_ref: Option<String>,
    pub chart_version: Option<String>,
    /// `awaiting_approval` | `declined` | `queued` | `running` | `succeeded` |
    /// `failed` | `cancelled`.
    pub state: String,
    #[schema(value_type = Option<String>)]
    pub run_id: Option<Uuid>,
    pub requested_by: String,
    pub requested_by_name: String,
    pub requested_at: String,
    pub decided_by: Option<String>,
    pub decided_by_name: Option<String>,
    pub decided_at: Option<String>,
    pub reason: Option<String>,
    pub outcome: Option<String>,
    /// A preview (ADR-0055); absent for a deploy of what runs there.
    pub preview: Option<PreviewDto>,
    /// What the deploy said when it was asked and goes on with, `CODE:
    /// message` each (`CONFIG_SECRET_SHADOWED_BY_DESCRIPTION`,
    /// `INFRA_ISSUER_UNREACHABLE_IN_CLUSTER`).
    pub warnings: Vec<String>,
    /// Whether it runs in Constructor Research (ADR-0049).
    pub research: bool,
    /// Where the application answers: a Research application's public
    /// address, a preview's host.
    pub public_url: Option<String>,
    /// Why it failed and what fixes it; only for a failed deploy (#1054).
    pub cause: Option<FailureCauseDto>,
    /// A deploy of a build of several components (ADR-0054 §7): each further
    /// release it installs beside `product`, in order. Empty for one.
    pub components: Vec<DeployedReleaseDto>,
}

/// One further release of a deploy of a build of several components.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DeployedReleaseDto {
    /// The release, which is its chart's name.
    pub release: String,
    pub chart_ref: Option<String>,
    pub chart_version: Option<String>,
    pub images: Vec<ImageDto>,
    /// The repository it was built from, `full_path`.
    pub source: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PreviewDto {
    pub name: String,
    /// RFC 3339: when the sweep removes it.
    pub expires_at: String,
    /// The host it answers on; absent for none.
    pub host: Option<String>,
    /// When it was removed; absent while it is there.
    pub removed_at: Option<String>,
    /// Why the last attempt to remove it failed; the next sweep tries again.
    pub removal_error: Option<String>,
}

fn deployment_dto(d: Deployment) -> EnvironmentDeploymentDto {
    let research = d.research.is_some();
    let public_url = d
        .preview
        .as_ref()
        .and_then(|p| p.host.as_ref().map(|h| format!("https://{h}")))
        .or_else(|| {
            research
                .then(|| d.outcome.as_deref().and_then(super::failure::public_url))
                .flatten()
        })
        // A cluster deploy: the address its Ingress names (deploy::app_url).
        .or_else(|| {
            (d.state == super::model::DeploymentState::Succeeded)
                .then(|| {
                    d.outcome
                        .as_deref()
                        .and_then(super::deploy::app_url::in_outcome)
                })
                .flatten()
        });
    let cause = (d.state == super::model::DeploymentState::Failed).then(|| {
        path_routes::cause_dto(super::failure::explain(
            super::failure::Of::Deploy,
            d.outcome
                .as_deref()
                .or(d.reason.as_deref())
                .unwrap_or_default(),
            None,
            research,
        ))
    });
    let components = d
        .components
        .iter()
        .map(|c| DeployedReleaseDto {
            release: c.release.clone(),
            chart_ref: c.chart_ref.as_ref().map(|r| r.reference.clone()),
            chart_version: c.chart_ref.as_ref().map(|r| r.version.clone()),
            images: c
                .images
                .iter()
                .map(|i| ImageDto {
                    app: i.app.clone(),
                    image: i.image.clone(),
                })
                .collect(),
            source: c.source.clone(),
        })
        .collect();
    EnvironmentDeploymentDto {
        research,
        public_url,
        cause,
        components,
        id: d.id,
        project_id: d.project_id,
        project_name: d.project_name,
        environment_id: d.environment_id,
        environment_name: d.environment_name,
        profile: d.profile,
        product: d.product,
        action: d.action.as_str().to_owned(),
        redeploy_of: d.redeploy_of,
        commit: d.commit,
        lock_hash: d.lock_hash,
        build: d.build,
        images: d
            .images
            .into_iter()
            .map(|i| ImageDto {
                app: i.app,
                image: i.image,
            })
            .collect(),
        namespace: d.namespace,
        chart_sha256: d.chart_sha256,
        chart_ref: d.chart_ref.as_ref().map(|r| r.reference.clone()),
        chart_version: d.chart_ref.map(|r| r.version),
        state: d.state.as_str().to_owned(),
        run_id: d.run_id,
        requested_by: d.requested_by,
        requested_by_name: d.requested_by_name,
        requested_at: d.requested_at,
        decided_by: d.decided_by,
        decided_by_name: d.decided_by_name,
        decided_at: d.decided_at,
        reason: d.reason,
        outcome: d.outcome,
        preview: d.preview.map(|p| PreviewDto {
            name: p.name,
            expires_at: p.expires_at,
            host: p.host,
            removed_at: p.removed_at,
            removal_error: p.removal_error,
        }),
        warnings: d.warnings,
    }
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DeploymentListDto {
    pub items: Vec<EnvironmentDeploymentDto>,
    pub total: u32,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct DeployImageItem {
    pub app: String,
    /// `repository:tag` as Generate built it, without a registry.
    pub image: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct CreateDeploymentRequest {
    #[schema(value_type = String)]
    pub environment_id: Uuid,
    /// The `kubernetes` profile the chart was generated for; with `build`,
    /// the build's when absent.
    #[serde(default)]
    pub profile: String,
    /// The product id: the Helm release; with `build`, the build's when
    /// absent.
    #[serde(default)]
    pub product: String,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub lock_hash: Option<String>,
    /// The build it came from: the IDE's build id (ADR-0045 §4).
    #[serde(default)]
    pub build: Option<String>,
    #[serde(default)]
    pub images: Vec<DeployImageItem>,
    /// The generated chart, packaged (`.tgz`), base64; at most 512 KiB. Or
    /// name a published one with `chart_ref`, never both.
    #[serde(default)]
    pub chart: Option<String>,
    /// A chart published to the environment's registry:
    /// `oci://<registry prefix>/…` (ADR-0048 §3). Needs `chart_version`, and
    /// an environment with a registry connection.
    #[serde(default)]
    pub chart_ref: Option<String>,
    #[serde(default)]
    pub chart_version: Option<String>,
    /// `install` (default) or `uninstall`: take the release (`product`) out
    /// of the environment. An uninstall takes no chart and no images.
    #[serde(default)]
    pub action: Option<String>,
    /// Install again what this earlier deployment of the project installed,
    /// in place of the chart, images and build: a rollback, or the same
    /// release promoted to the next environment.
    #[schema(value_type = Option<String>)]
    #[serde(default)]
    pub redeploy_of: Option<Uuid>,
    /// Install it as a preview (ADR-0055): into a namespace of its own, with
    /// an address of its own, removed when it expires.
    #[serde(default)]
    pub preview: Option<PreviewRequest>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct PreviewRequest {
    /// Lowercase letters, digits and `-`, at most 20 (`pr-42`); default made
    /// of the deployment's id.
    #[serde(default)]
    pub name: Option<String>,
    /// How long it lives; default, and at most, the environment's.
    #[serde(default)]
    pub ttl_hours: Option<u32>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PreviewRemovalDto {
    /// The run that removes it.
    #[schema(value_type = String)]
    pub run_id: Uuid,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct DeploymentDecisionRequest {
    /// `approve` | `decline`.
    pub action: String,
    /// Required to decline.
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct WorkloadDto {
    pub name: String,
    pub ready: i32,
    pub desired: i32,
    pub images: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DeploymentStatusDto {
    pub deployment: EnvironmentDeploymentDto,
    pub workloads: Vec<WorkloadDto>,
    /// Hosts the release's ingresses answer on.
    pub hosts: Vec<String>,
    /// The containers that cannot start, and why: one line each.
    pub problems: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ContainerLogDto {
    pub pod: String,
    pub container: String,
    /// The run before the last restart.
    pub previous: bool,
    pub text: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DeploymentLogsDto {
    pub containers: Vec<ContainerLogDto>,
}

#[derive(Debug, Deserialize)]
pub struct LogsQuery {
    #[serde(default)]
    lines: Option<i64>,
    /// The project the deployment is of: its organization is the one read.
    #[serde(default)]
    project_id: Option<Uuid>,
}

fn status_dto(d: Deployment, r: Rollout) -> DeploymentStatusDto {
    DeploymentStatusDto {
        deployment: deployment_dto(d),
        workloads: r
            .workloads
            .into_iter()
            .map(|w| WorkloadDto {
                name: w.name,
                ready: w.ready,
                desired: w.desired,
                images: w.images,
            })
            .collect(),
        hosts: r.hosts,
        problems: r.problems,
    }
}

#[derive(Debug, Deserialize)]
pub struct ProjectQuery {
    project_id: Uuid,
}

#[derive(Debug, Deserialize)]
pub struct DeploymentFilter {
    #[serde(default)]
    project_id: Option<Uuid>,
    #[serde(default)]
    environment_id: Option<Uuid>,
}

fn total(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/* ── Handlers ── */

async fn list_environments(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
) -> ApiResult<JsonBody<EnvironmentListDto>> {
    let org = ctx.subject_tenant_id();
    let list = envs.0.environments(&ctx, org).await.map_err(problem)?;
    let may_manage = envs.0.may_manage(&ctx, org).await;
    Ok(Json(EnvironmentListDto {
        total: total(list.items.len()),
        items: list.items.into_iter().map(env_dto).collect(),
        may_manage,
        open_clusters: OpenClustersDto {
            connection_ids: list.open_clusters,
        },
    }))
}

async fn update_open_clusters(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Json(body): Json<OpenClustersRequest>,
) -> ApiResult<JsonBody<OpenClustersDto>> {
    let connection_ids = envs
        .0
        .put_open_clusters(&ctx, ctx.subject_tenant_id(), body.connection_ids)
        .await
        .map_err(problem)?;
    Ok(Json(OpenClustersDto { connection_ids }))
}

async fn get_project_build(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<ProjectBuildDto>> {
    let b = envs
        .0
        .project_build(&ctx, q.project_id)
        .await
        .map_err(problem)?;
    Ok(Json(build_dto(b)))
}

#[derive(Debug, Deserialize)]
pub struct ProjectBuildFileQuery {
    project_id: Uuid,
    path: String,
}

async fn get_project_build_file(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectBuildFileQuery>,
) -> ApiResult<JsonBody<ProjectBuildDto>> {
    let text = envs
        .0
        .project_build_file(&ctx, q.project_id, &q.path)
        .await
        .map_err(problem)?;
    let dto: ProjectBuildDto = serde_json::from_str(&text).map_err(|e| {
        StudioEnvironmentsError::invalid_argument()
            .with_constraint(format!("{} is not a project build: {e}", q.path.trim()))
            .create()
    })?;
    Ok(Json(dto))
}

async fn get_project_build_detected(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<DetectedBuildDto>> {
    let d = envs
        .0
        .detect_project_build(&ctx, q.project_id)
        .await
        .map_err(problem)?;
    Ok(Json(detected_dto(d)))
}

async fn get_build_setup(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<BuildSetupDto>> {
    let s = envs
        .0
        .build_setup(&ctx, q.project_id)
        .await
        .map_err(problem)?;
    Ok(Json(build_setup_dto(s)))
}

async fn update_build_configuration(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Json(body): Json<BuildConfigurationDto>,
) -> ApiResult<JsonBody<BuildSetupDto>> {
    let s = envs
        .0
        .put_build_configuration(&ctx, q.project_id, build_configuration(body)?)
        .await
        .map_err(problem)?;
    Ok(Json(build_setup_dto(s)))
}

/// `?project_id=&fetch=` of `GET /project-build/refs`.
#[derive(Debug, Deserialize)]
pub struct BuildRefsQuery {
    project_id: Uuid,
    /// Fetch the branch heads from the provider before reading them.
    #[serde(default)]
    fetch: bool,
}

async fn get_project_build_refs(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<BuildRefsQuery>,
) -> ApiResult<JsonBody<BuildRefsDto>> {
    let r = envs
        .0
        .project_build_refs(&ctx, q.project_id, q.fetch)
        .await
        .map_err(problem)?;
    let items = |branches: Vec<crate::connectors::sdk::git_checkout::RemoteBranch>| {
        branches
            .into_iter()
            .map(|b| BuildRefBranchDto {
                name: b.name,
                commit: b.commit,
                committed_at: b.committed_at,
                subject: b.subject,
            })
            .collect::<Vec<_>>()
    };
    Ok(Json(BuildRefsDto {
        repository: r.repository,
        base_branch: r.base_branch,
        suggested: r.suggested,
        synced: r.synced,
        total: total(r.total),
        items: items(r.branches),
        fetch_warning: r.fetch_warning,
        sources: {
            let others: Vec<SourceRefsDto> = r
                .others
                .into_iter()
                .map(|o| SourceRefsDto {
                    repository: o.repository,
                    base_branch: o.base_branch,
                    suggested: o.suggested,
                    synced: o.synced,
                    total: total(o.total),
                    items: items(o.branches),
                    fetch_warning: o.fetch_warning,
                })
                .collect();
            SourceRefsListDto {
                total: u32::try_from(others.len()).unwrap_or(u32::MAX),
                items: others,
            }
        },
    }))
}

async fn update_project_build(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Json(body): Json<ProjectBuildDto>,
) -> ApiResult<JsonBody<ProjectBuildDto>> {
    let b = envs
        .0
        .put_project_build(&ctx, q.project_id, own_build(body)?)
        .await
        .map_err(problem)?;
    Ok(Json(build_dto(b)))
}

async fn list_project_environments(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<ProjectEnvironmentListDto>> {
    let (items, open_clusters) = envs
        .0
        .project_environments(&ctx, q.project_id)
        .await
        .map_err(problem)?;
    Ok(Json(ProjectEnvironmentListDto {
        total: total(items.len()),
        items: items.into_iter().map(env_dto).collect(),
        open_clusters: OpenClustersDto {
            connection_ids: open_clusters,
        },
    }))
}

async fn create_project_environment(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Json(body): Json<EnvironmentRequest>,
) -> ApiResult<(StatusCode, JsonBody<EnvironmentDto>)> {
    let input = env_input(body)?;
    let env = envs
        .0
        .put_project_environment(&ctx, q.project_id, None, input)
        .await
        .map_err(problem)?;
    Ok((StatusCode::CREATED, Json(env_dto(env))))
}

async fn update_project_environment(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Path(environment_id): Path<Uuid>,
    Json(body): Json<EnvironmentRequest>,
) -> ApiResult<JsonBody<EnvironmentDto>> {
    let input = env_input(body)?;
    let env = envs
        .0
        .put_project_environment(&ctx, q.project_id, Some(environment_id), input)
        .await
        .map_err(problem)?;
    Ok(Json(env_dto(env)))
}

async fn delete_project_environment(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Path(environment_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    envs.0
        .delete_project_environment(&ctx, q.project_id, environment_id)
        .await
        .map_err(problem)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_project_environment(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Path(environment_id): Path<Uuid>,
) -> ApiResult<JsonBody<EnvironmentTestDto>> {
    let org = envs
        .0
        .organization_of_project(&ctx, q.project_id)
        .await
        .map_err(problem)?;
    let message = envs
        .0
        .test_environment(&ctx, &ctx, org, environment_id, Some(q.project_id))
        .await
        .map_err(problem)?;
    Ok(Json(EnvironmentTestDto { message }))
}

async fn create_environment(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Json(body): Json<EnvironmentRequest>,
) -> ApiResult<(StatusCode, JsonBody<EnvironmentDto>)> {
    let input = env_input(body)?;
    let env = envs
        .0
        .put_environment(&ctx, ctx.subject_tenant_id(), None, input)
        .await
        .map_err(problem)?;
    Ok((StatusCode::CREATED, Json(env_dto(env))))
}

async fn update_environment(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Path(environment_id): Path<Uuid>,
    Json(body): Json<EnvironmentRequest>,
) -> ApiResult<JsonBody<EnvironmentDto>> {
    let input = env_input(body)?;
    let env = envs
        .0
        .put_environment(&ctx, ctx.subject_tenant_id(), Some(environment_id), input)
        .await
        .map_err(problem)?;
    Ok(Json(env_dto(env)))
}

async fn delete_environment(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Path(environment_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    envs.0
        .delete_environment(&ctx, ctx.subject_tenant_id(), environment_id)
        .await
        .map_err(problem)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_environment(
    Extension(caller): Extension<SecurityContext>,
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Path(environment_id): Path<Uuid>,
) -> ApiResult<JsonBody<EnvironmentTestDto>> {
    let message = envs
        .0
        .test_environment(&ctx, &caller, ctx.subject_tenant_id(), environment_id, None)
        .await
        .map_err(problem)?;
    Ok(Json(EnvironmentTestDto { message }))
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ResearchProjectDto {
    pub id: String,
    pub name: String,
    /// The project's "Deployment" setting: off, Research refuses to build
    /// images there. `None` where Research did not say.
    pub deployment_enabled: Option<bool>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ResearchProjectListDto {
    pub items: Vec<ResearchProjectDto>,
    /// Research answers every project at once, so this is `items`' length.
    pub total: u32,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ResearchHardwareDto {
    pub id: String,
    pub name: String,
    /// A trial configuration: Research ends what runs on it by its own rules.
    pub trial: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ResearchHardwareListDto {
    pub items: Vec<ResearchHardwareDto>,
    /// Research answers every configuration at once, so this is `items`' length.
    pub total: u32,
}

#[derive(Debug, Deserialize)]
pub struct ResearchQuery {
    connection_id: Uuid,
}

async fn list_research_projects(
    Extension(caller): Extension<SecurityContext>,
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ResearchQuery>,
) -> ApiResult<JsonBody<ResearchProjectListDto>> {
    let items = envs
        .0
        .research_projects(&ctx, &caller, ctx.subject_tenant_id(), q.connection_id)
        .await
        .map_err(problem)?;
    let items: Vec<ResearchProjectDto> = items
        .into_iter()
        .map(|p| ResearchProjectDto {
            id: p.id,
            name: p.name,
            deployment_enabled: p.deployment_enabled,
        })
        .collect();
    Ok(Json(ResearchProjectListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
    }))
}

async fn list_research_hardware(
    Extension(caller): Extension<SecurityContext>,
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Path(project): Path<String>,
    Query(q): Query<ResearchQuery>,
) -> ApiResult<JsonBody<ResearchHardwareListDto>> {
    let items = envs
        .0
        .research_hardware(
            &ctx,
            &caller,
            ctx.subject_tenant_id(),
            q.connection_id,
            &project,
        )
        .await
        .map_err(problem)?;
    let items: Vec<ResearchHardwareDto> = items
        .into_iter()
        .map(|h| ResearchHardwareDto {
            id: h.id,
            name: h.name,
            trial: h.trial,
        })
        .collect();
    Ok(Json(ResearchHardwareListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
    }))
}

/// One item the Constructor Research kit's Inbox sources answer
/// (`docs/design/studio-kits.md` §3.11, a source of kind `endpoint`): what
/// waits on the person, read from studio-environments' records.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ResearchInboxItemDto {
    /// Stable within the source: the deploy's id, or the sign-in's.
    pub id: String,
    pub title: String,
    /// The project it is about, when it is about one.
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub environment_name: Option<String>,
    /// When it is due, RFC 3339: when a sign-in runs out.
    pub due_at: Option<String>,
    pub overdue: bool,
    /// Whole days until a sign-in runs out; 0 once it has.
    pub days_left: Option<i64>,
    /// What else there is to read: why the deploy failed.
    pub detail: Option<String>,
    /// Where the portal opens it: the deploy itself on Project › Releases,
    /// with its log and cause (#1054).
    pub url: Option<String>,
    /// The deploy, for a deploy's item.
    pub deployment_id: Option<String>,
    /// Why the deploy failed and what fixes it.
    pub cause: Option<FailureCauseDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ResearchInboxItemListDto {
    pub items: Vec<ResearchInboxItemDto>,
    pub total: u32,
}

fn inbox_list(items: Vec<ResearchInboxItemDto>) -> ResearchInboxItemListDto {
    ResearchInboxItemListDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
    }
}

async fn research_inbox_deploys(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
) -> ApiResult<JsonBody<ResearchInboxItemListDto>> {
    let org = ctx.subject_tenant_id();
    let failed = envs
        .0
        .research_failed_deploys(&ctx, org)
        .await
        .map_err(problem)?;
    let mut items = Vec::with_capacity(failed.len());
    for d in failed {
        let url = envs.0.deployment_link(&ctx, org, d.project_id, d.id).await;
        items.push(research_inbox_item(d, url));
    }
    Ok(Json(inbox_list(items)))
}

/// Deploys waiting for the caller's decision: an Inbox `endpoint` source.
async fn inbox_deploys_awaiting_approval(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
) -> ApiResult<JsonBody<ResearchInboxItemListDto>> {
    let items = envs
        .0
        .deploys_awaiting_approval(&ctx, ctx.subject_tenant_id())
        .await
        .map_err(problem)?
        .into_iter()
        .map(|d| ResearchInboxItemDto {
            id: d.id.to_string(),
            title: format!(
                "{}: {} asks to deploy to {}",
                d.project_name,
                if d.requested_by_name.is_empty() {
                    "somebody"
                } else {
                    d.requested_by_name.as_str()
                },
                d.environment_name
            ),
            project_id: Some(d.project_id.to_string()),
            project_name: Some(d.project_name),
            environment_name: Some(d.environment_name),
            due_at: None,
            overdue: false,
            days_left: None,
            detail: Some(format!("asked {}", d.requested_at)),
            url: None,
            deployment_id: Some(d.id.to_string()),
            cause: None,
        })
        .collect();
    Ok(Json(inbox_list(items)))
}

/// A failed Research deploy as the Inbox shows it: what failed, its cause,
/// and the deploy itself to open, not a list (#1054).
fn research_inbox_item(d: Deployment, url: String) -> ResearchInboxItemDto {
    let cause = path_routes::cause_dto(super::failure::explain(
        super::failure::Of::Deploy,
        d.outcome
            .as_deref()
            .or(d.reason.as_deref())
            .unwrap_or_default(),
        None,
        true,
    ));
    ResearchInboxItemDto {
        id: d.id.to_string(),
        title: format!(
            "{}: the deploy to {} in Constructor Research failed: {}",
            d.project_name, d.environment_name, cause.summary
        ),
        project_id: Some(d.project_id.to_string()),
        project_name: Some(d.project_name),
        environment_name: Some(d.environment_name),
        due_at: None,
        overdue: false,
        days_left: None,
        detail: d.outcome,
        url: Some(url),
        deployment_id: Some(d.id.to_string()),
        cause: Some(cause),
    }
}

async fn research_inbox_sign_in(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
) -> ApiResult<JsonBody<ResearchInboxItemListDto>> {
    let due = envs
        .0
        .research_sign_in_due(&ctx, ctx.subject_tenant_id())
        .await
        .map_err(problem)?;
    let items = due
        .map(|due| {
            let title = if due.days_left == 0 {
                "Your Constructor Research sign-in has run out: sign in again under Connections"
                    .to_owned()
            } else {
                format!(
                    "Your Constructor Research sign-in runs out in {} day{}: sign in again under \
                     Connections",
                    due.days_left,
                    if due.days_left == 1 { "" } else { "s" }
                )
            };
            ResearchInboxItemDto {
                id: format!("{}@{}", due.connection_id, due.expires_at),
                title,
                project_id: None,
                project_name: None,
                environment_name: None,
                due_at: time::OffsetDateTime::from_unix_timestamp(due.expires_at)
                    .ok()
                    .and_then(|t| {
                        t.format(&time::format_description::well_known::Rfc3339)
                            .ok()
                    }),
                overdue: due.days_left == 0,
                days_left: Some(due.days_left),
                detail: None,
                url: None,
                deployment_id: None,
                cause: None,
            }
        })
        .into_iter()
        .collect();
    Ok(Json(inbox_list(items)))
}

fn binding_dto(b: Binding) -> BindingDto {
    BindingDto {
        profile: b.profile,
        environment_id: b.environment_id,
        values: b.values,
    }
}

async fn get_project_targets(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<ProjectTargetsDto>> {
    let t = envs.0.targets(&ctx, q.project_id).await.map_err(problem)?;
    Ok(Json(targets_dto(t)))
}

fn targets_dto(t: super::service::Targets) -> ProjectTargetsDto {
    ProjectTargetsDto {
        organization_id: t.organization_id,
        project_name: t.project_name,
        environments: t
            .environments
            .into_iter()
            .map(|(e, namespace)| TargetDto {
                environment: env_dto(e),
                namespace,
            })
            .collect(),
        bindings: t.bindings.into_iter().map(binding_dto).collect(),
        secrets: t
            .secrets
            .into_iter()
            .map(|s| ConfigSecretDto {
                environment_id: s.environment_id,
                key: s.key,
            })
            .collect(),
    }
}

async fn start_build(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Json(body): Json<StudioBuildRequest>,
) -> ApiResult<(StatusCode, JsonBody<StudioBuildDto>)> {
    let profile = match body.profile.filter(|p| !p.trim().is_empty()) {
        Some(p) => p,
        None => {
            envs.0
                .profile_for(&ctx, q.project_id, body.environment_id)
                .await
        }
    };
    let started = envs
        .0
        .request_build(
            &ctx,
            q.project_id,
            body.environment_id,
            &profile,
            body.product_file.as_deref(),
            body.git_ref,
            &body.refs,
            false,
            body.then_deploy,
        )
        .await
        .map_err(problem)?;
    let super::service::BuildAsked::Started(started) = started else {
        return Err(problem(Refusal::Internal(
            "a build was planned, not started".into(),
        )));
    };
    Ok((
        StatusCode::ACCEPTED,
        Json(StudioBuildDto {
            build_id: started.build_id,
            run_id: started.run_id,
            namespace: started.namespace,
        }),
    ))
}

async fn get_build_log(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Path(build_id): Path<String>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<BuildLogDto>> {
    let log = envs
        .0
        .build_log(&ctx, q.project_id, &build_id)
        .await
        .map_err(problem)?;
    Ok(Json(BuildLogDto {
        build_id,
        environment: log.environment,
        namespace: log.namespace,
        steps: log
            .steps
            .into_iter()
            .map(|s| BuildStepLogDto {
                step: s.step,
                state: s.state,
                log: s.log,
            })
            .collect(),
    }))
}

async fn scaffold_build_workflow(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Json(body): Json<BuildWorkflowRequest>,
) -> ApiResult<JsonBody<BuildWorkflowDto>> {
    let profile = match body.profile.filter(|p| !p.trim().is_empty()) {
        Some(p) => p,
        None => {
            envs.0
                .profile_for(&ctx, q.project_id, body.environment_id)
                .await
        }
    };
    let w = envs
        .0
        .propose_workflow(
            &ctx,
            q.project_id,
            body.environment_id,
            &profile,
            body.product_file.as_deref(),
        )
        .await
        .map_err(problem)?;
    Ok(Json(BuildWorkflowDto {
        path: w.path,
        branch: w.branch,
        pr_url: w.pr_url,
    }))
}

async fn create_push_token(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Path(environment_id): Path<Uuid>,
    Query(q): Query<ProjectQuery>,
    Json(body): Json<PushTokenRequest>,
) -> ApiResult<(StatusCode, JsonBody<PushTokenDto>)> {
    let t = envs
        .0
        .push_token(&ctx, q.project_id, environment_id, body.repositories)
        .await
        .map_err(problem)?;
    Ok((
        StatusCode::CREATED,
        Json(PushTokenDto {
            registry: t.registry,
            prefix: t.prefix,
            token: t.token,
            expires_in: t.expires_in,
        }),
    ))
}

async fn put_config_secret(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Path(key): Path<String>,
    Query(q): Query<ConfigSecretQuery>,
    Json(body): Json<ConfigSecretRequest>,
) -> ApiResult<JsonBody<ConfigSecretDto>> {
    let s = envs
        .0
        .put_config_secret(&ctx, q.project_id, q.environment_id, &key, Some(body.value))
        .await
        .map_err(problem)?;
    Ok(Json(ConfigSecretDto {
        environment_id: s.environment_id,
        key: s.key,
    }))
}

async fn delete_config_secret(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Path(key): Path<String>,
    Query(q): Query<ConfigSecretQuery>,
) -> ApiResult<StatusCode> {
    envs.0
        .put_config_secret(&ctx, q.project_id, q.environment_id, &key, None)
        .await
        .map_err(problem)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn update_bindings(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Json(body): Json<BindingsRequest>,
) -> ApiResult<JsonBody<BindingListDto>> {
    let items = body
        .items
        .into_iter()
        .map(|b| Binding {
            profile: b.profile.trim().to_owned(),
            environment_id: b.environment_id,
            values: b.values,
        })
        .collect();
    let saved = envs
        .0
        .put_bindings(&ctx, q.project_id, items)
        .await
        .map_err(problem)?;
    Ok(Json(BindingListDto {
        total: total(saved.len()),
        items: saved.into_iter().map(binding_dto).collect(),
    }))
}

async fn create_deployment(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Query(q): Query<ProjectQuery>,
    Json(body): Json<CreateDeploymentRequest>,
) -> ApiResult<(StatusCode, JsonBody<EnvironmentDeploymentDto>)> {
    let req = DeployRequest {
        environment_id: body.environment_id,
        profile: body.profile,
        product: body.product,
        commit: body.commit,
        lock_hash: body.lock_hash,
        build: body.build,
        images: body
            .images
            .into_iter()
            .map(|i| DeployImage {
                app: i.app.trim().to_owned(),
                image: i.image.trim().to_owned(),
            })
            .collect(),
        chart: body.chart,
        chart_ref: body.chart_ref,
        chart_version: body.chart_version,
        action: match body.action.as_deref().map(str::trim) {
            None | Some("" | "install") => DeploymentAction::Install,
            Some("uninstall") => DeploymentAction::Uninstall,
            Some(other) => {
                return Err(StudioEnvironmentsError::invalid_argument()
                    .with_constraint(format!("action is install or uninstall, not '{other}'"))
                    .create());
            }
        },
        redeploy_of: body.redeploy_of,
        preview: body.preview.map(|p| PreviewAsk {
            name: p.name,
            ttl_hours: p.ttl_hours,
        }),
        // A build's further components come from its record.
        components: Vec::new(),
    };
    let d = envs
        .0
        .request_deploy(&ctx, q.project_id, req)
        .await
        .map_err(problem)?;
    // 202: queued, or waiting for an approval; the record says which.
    Ok((StatusCode::ACCEPTED, Json(deployment_dto(d))))
}

async fn remove_preview(
    Extension(ctx): Extension<SecurityContext>,
    Extension(envs): Extension<Environments>,
    Path(deployment_id): Path<Uuid>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<(StatusCode, JsonBody<PreviewRemovalDto>)> {
    let run_id = envs
        .0
        .remove_preview(&ctx, q.project_id, deployment_id)
        .await
        .map_err(problem)?;
    Ok((StatusCode::ACCEPTED, Json(PreviewRemovalDto { run_id })))
}

/// The organization whose deployments a request reads: the project's when it
/// names one (refused when the caller cannot see the project), else the one
/// `?organization_id=` resolved to, the caller's own by default.
pub(super) async fn deployments_org(
    envs: &Environments,
    ctx: &SecurityContext,
    project: Option<Uuid>,
) -> ApiResult<Uuid> {
    match project {
        Some(project) => envs
            .0
            .organization_of_project(ctx, project)
            .await
            .map_err(problem),
        None => Ok(ctx.subject_tenant_id()),
    }
}

async fn list_deployments(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Query(f): Query<DeploymentFilter>,
) -> ApiResult<JsonBody<DeploymentListDto>> {
    // A project's history is its organization's, filtered: the organization is
    // found from the project when the request names one.
    let org = deployments_org(&envs, &ctx, f.project_id).await?;
    let items = envs
        .0
        .deployments(&ctx, org, f.project_id, f.environment_id)
        .await
        .map_err(problem)?;
    Ok(Json(DeploymentListDto {
        total: total(items.len()),
        items: items.into_iter().map(deployment_dto).collect(),
    }))
}

async fn decide_deployment(
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Path(deployment_id): Path<Uuid>,
    Json(body): Json<DeploymentDecisionRequest>,
) -> ApiResult<JsonBody<EnvironmentDeploymentDto>> {
    let approve = match body.action.trim() {
        "approve" => true,
        "decline" => false,
        other => {
            return Err(StudioEnvironmentsError::invalid_argument()
                .with_constraint(format!("action is approve or decline, not '{other}'"))
                .create());
        }
    };
    let d = envs
        .0
        .decide(
            &ctx,
            ctx.subject_tenant_id(),
            deployment_id,
            approve,
            body.reason,
        )
        .await
        .map_err(problem)?;
    Ok(Json(deployment_dto(d)))
}

async fn get_deployment_status(
    Extension(caller): Extension<SecurityContext>,
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Path(deployment_id): Path<Uuid>,
    Query(f): Query<DeploymentFilter>,
) -> ApiResult<JsonBody<DeploymentStatusDto>> {
    // As `GET /deployments/{id}`: a project's deployment is its organization's.
    let org = deployments_org(&envs, &ctx, f.project_id).await?;
    let (d, r) = envs
        .0
        .status(&ctx, &caller, org, f.project_id, deployment_id)
        .await
        .map_err(problem)?;
    Ok(Json(status_dto(d, r)))
}

async fn get_deployment_logs(
    Extension(caller): Extension<SecurityContext>,
    OrgCtx(ctx): OrgCtx,
    Extension(envs): Extension<Environments>,
    Path(deployment_id): Path<Uuid>,
    Query(q): Query<LogsQuery>,
) -> ApiResult<JsonBody<DeploymentLogsDto>> {
    // As `GET /deployments/{id}`: a project's deployment is its organization's.
    let org = deployments_org(&envs, &ctx, q.project_id).await?;
    let logs = envs
        .0
        .logs(
            &ctx,
            &caller,
            org,
            q.project_id,
            deployment_id,
            super::deploy::log_lines(q.lines),
        )
        .await
        .map_err(problem)?;
    Ok(Json(DeploymentLogsDto {
        containers: logs
            .into_iter()
            .map(|l| ContainerLogDto {
                pod: l.pod,
                container: l.container,
                previous: l.previous,
                text: l.text,
            })
            .collect(),
    }))
}

/* ── Registration ── */

const TAG: &str = "StudioEnvironments";

pub fn register_routes(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Arc<EnvironmentService>,
) -> Router {
    router = OperationBuilder::get("/studio-environments/v1/environments")
        .operation_id("studio_environments.list_environments")
        .summary("List an organization's deployment environments")
        .description(
            "The places the organization's products run (ADR-0043): each with its cluster \
             connection, registry, namespace pattern and whether a deploy needs approval. \
             Name the organization with `?organization_id=`. `may_manage` says whether \
             the caller may change them.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, "The organization", "string")
        .handler(list_environments)
        .json_response_with_schema::<EnvironmentListDto>(openapi, StatusCode::OK, "Environments")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-environments/v1/environments")
        .operation_id("studio_environments.create_environment")
        .summary("Add a deployment environment")
        .description(
            "Organization administrators only. The cluster is a `kubernetes` connection the \
             organization holds and shares (not a personal one): deploys run on the server, \
             as the service, and read it from there.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, "The organization", "string")
        .json_request::<EnvironmentRequest>(openapi, "The environment")
        .handler(create_environment)
        .json_response_with_schema::<EnvironmentDto>(openapi, StatusCode::CREATED, "Added")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-environments/v1/environments/{environment_id}")
        .operation_id("studio_environments.update_environment")
        .summary("Change a deployment environment")
        .description(
            "Organization administrators only. The whole environment is sent. A deploy \
             already queued keeps what it was given; the next one uses the change.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("environment_id", "Environment id")
        .query_param_typed("organization_id", false, "The organization", "string")
        .json_request::<EnvironmentRequest>(openapi, "The environment")
        .handler(update_environment)
        .json_response_with_schema::<EnvironmentDto>(openapi, StatusCode::OK, "Changed")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::delete("/studio-environments/v1/environments/{environment_id}")
        .operation_id("studio_environments.delete_environment")
        .summary("Remove a deployment environment")
        .description(
            "Organization administrators only. What already runs in the cluster stays \
             there, and its deployment records stay in the history.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("environment_id", "Environment id")
        .query_param_typed("organization_id", false, "The organization", "string")
        .handler(delete_environment)
        .no_content_response(StatusCode::NO_CONTENT, "Removed")
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-environments/v1/environments/{environment_id}/test")
        .operation_id("studio_environments.test_environment")
        .summary("Reach an environment's cluster")
        .description(
            "Asks the cluster's API server for its version with the environment's \
             connection, as a deploy would reach it. Nothing is changed in the cluster.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("environment_id", "Environment id")
        .query_param_typed("organization_id", false, "The organization", "string")
        .handler(test_environment)
        .json_response_with_schema::<EnvironmentTestDto>(
            openapi,
            StatusCode::OK,
            "The cluster answered",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/research/projects")
        .operation_id("studio_environments.list_research_projects")
        .summary("The Research projects a connection may run products in")
        .description(
            "For `?connection_id=` (an organization's `research` connection): the Constructor \
             Research projects its user owns or collaborates on, as Research's integration \
             service lists them (ADR-0049). What a Research environment is created from.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("connection_id", true, "The research connection", "string")
        .query_param_typed("organization_id", false, "The organization", "string")
        .handler(list_research_projects)
        .json_response_with_schema::<ResearchProjectListDto>(
            openapi,
            StatusCode::OK,
            "Its projects",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/research/projects/{project}/hardware")
        .operation_id("studio_environments.list_research_hardware")
        .summary("The hardware a Research project's services may run on")
        .description(
            "For `?connection_id=`: the hardware configurations of the Research project its \
             user may use, trial ones marked (ADR-0049).",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("project", "Research project id")
        .query_param_typed("connection_id", true, "The research connection", "string")
        .query_param_typed("organization_id", false, "The organization", "string")
        .handler(list_research_hardware)
        .json_response_with_schema::<ResearchHardwareListDto>(
            openapi,
            StatusCode::OK,
            "Its hardware",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    // The Constructor Research kit's Inbox sources (kind `endpoint`,
    // docs/design/studio-kits.md §3.11): studio-user's Inbox calls them as
    // the person.
    router = OperationBuilder::get("/studio-environments/v1/research/inbox/deploys")
        .operation_id("studio_environments.list_research_inbox_deploys")
        .summary("The caller's Research deploys that failed")
        .description(
            "Any member, for themselves: each Constructor Research deploy they asked for whose \
             newest attempt in its environment failed, newest first, in the projects where the \
             Constructor Research kit applies (the project's, its organization's or a base \
             installation). An item leaves when a newer deploy there succeeds. The kit's Inbox \
             source `deploy-failed`.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, "The organization", "string")
        .handler(research_inbox_deploys)
        .json_response_with_schema::<ResearchInboxItemListDto>(
            openapi,
            StatusCode::OK,
            "The deploys that wait on the caller",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/inbox/deploys-awaiting-approval")
        .operation_id("studio_environments.list_inbox_deploys_awaiting_approval")
        .summary("Deploys waiting for the caller's decision")
        .description(
            "For whoever decides deploys in the organization (an organization administrator, \
             or a holder of the environments' manage privilege): each deploy \
             `awaiting_approval`, the longest waiting first; empty for anybody else. An Inbox \
             `endpoint` source (ADR-0068 §6, the Releases kit's): an item is answered by \
             `POST /studio-environments/v1/deployments/{deployment_id}/decisions` (approve, or decline with \
             a reason) and leaves when it is decided.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, "The organization", "string")
        .handler(inbox_deploys_awaiting_approval)
        .json_response_with_schema::<ResearchInboxItemListDto>(
            openapi,
            StatusCode::OK,
            "The deploys waiting for a decision",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/research/inbox/sign-in")
        .operation_id("studio_environments.list_research_inbox_sign_ins")
        .summary("The caller's Research sign-in, when it runs out soon")
        .description(
            "Any member, for themselves: their own Constructor Research sign-in when its access \
             key runs out within 14 days or has run out (a key lasts 90 days from the sign-in, \
             ADR-0049 §1), where the Constructor Research kit is in use (it applies to the \
             organization, or to a project the caller deployed to Research). At most one item. \
             The kit's Inbox source `sign-in-expires`.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, "The organization", "string")
        .handler(research_inbox_sign_in)
        .json_response_with_schema::<ResearchInboxItemListDto>(
            openapi,
            StatusCode::OK,
            "The sign-in, when it is due",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-environments/v1/open-clusters")
        .operation_id("studio_environments.update_open_clusters")
        .summary("Say which clusters projects may put environments of their own on")
        .description(
            "Organization administrators only (ADR-0054 §2). The whole list of `kubernetes` \
             connections the organization holds and shares that its projects may put \
             environments of their own on. A project may always use a cluster it holds itself.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, "The organization", "string")
        .json_request::<OpenClustersRequest>(openapi, "The clusters")
        .handler(update_open_clusters)
        .json_response_with_schema::<OpenClustersDto>(openapi, StatusCode::OK, "Saved")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/project-build")
        .operation_id("studio_environments.get_project_build")
        .summary("How a project builds")
        .description(
            "For `?project_id=` (ADR-0054 §7): `gears`, from its product description, or \
             `own`, from the repository's own Dockerfiles and Helm chart.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .handler(get_project_build)
        .json_response_with_schema::<ProjectBuildDto>(openapi, StatusCode::OK, "How it builds")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/project-build/file")
        .operation_id("studio_environments.get_project_build_file")
        .summary("A project build as a file in its repository writes it")
        .description(
            "For `?project_id=` and `?path=` (a `.json` file from the repository's root,              e.g. `deploy/studio/project-build.json`): the file's build, read from the              server's checkout of the project's repository at its last sync, to fill a              form from. Nothing is saved or checked beyond its shape; 404 when the              repository has no such file.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .query_param_typed("path", true, "The file, from the repository's root", "string")
        .handler(get_project_build_file)
        .json_response_with_schema::<ProjectBuildDto>(openapi, StatusCode::OK, "The file's build")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/project-build/detected")
        .operation_id("studio_environments.get_project_build_detected")
        .summary("An own build proposed from the project's repository")
        .description(
            "For `?project_id=`: the project's repository read from the server's checkout at \
             its last sync (never the provider) -- its Dockerfiles (`Dockerfile` at the root \
             first, then one folder down, then under `deploy/`), each read for its exposed \
             port, user, health check path, stages and the build args it declares without a \
             default and uses, and a Helm chart folder (`Chart.yaml`) if any, else Studio's \
             default chart. Answers the build proposed, the args it still needs values for, \
             every Dockerfile found and notes on what could not be read. Nothing is saved.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .handler(get_project_build_detected)
        .json_response_with_schema::<DetectedBuildDto>(openapi, StatusCode::OK, "The proposal")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/build-setup")
        .operation_id("studio_environments.get_build_setup")
        .summary("What the project builds, read from its repositories")
        .description(
            "For `?project_id=` (ADR-0089): every deployable part of the project's \
             repositories, read from each source's checkout at its last sync (never the \
             provider) -- the repository's Dockerfile (each final target of a multi-target one \
             its own image), a static web app (Vite, webpack, Create React App, Next.js export) \
             or an ASP.NET project built by a Dockerfile Studio generates, or a part Studio \
             cannot build yet with the reason -- each with its evidence, confidence, \
             toolchain, steps, output (the image and how it is named) and what deploys it \
             (chart, compose, CI). With it the build configuration the project's members \
             chose: `build_on` and `publish_to` (absent: not chosen yet) and per-part \
             overrides, laid on the parts; the questions still open and the own build the \
             included parts add up to. Needs no environment, registry or builder. Nothing is \
             saved.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .handler(get_build_setup)
        .json_response_with_schema::<BuildSetupDto>(
            openapi,
            StatusCode::OK,
            "The plan and its configuration",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-environments/v1/build-setup/configuration")
        .operation_id("studio_environments.update_build_configuration")
        .summary("Set where the project builds and publishes, and its changes to the plan")
        .description(
            "For `?project_id=`, by a member who may write the project's settings (ADR-0089): \
             the WHOLE build configuration replaces the one kept -- `build_on` (`environment` \
             with its id, or `ci`), `publish_to` (`environment` with its id), each optional, \
             and `parts`, each naming a part of the plan as it reads now: `exclude`, \
             `build_args`, `health_path` (Studio's chart only), `dockerfile` (a generated one \
             only). The plan is never saved: a later reading keeps these choices, and one \
             naming a part no longer found is answered in `stale_parts`. Answers the Build tab \
             as `GET /build-setup` would.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<BuildConfigurationDto>(openapi, "The configuration")
        .handler(update_build_configuration)
        .json_response_with_schema::<BuildSetupDto>(openapi, StatusCode::OK, "Saved, with the plan")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/project-build/refs")
        .operation_id("studio_environments.list_project_build_refs")
        .summary("The refs a build of the project can take")
        .description(
            "For `?project_id=`: the branches of the project's repository as the server's \
             checkout last fetched them (a sync, which a push through Studio queues), newest \
             tip first, each with its commit, and the ref proposed -- the branch last pushed \
             or the one the IDE works on, else the base branch. Read from the checkout, never \
             the provider; a repository never synced answers no branches (`synced: false`). \
             With `fetch=true` each checkout's branch list is first brought up to the \
             provider's heads (at most 20 s; no sync, nothing else moves); a repository whose \
             heads could not be fetched answers its list as it was, with `fetch_warning`. \
             A tag or a commit is asked for by name in `POST /builds` (`ref`).",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .query_param_typed(
            "fetch",
            false,
            "Fetch the branch heads from the provider first",
            "boolean",
        )
        .handler(get_project_build_refs)
        .json_response_with_schema::<BuildRefsDto>(openapi, StatusCode::OK, "Its refs")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-environments/v1/project-build")
        .operation_id("studio_environments.update_project_build")
        .summary("Set how a project builds")
        .description(
            "For `?project_id=`, by a member who may write the project's settings. A build in \
             Studio then generates the product on gears, or builds the Dockerfiles named and \
             publishes the chart folder named, each path from the repository's root.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<ProjectBuildDto>(openapi, "How it builds")
        .handler(update_project_build)
        .json_response_with_schema::<ProjectBuildDto>(openapi, StatusCode::OK, "Saved")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/project-environments")
        .operation_id("studio_environments.list_project_environments")
        .summary("List a project's own environments")
        .description(
            "For `?project_id=` (ADR-0054): the environments the project keeps itself, and the \
             organization's clusters it may put one on.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .handler(list_project_environments)
        .json_response_with_schema::<ProjectEnvironmentListDto>(
            openapi,
            StatusCode::OK,
            "The project's environments",
        )
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-environments/v1/project-environments")
        .operation_id("studio_environments.create_project_environment")
        .summary("Add an environment of the project's own")
        .description(
            "For `?project_id=`, by a member who may write the project's settings (ADR-0054 \
             §4). Its cluster is one the project holds, or one the organization opened to its \
             projects; or it runs in the member's Constructor Research. It lists no projects \
             and needs no approval.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<EnvironmentRequest>(openapi, "The environment")
        .handler(create_project_environment)
        .json_response_with_schema::<EnvironmentDto>(openapi, StatusCode::CREATED, "Added")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-environments/v1/project-environments/{environment_id}")
        .operation_id("studio_environments.update_project_environment")
        .summary("Change an environment of the project's own")
        .description("For `?project_id=`. The whole environment is sent.")
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("environment_id", "Environment id")
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<EnvironmentRequest>(openapi, "The environment")
        .handler(update_project_environment)
        .json_response_with_schema::<EnvironmentDto>(openapi, StatusCode::OK, "Changed")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router =
        OperationBuilder::delete("/studio-environments/v1/project-environments/{environment_id}")
            .operation_id("studio_environments.delete_project_environment")
            .summary("Remove an environment of the project's own")
            .description(
                "For `?project_id=`. Its bindings go with it; what runs there stays, and its \
                 records stay in the organization's history.",
            )
            .tag(TAG)
            .authenticated()
            .require_license_features::<License>([])
            .path_param("environment_id", "Environment id")
            .query_param_typed("project_id", true, "The project", "string")
            .handler(delete_project_environment)
            .no_content_response(StatusCode::NO_CONTENT, "Removed")
            .error_401(openapi)
            .error_404(openapi)
            .error_500(openapi)
            .register(router, openapi);

    router = OperationBuilder::post(
        "/studio-environments/v1/project-environments/{environment_id}/test",
    )
    .operation_id("studio_environments.test_project_environment")
    .summary("Reach the cluster of an environment of the project's own")
    .description("For `?project_id=`: asks the cluster's API server, or Research, what answers.")
    .tag(TAG)
    .authenticated()
    .require_license_features::<License>([])
    .path_param("environment_id", "Environment id")
    .query_param_typed("project_id", true, "The project", "string")
    .handler(test_project_environment)
    .json_response_with_schema::<EnvironmentTestDto>(openapi, StatusCode::OK, "What answered")
    .error_400(openapi)
    .error_401(openapi)
    .error_403(openapi)
    .error_404(openapi)
    .error_500(openapi)
    .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/targets")
        .operation_id("studio_environments.get_project_targets")
        .summary("Where a project's product can be deployed")
        .description(
            "For `?project_id=`: the organization's environments that take the project's \
             deploys, the namespace its release gets in each, and how its product's \
             kubernetes profiles are bound to them. What the portal's product card and the \
             desktop's Deploy read.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .handler(get_project_targets)
        .json_response_with_schema::<ProjectTargetsDto>(openapi, StatusCode::OK, "Targets")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::put("/studio-environments/v1/bindings")
        .operation_id("studio_environments.update_bindings")
        .summary("Bind a project's product profiles to environments")
        .description(
            "For `?project_id=`: the whole list, each environment at most once with the \
             kubernetes profile it runs (a profile may run in several), each one that takes \
             the project's deploys. A binding grants nothing: every deploy is still checked \
             against its environment.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<BindingsRequest>(openapi, "The bindings")
        .handler(update_bindings)
        .json_response_with_schema::<BindingListDto>(openapi, StatusCode::OK, "Saved")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-environments/v1/builds")
        .operation_id("studio_environments.start_build")
        .summary("Build a project's product in an environment's cluster")
        .description(
            "For `?project_id=` (ADR-0048 §9). Studio starts a Job in the project's namespace \
             of the environment's cluster: it clones the product's repository and gear \
             sources, generates the profile with the Gearbox engine this Studio runs, builds \
             the images with rootless BuildKit, and pushes them and the chart under the \
             environment's registry. Answers 202 with the build's id, recorded as running in \
             the project's builds and as passed or failed when the Job ends; a passed build \
             can then be deployed by id.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<StudioBuildRequest>(openapi, "What to build, where")
        .handler(start_build)
        .json_response_with_schema::<StudioBuildDto>(openapi, StatusCode::ACCEPTED, "Started")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/builds/{build_id}/log")
        .operation_id("studio_environments.get_build_log")
        .summary("A build Studio runs, step by step with the end of each step's log")
        .description(
            "For `?project_id=`: one of the project's builds the caller can see. Reads the \
             build's pod in the environment's cluster, through the environment's connection: \
             each step (prepare, build, publish), whether it waits, runs, passed or failed, \
             and the last lines it wrote. Asked on demand: the cluster is not polled. 404 \
             once the pod is gone, a day after the build ended.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("build_id", "Build id")
        .query_param_typed("project_id", true, "The project", "string")
        .handler(get_build_log)
        .json_response_with_schema::<BuildLogDto>(openapi, StatusCode::OK, "The build's steps")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-environments/v1/build-workflows")
        .operation_id("studio_environments.scaffold_build_workflow")
        .summary("Propose the workflow that builds a project's product for an environment")
        .description(
            "For `?project_id=`: a pull request to the project's repository adding \
             `.github/workflows/studio-build-<product>.yml` for `product_file` (default \
             the path the product record gives; ADR-0048 §5). It generates the profile with \
             the Gearbox engine this Studio runs, pushes the images and the chart under the \
             environment's registry prefix, and uploads `studio-build.json`, which the sync \
             records as the run's build. Answers with the pull request.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<BuildWorkflowRequest>(openapi, "Which environment and profile")
        .handler(scaffold_build_workflow)
        .json_response_with_schema::<BuildWorkflowDto>(openapi, StatusCode::OK, "Proposed")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router =
        OperationBuilder::post("/studio-environments/v1/environments/{environment_id}/push-tokens")
            .operation_id("studio_environments.create_push_token")
            .summary(
                "Get a token that pushes a build's images and chart to an environment's registry",
            )
            .description(
                "For `?project_id=`, a member of a project the environment takes. The registry's \
             own token service issues a short-lived bearer token scoped to pull and push the \
             named repositories under the environment's prefix (ADR-0048 §1); the stored \
             login never leaves the server. Refused for a registry without a token service.",
            )
            .tag(TAG)
            .authenticated()
            .require_license_features::<License>([])
            .path_param("environment_id", "Environment id")
            .query_param_typed("project_id", true, "The project", "string")
            .json_request::<PushTokenRequest>(openapi, "What to push")
            .handler(create_push_token)
            .json_response_with_schema::<PushTokenDto>(openapi, StatusCode::CREATED, "Issued")
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_404(openapi)
            .error_500(openapi)
            .error_503(openapi)
            .register(router, openapi);

    router = OperationBuilder::put("/studio-environments/v1/config-secrets/{key}")
        .operation_id("studio_environments.upsert_config_secret")
        .summary("Set a secret of a project's configuration in an environment")
        .description(
            "For `?project_id=` and `?environment_id=`: the value of `key`, an environment \
             variable name, kept in credstore and never returned (ADR-0048 §7). Each deploy \
             there writes the project's secrets into the release's `<release>-config` \
             secret, which every application of the chart reads.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("key", "The variable name, SMTP_PASSWORD")
        .query_param_typed("project_id", true, "The project", "string")
        .query_param_typed("environment_id", true, "The environment", "string")
        .json_request::<ConfigSecretRequest>(openapi, "The value")
        .handler(put_config_secret)
        .json_response_with_schema::<ConfigSecretDto>(openapi, StatusCode::OK, "Set")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::delete("/studio-environments/v1/config-secrets/{key}")
        .operation_id("studio_environments.delete_config_secret")
        .summary("Remove a secret of a project's configuration in an environment")
        .description(
            "For `?project_id=` and `?environment_id=`. The next deploy there writes the \
             release's configuration secret without it.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("key", "The variable name")
        .query_param_typed("project_id", true, "The project", "string")
        .query_param_typed("environment_id", true, "The environment", "string")
        .handler(delete_config_secret)
        .no_content_response(StatusCode::NO_CONTENT, "Removed")
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::post("/studio-environments/v1/deployments")
        .operation_id("studio_environments.create_deployment")
        .summary("Ask to deploy a project's product into an environment")
        .description(
            "For `?project_id=`, with the generated chart packaged, or a chart published to \
             the environment's registry (`chart_ref`, `chart_version`), and the images \
             (pushed to the environment's registry beforehand). The server installs \
             it as a background run with the environment's connection; a protected \
             environment holds it until an organization administrator approves. Answers \
             202 with the record: `queued` or `awaiting_approval`.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("project_id", true, "The project", "string")
        .json_request::<CreateDeploymentRequest>(openapi, "The deploy")
        .handler(create_deployment)
        .json_response_with_schema::<EnvironmentDeploymentDto>(
            openapi,
            StatusCode::ACCEPTED,
            "Accepted",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::delete("/studio-environments/v1/previews/{deployment_id}")
        .operation_id("studio_environments.delete_preview")
        .summary("Remove a preview of a project's product")
        .description(
            "For `?project_id=`: deletes the preview's namespace with everything in it, as a \
             background run, before it expires (ADR-0055). Answers 202 with the run; the \
             deployment's `preview.removed_at` says when it is gone.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("deployment_id", "The preview's deployment")
        .query_param_typed("project_id", true, "The project", "string")
        .handler(remove_preview)
        .json_response_with_schema::<PreviewRemovalDto>(openapi, StatusCode::ACCEPTED, "Accepted")
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .error_503(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/deployments")
        .operation_id("studio_environments.list_deployments")
        .summary("What runs where: an organization's deployments")
        .description(
            "Newest first, each with where its run has got to. Filter by `?project_id=` or \
             `?environment_id=`; name the organization with `?organization_id=` when no \
             project is named. The latest deployment of every project and environment is \
             always kept.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .query_param_typed("organization_id", false, "The organization", "string")
        .query_param_typed("project_id", false, "Only this project's", "string")
        .query_param_typed("environment_id", false, "Only this environment's", "string")
        .handler(list_deployments)
        .json_response_with_schema::<DeploymentListDto>(openapi, StatusCode::OK, "Deployments")
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router =
        OperationBuilder::post("/studio-environments/v1/deployments/{deployment_id}/decisions")
            .operation_id("studio_environments.decide_deployment")
            .summary("Approve or decline a deploy to a protected environment")
            .description(
                "Organization administrators only, for a deploy `awaiting_approval`. Approving \
             queues it; declining needs a reason. Who decided, when and why is kept on the \
             record.",
            )
            .tag(TAG)
            .authenticated()
            .require_license_features::<License>([])
            .path_param("deployment_id", "Deployment id")
            .query_param_typed("organization_id", false, "The organization", "string")
            .json_request::<DeploymentDecisionRequest>(openapi, "The decision")
            .handler(decide_deployment)
            .json_response_with_schema::<EnvironmentDeploymentDto>(
                openapi,
                StatusCode::OK,
                "Decided",
            )
            .error_400(openapi)
            .error_401(openapi)
            .error_403(openapi)
            .error_404(openapi)
            .error_500(openapi)
            .error_503(openapi)
            .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/deployments/{deployment_id}/status")
        .operation_id("studio_environments.get_deployment_status")
        .summary("A deployed release as its cluster reports it now")
        .description(
            "Reads the release's workloads (ready of desired, images) and the hosts its \
             ingresses answer on from the environment's cluster, through the environment's \
             connection. Asked on demand: the cluster is not polled. Name the project with \
             `?project_id=`, or the organization with `?organization_id=`.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("deployment_id", "Deployment id")
        .query_param_typed("organization_id", false, "The organization", "string")
        .query_param_typed("project_id", false, "The project it is of", "string")
        .handler(get_deployment_status)
        .json_response_with_schema::<DeploymentStatusDto>(openapi, StatusCode::OK, "Status")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router = OperationBuilder::get("/studio-environments/v1/deployments/{deployment_id}/logs")
        .operation_id("studio_environments.get_deployment_logs")
        .summary("The end of each container's log of a deployed release")
        .description(
            "Reads the last `lines` lines (200 unless asked, at most 2000) of every container \
             of the release's pods from the environment's cluster, through the environment's \
             connection; for a container that restarted and is not running, also the run \
             before. A container that never started answers with the cluster's reason. Name \
             the project with `?project_id=`, or the organization with `?organization_id=`.",
        )
        .tag(TAG)
        .authenticated()
        .require_license_features::<License>([])
        .path_param("deployment_id", "Deployment id")
        .query_param_typed("organization_id", false, "The organization", "string")
        .query_param_typed("project_id", false, "The project it is of", "string")
        .query_param_typed("lines", false, "Lines of each log, from its end", "integer")
        .handler(get_deployment_logs)
        .json_response_with_schema::<DeploymentLogsDto>(openapi, StatusCode::OK, "Logs")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    // A project's images, the organization's registries, readiness,
    // namespace assignments and a build's plan (ADR-0062).
    router = images_routes::register(router, openapi);
    router = infra_routes::register(router, openapi);
    // One build, one deployment, an environment's secret keys (docs/mcp.md).
    router = pipeline_routes::register(router, openapi);
    router = path_routes::register(router, openapi);

    router.layer(Extension(Environments(service)))
}
