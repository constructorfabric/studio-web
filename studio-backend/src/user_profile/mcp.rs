//! The person's inbox, as MCP tools (`crate::mcp`): everything that waits
//! for them, and the marks they keep on it.
//!
//! Nothing here stores an item. Each [`Source`] reads one kind of fact
//! through the route the portal reads it from -- deploys waiting for an
//! approval, reviews asked of the person, pull requests whose next move is
//! theirs, their background work that failed -- and says what waits. The
//! marks (done, snoozed) are studio-user's own `me/inbox-marks`, the same the
//! portal's Inbox writes, so an item an agent marks done is gone in the
//! browser too. A kit's source is an `InboxToolSource` its gear submits
//! (the Inbox port, `super::port`, ADR-0079 §4); the failed runs are the
//! shell's own.
//!
//! Each item says how to act on it (`act`): the tool to call and its
//! arguments, so an agent goes from the list to the action.
//!
//! What Search and People find through the kits (`super::kit_ports`) is
//! here too: `me_search` and `me_work_signals` send the portal's requests
//! of `GET /me/search` and `GET /me/work-signals` as the caller, so an agent
//! is answered what the screens are, within the same limits.

use serde_json::{Map, Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::port::{InboxScope, InboxToolSource, ToolItemsFuture, list_or_none, text, tool_sources};
use crate::mcp::sdk::{
    Api, Effect, Run, Tool, ToolError, ToolFuture, fill_path, object, optional_text, required_text,
};

/// The route `me_work_signals` reads.
const WORK_SIGNALS: &str = "/studio-user/v1/me/work-signals";

const WORKSPACE_TYPE: &str = "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.workspace.v1~";

/// How long a failed run stays in the inbox; past it, `task_run` and the
/// portal's Background work have it.
const RUN_DAYS: i64 = 7;

/// Pages of a listing read at most, so a cursor that never ends cannot hang
/// a tool call.
const MAX_PAGES: usize = 20;

// The shell's own source: the person's failed background work.
inventory::submit! {
    InboxToolSource {
        kind: "run",
        gear: "studio-user",
        order: 40,
        describes: "your background work that failed in the last 7 days, an undelivered \
            notification among it",
        read: runs,
    }
}

/// What the registered sources' items are, `"<what> (`<id>`)"`, lowest
/// `order` first: the kits' words, so the core names no kit's source.
fn listed(mut sources: Vec<(u16, &'static str, &'static str)>) -> String {
    sources.sort_by_key(|(order, id, _)| (*order, *id));
    sources
        .into_iter()
        .map(|(_, id, what)| format!("{what} (`{id}`)"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The `inbox` tool's description, with the kinds of item registered in
/// this build (`InboxToolSource`).
fn inbox_description() -> &'static str {
    static TEXT: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        let kinds = listed(
            studio_kit_ports::inbox::tool_sources()
                .map(|s| (s.order, s.kind, s.describes))
                .collect(),
        );
        Box::leak(
            format!(
                "Everything that waits for you in one organization, as the portal's Inbox \
                 lists it: {kinds}. Each item has a `key`, a `title`, its `project_id` when it \
                 has one, and `act`: the tool to call to act on it and its arguments. Items \
                 you marked done or snoozed (`inbox_mark`) are left out unless \
                 `include_hidden`; `errors` names a source that could not be read."
            )
            .into_boxed_str(),
        )
    })
}

/// The `me_inbox` tool's description, with the sources registered in this
/// build (`InboxSource`).
fn me_inbox_description() -> &'static str {
    static TEXT: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        let sources = listed(
            studio_kit_ports::inbox::sources()
                .map(|s| (s.order, s.id, s.describes))
                .collect(),
        );
        Box::leak(
            format!(
                "Your Inbox as the server composes it (`GET /studio-user/v1/me/inbox`, \
                 ADR-0068 §6), across every workspace of your organizations, overdue first: \
                 {sources}; and what the installed kits' own sources say waits on you, each \
                 of those with its `kit`. Each item names its `source` and carries the \
                 source's record; `unread` names a source that could not be read. `view: \
                 hidden` lists what you marked done or snoozed instead. `inbox` lists more \
                 kinds of item for one organization."
            )
            .into_boxed_str(),
        )
    })
}

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "inbox",
            description: inbox_description(),
            input_schema: || {
                object(
                    json!({
                        "organization_id": { "type": "string",
                            "description": "The organization: the id in the portal's address of it." },
                        "include_hidden": { "type": "boolean",
                            "description": "Also list the items marked done or snoozed, each with its `mark`." }
                    }),
                    &["organization_id"],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Custom(inbox),
        },
        Tool {
            name: "me_inbox",
            description: me_inbox_description(),
            input_schema: || {
                object(
                    json!({
                        "view": { "type": "string", "enum": ["open", "hidden"] },
                        "offset": { "type": "integer", "minimum": 0 },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200,
                            "description": "Items per page. Default 50." }
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-user/v1/me/inbox"),
        },
        Tool {
            name: "inbox_mark",
            description: "Mark one inbox item by its `key` from `inbox`: `done` hides it until \
                its fact changes (a pull request's key carries when it last changed, so new \
                activity is a new item), `snoozed` hides it until `until` (RFC 3339), `open` \
                clears the mark. The mark is yours and shows in the portal too; the fact \
                itself is not changed -- act on it with the tool its `act` names.",
            input_schema: || {
                object(
                    json!({
                        "item_key": { "type": "string", "description": "The item's `key` from `inbox`." },
                        "state": { "type": "string", "enum": ["done", "snoozed", "open"] },
                        "until": { "type": "string", "description": "When a snooze ends, RFC 3339." }
                    }),
                    &["item_key", "state"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-user/v1/me/inbox-marks",
                query: &[],
            },
        },
        Tool {
            name: "me_search",
            description: "What the kits' searches find for your words in one organization, as \
                the portal's Search lists it below the workspaces and projects it finds by name \
                (`GET /studio-user/v1/me/search`): every search provider whose kit applies to \
                the organization is asked for `text`, as you, and the hits come back together, \
                each provider's most relevant first. Each hit names its `provider`, its `kind` \
                (`repository`, `file`, `issue`, `pull_request`, `commit`, `comment`, `person`), \
                its `title` and `detail`, its `url` on its host, and the `project_id` and \
                `path` where it opens. Text of fewer than two letters asks nobody, so a call \
                without `text` says which providers apply (`providers`; none: no kit there \
                searches). `unread` names a provider that could not be read: what it holds is \
                not known, never nothing.",
            input_schema: || {
                object(
                    json!({
                        "organization_id": { "type": "string",
                            "description": "The organization: the id in the portal's address of it. Absent: your home organization." },
                        "text": { "type": "string",
                            "description": "What to look for, at least two letters." },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200,
                            "description": "The most hits each provider answers. Default 20." }
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-user/v1/me/search"),
        },
        Tool {
            name: "me_work_signals",
            description: "Where people work on an organization's projects, as the kits that \
                apply there know it and the portal's People shows it \
                (`GET /studio-user/v1/me/work-signals`): for each project in `project_ids`, \
                in the order given, its open pull requests (`open_pull_requests`, each with \
                whom it waits on) and what happened in it (`events`: checks and comments, \
                newest first), from every registration whose kit applies to the organization, \
                read as you. At most 50 projects in one call; more is refused. Without \
                `project_ids` nothing is read and `providers` says which registrations apply \
                (none: no kit there knows). A part that could not be read is in the \
                project's `unread`: what it holds is not known, never nothing.",
            input_schema: || {
                object(
                    json!({
                        "organization_id": { "type": "string",
                            "description": "The organization: the id in the portal's address of it. Absent: your home organization." },
                        "project_ids": { "type": "array", "items": { "type": "string" }, "maxItems": 50,
                            "description": "The projects, each by the id in the portal's address of it; at most 50." }
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Custom(work_signals),
        },
    ]
}

/// `me_work_signals`: the route's one request, the ids sent as the portal
/// sends them.
fn work_signals(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let query = work_signals_query(&args)?;
        api.get(WORK_SIGNALS, &query).await
    })
}

/// The query of `me_work_signals`: the organization as given, the projects
/// comma-separated, as the route reads them and the portal sends them. The
/// route trims them, drops repeats and refuses more than 50.
fn work_signals_query(args: &Map<String, Value>) -> Result<Vec<(String, String)>, ToolError> {
    let not_a_list = || ToolError::new("`project_ids` is a list of project ids");
    let ids: Vec<&str> = match args.get("project_ids") {
        None | Some(Value::Null) => Vec::new(),
        // Comma-separated, as the route takes it.
        Some(Value::String(s)) => vec![s.as_str()],
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| v.as_str().ok_or_else(not_a_list))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(not_a_list()),
    };
    let mut query = Vec::new();
    if let Some(organization_id) = optional_text(args, "organization_id") {
        query.push(("organization_id".to_owned(), organization_id));
    }
    let projects = ids.join(",");
    if !projects.trim().is_empty() {
        query.push(("project_ids".to_owned(), projects));
    }
    Ok(query)
}

fn inbox(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let organization_id = required_text(&args, "organization_id")?;
        let include_hidden = args
            .get("include_hidden")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let workspaces = workspaces_of(&api, &organization_id).await?;
        let mut me = vec![api.who().to_owned()];
        if let Ok(profile) = api.get("/studio-user/v1/me", &[]).await
            && let Some(id) = profile["id"].as_str()
        {
            me.push(id.to_owned());
        }
        me.retain(|s| !s.is_empty());
        let scope = InboxScope {
            organization_id,
            workspaces,
            me,
            now: OffsetDateTime::now_utc(),
        };
        let sources = tool_sources();
        let reads = sources.iter().map(|s| (s.read)(api.clone(), scope.clone()));
        let answers = futures_util::future::join_all(reads).await;
        let mut items = Vec::new();
        let mut errors = Vec::new();
        for (source, answer) in sources.iter().zip(answers) {
            match answer {
                Ok(found) => items.extend(found),
                Err(e) => errors.push(json!({ "source": source.kind, "error": e.0 })),
            }
        }
        let marks = api
            .get("/studio-user/v1/me/inbox-marks", &[])
            .await
            .map(|m| m["items"].clone())
            .unwrap_or(Value::Null);
        Ok(merge(items, &marks, scope.now, include_hidden, errors))
    })
}

/// The organization's workspaces, every page of them.
async fn workspaces_of(api: &Api, organization_id: &str) -> Result<Vec<String>, ToolError> {
    let (path, _) = fill_path(
        "/account-management/v1/tenants/{id}/children",
        json!({ "id": organization_id })
            .as_object()
            .cloned()
            .unwrap_or_default(),
    )?;
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut query = vec![("limit".to_owned(), "200".to_owned())];
        if let Some(c) = &cursor {
            query.push(("cursor".to_owned(), c.clone()));
        }
        let page = api.get(&path, &query).await?;
        for t in page["items"].as_array().into_iter().flatten() {
            if t["tenant_type"].as_str() == Some(WORKSPACE_TYPE)
                && let Some(id) = t["id"].as_str()
            {
                out.push(id.to_owned());
            }
        }
        cursor = page["page_info"]["next_cursor"]
            .as_str()
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    Ok(out)
}

fn runs(api: Api, scope: InboxScope) -> ToolItemsFuture {
    Box::pin(async move {
        let list = list_or_none(
            &api,
            "/studio-tasks/v1/runs",
            &[
                ("state".to_owned(), "failed".to_owned()),
                ("limit".to_owned(), "100".to_owned()),
            ],
        )
        .await?;
        Ok(run_items(&list["items"], &scope.me, scope.now))
    })
}

/* ── The facts as items: pure, so they are tested without a server ── */

fn run_items(list: &Value, me: &[String], now: OffsetDateTime) -> Vec<Value> {
    let since = now - time::Duration::days(RUN_DAYS);
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|r| text(r, "state") == "failed")
        .filter(|r| me.is_empty() || me.iter().any(|m| m.as_str() == text(r, "requested_by")))
        .filter(|r| {
            let at = r["finished_at"].as_str().unwrap_or(text(r, "updated_at"));
            OffsetDateTime::parse(at, &Rfc3339).is_ok_and(|t| t >= since)
        })
        .map(|r| {
            let title = if text(r, "task_type") == "notify.deliver" {
                "A notification was not delivered".to_owned()
            } else {
                format!("{} failed", text(r, "task_type"))
            };
            let detail = text(r, "last_error").lines().next().unwrap_or_default();
            let ended = r["finished_at"]
                .as_str()
                .map_or_else(|| r["updated_at"].clone(), |s| json!(s));
            json!({
                "source": "run",
                "key": format!("run:{}@{}", text(r, "id"), text(r, "updated_at")),
                "title": title,
                "detail": detail,
                "at": ended,
                "act": { "tool": "task_run", "arguments": { "id": r["id"] } }
            })
        })
        .collect()
}

/// Whether `mark` hides its item at `now`: done does, a snooze until it
/// runs out, `open` never.
fn hides(mark: &Value, now: OffsetDateTime) -> bool {
    match text(mark, "state") {
        "done" => true,
        "snoozed" => mark["until"]
            .as_str()
            .and_then(|u| OffsetDateTime::parse(u, &Rfc3339).ok())
            .is_some_and(|u| u > now),
        _ => false,
    }
}

/// The items with the marks applied, overdue first and then in source order.
fn merge(
    items: Vec<Value>,
    marks: &Value,
    now: OffsetDateTime,
    include_hidden: bool,
    errors: Vec<Value>,
) -> Value {
    let mut open = Vec::new();
    let mut hidden = 0u32;
    for mut item in items {
        let mark = marks
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| m["item_key"] == item["key"]);
        if let Some(m) = mark.filter(|m| hides(m, now)) {
            hidden += 1;
            if !include_hidden {
                continue;
            }
            item["mark"] = json!({ "state": m["state"], "until": m["until"] });
        }
        open.push(item);
    }
    // Stable: within each half the sources keep their order.
    open.sort_by_key(|i| !i["overdue"].as_bool().unwrap_or(false));
    json!({ "items": open, "hidden": hidden, "errors": errors })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::sdk::request_of;

    fn at(s: &str) -> OffsetDateTime {
        OffsetDateTime::parse(s, &Rfc3339).unwrap()
    }

    /// The tools say what waits as the registered sources say it, each by
    /// its id: the core names no kit's source.
    #[test]
    fn the_inbox_tools_describe_the_registered_sources() {
        let tools = tools();
        let described = |name: &str| {
            tools
                .iter()
                .find(|t| t.name == name)
                .map(|t| t.description)
                .unwrap()
        };
        let inbox = described("inbox");
        for s in studio_kit_ports::inbox::tool_sources() {
            let said = format!("{} (`{}`)", s.describes, s.kind);
            assert!(inbox.contains(&said), "{said} is not in: {inbox}");
        }
        assert!(inbox.contains("(`run`)"), "the shell's own kind: {inbox}");
        let me_inbox = described("me_inbox");
        for s in studio_kit_ports::inbox::sources() {
            let said = format!("{} (`{}`)", s.describes, s.id);
            assert!(me_inbox.contains(&said), "{said} is not in: {me_inbox}");
        }
    }

    #[test]
    fn only_the_caller_s_recent_failed_runs_are_in_the_inbox() {
        let now = at("2026-11-06T12:00:00Z");
        let items = run_items(
            &json!([
                { "id": "1", "state": "failed", "task_type": "notify.deliver", "requested_by": "me",
                  "updated_at": "2026-11-06T00:00:00Z", "last_error": "401\nmore" },
                { "id": "2", "state": "failed", "task_type": "x.y", "requested_by": "other",
                  "updated_at": "2026-11-06T00:00:00Z" },
                { "id": "3", "state": "failed", "task_type": "x.y", "requested_by": "me",
                  "updated_at": "2026-11-06T00:00:00Z", "finished_at": "2026-10-01T00:00:00Z" },
                { "id": "4", "state": "succeeded", "task_type": "x.y", "requested_by": "me",
                  "updated_at": "2026-11-06T00:00:00Z" }
            ]),
            &["me".to_owned()],
            now,
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["title"], "A notification was not delivered");
        assert_eq!(items[0]["detail"], "401");
        assert_eq!(items[0]["act"]["tool"], "task_run");
    }

    #[test]
    fn marks_hide_what_is_done_and_what_is_snoozed_until_it_runs_out() {
        let now = at("2026-11-06T12:00:00Z");
        let items = vec![
            json!({ "key": "a" }),
            json!({ "key": "b" }),
            json!({ "key": "c" }),
            json!({ "key": "d", "overdue": true }),
        ];
        let marks = json!([
            { "item_key": "a", "state": "done" },
            { "item_key": "b", "state": "snoozed", "until": "2026-11-07T00:00:00Z" },
            { "item_key": "c", "state": "snoozed", "until": "2026-11-05T00:00:00Z" }
        ]);
        let out = merge(items.clone(), &marks, now, false, vec![]);
        let keys: Vec<&str> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, vec!["d", "c"]);
        assert_eq!(out["hidden"], 2);
        let all = merge(items, &marks, now, true, vec![json!({"source": "pull"})]);
        assert_eq!(all["items"].as_array().unwrap().len(), 4);
        assert_eq!(all["items"][1]["mark"]["state"], "done");
        assert_eq!(all["errors"][0]["source"], "pull");
    }

    /// Each kind of the `inbox` tool once: here the core's own, in their
    /// order, since the core's tests link no kit. The kinds the product's
    /// kits bring among them are the assembly's to check
    /// (`assembly/src/core_over_kits/`).
    #[test]
    fn every_source_has_its_own_kind() {
        let kinds: Vec<&str> = tool_sources().iter().map(|s| s.kind).collect();
        assert_eq!(kinds, vec!["git-space", "run"]);
    }

    #[test]
    fn the_server_inbox_is_read_with_its_view() {
        let r = request_of(&tools(), "me_inbox", json!({ "view": "hidden" }));
        assert_eq!(r.path, "/studio-user/v1/me/inbox");
        assert_eq!(r.query, vec![("view".to_owned(), "hidden".to_owned())]);
    }

    #[test]
    fn search_is_the_route_s_request_and_reads_nothing_else() {
        let r = request_of(
            &tools(),
            "me_search",
            json!({ "organization_id": "o1", "text": "lib", "limit": 5 }),
        );
        assert_eq!(r.path, "/studio-user/v1/me/search");
        assert_eq!(
            r.query,
            vec![
                ("limit".to_owned(), "5".to_owned()),
                ("organization_id".to_owned(), "o1".to_owned()),
                ("text".to_owned(), "lib".to_owned()),
            ]
        );
        let read_only = |name: &str| {
            tools()
                .iter()
                .find(|t| t.name == name)
                .is_some_and(|t| t.effect == Effect::Read)
        };
        assert!(read_only("me_search") && read_only("me_work_signals"));
    }

    #[test]
    fn the_projects_asked_about_are_sent_as_the_portal_sends_them() {
        let query = |args: Value| work_signals_query(args.as_object().unwrap());
        assert_eq!(
            query(json!({ "organization_id": "o1", "project_ids": ["p1", "p2"] })).unwrap(),
            vec![
                ("organization_id".to_owned(), "o1".to_owned()),
                ("project_ids".to_owned(), "p1,p2".to_owned()),
            ]
        );
        // As the route takes them, comma-separated.
        assert_eq!(
            query(json!({ "project_ids": "p1,p2" })).unwrap(),
            vec![("project_ids".to_owned(), "p1,p2".to_owned())]
        );
        // None: the route says which registrations apply and reads nothing.
        assert!(query(json!({ "project_ids": [] })).unwrap().is_empty());
        assert!(query(json!({})).unwrap().is_empty());
        assert!(query(json!({ "project_ids": [1] })).is_err());
        assert!(query(json!({ "project_ids": { "id": "p1" } })).is_err());
    }

    #[test]
    fn a_mark_is_put_as_the_portal_puts_it() {
        let r = request_of(
            &tools(),
            "inbox_mark",
            json!({ "item_key": "deploy:d1", "state": "done" }),
        );
        assert_eq!(r.path, "/studio-user/v1/me/inbox-marks");
        assert_eq!(r.body, json!({ "item_key": "deploy:d1", "state": "done" }));
    }
}
