// Ported from the portal's waiting-on-me.test.ts at 00828880.
//
// The core's own rules -- the order, the marks, the kits' declarative
// sources, which registered source an organization's kits turn on -- are
// checked on items made here, of sources no kit names. The sources the
// kits' gears register through the Inbox port are read at run time, naming
// none: here, two the fake kits' gears register; what a kit's source makes of
// its records is its kit's crate's to check.

use serde_json::json;
use time::macros::datetime;

use super::*;
use crate::kit_registry::testing::{BOARD, NOTES};
use studio_kit_ports::inbox::{InboxSource, RowsFuture, WorkspaceRows};

/// Two sources of Studio's own kind no kit registers: their items never come
/// first at an equal due date.
const ASKS: &str = "fx-asks";
const PULLS: &str = "fx-pulls";

// Two sources the fake kits' gears register, as a kit's crate would: the
// core's tests link none. The first comes first at an equal due date. Each
// reads its route in a workspace and makes an item of each record.

fn fx_rows(api: Api, route: &'static str, workspace_id: String) -> RowsFuture {
    Box::pin(async move {
        let q = vec![("workspace_id".to_owned(), workspace_id)];
        match api.get(route, &q).await {
            Ok(r) => WorkspaceRows {
                rows: r["items"].as_array().cloned().unwrap_or_default(),
                ..WorkspaceRows::none()
            },
            Err(_) => WorkspaceRows::none(),
        }
    })
}

fn fx_items(source: &str, workspace_id: &str, workspace_name: &str, rows: Vec<Value>) -> Vec<Item> {
    rows.into_iter()
        .map(|r| Item {
            key: format!("{source}:{}", r["id"].as_str().unwrap_or_default()),
            source: source.to_owned(),
            kit: None,
            workspace_id: workspace_id.to_owned(),
            workspace_name: workspace_name.to_owned(),
            title: r["title"].as_str().unwrap_or_default().to_owned(),
            url: None,
            due_at: None,
            overdue: false,
            record: r,
            destination: None,
        })
        .collect()
}

fn fx_review_rows(api: Api, workspace_id: String) -> RowsFuture {
    fx_rows(api, "/studio-fx-notes/v1/reviews", workspace_id)
}

fn fx_review_items(workspace_id: &str, workspace_name: &str, rows: Vec<Value>) -> Vec<Item> {
    fx_items("fx-note-reviews", workspace_id, workspace_name, rows)
}

fn fx_card_rows(api: Api, workspace_id: String) -> RowsFuture {
    fx_rows(api, "/studio-fx-board/v1/cards", workspace_id)
}

fn fx_card_items(workspace_id: &str, workspace_name: &str, rows: Vec<Value>) -> Vec<Item> {
    fx_items("fx-board-cards", workspace_id, workspace_name, rows)
}

inventory::submit! {
    InboxSource {
        id: "fx-note-reviews",
        gear: crate::kit_registry::testing::NOTES_GEAR,
        describes: "notes waiting for your review",
        moves_on: None,
        order: 10,
        first_at_equal_due: true,
        read: fx_review_rows,
        items: fx_review_items,
    }
}
inventory::submit! {
    InboxSource {
        id: "fx-board-cards",
        gear: crate::kit_registry::testing::BOARD_GEAR,
        describes: "board cards assigned to you",
        moves_on: None,
        order: 20,
        first_at_equal_due: false,
        read: fx_card_rows,
        items: fx_card_items,
    }
}

/// An item of `source` waiting in workspace `w`, keyed `<source>:<id>`.
fn item(source: &str, id: &str, due: Option<&str>, overdue: bool) -> Item {
    Item {
        key: format!("{source}:{id}"),
        source: source.to_owned(),
        kit: None,
        workspace_id: "w".into(),
        workspace_name: "W".into(),
        title: id.to_owned(),
        url: None,
        due_at: due.map(str::to_owned),
        overdue,
        record: json!({ "id": id }),
        destination: None,
    }
}

/// A registered source's record: what a gear's route answers.
fn record(id: &str) -> Value {
    json!({"id": id, "title": id, "updated_at": "2026-10-13T09:00:00Z"})
}

/// A registered source whose items come first at an equal due date,
/// whichever kit registers it.
fn first_at_equal_due() -> &'static str {
    super::super::port::sources()
        .into_iter()
        .find(|s| s.first_at_equal_due)
        .map(|s| s.id)
        .expect("no registered Inbox source comes first at an equal due date")
}

fn mark(key: &str, state: &str, until: Option<OffsetDateTime>) -> Mark {
    Mark {
        item_key: key.into(),
        state: state.into(),
        until,
    }
}

