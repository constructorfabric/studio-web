//! The search and work-signals ports as studio-user asks them, on providers
//! of the test's own: which apply, in what order, and how their answers and
//! failures come back.

use serde_json::json;
use studio_kit_ports::mcp::ToolError;
use studio_kit_ports::search::{HitsFuture, SearchHit, SearchProvider, SearchQuery};
use studio_kit_ports::signals::{ProjectSignals, SignalsFuture, WorkSignals};

use super::*;

fn hit(id: &str, query: &SearchQuery) -> SearchHit {
    SearchHit {
        id: id.to_owned(),
        kind: "file".to_owned(),
        title: format!("{id} for {}", query.text),
        detail: String::new(),
        url: None,
        project_id: Some("p1".to_owned()),
        workspace_id: None,
        path: Some("src/lib.rs".to_owned()),
    }
}

fn finds(_: Api, query: SearchQuery) -> HitsFuture {
    Box::pin(async move { Ok(vec![hit("a", &query), hit("b", &query)]) })
}

fn refuses(_: Api, _: SearchQuery) -> HitsFuture {
    Box::pin(async { Err(ToolError::new("the index is rebuilding")) })
}

static FINDS: SearchProvider = SearchProvider {
    id: "finds",
    kit: "test-search",
    gear: "studio-test-search",
    order: 20,
    search: finds,
};

static REFUSES: SearchProvider = SearchProvider {
    id: "refuses",
    kit: "test-other",
    gear: "studio-test-other",
    order: 10,
    search: refuses,
};

fn api() -> Api {
    Api::new(reqwest::Client::new(), "http://127.0.0.1:1/cf", None)
}

fn kits(slugs: &[&str]) -> Vec<String> {
    slugs.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn a_provider_applies_where_its_kit_does_lowest_order_first() {
    let all = || [&FINDS, &REFUSES].into_iter();
    let ids = |found: Vec<&'static SearchProvider>| found.iter().map(|p| p.id).collect::<Vec<_>>();
    // Not known which kits apply: nothing is hidden.
    assert_eq!(ids(applying(all(), None)), ["refuses", "finds"]);
    assert_eq!(
        ids(applying(all(), Some(&kits(&["test-search"])[..]))),
        ["finds"]
    );
    assert!(applying(all(), Some(&kits(&[])[..])).is_empty());
}

#[tokio::test]
async fn hits_come_back_in_the_providers_order_and_a_failure_is_unread() {
    let found = search_with(&[&REFUSES, &FINDS], Some(api()), " lib ", 20).await;
    assert_eq!(found.providers, ["refuses", "finds"]);
    assert_eq!(found.total, 2);
    let ids: Vec<(&str, &str)> = found
        .items
        .iter()
        .map(|h| (h.provider.as_str(), h.id.as_str()))
        .collect();
    assert_eq!(ids, [("finds", "a"), ("finds", "b")]);
    // The words as typed, trimmed.
    assert_eq!(found.items[0].title, "a for lib");
    assert_eq!(found.items[0].path.as_deref(), Some("src/lib.rs"));
    assert_eq!(found.unread, ["refuses: the index is rebuilding"]);
}

#[tokio::test]
async fn one_letter_asks_nobody_and_says_who_would_be_asked() {
    let found = search_with(&[&FINDS], Some(api()), "a", 20).await;
    assert_eq!(found.providers, ["finds"]);
    assert!(found.items.is_empty());
    assert_eq!(found.total, 0);
    // No caller's API (no text was worth asking): nobody is asked either.
    let found = search_with(&[&FINDS], None, "lib", 20).await;
    assert!(found.items.is_empty());
    assert!(found.unread.is_empty());
}

fn reads(_: Api, project: String) -> SignalsFuture {
    Box::pin(async move {
        ProjectSignals {
            open_pull_requests: Ok(vec![
                json!({ "id": format!("{project}#1"), "waiting": "review" }),
            ]),
            events: Ok(vec![json!({ "id": "e1", "kind": "check" })]),
        }
    })
}

fn reads_half(_: Api, _: String) -> SignalsFuture {
    Box::pin(async {
        ProjectSignals {
            open_pull_requests: Err("the host refused".to_owned()),
            events: Ok(vec![json!({ "id": "e2", "kind": "comment" })]),
        }
    })
}

static READS: WorkSignals = WorkSignals {
    id: "reads",
    kit: "test-search",
    gear: "studio-test-search",
    order: 10,
    read: reads,
};

static READS_HALF: WorkSignals = WorkSignals {
    id: "half",
    kit: "test-other",
    gear: "studio-test-other",
    order: 20,
    read: reads_half,
};

#[tokio::test]
async fn a_projects_signals_are_every_registrations_and_a_part_not_read_is_named() {
    let signals = signals_with(
        &[&READS, &READS_HALF],
        Some(api()),
        vec!["p1".to_owned(), "p2".to_owned()],
    )
    .await;
    assert_eq!(signals.providers, ["reads", "half"]);
    let ids: Vec<&str> = signals
        .projects
        .iter()
        .map(|p| p.project_id.as_str())
        .collect();
    assert_eq!(ids, ["p1", "p2"]);
    let p1 = &signals.projects[0];
    assert_eq!(
        p1.open_pull_requests,
        [json!({ "id": "p1#1", "waiting": "review" })]
    );
    assert_eq!(
        p1.events
            .iter()
            .map(|e| e["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["e1", "e2"]
    );
    assert_eq!(p1.unread.len(), 1);
    assert_eq!(p1.unread[0].provider, "half");
    assert_eq!(p1.unread[0].part, "open_pull_requests");
    assert_eq!(p1.unread[0].detail, "the host refused");
    assert_eq!(
        signals.projects[1].open_pull_requests,
        [json!({ "id": "p2#1", "waiting": "review" })]
    );
}

#[tokio::test]
async fn without_projects_or_registrations_nothing_is_read() {
    let signals = signals_with(&[&READS], Some(api()), Vec::new()).await;
    assert_eq!(signals.providers, ["reads"]);
    assert!(signals.projects.is_empty());
    let none = signals_with(&[], Some(api()), vec!["p1".to_owned()]).await;
    assert!(none.providers.is_empty() && none.projects.is_empty());
    let no_api = signals_with(&[&READS], None, vec!["p1".to_owned()]).await;
    assert!(no_api.projects.is_empty());
}

#[test]
fn the_projects_asked_about_are_read_once_each_and_bounded() {
    assert_eq!(project_list(Some(" p1, ,p2,p1 ")).unwrap(), ["p1", "p2"]);
    assert!(project_list(None).unwrap().is_empty());
    let many = (0..=MAX_PROJECTS)
        .map(|n| format!("p{n}"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(project_list(Some(&many)).is_err());
}
