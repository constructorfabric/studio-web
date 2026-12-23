//! The screen-previews, people-figures and sources-changed ports as
//! studio-user asks them, on registrations of the test's own.

use serde_json::json;
use studio_kit_ports::mcp::ToolError;
use studio_kit_ports::previews::PreviewsFuture;
use studio_kit_ports::signals::FiguresFuture;
use studio_kit_ports::sources::SourcesChangedFuture;

use super::*;

fn api() -> Api {
    Api::new(reqwest::Client::new(), "http://127.0.0.1:1/cf", None)
}

fn applies(kits: &[&str]) -> impl Future<Output = ApiResult<Option<Vec<String>>>> {
    let kits: Vec<String> = kits.iter().map(|k| (*k).to_owned()).collect();
    async move { Ok(Some(kits)) }
}

fn no_api() -> ApiResult<Api> {
    panic!("nobody is asked, so no API is taken")
}

fn pictures(_: Api, q: PreviewsQuery) -> PreviewsFuture {
    Box::pin(async move {
        Ok(vec![json!({
            "component": q.component,
            "organization": q.organization,
            "screen": "home",
        })])
    })
}

fn no_pictures(_: Api, _: PreviewsQuery) -> PreviewsFuture {
    Box::pin(async { Err(ToolError::new("the store is down")) })
}

static PICTURES: ScreenPreviews = ScreenPreviews {
    id: "pictures",
    kit: "test-previews",
    gear: "studio-test-previews",
    order: 10,
    read: pictures,
};

static NO_PICTURES: ScreenPreviews = ScreenPreviews {
    id: "broken",
    kit: "test-other",
    gear: "studio-test-other",
    order: 20,
    read: no_pictures,
};

#[tokio::test]
async fn pictures_come_from_the_registrations_that_apply_and_a_failure_is_unread() {
    let org = Uuid::from_u128(7);
    let found = previews_answer(
        vec![&PICTURES, &NO_PICTURES],
        applies(&["test-previews", "test-other"]),
        || Ok(api()),
        ScreenPreviewsParams {
            organization_id: Some(org),
            component: " shop-mfe ".to_owned(),
        },
    )
    .await
    .unwrap();
    assert_eq!(found.providers, ["pictures", "broken"]);
    assert_eq!(found.total, 1);
    assert_eq!(found.items[0]["component"], "shop-mfe");
    assert_eq!(found.items[0]["organization"], org.to_string());
    assert_eq!(found.unread, ["broken: the store is down"]);
}

#[tokio::test]
async fn with_no_kit_that_keeps_pictures_nobody_is_asked() {
    let found = previews_answer(
        vec![&PICTURES],
        applies(&[]),
        no_api,
        ScreenPreviewsParams {
            organization_id: None,
            component: "shop-mfe".to_owned(),
        },
    )
    .await
    .unwrap();
    assert!(found.providers.is_empty());
    assert!(found.items.is_empty());
    let refused = previews_answer(
        vec![&PICTURES],
        applies(&["test-previews"]),
        no_api,
        ScreenPreviewsParams {
            organization_id: None,
            component: " ".to_owned(),
        },
    )
    .await;
    assert!(refused.is_err(), "a component is required");
}

fn counts(_: Api, q: FiguresQuery) -> FiguresFuture {
    Box::pin(async move { Ok(json!({ "logins": q.logins, "days": q.days })) })
}

static COUNTS: PeopleFigures = PeopleFigures {
    id: "counts",
    kit: "test-figures",
    gear: "studio-test-figures",
    order: 10,
    read: counts,
};

fn ask(logins: &[&str], days: Option<u32>) -> PeopleFiguresAsk {
    PeopleFiguresAsk {
        organization_id: Uuid::from_u128(7),
        logins: logins.iter().map(|l| (*l).to_owned()).collect(),
        days,
    }
}

#[tokio::test]
async fn figures_are_each_registrations_over_the_window_asked() {
    let got = figures_answer(
        vec![&COUNTS],
        applies(&["test-figures"]),
        || Ok(api()),
        ask(&["ann"], None),
    )
    .await
    .unwrap();
    assert_eq!(got.providers, ["counts"]);
    assert_eq!(got.figures.len(), 1);
    assert_eq!(got.figures[0].provider, "counts");
    assert_eq!(
        got.figures[0].figures,
        json!({ "logins": ["ann"], "days": 90 })
    );
    // Where the kit does not apply: no figures, and nobody asked.
    let none = figures_answer(vec![&COUNTS], applies(&[]), no_api, ask(&["ann"], Some(30)))
        .await
        .unwrap();
    assert!(none.providers.is_empty() && none.figures.is_empty());
}

#[tokio::test]
async fn too_long_a_window_or_too_many_logins_is_refused_before_anything_is_read() {
    let long = figures_answer(
        vec![&COUNTS],
        applies(&["test-figures"]),
        no_api,
        ask(&["a"], Some(400)),
    )
    .await;
    assert!(long.is_err());
    let many: Vec<String> = (0..=MAX_LOGINS).map(|i| format!("u{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let crowd = figures_answer(
        vec![&COUNTS],
        applies(&["test-figures"]),
        no_api,
        ask(&many, None),
    )
    .await;
    assert!(crowd.is_err());
}

fn rereads(_: Api, of: SourcesOf) -> SourcesChangedFuture {
    Box::pin(async move {
        if of.tenant == of.organization {
            Ok(())
        } else {
            Err(ToolError::new("not this tenant"))
        }
    })
}

static REREADS: SourcesChanged = SourcesChanged {
    id: "rereads",
    kit: "test-sources",
    gear: "studio-test-sources",
    order: 10,
    run: rereads,
};

#[tokio::test]
async fn a_change_asks_every_registration_that_applies_and_names_a_refusal() {
    let org = Uuid::from_u128(7);
    let told = sources_changed_answer(
        vec![&REREADS],
        applies(&["test-sources"]),
        || Ok(api()),
        org,
        org,
    )
    .await
    .unwrap();
    assert_eq!(told.providers, ["rereads"]);
    assert!(told.unread.is_empty());
    let refused = sources_changed_answer(
        vec![&REREADS],
        applies(&["test-sources"]),
        || Ok(api()),
        org,
        Uuid::from_u128(8),
    )
    .await
    .unwrap();
    assert_eq!(refused.unread, ["rereads: not this tenant"]);
    let nobody = sources_changed_answer(vec![&REREADS], applies(&[]), no_api, org, org)
        .await
        .unwrap();
    assert!(nobody.providers.is_empty());
}
