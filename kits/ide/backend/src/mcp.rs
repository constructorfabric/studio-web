//! The coding agent in a project's IDE session, as MCP tools (`studio_kit_ports::mcp`,
//! ADR-0082): an agent outside Studio -- Claude Code on a developer's laptop
//! -- asks the agent the project's IDE runs, the one adapted to the project's
//! code and tools, and reads its answer.
//!
//! `ide_agent_ask` starts a turn and waits for it up to the timeout;
//! `ide_agent_wait` waits on a turn still running. Both go through the
//! studio-theia routes as the caller, like every tool.

use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use studio_kit_ports::mcp::{
    Api, Effect, Run, Tool, ToolError, ToolFuture, fill_path, object, optional_text, pause,
    project_id, required_text,
};

/// The tool that asks the agent, counted per person and hour (`lib.rs`'s
/// `ToolLimit`).
pub const ASK: &str = "ide_agent_ask";

const RUNS: &str = "/studio-theia/v1/agent-runs";
const RUN: &str = "/studio-theia/v1/agent-runs/{run_id}";

/// How long one call waits at most: under the gateway's 30-second cut.
const MAX_WAIT_SECS: u64 = 25;
const _: () = assert!(MAX_WAIT_SECS + 5 <= 30);
const POLL: Duration = Duration::from_secs(3);

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: ASK,
            description: "Ask the coding agent in the project's live IDE session: the agent the \
                project's developers chat with in the IDE, working on the project's own checkout \
                with its tools and instructions. It runs as you, with your Studio access. Answers \
                when it finishes or after `timeout_seconds` (25 at most): `done` with the run \
                (`answer`, the `steps` it took, `thread_id`), or `done: false` and `run_id` to \
                wait on with `ide_agent_wait`. Pass the `thread_id` of an earlier answer to \
                continue that conversation. `sandbox`: `read-only` (default) to ask, \
                `workspace-write` to let it change files in the session's checkout. The project \
                needs a live IDE session: open its IDE once if Studio says there is none.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "prompt": { "type": "string",
                            "description": "The question or task, as you would write it in the IDE's chat." },
                        "thread_id": { "type": "string",
                            "description": "Continue this conversation (from an earlier answer)." },
                        "sandbox": { "type": "string", "enum": ["read-only", "workspace-write"],
                            "description": "read-only (default) or workspace-write." },
                        "timeout_seconds": timeout_schema(),
                    }),
                    &["project_id", "prompt"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Custom(ide_agent_ask),
        },
        Tool {
            name: "ide_agent_wait",
            description: "Wait until a run of the project's IDE agent ends, up to \
                `timeout_seconds` (25 at most), and answer `done` with the run: `answer` and \
                `steps` when it is `done`, `error` when it `failed`. Not ended by then: \
                `done: false` and the run as it is; call again. Only the person who asked reads \
                a run, and a restarted session has forgotten its runs.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "run_id": { "type": "string" },
                        "timeout_seconds": timeout_schema(),
                    }),
                    &["project_id", "run_id"],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Custom(ide_agent_wait),
        },
        Tool {
            name: "ide_download_request",
            description: "Ask to download one file out of your live IDE session on the project \
                (#1305). Studio reads and checks it (no directory, no archive, within the \
                organization's limits, see `ide_transfer_limits`; not while a request of yours \
                for the same content is pending) and files a request an organization's reviewer \
                approves or declines; content you downloaded before needs a new approval, and \
                the reviewer sees how many times. Once approved, you fetch it once, while the \
                approval holds, from the project's IDE page in Studio; the file never comes \
                back through this tool.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "path": { "type": "string",
                            "description": "The file, relative to the workspace's root." },
                        "reason": { "type": "string", "maxLength": 2000,
                            "description": "Why, for the reviewer." },
                    }),
                    &["project_id", "path"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-theia/v1/transfers/downloads",
                query: &[],
            },
        },
        Tool {
            name: "ide_downloads",
            description: "Download requests out of the organization's IDE sessions: every one \
                for a reviewer (`transfer.review`), your own otherwise. `state`: `pending`, \
                `approved`, `declined` or `served`.",
            input_schema: || {
                object(
                    json!({
                        "organization_id": { "type": "string",
                            "description": "The organization; yours when absent." },
                        "state": { "type": "string",
                            "enum": ["pending", "approved", "declined", "served"] },
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-theia/v1/transfers/downloads"),
        },
        Tool {
            name: "ide_download_decide",
            description: "Approve or decline a pending download out of an IDE session, as the \
                organization's reviewer (`transfer.review`); never your own. A decline says why \
                (`note`). `ide_downloads` shows `already_downloaded` (how many times the person \
                had the same content) and, with `preview` `kept`, `ide_download_preview` reads \
                a text file's beginning.",
            input_schema: || {
                object(
                    json!({
                        "download_id": { "type": "string" },
                        "action": { "type": "string", "enum": ["approve", "decline"] },
                        "note": { "type": "string", "maxLength": 2000 },
                        "organization_id": { "type": "string",
                            "description": "The organization; yours when absent." },
                    }),
                    &["download_id", "action"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-theia/v1/transfers/downloads/{download_id}/decision",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "ide_download_preview",
            description: "Read the beginning (at most 256 KiB) of a pending download's text \
                file, to decide it, as the organization's reviewer (`transfer.review`); never \
                your own request. Recorded in the organization's audit. A binary file has no \
                preview: its path, size, hash and reason are all there is.",
            input_schema: || {
                object(
                    json!({
                        "download_id": { "type": "string" },
                        "organization_id": { "type": "string",
                            "description": "The organization; yours when absent." },
                    }),
                    &["download_id"],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-theia/v1/transfers/downloads/{download_id}/preview"),
        },
        Tool {
            name: "ide_transfer_limits",
            description: "The limits of downloads out of the organization's IDE sessions: the \
                installation's (the ceiling), what the organization's administrators tightened, \
                and what applies (the largest file, requests and bytes a person in 24 hours, how \
                many hours an approval holds, how many days requests are kept).",
            input_schema: || {
                object(
                    json!({
                        "organization_id": { "type": "string",
                            "description": "The organization; yours when absent." },
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-theia/v1/transfer-limits"),
        },
        Tool {
            name: "ide_transfer_limits_set",
            description: "Tighten the limits of downloads out of the organization's IDE \
                sessions, as its administrator (`access.manage`). Each value at most the \
                installation's; one left out keeps it. A null `narrowing` drops the tightening.",
            input_schema: || {
                let value = json!({ "type": "integer", "minimum": 0 });
                object(
                    json!({
                        "organization_id": { "type": "string",
                            "description": "The organization; yours when absent." },
                        "narrowing": {
                            "type": ["object", "null"],
                            "properties": {
                                "max_file_bytes": value,
                                "daily_count": value,
                                "daily_bytes": value,
                                "approval_hours": value,
                                "keep_days": value,
                            },
                            "additionalProperties": false,
                        },
                    }),
                    &["narrowing"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-theia/v1/transfer-limits",
                query: &[],
            },
        },
    ]
}

fn timeout_schema() -> Value {
    json!({ "type": "integer", "minimum": 0, "maximum": MAX_WAIT_SECS,
        "description": "How long to wait, in seconds. Default and most 25." })
}

fn wait_of(args: &Map<String, Value>) -> Duration {
    Duration::from_secs(
        args.get("timeout_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(MAX_WAIT_SECS)
            .min(MAX_WAIT_SECS),
    )
}

fn ended(run: &Value) -> bool {
    matches!(run["status"].as_str(), Some("done" | "failed"))
}

/// The body `ide_agent_ask` sends: the question and how to run it.
fn ask_body(args: &Map<String, Value>) -> Result<Value, ToolError> {
    let mut body = json!({ "prompt": required_text(args, "prompt")? });
    if let Some(thread) = optional_text(args, "thread_id") {
        body["thread_id"] = json!(thread);
    }
    if let Some(sandbox) = optional_text(args, "sandbox") {
        body["sandbox"] = json!(sandbox);
    }
    Ok(body)
}

fn ide_agent_ask(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let project = required_text(&args, "project_id")?;
        let body = ask_body(&args)?;
        // Each question is a model turn on the caller's key: counted per hour.
        api.take(ASK)?;
        let query = vec![("project_id".to_owned(), project)];
        let started = Instant::now();
        let run = api.post(RUNS, &query, &body).await?;
        let run_id = run["run_id"]
            .as_str()
            .ok_or_else(|| ToolError::new("Studio answered no run_id for the question"))?
            .to_owned();
        follow(&api, &run_id, query, run, started, wait_of(&args)).await
    })
}

fn ide_agent_wait(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let project = required_text(&args, "project_id")?;
        let run_id = required_text(&args, "run_id")?;
        let query = vec![("project_id".to_owned(), project)];
        let started = Instant::now();
        let (path, _) = fill_path(RUN, Map::from_iter([("run_id".to_owned(), json!(run_id))]))?;
        let run = api.get(&path, &query).await?;
        follow(&api, &run_id, query, run, started, wait_of(&args)).await
    })
}

/// Read the run until it ends or the wait is up.
async fn follow(
    api: &Api,
    run_id: &str,
    query: Vec<(String, String)>,
    mut run: Value,
    started: Instant,
    wait: Duration,
) -> Result<Value, ToolError> {
    let (path, _) = fill_path(RUN, Map::from_iter([("run_id".to_owned(), json!(run_id))]))?;
    let deadline = started + wait;
    loop {
        if ended(&run) {
            return Ok(answer(true, started, run));
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(answer(false, started, run));
        }
        pause(POLL.min(deadline.saturating_duration_since(now))).await;
        run = api.get(&path, &query).await?;
    }
}

fn answer(done: bool, started: Instant, run: Value) -> Value {
    json!({ "done": done, "waited_seconds": started.elapsed().as_secs(), "run": run })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_with_the_prompt_and_only_the_options_given() {
        let args =
            json!({ "project_id": "p", "prompt": " find it ", "sandbox": "workspace-write" });
        let body = ask_body(args.as_object().unwrap()).unwrap();
        assert_eq!(
            body,
            json!({ "prompt": "find it", "sandbox": "workspace-write" })
        );

        let missing = json!({ "project_id": "p" });
        assert_eq!(
            ask_body(missing.as_object().unwrap()).unwrap_err().0,
            "`prompt` is required"
        );
    }

    #[test]
    fn waits_no_longer_than_the_gateway_allows() {
        let long = json!({ "timeout_seconds": 600 });
        assert_eq!(wait_of(long.as_object().unwrap()), Duration::from_secs(25));
        let short = json!({ "timeout_seconds": 3 });
        assert_eq!(wait_of(short.as_object().unwrap()), Duration::from_secs(3));
        assert_eq!(wait_of(&Map::new()), Duration::from_secs(25));
    }

    #[test]
    fn a_run_ends_when_done_or_failed() {
        assert!(ended(&json!({ "status": "done" })));
        assert!(ended(&json!({ "status": "failed" })));
        assert!(!ended(&json!({ "status": "running" })));
    }

    #[test]
    fn the_ask_tool_writes_and_says_it_is_experimental() {
        let tools = tools();
        let ask = tools.iter().find(|t| t.name == "ide_agent_ask").unwrap();
        assert_eq!(ask.effect, Effect::Write);
        assert!(ask.experimental);
        let wait = tools.iter().find(|t| t.name == "ide_agent_wait").unwrap();
        assert_eq!(wait.effect, Effect::Read);
    }

    #[test]
    fn a_person_may_ask_thirty_questions_an_hour() {
        let limits: Vec<(&str, u32)> = studio_kit_ports::mcp::tool_limits()
            .map(|l| (l.tool, l.per_hour))
            .collect();
        assert!(limits.contains(&("ide_agent_ask", 30)), "{limits:?}");
    }
}
