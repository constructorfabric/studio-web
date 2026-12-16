//! The routes under `/studio-dependency-map/v1`: a project's dependency map,
//! and one node of it.
//!
//! Every route takes `?project_id=` and first shows that the caller reaches
//! the project (`ProjectReach::project_workspace`). Both are reads, open to
//! whoever reaches the project, and listed in the kit's `permissions.reads`:
//! the public read another kit copies the map through (ADR-0086's share,
//! #1214). The map is read from the project's sources at the commits the
//! last sync marked (`ProjectSources::synced_tree`, `synced_texts`); a
//! source never synced is listed and says so.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::Query;
use axum::{Extension, Router};
use serde::Deserialize;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::project::{ProjectReach, ProjectSources};

use crate::map::{self, DependencyMapDto, DependencyMapNodeDetailDto, RepoInput, Synced};

#[resource_error(gts_id!("cf.studio._.dependency_map.v1~"))]
pub struct DependencyMapError;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// Projects whose map is kept, at most: past it the cache starts over.
const MAX_CACHED: usize = 128;

pub struct State {
    pub hub: Arc<ClientHub>,
    /// Each project's map, keyed by its sources and their synced commits.
    cache: Mutex<HashMap<Uuid, (String, Arc<DependencyMapDto>)>>,
}

impl State {
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self {
            hub,
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn cached(&self, project: Uuid, key: &str) -> Option<Arc<DependencyMapDto>> {
        let cache = self.cache.lock().ok()?;
        cache
            .get(&project)
            .filter(|(k, _)| k == key)
            .map(|(_, m)| Arc::clone(m))
    }

    fn keep(&self, project: Uuid, key: String, map: Arc<DependencyMapDto>) {
        if let Ok(mut cache) = self.cache.lock() {
            if cache.len() >= MAX_CACHED && !cache.contains_key(&project) {
                cache.clear();
            }
            cache.insert(project, (key, map));
        }
    }
}

#[derive(Deserialize)]
pub struct MapQuery {
    pub project_id: String,
}

#[derive(Deserialize)]
pub struct NodeQuery {
    pub project_id: String,
    pub id: String,
}

fn invalid(field: &str, why: impl Into<String>) -> CanonicalError {
    DependencyMapError::invalid_argument()
        .with_field_violation(field, why.into(), "INVALID")
        .create()
}

fn unavailable(why: impl Into<String>) -> CanonicalError {
    CanonicalError::service_unavailable()
        .with_detail(why.into())
        .create()
}

/// The project, after showing the caller reaches it: one answer for a project
/// that does not exist and one that is not theirs.
async fn reach(st: &State, ctx: &SecurityContext, raw: &str) -> ApiResult<Uuid> {
    let project_id = Uuid::parse_str(raw.trim())
        .map_err(|_| invalid("project_id", format!("`{}` is not a uuid", raw.trim())))?;
    let docs = st
        .hub
        .get::<dyn ProjectReach>()
        .map_err(|_| unavailable("the documents gear is not part of this deployment"))?;
    docs.project_workspace(ctx, project_id)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?
        .ok_or_else(|| {
            DependencyMapError::not_found("no such project, or not one the caller reaches")
                .with_resource("project")
                .create()
        })?;
    Ok(project_id)
}

/// The project's map: from the cache while its sources' synced commits are
/// unchanged, else read from them.
pub async fn project_map(
    st: &State,
    ctx: &SecurityContext,
    project_id: Uuid,
) -> ApiResult<Arc<DependencyMapDto>> {
    let port = st
        .hub
        .get::<dyn ProjectSources>()
        .map_err(|_| unavailable("the project's sources are not readable in this deployment"))?;
    let sources = port.sources(ctx, project_id).await.unwrap_or_default();
    let mut trees = Vec::with_capacity(sources.len());
    for source in sources {
        let tree = match port.synced_tree(ctx, project_id, &source.dir).await {
            Ok(tree) => tree,
            Err(error) => {
                tracing::warn!(%project_id, source = %source.dir, error = %format!("{error:#}"), "dependency map: a source's tree could not be read");
                None
            }
        };
        trees.push((source, tree));
    }
    let key = trees
        .iter()
        .map(|(s, t)| {
            format!(
                "{}={}@{}",
                s.dir,
                s.full_path,
                t.as_ref().map_or("-", |t| t.commit.as_str())
            )
        })
        .collect::<Vec<_>>()
        .join(";");
    if let Some(hit) = st.cached(project_id, &key) {
        return Ok(hit);
    }
    let mut inputs = Vec::with_capacity(trees.len());
    for (source, tree) in trees {
        let synced = match tree {
            Some(tree) => {
                let paths = map::to_read(&tree.files);
                let mut texts: std::collections::BTreeMap<String, String> = port
                    .synced_texts(ctx, project_id, &source.dir, &tree.commit, &paths)
                    .await
                    .unwrap_or_else(|error| {
                        tracing::warn!(%project_id, source = %source.dir, error = %format!("{error:#}"), "dependency map: a source's files could not be read");
                        Vec::new()
                    })
                    .into_iter()
                    .collect();
                // What else to read: the files the pipelines include (a few levels
                // down), the front ends' endpoint and API files.
                for _ in 0..3 {
                    let more = map::read_next(&tree.files, &texts);
                    if more.is_empty() {
                        break;
                    }
                    match port
                        .synced_texts(ctx, project_id, &source.dir, &tree.commit, &more)
                        .await
                    {
                        Ok(read) if !read.is_empty() => texts.extend(read),
                        Ok(_) => break,
                        Err(error) => {
                            tracing::warn!(%project_id, source = %source.dir, error = %format!("{error:#}"), "dependency map: a source's further files could not be read");
                            break;
                        }
                    }
                }
                Some(Synced {
                    commit: tree.commit,
                    files: tree.files,
                    texts,
                })
            }
            None => None,
        };
        inputs.push(RepoInput {
            dir: source.dir,
            full_path: source.full_path,
            synced,
        });
    }
    let built = Arc::new(map::build(&project_id.to_string(), &inputs));
    st.keep(project_id, key, Arc::clone(&built));
    Ok(built)
}

async fn get_map(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<MapQuery>,
) -> ApiResult<JsonBody<DependencyMapDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let built = project_map(&st, &ctx, project_id).await?;
    Ok(Json((*built).clone()))
}

