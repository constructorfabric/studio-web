//! A project's builds, as MCP tools (`crate::mcp`).
//!
//! Every build is recorded here, whoever ran it: Studio in an environment's
//! cluster (`build_start`), a CI workflow, or a desktop. These read the
//! records: status, failure, images and chart. One build by its id, with the
//! infra services its lock resolved, is `build_get`, and the steps of a build
//! Studio runs, read from its pod, are `build_log` (both environments).
//!
//! What happened in a project — its comments and checks, folded by the pull
//! request, issue or document they happened to — is `project_activity`, the
//! Activity screen's read.

use serde_json::{Map, Value, json};

use studio_kit_ports::mcp::{
    Api, Effect, Run, Tool, ToolError, ToolFuture, object, optional_text, project_id, required_text,
};

const NODES: &str = "/studio-artifact-ingest/v1/nodes";
/// The most builds one read lists.
const MAX_BUILDS: u64 = 200;
const DEFAULT_BUILDS: u64 = 20;
const ACTIVITY: &str = "/studio-artifact-ingest/v1/activity";
/// The most events one read takes from the feed: the route's largest page.
const MAX_ACTIVITY: u64 = 200;
/// The route's own page when a read does not say.
const DEFAULT_ACTIVITY: u64 = 100;
/// How many people a document's entry names before "and N more".
const PEOPLE_SHOWN: usize = 5;

/// The project-sources step's tool this gear serves: detach one repository
/// (its own set, right after studio-organizations' sources in `tools/list`).
pub fn source_tools() -> Vec<Tool> {
    vec![Tool {
        name: "project_source_detach",
        description: "Detach one repository from the project: it leaves the project's \
                sources and everything synced from it (issues, pull requests, files, specs' \
                bindings) is forgotten, as one durable run. `clone_url` is the source's, from \
                `project_sources`. Answers `run_id`; read the outcome with `task_run`. Ask \
                your person first: it cannot be undone except by attaching and syncing the \
                repository again.",
        input_schema: || {
            object(
                json!({
                    "project_id": project_id(),
                    "clone_url": { "type": "string", "description": "The source's clone URL." }
                }),
                &["project_id", "clone_url"],
            )
        },
        effect: Effect::Destructive,
        experimental: true,
        run: Run::Post {
            path: "/studio-artifact-ingest/v1/sources/detach",
            query: &["project_id"],
        },
    }]
}

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "build_list",
            description: "The project's builds, newest first: each with `build_id`, `status` \
                (running, passed, failed), `failure` and the stage it failed in, where it ran, \
                the product, commit, images and published chart. A passed build's `build_id` \
                is what `deploy_request` deploys.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_BUILDS,
                            "description": "How many, newest first. Default 20." }
                    }),
                    &["project_id"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Custom(build_list),
        },
        Tool {
            name: "project_activity",
            description: "What happened in the project: its comments and checks folded by the \
                pull request, issue or document they happened to, the most recently active \
                first. Each entry has the `document` (`id`, `kind` pull_request / issue / item / \
                document, `number`, `title`, `repo`, `state`, `url`), how many `events`, the \
                `people` who took part, the first and latest time and the latest comment's \
                opening words. Comments by automation accounts (CI bots, apps, project access \
                tokens) are left out unless `include_bots`. Give `document` (an entry's \
                `document.id`) to read that document's events one by one instead. One page of \
                the feed at a time: the newest `limit` events, folded; `total` is how many the \
                whole feed has. When older events follow, the answer carries `next_cursor`: \
                pass it back as `cursor` (with the same `project_id`) for the next, older page, \
                where a document can come back with its older events. It is absent on the last \
                page, and once the page is older than `since`.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "kind": { "type": "string", "enum": ["comment", "check", "all"],
                            "description": "Only comments, only checks, or both (the default)." },
                        "include_bots": { "type": "boolean",
                            "description": "Keep comments by automation accounts. Default false." },
                        "since": { "type": "string",
                            "description": "Only what happened on or after this day, `YYYY-MM-DD` (UTC)." },
                        "document": { "type": "string",
                            "description": "One document's events on the page, newest first, instead of the folded list." },
                        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_ACTIVITY,
                            "description": "How many events the page reads from the feed, newest first. Default 100." },
                        "cursor": { "type": "string",
                            "description": "The `next_cursor` of the page before, unchanged: reads the next, older page." }
                    }),
                    &["project_id"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Custom(project_activity),
        },
    ]
}

fn builds_query(project: String, limit: u64) -> Vec<(String, String)> {
    vec![
        ("type".to_owned(), "build".to_owned()),
        ("scope".to_owned(), project),
        ("sort".to_owned(), "updated".to_owned()),
        ("limit".to_owned(), limit.to_string()),
    ]
}