fn keys(items: &[Item]) -> Vec<String> {
    items.iter().map(|i| i.key.clone()).collect()
}

const NOW: OffsetDateTime = datetime!(2026-10-13 12:00:00 UTC);

/// Overdue first, then by due date, then a source that comes first at an
/// equal due date before the rest, then as the lists gave them.
#[test]
fn overdue_first_then_by_due_date_then_a_source_first_at_an_equal_due_date() {
    let first = first_at_equal_due();
    let items = vec![
        item(PULLS, "p1", None, false),
        item(PULLS, "p2", None, false),
        item(first, "later", Some("2026-10-20T23:59:59Z"), false),
        item(first, "none", None, false),
        item(first, "late", Some("2026-10-10T23:59:59Z"), true),
        item(first, "soon", Some("2026-10-14T23:59:59Z"), false),
    ];
    let (open, hidden) = inbox(items, &[], NOW);
    let ids: Vec<&str> = open
        .iter()
        .map(|i| i.record["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["late", "soon", "later", "none", "p1", "p2"]);
    assert!(hidden.is_empty());
    assert_eq!(open[4].source, PULLS);
    assert_eq!(open[0].source, first);
}

#[test]
fn what_is_done_or_snoozed_until_later_is_hidden_and_listed_apart() {
    let marks = [
        mark("fx-asks:a", "done", None),
        mark(
            "fx-asks:b",
            "snoozed",
            Some(datetime!(2026-10-14 00:00:00 UTC)),
        ),
        mark(
            "fx-asks:c",
            "snoozed",
            Some(datetime!(2026-10-13 11:00:00 UTC)),
        ),
        mark("fx-pulls:p1@2026-10-13T09:00:00Z", "done", None),
        mark("fx-asks:gone", "done", None),
    ];
    let items = vec![
        item(ASKS, "a", None, false),
        item(ASKS, "b", None, false),
        item(ASKS, "c", None, false),
        item(PULLS, "p1@2026-10-13T09:00:00Z", None, false),
    ];
    let (open, hidden) = inbox(items, &marks, NOW);
    assert_eq!(keys(&open), ["fx-asks:c"]);
    // Only items still on a list: a mark for one that is gone is not hidden.
    assert_eq!(
        keys(&hidden),
        ["fx-asks:a", "fx-asks:b", "fx-pulls:p1@2026-10-13T09:00:00Z"]
    );
}

/// A mark holds an item by its key: an item its source keys anew (a pull
/// request that moved again) comes back.
#[test]
fn an_item_keyed_anew_comes_back() {
    let done = [mark("fx-pulls:p1@2026-10-13T09:00:00Z", "done", None)];
    let moved = item(PULLS, "p1@2026-10-13T11:30:00Z", None, false);
    let (open, hidden) = inbox(vec![moved], &done, NOW);
    assert_eq!(open.len(), 1);
    assert!(hidden.is_empty());
}

/// Each registered source makes its items of its records in one workspace:
/// they name it and the workspace, in the sources' order. Whichever sources
/// the linked kits register.
#[test]
fn a_registered_source_s_items_name_it_in_the_sources_order() {
    let sources = super::super::port::sources();
    assert!(!sources.is_empty(), "no kit registers an Inbox source");
    let rows: Vec<Vec<Value>> = sources.iter().map(|_| vec![record("r1")]).collect();
    let items = items_of("w1", "One", rows);
    assert!(!items.is_empty());
    let at: Vec<usize> = items
        .iter()
        .map(|i| {
            sources
                .iter()
                .position(|s| s.id == i.source)
                .unwrap_or_else(|| panic!("{}: no registered source", i.source))
        })
        .collect();
    assert!(at.windows(2).all(|w| w[0] <= w[1]), "{at:?}");
    for i in &items {
        assert_eq!(
            (i.workspace_id.as_str(), i.workspace_name.as_str()),
            ("w1", "One")
        );
    }
}

/// The backend's routes as the Inbox calls them, recording each path: two
/// workspaces; the organization's kits list every registered source and a
/// query source of their own; a registered source's route, whichever it is,
/// answers one record of the workspace asked for. The organizations gear
/// answers nothing.
async fn backend() -> (Api, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use axum::extract::Request;
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = calls.clone();
    let listed: Vec<Value> = super::super::port::sources()
        .iter()
        .map(|s| studio_source(NOTES, s.id))
        .chain([json!({"kit_slug": BOARD, "kit_name": "Fixture board",
            "kit_version": "1.0.0", "kind": "query", "id": "fx-board-waiting",
            "label": "Boards", "query": {"type": "project"}, "destination": null})])
        .collect();
    let app = axum::Router::new().fallback(move |req: Request| {
        let seen = seen.clone();
        let listed = listed.clone();
        async move {
            let path = req.uri().path().to_string();
            let query = req.uri().query().unwrap_or_default().to_string();
            seen.lock().unwrap().push(path.clone());
            let ws = if query.contains("workspace_id=w2") {
                "w2"
            } else {
                "w1"
            };
            let body = match path.as_str() {
                "/studio-kits/v1/inbox-sources" => json!({ "items": listed }),
                "/studio-tasks/v1/runs" => json!({"items": []}),
                "/studio-domain-model/v1/query" => json!({"items": []}),
                // Not a platform administrator's Inbox: no Git space request.
                "/studio-connector/v1/git-space-requests" => json!({"items": [], "total": 0}),
                p if p.starts_with("/studio-organizations/") => {
                    return (
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        axum::Json(json!({"detail": "not expected"})),
                    );
                }
                _ => json!({
                    "items": [record(&format!("r-{ws}"))], "total": 1, "members_known": true}),
            };
            (axum::http::StatusCode::OK, axum::Json(body))
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let api = Api::new(reqwest::Client::new(), &format!("http://{addr}"), None);
    (api, calls)
}

/// What Dev showed (#1077): the Inbox asked `GET /rollups` -- every
/// project's counts, 10 s at the median -- for the workspace list alone.
/// It is handed the list now, and calls no route of the organizations gear.
#[tokio::test]
async fn the_inbox_reads_its_sources_without_asking_for_rollups() {
    let (api, calls) = backend().await;
    let spaces = vec![
        ("w1".to_string(), "One".to_string()),
        ("w2".to_string(), "Two".to_string()),
    ];
    let read = read(&api, "u-7", Some("org-1"), async { Ok(spaces) }).await;
    assert!(read.unread.is_empty(), "{:?}", read.unread);
    assert_eq!(read.workspaces, 2);
    let keys: Vec<(&str, &str)> = read
        .items
        .iter()
        .map(|i| (i.source.as_str(), i.workspace_id.as_str()))
        .collect();
    // In the order the portal put them: every workspace's items of one
    // registered source, then every workspace's of the next; each source
    // made one item of its one record.
    let want: Vec<(&str, &str)> = super::super::port::sources()
        .iter()
        .flat_map(|s| [(s.id, "w1"), (s.id, "w2")])
        .collect();
    assert!(!want.is_empty());
    assert_eq!(keys, want);
    let calls = calls.lock().unwrap().clone();
    assert!(
        !calls
            .iter()
            .any(|p| p.starts_with("/studio-organizations/")),
        "{calls:?}"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|p| p.as_str() == "/studio-domain-model/v1/query")
            .count(),
        1,
        "the kit's source is read once"
    );
}

/// A workspace list that could not be read is named, and the rest is still
/// read.
#[tokio::test]
async fn workspaces_that_could_not_be_listed_are_named_not_shown_as_none() {
    let (api, _) = backend().await;
    let read = read(&api, "u-7", None, async {
        Err("account-management: unavailable".to_string())
    })
    .await;
    assert_eq!(read.workspaces, 0);
    assert_eq!(read.unread, ["workspaces: account-management: unavailable"]);
}

#[test]
fn a_kit_s_source_names_the_person_as_me() {
    let q = json!({"type": "project", "where": {"_and": [{"phase_owner": {"_eq": "$me"}}, {"phase": {"_in": ["idea"]}}]}});
    let q = with_me(&q, "u-7");
    assert_eq!(q["where"]["_and"][0]["phase_owner"]["_eq"], "u-7");
    assert_eq!(q["where"]["_and"][1]["phase"]["_in"][0], "idea");
}

#[test]
fn a_kit_s_title_is_filled_from_the_row() {
    let row = json!({"name": "Atlas", "phase": "build", "n": 3});
    assert_eq!(
        fill("{name} waits in its {phase} phase", &row),
        "Atlas waits in its build phase"
    );
    assert_eq!(fill("{n} of {missing}{", &row), "3 of {");
}

#[test]
fn a_kit_s_rows_are_items_that_carry_their_kit() {
    let source = json!({"kit_slug": NOTES, "kit_name": "Fixture notes", "kit_version": "1.0.0",
        "id": "fx-notes-waiting", "label": "A project waiting", "title": "{name} waits in its {phase} phase",
        "workspace_field": "parent_tenant_id"});
    let row = |phase: &str| {
        json!({"id": "obj-1", "entity": "project",
        "value": {"name": "Atlas", "phase": phase, "parent_tenant_id": "w1"}})
    };
    let spaces = [("w1".to_string(), "One".to_string())];
    let items = kit_items(&source, vec![row("idea")], &spaces);
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.source, "kit:fx-notes/fx-notes-waiting");
    assert_eq!(item.title, "Atlas waits in its idea phase");
    assert_eq!(
        (item.workspace_id.as_str(), item.workspace_name.as_str()),
        ("w1", "One")
    );
    let kit = item.kit.as_ref().unwrap();
    assert_eq!(
        (kit.slug.as_str(), kit.name.as_str()),
        (NOTES, "Fixture notes")
    );
    assert!(item.key.starts_with("kit:fx-notes/fx-notes-waiting:obj-1@"));
    // Marked done, it comes back when its object moves on.
    let moved = kit_items(&source, vec![row("discovery")], &spaces);
    assert_ne!(moved[0].key, item.key);
    assert_eq!(
        kit_items(&source, vec![row("idea")], &spaces)[0].key,
        item.key
    );
    // Ordered with the rest: not overdue, no due date.
    let (open, _) = inbox(items, &[], NOW);
    assert_eq!(open.len(), 1);
}

#[test]
fn an_endpoint_source_s_items_are_what_its_route_answers() {
    let source = json!({
        "kit_slug": NOTES, "kit_name": "Fixture notes",
        "kit_version": "0.9.0", "id": "fx-notes-review", "label": "A note waits for review",
        "kind": "endpoint", "path": "/studio-fx-notes/v1/inbox"
    });
    let spaces = vec![("w1".to_owned(), "Web".to_owned())];
    let items = endpoint_items(
        &source,
        vec![
            json!({"id": "d1", "title": "Shop: the note waits", "workspace_id": "w1",
                   "due_at": "2026-11-20T00:00:00Z", "overdue": true}),
            json!({"title": "no id: left out"}),
            json!({"id": 7}),
        ],
        &spaces,
    );
    assert_eq!(items.len(), 2);
    let first = &items[0];
    assert_eq!(first.source, "kit:fx-notes/fx-notes-review");
    assert!(first.key.starts_with("kit:fx-notes/fx-notes-review:d1@"));
    assert_eq!(first.title, "Shop: the note waits");
    assert_eq!(
        (first.workspace_id.as_str(), first.workspace_name.as_str()),
        ("w1", "Web")
    );
    assert_eq!(first.due_at.as_deref(), Some("2026-11-20T00:00:00Z"));
    assert!(first.overdue);
    assert_eq!(first.kit.as_ref().unwrap().name, "Fixture notes");
    // No title of its own: the source's label.
    assert_eq!(items[1].title, "A note waits for review");
    assert!(items[1].key.contains(":7@"));
    // A changed item is a new one: a done mark does not hide it.
    let again = endpoint_items(
        &source,
        vec![json!({"id": "d1", "title": "other"})],
        &spaces,
    );
    assert_ne!(again[0].key, first.key);
    // The source's template wins over the item's title.
    let templated = json!({"kit_slug": "k", "id": "s", "label": "L", "title": "{name} waits",
                           "kind": "endpoint"});
    let items = endpoint_items(&templated, vec![json!({"id": "1", "name": "Atlas"})], &[]);
    assert_eq!(items[0].title, "Atlas waits");
}

#[test]
fn an_endpoint_source_calls_only_studio_s_own_routes() {
    assert!(endpoint_path_allowed("/studio-fx-notes/v1/inbox"));
    for bad in [
        "https://evil.example/studio-x/v1/y",
        "/studio-fx-notes/v1/x?all=1",
        "/studio-fx-notes/v1/../v2/x",
        "/studio-fx-notes/v1/{id}",
        "/api/v1/x",
        "//studio-x/v1/y",
    ] {
        assert!(!endpoint_path_allowed(bad), "{bad}");
    }
}

#[test]
fn a_failed_run_of_the_person_waits_on_them_for_a_week() {
    let now = time::OffsetDateTime::parse(
        "2026-11-11T12:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    let run = |id: &str, by: &str, state: &str, at: &str| {
        serde_json::json!({
            "id": id, "requested_by": by, "state": state, "updated_at": at,
            "task_type": "notify.send", "last_error": "the channel refused it",
        })
    };
    let items = failed_run_items(
        vec![
            run("old", "me", "failed", "2026-11-01T12:00:00Z"),
            run("a", "me", "failed", "2026-11-09T12:00:00Z"),
            run("b", "me", "failed", "2026-11-10T12:00:00Z"),
            run("theirs", "you", "failed", "2026-11-10T12:00:00Z"),
            run("fine", "me", "succeeded", "2026-11-10T12:00:00Z"),
        ],
        "me",
        now,
    );
    let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys, ["run:b", "run:a"]);
    assert_eq!(items[0].source, FAILED_RUNS);
    assert_eq!(items[0].title, "notify.send failed: the channel refused it");
}

// ── Studio's own sources belong to kits (ADR-0070 §7) ──

fn studio_source(kit: &str, id: &str) -> Value {
    json!({"kit_slug": kit, "kit_name": kit, "kit_version": "1.0.0", "kind": "studio",
        "id": id, "label": id, "query": null, "destination": null})
}

#[test]
fn studio_s_own_sources_are_read_only_where_their_kits_list_them() {
    let notes = studio_source(NOTES, ASKS);
    let board = studio_source(BOARD, PULLS);
    let other = json!({"kit_slug": "fx-other", "kind": "endpoint",
        "id": "fx-other-waits", "path": "/studio-fx-other/v1/inbox/x"});

    // Both kits installed: both sources, each with its kit.
    let both = [notes.clone(), board.clone(), other.clone()];
    assert_eq!(owner(Some(&both), ASKS), Some(Some(notes.clone())));
    assert_eq!(owner(Some(&both), PULLS), Some(Some(board.clone())));

    // Without the notes kit: no asks.
    let no_notes = [board.clone(), other.clone()];
    assert!(owner(Some(&no_notes), ASKS).is_none());
    assert!(owner(Some(&no_notes), PULLS).is_some());

    // An organization with no kits at all: neither.
    assert!(owner(Some(&[]), ASKS).is_none());
    assert!(owner(Some(&[]), PULLS).is_none());

    // A source of the same id that is not Studio's kind turns nothing on.
    let mut endpoint = board.clone();
    endpoint["kind"] = json!("endpoint");
    assert!(owner(Some(&[endpoint]), PULLS).is_none());

    // The kits could not be read: both are read, as the shell's.
    assert_eq!(owner(None, ASKS), Some(None));
    assert_eq!(owner(None, PULLS), Some(None));
}

/// The registered sources, whichever the linked kits register, in the order
/// their items are listed: lowest `order` first, then by id; each id once,
/// and each read by a kit's gear.
#[test]
fn the_registered_sources_are_listed_by_their_order() {
    let sources = super::super::port::sources();
    let listed: Vec<(u16, &str)> = sources.iter().map(|s| (s.order, s.id)).collect();
    let mut sorted = listed.clone();
    sorted.sort_unstable();
    assert_eq!(listed, sorted);
    let ids: std::collections::BTreeSet<&str> = sources.iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), sources.len(), "an id registered twice");
    for s in &sources {
        assert!(
            !crate::composition::kits_of(s.gear).is_empty(),
            "{}: {} is no kit's gear",
            s.id,
            s.gear
        );
    }
}

