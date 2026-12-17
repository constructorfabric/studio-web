//! Ship a branch from an agent (docs/mcp.md, "Ship from Claude Code"): build
//! it in an environment, read how the build went, deploy it, and read where
//! the deploy answers -- four calls, each one route or two the portal calls,
//! sent as the signed-in caller, so each is allowed exactly where the REST
//! route allows it.
//!
//! Glasshouse's rule holds here too: a vendor's code never leaves. These
//! tools answer ids, states, causes and the bounded end of a build's log;
//! never a file of the repository. A deploy takes a passed build only: no
//! chart, no images, no uninstall (those stay `deploy_request`'s).

use serde_json::{Map, Value, json};

use studio_kit_ports::mcp::{
    Api, Effect, Run, Tool, ToolError, ToolFuture, fill_path, object, optional_text, project_id,
    required_text,
};

const ENVIRONMENTS: &str = "/studio-environments/v1";

/// How many of a build log's last lines `project_build_status` answers by
/// default and at most, and how many characters at most whatever the lines.
const DEFAULT_LOG_LINES: usize = 40;
const MAX_LOG_LINES: usize = 200;
const MAX_LOG_CHARS: usize = 16_000;

// After the environments gear's own set (110), before the builds list (120).
inventory::submit! {
    studio_kit_ports::mcp::ToolSet {
        gear: "studio-environments",
        order: 111,
        tools,
    }
}

fn id(what: &str) -> Value {
    json!({ "type": "string", "description": what })
}

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "project_build_start",
            description: "Build a branch of the project in an environment's cluster, as \
                Studio's Build button does: answers at once with `build_id`. Follow it with \
                `project_build_status`; a passed build is what `project_deploy` deploys. \
                Refused with the reason `build_plan` gives. Ask your person first.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "environment_id": id("The environment whose cluster builds it and whose registry gets it (`deploy_targets`)."),
                        "ref": id("The branch, tag or commit; the repository's branch when absent."),
                        "branch": id("The branch, when `ref` is not given.")
                    }),
                    &["project_id", "environment_id"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Custom(build_start),
        },
        Tool {
            name: "project_build_status",
            description: "How a build of the project goes: `state` (running, passed, failed, \
                cancelled), `ended`, the failure with its step and `cause` (what fixes it), the \
                steps with their states, and the end of the log of the failed step (else the \
                last one that wrote): `log_lines` lines, 40 unless asked, at most 200. No log \
                once the build's pod is gone (a day after it ended); the state stays.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "build_id": id("The build, as `project_build_start` answered it."),
                        "log_lines": { "type": "integer", "minimum": 0, "maximum": MAX_LOG_LINES,
                            "description": "How many of the log's last lines; 40 unless given." }
                    }),
                    &["project_id", "build_id"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Custom(build_status),
        },
        Tool {
            name: "project_deploy",
            description: "Deploy a passed build of the project to an environment: answers \
                `deployment_id` and its `state`, `queued`, or `awaiting_approval` for a \
                protected environment, which an organization administrator decides. Only a \
                build: to redeploy or uninstall, `deploy_request`. Follow it with \
                `project_deployment_status`. Ask your person first.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "environment_id": id("The environment to deploy to."),
                        "build_id": id("A passed build's id.")
                    }),
                    &["project_id", "environment_id", "build_id"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Custom(deploy),
        },
        Tool {
            name: "project_deployment_status",
            description: "Where a deployment of the project stands: `state` (awaiting_approval, \
                declined, queued, running, succeeded, failed, cancelled), its outcome and \
                `cause` when it failed, and `url`, where the application answers (a preview's \
                or Research's address, else the first host its ingresses answer on). The hosts, \
                workloads and the containers that cannot start come from the cluster now; \
                `cluster` says why when it could not be asked.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "deployment_id": id("The deployment, as `project_deploy` answered it.")
                    }),
                    &["project_id", "deployment_id"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Custom(deployment_status),
        },
    ]
}

/// `POST /builds`'s query and body: the project, the environment and the
/// ref (`ref`, else `branch`), nothing else.
fn build_request(args: &Map<String, Value>) -> Result<(Vec<(String, String)>, Value), ToolError> {
    let project = required_text(args, "project_id")?;
    let environment = required_text(args, "environment_id")?;
    let mut body = json!({ "environment_id": environment });
    if let Some(r) = optional_text(args, "ref").or_else(|| optional_text(args, "branch")) {
        body["ref"] = json!(r);
    }
    Ok((vec![("project_id".to_owned(), project)], body))
}

fn build_start(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let (query, body) = build_request(&args)?;
        let started = api
            .post(&format!("{ENVIRONMENTS}/builds"), &query, &body)
            .await?;
        Ok(json!({
            "build_id": started["build_id"],
            "run_id": started["run_id"],
            "namespace": started["namespace"],
            "ref": body.get("ref").cloned().unwrap_or(Value::Null),
            "next": "project_build_status",
        }))
    })
}

/// The path of `template` with `{name}` filled with the argument, and the
/// project's query.
fn project_path(
    args: &Map<String, Value>,
    template: &str,
    name: &str,
) -> Result<(String, Vec<(String, String)>), ToolError> {
    let project = required_text(args, "project_id")?;
    let value = required_text(args, name)?;
    let (path, _) = fill_path(template, Map::from_iter([(name.to_owned(), json!(value))]))?;
    Ok((path, vec![("project_id".to_owned(), project)]))
}

fn log_lines_of(args: &Map<String, Value>) -> usize {
    args.get("log_lines")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_LOG_LINES, |n| {
            usize::try_from(n).unwrap_or(MAX_LOG_LINES)
        })
        .min(MAX_LOG_LINES)
}