async fn get_node(
    Extension(ctx): Extension<SecurityContext>,
    Extension(st): Extension<Arc<State>>,
    Query(q): Query<NodeQuery>,
) -> ApiResult<JsonBody<DependencyMapNodeDetailDto>> {
    let project_id = reach(&st, &ctx, &q.project_id).await?;
    let id = q.id.trim();
    if id.is_empty() {
        return Err(invalid("id", "a node id is required"));
    }
    let built = project_map(&st, &ctx, project_id).await?;
    built.detail(id).map(Json).ok_or_else(|| {
        DependencyMapError::not_found(format!("the project's map has no node `{id}`"))
            .with_resource("node")
            .create()
    })
}

pub fn register_routes(router: Router, openapi: &dyn OpenApiRegistry, state: Arc<State>) -> Router {
    let router = OperationBuilder::get("/studio-dependency-map/v1/map")
        .operation_id("studio_dependency_map.get_map")
        .summary("A project's dependency map, read from its repositories and documents")
        .description(
            "What the project is (the first README's title and paragraph, and the documents \
             beside it), an `overview` of it in a few lines (its parts, how they are built and \
             deployed, environments, infrastructure, links between repositories), its \
             repositories, and what they hold: services, apps and libraries (directories with a \
             package manifest or a Dockerfile, or built by a multi-target Dockerfile), Helm \
             charts, CI pipelines (a root pipeline with the files it includes) and compose \
             files; project-wide, the shared CI definitions the pipelines include and the \
             infrastructure the parts need. Edges: `contains` (repository to node), \
             `depends-on` (a unit's manifest names another unit's package or path, its \
             Dockerfile builds FROM another unit's image, a compose `depends_on`; a chart's \
             `file://` dependency), `deployed-by` (a unit to the chart whose values name its \
             image, the compose file that builds or runs it, the pipeline that names its \
             directory or Dockerfile, the shared CI definition whose inputs name it; a chart \
             to the pipeline that names it), `includes` (pipeline to shared CI definition), \
             `uses` (a unit, chart or compose file to the infrastructure it needs), `calls` (a \
             unit to the unit serving an API it calls, `inferred` when only the name says \
             so). Each node \
             says what building it makes (`built_as`) and how it is built and deployed \
             (`how`), with its files, environments and infrastructure. Read at the commits the \
             last sync marked; a source not synced yet is listed with `synced: false`. \
             Deterministic: the same files give the same map.",
        )
        .tag("StudioDependencyMap")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(get_map)
        .json_response_with_schema::<DependencyMapDto>(openapi, StatusCode::OK, "The map")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-dependency-map/v1/node")
        .operation_id("studio_dependency_map.get_node")
        .summary("One node of a project's dependency map, with its edges and neighbours")
        .description(
            "The node `id` (as the map names it: `repo:<repo>`, `unit:<repo>:<dir>`, \
             `chart:<repo>:<dir>`, `pipeline:<repo>:<file>`, `compose:<repo>:<file>`, \
             `ci:<definition>[@<version>]`, `infra:<kind>`), every edge at it in either \
             direction, and the nodes at their other ends.",
        )
        .tag("StudioDependencyMap")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .query_param("id", true, "The node's id")
        .handler(get_node)
        .json_response_with_schema::<DependencyMapNodeDetailDto>(
            openapi,
            StatusCode::OK,
            "The node",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(state))
}