/// The records of a node page: their values.
fn records(page: &Value) -> Vec<Value> {
    page["nodes"]
        .as_array()
        .map(|nodes| nodes.iter().map(|n| n["value"].clone()).collect())
        .unwrap_or_default()
}

fn build_list(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let project = required_text(&args, "project_id")?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_BUILDS)
            .clamp(1, MAX_BUILDS);
        let page = api.get(NODES, &builds_query(project, limit)).await?;
        let items = records(&page);
        Ok(json!({ "total": page["total"], "items": items }))
    })
}

/// Which of the feed's events an activity read keeps.
#[derive(Debug, Clone, Default)]
struct ActivityFilter {
    /// `comment` or `check`; `None` keeps both.
    kind: Option<String>,
    include_bots: bool,
    /// `YYYY-MM-DD`: events recorded on or after it. An undated event is not.
    since: Option<String>,
}

impl ActivityFilter {
    fn keeps(&self, e: &Value) -> bool {
        if let Some(kind) = &self.kind
            && e["kind"].as_str() != Some(kind)
        {
            return false;
        }
        if !self.include_bots && e["by_bot"].as_bool() == Some(true) {
            return false;
        }
        if let Some(since) = &self.since {
            // RFC 3339 in UTC compares as text against a day.
            return e["recorded"].as_str().is_some_and(|r| r >= since.as_str());
        }
        true
    }
}

/// A page of the feed (`GET /activity`) folded by document, the most
/// recently active first: what the Activity screen shows as a document's row.
fn fold_activity(feed: &Value, filter: &ActivityFilter) -> Value {
    let documents: std::collections::HashMap<&str, &Value> = feed["included"]["documents"]
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(|d| Some((d["id"].as_str()?, d)))
                .collect()
        })
        .unwrap_or_default();
    let events = feed["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    // The feed runs newest first, so a document's first event seen is its latest.
    let mut order: Vec<String> = Vec::new();
    let mut groups: std::collections::HashMap<String, Map<String, Value>> =
        std::collections::HashMap::new();
    let mut kept = 0usize;
    for e in events.iter().filter(|e| filter.keeps(e)) {
        kept += 1;
        let key = e["document_id"].as_str().map_or_else(
            || format!("event:{}", e["id"].as_str().unwrap_or("")),
            str::to_owned,
        );
        let group = groups.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            let mut g = Map::new();
            g.insert(
                "document".to_owned(),
                e["document_id"]
                    .as_str()
                    .and_then(|id| documents.get(id))
                    .map_or_else(|| json!({ "title": e["subject"] }), |d| (*d).clone()),
            );
            g.insert("kind".to_owned(), e["kind"].clone());
            g.insert("latest".to_owned(), e["recorded"].clone());
            g.insert("latest_text".to_owned(), e["text"].clone());
            g.insert("events".to_owned(), json!(0));
            g.insert("people".to_owned(), json!([]));
            g.insert("bot_events".to_owned(), json!(0));
            g
        });
        let n = group["events"].as_u64().unwrap_or(0) + 1;
        group.insert("events".to_owned(), json!(n));
        if !e["recorded"].is_null() {
            group.insert("first".to_owned(), e["recorded"].clone());
        }
        if e["by_bot"].as_bool() == Some(true) {
            let b = group["bot_events"].as_u64().unwrap_or(0) + 1;
            group.insert("bot_events".to_owned(), json!(b));
        }
        if matches!(e["severity"].as_str(), Some("high" | "gate-failed")) {
            group.insert("failed_checks".to_owned(), json!(true));
        }
        if let (Some(by), Some(people)) = (e["by"].as_str(), group.get_mut("people"))
            && let Some(people) = people.as_array_mut()
            && !people.iter().any(|p| p == by)
        {
            people.push(json!(by));
        }
    }
    let total_documents = order.len();
    let entries: Vec<Value> = order
        .into_iter()
        .filter_map(|k| groups.remove(&k))
        .map(|mut g| {
            if let Some(people) = g.get_mut("people").and_then(Value::as_array_mut)
                && people.len() > PEOPLE_SHOWN
            {
                let more = people.len() - PEOPLE_SHOWN;
                people.truncate(PEOPLE_SHOWN);
                g.insert("people_more".to_owned(), json!(more));
            }
            Value::Object(g)
        })
        .collect();
    json!({
        "events": kept,
        "documents": total_documents,
        "shown": entries.len(),
        "items": entries,
    })
}

