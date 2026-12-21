//! Scope every operation to a registered project source.
use super::*;
use serde_json::{Value, json};
use studio_kit_ports::org::{IDENTITY_INSTANCE_ID, OrgAuthority};
use toolkit::client_hub::{ClientHub, ClientScope};

#[derive(Clone)]
struct ReviewHub(Arc<ClientHub>);

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct StudioPullInput {
    pub project_id: Uuid,
    pub source: Option<String>,
    pub number: Option<i64>,
    pub page: Option<u32>,
    pub sha: Option<String>,
    pub style: Option<String>,
    pub event: Option<String>,
    pub body: Option<String>,
    pub merge_through_studio: Option<bool>,
}
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct StudioPullAnswer {
    pub merge_through_studio: bool,
    pub can_manage: bool,
    pub result: Value,
}

fn denied() -> CanonicalError {
    StudioConnectorError::permission_denied()
        .with_reason("PULL_REQUEST_ACCESS_DENIED")
        .create()
}
fn invalid() -> CanonicalError {
    StudioConnectorError::invalid_argument()
        .with_constraint("Required pull request arguments are missing or invalid")
        .create()
}
fn failure(e: anyhow::Error) -> CanonicalError {
    source_refusal("pull request", SourceRefusal::Unavailable(e))
}

