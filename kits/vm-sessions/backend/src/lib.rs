//! IDE session operations use the caller's access to the session service.
mod admin;
pub mod boot;
mod discovery;
mod driver;
pub mod egress;
#[cfg(test)]
mod fake;
#[cfg(test)]
mod fake_cloud;
mod gateway;
pub mod image_sync;
mod kubevirt;
mod openstack;
mod probe;
pub mod readiness;
mod security_group;
pub mod settings;

use serde_json::{Map, Value, json};
use studio_kit_ports::mcp::{
    Api, Effect, Run, Tool, ToolFuture, fill_path, object, project_id, required_text,
};

inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

inventory::submit! {
    studio_kit_ports::mcp::ToolSet {
        gear: "studio-session",
        order: 151,
        tools,
    }
}

const SESSION: &str = "/studio-session/v1/sessions/{session_id}";

fn session_input() -> Value {
    object(
        json!({"session_id": {"type": "string", "format": "uuid"}}),
        &["session_id"],
    )
}

fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "ide_session_open",
            description: "Open or reuse a project's IDE. Follow ready_run_id with task_run.",
            input_schema: || {
                object(
                    json!({"project_id": project_id(), "size":{"type":"string"}}),
                    &["project_id"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Custom(open),
        },
        Tool {
            name: "ide_session",
            description: "Read the state of an IDE session you can access.",
            input_schema: session_input,
            effect: Effect::Read,
            experimental: true,
            run: Run::Custom(inspect),
        },
        Tool {
            name: "ide_session_stop",
            description: "Stop the IDE session. Unsaved changes may be lost.",
            input_schema: session_input,
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Custom(stop),
        },
        Tool {
            name: "ide_session_sizes",
            description: "List IDE sizes allowed for the project's organization.",
            input_schema: || object(json!({"project_id": project_id()}), &["project_id"]),
            effect: Effect::Read,
            experimental: true,
            run: Run::Custom(|api, args| {
                Box::pin(async move {
                    let (path, _) =
                        fill_path("/studio-session/v1/workspaces/{project_id}/sizes", args)?;
                    api.get(&path, &[]).await
                })
            }),
        },
    ]
}

// The browser URL is a capability. Project only the fields an agent needs.
fn summary(session: Value) -> Value {
    let mut result = Map::new();
    for key in [
        "id",
        "workspace_id",
        "state",
        "ready_run_id",
        "created_at_epoch_secs",
        "last_seen_epoch_secs",
        "driver",
        "size",
        "stage",
    ] {
        if let Some(value) = session.get(key)
            && (value.is_string() || value.is_number())
        {
            result.insert(key.to_owned(), value.clone());
        }
    }
    Value::Object(result)
}

fn open(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let mut body = json!({"workspace_id": required_text(&args, "project_id")?});
        if args.contains_key("size") {
            body["size"] = json!(required_text(&args, "size")?);
        }
        let session = api.post("/studio-session/v1/sessions", &[], &body).await?;
        Ok(summary(session))
    })
}

fn inspect(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let (path, _) = fill_path(SESSION, args)?;
        Ok(summary(api.get(&path, &[]).await?))
    })
}

fn stop(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let (path, _) = fill_path(SESSION, args)?;
        api.delete(&path, &[]).await?;
        Ok(json!({"stopped": true}))
    })
}

#[test]
fn only_session_progress_reaches_the_agent() {
    let response = json!({"id": "a", "state": "starting", "ready_run_id": "b",
        "url": "private", "sources": ["private"], "stage": {"url": "private"}});
    assert_eq!(
        summary(response),
        json!({"id": "a", "state": "starting", "ready_run_id": "b"})
    );
}