/// One document's events on a page of the feed, newest first.
fn document_events(feed: &Value, filter: &ActivityFilter, document: &str) -> Value {
    let doc = feed["included"]["documents"]
        .as_array()
        .and_then(|all| all.iter().find(|d| d["id"] == document))
        .cloned()
        .unwrap_or(Value::Null);
    let all: Vec<&Value> = feed["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|e| e["document_id"] == document && filter.keeps(e))
                .collect()
        })
        .unwrap_or_default();
    let items: Vec<Value> = all
        .iter()
        .map(|e| {
            json!({
                "kind": e["kind"], "by": e["by"], "by_bot": e["by_bot"],
                "recorded": e["recorded"], "text": e["text"], "url": e["url"],
                "severity": e["severity"], "event": e["event"],
            })
        })
        .collect();
    json!({ "document": doc, "events": all.len(), "shown": items.len(), "items": items })
}

fn activity_filter(args: &Map<String, Value>) -> Result<ActivityFilter, ToolError> {
    let kind = match optional_text(args, "kind").as_deref() {
        None | Some("all") => None,
        Some(k @ ("comment" | "check")) => Some(k.to_owned()),
        Some(other) => {
            return Err(ToolError::new(format!(
                "`kind` is comment, check or all, not `{other}`"
            )));
        }
    };
    let since = optional_text(args, "since");
    if let Some(day) = &since {
        let ok = day.len() == 10
            && day.bytes().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            });
        if !ok {
            return Err(ToolError::new(format!(
                "`since` is a day, `YYYY-MM-DD`, not `{day}`"
            )));
        }
    }
    Ok(ActivityFilter {
        kind,
        include_bots: args
            .get("include_bots")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        since,
    })
}

/// The query of one page of the feed.
fn activity_query(project: String, limit: u64, cursor: Option<String>) -> Vec<(String, String)> {
    let mut query = vec![
        ("project_id".to_owned(), project),
        ("limit".to_owned(), limit.to_string()),
    ];
    if let Some(cursor) = cursor {
        query.push(("cursor".to_owned(), cursor));
    }
    query
}

/// The page's `next_cursor`, unless nothing after it can pass `since`: the
/// feed runs newest first and undated last, so a page whose last event is
/// older than `since` (or undated) ends what a read since that day wants.
fn next_cursor(feed: &Value, filter: &ActivityFilter) -> Option<String> {
    let next = feed["next_cursor"].as_str()?;
    if let Some(since) = &filter.since {
        let last = feed["items"].as_array().and_then(|items| items.last());
        let passed = last.is_some_and(|e| {
            e["recorded"]
                .as_str()
                .is_none_or(|recorded| recorded < since.as_str())
        });
        if passed {
            return None;
        }
    }
    Some(next.to_owned())
}