/// The last `lines` lines of `text`, and at most `MAX_LOG_CHARS` of their
/// end; whether anything was left out.
fn tail(text: &str, lines: usize) -> (String, bool) {
    let all: Vec<&str> = text.lines().collect();
    let kept = &all[all.len().saturating_sub(lines)..];
    let mut out = kept.join("\n");
    let mut cut = kept.len() < all.len();
    if out.len() > MAX_LOG_CHARS {
        let mut start = out.len() - MAX_LOG_CHARS;
        while !out.is_char_boundary(start) {
            start += 1;
        }
        out = out[start..].to_owned();
        cut = true;
    }
    (out, cut)
}

/// What a build's log (`GET /builds/{id}/log`) says, bounded: each step's
/// state, and the end of the failed step's log, else of the last step that
/// wrote.
fn log_part(log: &Value, lines: usize) -> Value {
    let steps: &[Value] = log["steps"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let wrote = |s: &&Value| !s["log"].as_str().unwrap_or_default().trim().is_empty();
    let chosen = steps
        .iter()
        .find(|s| s["state"].as_str() == Some("failed"))
        .filter(wrote)
        .or_else(|| steps.iter().rev().find(wrote));
    let states: Vec<Value> = steps
        .iter()
        .map(|s| json!({ "step": s["step"], "state": s["state"] }))
        .collect();
    let mut out =
        json!({ "steps": states, "log_step": Value::Null, "log_tail": "", "log_truncated": false });
    if let Some(step) = chosen {
        let (text, cut) = tail(step["log"].as_str().unwrap_or_default(), lines);
        out["log_step"] = step["step"].clone();
        out["log_tail"] = json!(text);
        out["log_truncated"] = json!(cut);
    }
    out
}

/// A build's record as the status answers it: no images, chart or sources.
fn build_part(build: &Value) -> Value {
    let state = build["status"].as_str().unwrap_or_default();
    json!({
        "build_id": build["build_id"],
        "state": state,
        "ended": matches!(state, "passed" | "failed" | "cancelled"),
        "failure": build["failure"],
        "failure_step": build["failure_step"],
        "cause": build["cause"],
        "commit": build["commit"],
        "ref": build["git_ref"],
        "environment": build["environment"],
        "environment_id": build["environment_id"],
    })
}

fn build_status(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let lines = log_lines_of(&args);
        let (path, query) = project_path(
            &args,
            "/studio-environments/v1/builds/{build_id}",
            "build_id",
        )?;
        let build = api.get(&path, &query).await?;
        let mut out = build_part(&build);
        let log = api.get_answer(&format!("{path}/log"), &query).await?;
        if log.ok() {
            for (k, v) in log_part(&log.body, lines).as_object().into_iter().flatten() {
                out[k] = v.clone();
            }
        } else {
            out["log_tail"] = Value::Null;
            out["log_unavailable"] = json!(if log.status == 404 {
                "the build's pod is gone (or it never ran in a Studio cluster); its state stays"
                    .to_owned()
            } else {
                log.refusal().0
            });
        }
        Ok(out)
    })
}

/// `POST /deployments`'s query and body: a build to an environment, the
/// profile and product left to the server; nothing else is sent.
fn deploy_request(args: &Map<String, Value>) -> Result<(Vec<(String, String)>, Value), ToolError> {
    let project = required_text(args, "project_id")?;
    let environment = required_text(args, "environment_id")?;
    let build = required_text(args, "build_id")?;
    Ok((
        vec![("project_id".to_owned(), project)],
        json!({ "environment_id": environment, "build": build, "profile": "", "product": "" }),
    ))
}

fn deploy(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let (query, body) = deploy_request(&args)?;
        let d = api
            .post(&format!("{ENVIRONMENTS}/deployments"), &query, &body)
            .await?;
        Ok(json!({
            "deployment_id": d["id"],
            "state": d["state"],
            "environment": d["environment_name"],
            "build": d["build"],
            "warnings": d["warnings"],
            "next": "project_deployment_status",
        }))
    })
}

/// A deployment's record and, when the cluster answered, its status: the
/// state, why it failed, and where it answers.
fn deployment_part(record: &Value, cluster: Option<&Value>) -> Value {
    let hosts: Vec<Value> = cluster
        .and_then(|c| c["hosts"].as_array())
        .cloned()
        .unwrap_or_default();
    let url = record["public_url"]
        .as_str()
        .filter(|u| !u.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            hosts
                .first()
                .and_then(Value::as_str)
                .map(|h| format!("https://{h}"))
        });
    json!({
        "deployment_id": record["id"],
        "state": record["state"],
        "outcome": record["outcome"],
        "cause": record["cause"],
        "environment": record["environment_name"],
        "build": record["build"],
        "namespace": record["namespace"],
        "url": url,
        "hosts": hosts,
        "workloads": cluster.map_or(Value::Null, |c| c["workloads"].clone()),
        "problems": cluster.map_or(Value::Null, |c| c["problems"].clone()),
    })
}

fn deployment_status(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let (path, query) = project_path(
            &args,
            "/studio-environments/v1/deployments/{deployment_id}",
            "deployment_id",
        )?;
        let record = api.get(&path, &query).await?;
        // The cluster is asked only for what is or was installed.
        let asked = matches!(
            record["state"].as_str(),
            Some("running" | "succeeded" | "failed")
        );
        if !asked {
            return Ok(deployment_part(&record, None));
        }
        let cluster = api.get_answer(&format!("{path}/status"), &query).await?;
        if cluster.ok() {
            return Ok(deployment_part(&record, Some(&cluster.body)));
        }
        let mut out = deployment_part(&record, None);
        out["cluster"] = json!(cluster.refusal().0);
        Ok(out)
    })
}

#[cfg(test)]
#[path = "mcp_ship_tests.rs"]
mod tests;