async fn execute(
    hub: &ClientHub,
    svc: &ConnectorService,
    ctx: &SecurityContext,
    input: StudioPullInput,
    op: &str,
) -> ApiResult<JsonBody<StudioPullAnswer>> {
    let project = input.project_id;
    let reached = studio_kit_ports::reach::reach(hub, ctx, project)
        .await
        .map_err(|_| denied())?;
    crate::organizations::project_settings::read(
        svc.account_management(),
        reached.caller(),
        project,
    )
    .await
    .map_err(|_| denied())?;
    let org = studio_kit_ports::reach::reach_organization_of(hub, ctx, project)
        .await
        .map_err(|_| denied())?;
    let can_manage =
        match hub.get_scoped::<dyn OrgAuthority>(&ClientScope::gts_id(IDENTITY_INSTANCE_ID)) {
            Ok(auth) => auth.may_dispose(ctx, org.tenant()).await,
            Err(_) => false,
        };
    // Keep the administrative grant outside the member-editable project config.
    let key = format!("studio-merge-through-{project}");
    if op == "policy_set" {
        if !can_manage {
            return Err(denied());
        }
        let enabled = input.merge_through_studio.ok_or_else(invalid)?;
        svc.keep_platform_secret(&key, if enabled { "true" } else { "false" })
            .await
            .map_err(failure)?;
    }
    let enabled = svc.platform_secret(&key).await.map_err(failure)?.as_deref() == Some("true");
    let answer = |result| {
        Ok(Json(StudioPullAnswer {
            merge_through_studio: enabled,
            can_manage,
            result,
        }))
    };
    if matches!(op, "policy" | "policy_set") {
        return answer(Value::Null);
    }
    if op == "list" {
        let sources = crate::project_sources::read(svc.account_management().as_ref(), ctx, project)
            .await
            .ok_or_else(denied)?;
        let mut items = Vec::new();
        let mut repositories = Vec::new();
        let mut failed = Vec::new();
        for src in sources {
            let Ok((driver, auth)) = svc.source_connection(ctx, project, &src).await else {
                failed.push(src.dir);
                continue;
            };
            let Some(host) = driver.review_host() else {
                continue;
            };
            repositories
                .push(json!({"source":src.dir,"repo":src.full_path,"provider":driver.provider()}));
            let Ok(rows) = driver
                .list_pull_requests(
                    &auth,
                    &src.full_path,
                    None,
                    input.page.unwrap_or(1).max(1),
                    20,
                )
                .await
            else {
                failed.push(src.dir);
                continue;
            };
            for row in rows {
                let checks = match row.head_sha.as_deref() {
                    Some(sha) => host.commit_statuses(&auth, &src.full_path, sha).await.ok(),
                    None => None,
                };
                items.push(json!({"source":src.dir,"provider":driver.provider(),"number":row.number,"title":row.title,"state":row.state,"author":row.author,"updated":row.updated_at,"reviewers":row.requested_reviewers,"checks":checks,"url":row.url,"sha":row.head_sha}));
            }
        }
        return answer(json!({"items":items,"unavailable":failed,"sources":repositories}));
    }
    let source = input.source.as_deref().ok_or_else(invalid)?;
    let n = input.number.filter(|n| *n > 0).ok_or_else(invalid)?;
    let src = svc
        .project_source(ctx, project, source)
        .await
        .map_err(|e| source_refusal(source, e))?;
    let (driver, auth) = svc
        .source_connection(ctx, project, &src)
        .await
        .map_err(failure)?;
    let host = driver
        .review_host()
        .ok_or_else(|| failure(anyhow::anyhow!("This host does not support review")))?;
    let repo = &src.full_path;
    let mut detail = host
        .pull_request_get(&auth, repo, n)
        .await
        .map_err(failure)?;
    let sha = detail["sha"].as_str().ok_or_else(invalid)?.to_owned();
    detail["provider"] = json!(driver.provider());
    if op == "merge" && !enabled {
        return Err(StudioConnectorError::failed_precondition()
            .with_precondition_violation(
                source.to_string(),
                format!(
                    "Merge on the host: {}",
                    detail["url"].as_str().unwrap_or_default()
                ),
                "MERGE_THROUGH_STUDIO_DISABLED",
            )
            .create());
    }
    if matches!(op, "review" | "merge") && input.sha.as_deref() != Some(&sha) {
        return Err(failure(anyhow::anyhow!(
            "The head changed. Refresh before continuing."
        )));
    }
    match op {
        "get" => {
            detail["checks"] = host
                .commit_statuses(&auth, repo, &sha)
                .await
                .map_err(failure)?;
            detail["discussion"] = host
                .pull_request_reviews(&auth, repo, n)
                .await
                .map_err(failure)?;
        }
        "diff" => {
            detail["diff"] = host
                .pull_request_diff(&auth, repo, n)
                .await
                .map_err(failure)?;
            if host
                .pull_request_get(&auth, repo, n)
                .await
                .map_err(failure)?["sha"]
                != sha
            {
                return Err(failure(anyhow::anyhow!(
                    "The head changed while reading the diff"
                )));
            }
        }
        "review" => host
            .submit_review(
                &auth,
                repo,
                n,
                &sha,
                input.event.as_deref().ok_or_else(invalid)?,
                input.body.as_deref().unwrap_or_default(),
            )
            .await
            .map_err(failure)?,
        "comment" => host
            .comment(&auth, repo, n, input.body.as_deref().ok_or_else(invalid)?)
            .await
            .map_err(failure)?,
        "merge" => host
            .merge(
                &auth,
                repo,
                n,
                &sha,
                input.style.as_deref().ok_or_else(invalid)?,
            )
            .await
            .map_err(failure)?,
        _ => return Err(invalid()),
    }
    answer(detail)
}
async fn pull_request_list(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(hub): Extension<ReviewHub>,
    Query(input): Query<StudioPullInput>,
) -> ApiResult<JsonBody<StudioPullAnswer>> {
    execute(&hub.0, connectors.get()?, &ctx, input, "list").await
}
async fn pull_request_get(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(hub): Extension<ReviewHub>,
    Query(input): Query<StudioPullInput>,
) -> ApiResult<JsonBody<StudioPullAnswer>> {
    execute(&hub.0, connectors.get()?, &ctx, input, "get").await
}
async fn pull_request_diff(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(hub): Extension<ReviewHub>,
    Query(input): Query<StudioPullInput>,
) -> ApiResult<JsonBody<StudioPullAnswer>> {
    execute(&hub.0, connectors.get()?, &ctx, input, "diff").await
}
async fn pull_request_review(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(hub): Extension<ReviewHub>,
    Json(input): Json<StudioPullInput>,
) -> ApiResult<JsonBody<StudioPullAnswer>> {
    execute(&hub.0, connectors.get()?, &ctx, input, "review").await
}
async fn pull_request_comment(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(hub): Extension<ReviewHub>,
    Json(input): Json<StudioPullInput>,
) -> ApiResult<JsonBody<StudioPullAnswer>> {
    execute(&hub.0, connectors.get()?, &ctx, input, "comment").await
}
async fn pull_request_merge(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(hub): Extension<ReviewHub>,
    Json(input): Json<StudioPullInput>,
) -> ApiResult<JsonBody<StudioPullAnswer>> {
    execute(&hub.0, connectors.get()?, &ctx, input, "merge").await
}
async fn pull_request_policy(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(hub): Extension<ReviewHub>,
    Query(input): Query<StudioPullInput>,
) -> ApiResult<JsonBody<StudioPullAnswer>> {
    execute(&hub.0, connectors.get()?, &ctx, input, "policy").await
}
async fn pull_request_policy_set(
    Extension(ctx): Extension<SecurityContext>,
    Extension(connectors): Extension<Connectors>,
    Extension(hub): Extension<ReviewHub>,
    Json(input): Json<StudioPullInput>,
) -> ApiResult<JsonBody<StudioPullAnswer>> {
    execute(&hub.0, connectors.get()?, &ctx, input, "policy_set").await
}
pub(crate) fn register(
    mut router: Router,
    openapi: &dyn OpenApiRegistry,
    hub: Arc<ClientHub>,
) -> Router {
    router = OperationBuilder::get("/studio-connector/v1/pull-requests/list")
        .operation_id("studio_connector.pull_request_list")
        .summary("List pull requests across project sources, one page per source.")
        .description("Use the registered project source and the caller's reach.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "project id")
        .query_param("page", false, "page")
        .handler(pull_request_list)
        .json_response_with_schema::<StudioPullAnswer>(
            openapi,
            StatusCode::OK,
            "Host result and project policy",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::get("/studio-connector/v1/pull-requests/get")
        .operation_id("studio_connector.pull_request_get")
        .summary("Read a pull request, its reviews and head checks.")
        .description(
            "Read a pull request, its reviews and head checks. The caller must reach the project.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "project id")
        .query_param("source", true, "source")
        .query_param("number", true, "number")
        .handler(pull_request_get)
        .json_response_with_schema::<StudioPullAnswer>(
            openapi,
            StatusCode::OK,
            "Host result and project policy",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::get("/studio-connector/v1/pull-requests/diff")
        .operation_id("studio_connector.pull_request_diff")
        .summary("Read changed files and a bounded patch with the host URL.")
        .description("Use the registered project source and the caller’s reach.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "project id")
        .query_param("source", true, "source")
        .query_param("number", true, "number")
        .handler(pull_request_diff)
        .json_response_with_schema::<StudioPullAnswer>(
            openapi,
            StatusCode::OK,
            "Host result and project policy",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::post("/studio-connector/v1/pull-requests/review")
        .operation_id("studio_connector.pull_request_review")
        .summary("Review the expected head of a pull request.")
        .description(
            "Review the expected head of a pull request. The caller must reach the project.",
        )
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<StudioPullInput>(openapi, "Project and action arguments")
        .handler(pull_request_review)
        .json_response_with_schema::<StudioPullAnswer>(
            openapi,
            StatusCode::OK,
            "Host result and project policy",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::post("/studio-connector/v1/pull-requests/comment")
        .operation_id("studio_connector.pull_request_comment")
        .summary("Add a pull request discussion comment.")
        .description("Add a pull request discussion comment. The caller must reach the project.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<StudioPullInput>(openapi, "Project and action arguments")
        .handler(pull_request_comment)
        .json_response_with_schema::<StudioPullAnswer>(
            openapi,
            StatusCode::OK,
            "Host result and project policy",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::post("/studio-connector/v1/pull-requests/merge")
        .operation_id("studio_connector.pull_request_merge")
        .summary("Merge the expected head when project policy and host protection allow it.")
        .description("Use the registered project source and the caller’s reach.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<StudioPullInput>(openapi, "Project and action arguments")
        .handler(pull_request_merge)
        .json_response_with_schema::<StudioPullAnswer>(
            openapi,
            StatusCode::OK,
            "Host result and project policy",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::get("/studio-connector/v1/pull-requests/policy")
        .operation_id("studio_connector.pull_request_policy")
        .summary("Read the project merge policy and whether the caller may change it.")
        .description("Use the registered project source and the caller’s reach.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "project id")
        .handler(pull_request_policy)
        .json_response_with_schema::<StudioPullAnswer>(
            openapi,
            StatusCode::OK,
            "Host result and project policy",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);
    router = OperationBuilder::post("/studio-connector/v1/pull-requests/policy-set")
        .operation_id("studio_connector.pull_request_policy_set")
        .summary("Allow or disable merging through Studio for this project.")
        .description("Use the registered project source and the caller’s reach.")
        .tag("StudioConnectors")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<StudioPullInput>(openapi, "Project and action arguments")
        .handler(pull_request_policy_set)
        .json_response_with_schema::<StudioPullAnswer>(
            openapi,
            StatusCode::OK,
            "Host result and project policy",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_403(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(ReviewHub(hub)))
}