fn project_activity(api: Api, args: Map<String, Value>) -> ToolFuture {
    Box::pin(async move {
        let project = required_text(&args, "project_id")?;
        let filter = activity_filter(&args)?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_ACTIVITY)
            .clamp(1, MAX_ACTIVITY);
        let cursor = optional_text(&args, "cursor");
        let feed = api
            .get(ACTIVITY, &activity_query(project, limit, cursor))
            .await?;
        let mut out = match optional_text(&args, "document") {
            Some(document) => document_events(&feed, &filter, &document),
            None => fold_activity(&feed, &filter),
        };
        out["total"] = feed["total"].clone();
        if let Some(next) = next_cursor(&feed, &filter) {
            out["next_cursor"] = json!(next);
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_are_read_as_the_project_s_build_nodes_newest_first() {
        let q = builds_query("p".to_owned(), 5);
        assert!(q.contains(&("type".to_owned(), "build".to_owned())));
        assert!(q.contains(&("scope".to_owned(), "p".to_owned())));
        assert!(q.contains(&("sort".to_owned(), "updated".to_owned())));
        assert!(q.contains(&("limit".to_owned(), "5".to_owned())));
    }

    #[test]
    fn a_build_is_its_node_s_value() {
        let page = json!({"total": 2, "nodes": [
            {"type_id": "t", "instance_id": "i1", "value": {"build_id": "b1", "status": "passed"}},
            {"type_id": "t", "instance_id": "i2", "value": {"build_id": "b2", "status": "failed"}}
        ]});
        let all = records(&page);
        assert_eq!(all.len(), 2);
        let found = all.iter().find(|b| b["build_id"] == "b2").unwrap();
        assert_eq!(found["status"], "failed");
        assert!(records(&json!({})).is_empty());
    }

    fn feed() -> Value {
        json!({
            "included": { "documents": [
                {"id": "pr1", "kind": "pull_request", "number": 10, "title": "Add the parser", "repo": "g/app"},
                {"id": "is2", "kind": "issue", "number": 11, "title": "Crash on start", "repo": "g/app"},
                {"id": "doc", "kind": "document", "title": "prd.md"}
            ] },
            "items": [
                {"id": "c5", "kind": "comment", "by": "ann", "by_bot": false, "document_id": "pr1",
                 "recorded": "2026-12-16T10:00:00Z", "text": "Thanks"},
                {"id": "c4", "kind": "comment", "by": "ci-bot", "by_bot": true, "document_id": "pr1",
                 "recorded": "2026-12-16T09:00:00Z", "text": "Pipeline passed"},
                {"id": "f1", "kind": "check", "by": "leak", "by_bot": false, "document_id": "doc",
                 "recorded": "2026-12-15T09:00:00Z", "severity": "high"},
                {"id": "c3", "kind": "comment", "by": "bob", "by_bot": false, "document_id": "is2",
                 "recorded": "2026-12-14T09:00:00Z", "text": "Seen it too"},
                {"id": "c2", "kind": "comment", "by": "bob", "by_bot": false, "document_id": "pr1",
                 "recorded": "2026-12-10T09:00:00Z", "text": "Why this?"},
                {"id": "c1", "kind": "comment", "by": "ci-bot", "by_bot": true, "document_id": "is2",
                 "recorded": "2026-12-01T09:00:00Z"}
            ]
        })
    }

    #[test]
    fn activity_folds_by_document_latest_first_without_bots() {
        let out = fold_activity(&feed(), &ActivityFilter::default());
        assert_eq!(out["events"], 4, "the bots' two comments are left out");
        let items = out["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["document"]["title"], "Add the parser");
        assert_eq!(items[0]["events"], 2);
        assert_eq!(items[0]["people"], json!(["ann", "bob"]));
        assert_eq!(items[0]["latest"], "2026-12-16T10:00:00Z");
        assert_eq!(items[0]["first"], "2026-12-10T09:00:00Z");
        assert_eq!(items[0]["latest_text"], "Thanks");
        assert_eq!(items[1]["document"]["kind"], "document");
        assert_eq!(items[1]["failed_checks"], true);
    }

    #[test]
    fn activity_keeps_bots_kind_and_day_when_asked() {
        let with_bots = ActivityFilter {
            include_bots: true,
            ..ActivityFilter::default()
        };
        let out = fold_activity(&feed(), &with_bots);
        assert_eq!(out["events"], 6);
        assert_eq!(out["items"][0]["bot_events"], 1);

        let comments_since = ActivityFilter {
            kind: Some("comment".to_owned()),
            since: Some("2026-12-14".to_owned()),
            ..ActivityFilter::default()
        };
        let out = fold_activity(&feed(), &comments_since);
        assert_eq!(out["events"], 2);
        assert_eq!(out["documents"], 2);
    }

    #[test]
    fn one_document_reads_as_its_events() {
        let out = document_events(&feed(), &ActivityFilter::default(), "pr1");
        assert_eq!(out["document"]["number"], 10);
        assert_eq!(out["events"], 2);
        assert_eq!(out["items"][0]["text"], "Thanks");
        assert_eq!(out["items"][1]["by"], "bob");
    }

    #[test]
    fn a_page_is_asked_for_by_its_size_and_the_cursor_before_it() {
        let first = activity_query("p".to_owned(), 100, None);
        assert_eq!(
            first,
            [
                ("project_id".to_owned(), "p".to_owned()),
                ("limit".to_owned(), "100".to_owned())
            ]
        );
        let next = activity_query("p".to_owned(), 50, Some("abc".to_owned()));
        assert!(next.contains(&("cursor".to_owned(), "abc".to_owned())));
        assert!(next.contains(&("limit".to_owned(), "50".to_owned())));
    }

    #[test]
    fn the_next_page_is_offered_until_since_is_passed() {
        let mut page = feed();
        page["next_cursor"] = json!("more");
        let any = ActivityFilter::default();
        assert_eq!(next_cursor(&page, &any).as_deref(), Some("more"));
        // The page ends on 2026-12-01: a read since the 1st may want what
        // follows, one since the 10th does not.
        let since = |day: &str| ActivityFilter {
            since: Some(day.to_owned()),
            ..ActivityFilter::default()
        };
        assert_eq!(
            next_cursor(&page, &since("2026-12-01")).as_deref(),
            Some("more")
        );
        assert_eq!(next_cursor(&page, &since("2026-12-10")), None);
        // The last page has no cursor to offer.
        assert_eq!(next_cursor(&feed(), &any), None);
    }

    #[test]
    fn activity_arguments_are_checked() {
        let args = |v: Value| v.as_object().cloned().unwrap();
        assert!(activity_filter(&args(json!({"kind": "push"}))).is_err());
        assert!(activity_filter(&args(json!({"since": "yesterday"}))).is_err());
        let f = activity_filter(&args(json!({"kind": "all", "since": "2026-12-01"}))).unwrap();
        assert_eq!(f.kind, None);
        assert_eq!(f.since.as_deref(), Some("2026-12-01"));
        assert!(!f.include_bots);
    }
}