#[test]
fn an_item_of_studio_s_own_source_names_its_kit_and_keeps_its_key() {
    let items = vec![
        item(ASKS, "r1", None, false),
        item(PULLS, "p1@2026-10-13T09:00:00Z", None, false),
    ];
    let board = studio_source(BOARD, PULLS);
    let (asks, pulls): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| i.source == ASKS);
    let pulls = owned_by(pulls, Some(&board));
    assert_eq!(pulls[0].source, PULLS);
    assert_eq!(
        pulls[0].key, "fx-pulls:p1@2026-10-13T09:00:00Z",
        "marks still apply"
    );
    assert_eq!(
        pulls[0].kit,
        Some(ItemKit {
            slug: BOARD.into(),
            name: BOARD.into(),
            version: "1.0.0".into()
        })
    );
    // Without an owner, an item stays the shell's.
    let asks = owned_by(asks, None);
    assert!(asks[0].kit.is_none());
}

#[test]
fn a_pending_git_space_request_waits_on_the_platform_administrator() {
    let items = git_space_items(&[serde_json::json!({
        "organization_id": "o1", "organization_name": "Acme",
        "requested_at": "2026-12-15T10:00:00Z", "status": "pending"
    })]);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].source, "git-space-requests");
    assert_eq!(items[0].key, "git-space:o1@2026-12-15T10:00:00Z");
    assert_eq!(
        items[0].title,
        "Approve a Git space for Acme (Admin › Git spaces)"
    );
    assert!(items[0].kit.is_none());
}
