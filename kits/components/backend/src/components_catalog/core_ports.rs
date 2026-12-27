//! What this gear brings to the core's screens through the core's ports,
//! read as the person through its own routes:
//!
//! - the kit library's screen pictures (`studio_kit_ports::previews`): the
//!   pictures builds took of a micro-frontend's screens;
//! - a re-read of a tenant's sources after a person changed them
//!   (`studio_kit_ports::sources::SourcesChanged`): the tenant's own
//!   catalogue is synced now, as the hourly walk would.

use serde_json::json;
use studio_kit_ports::mcp::{Answer, Api};
use studio_kit_ports::previews::{PreviewsFuture, PreviewsQuery, ScreenPreviews};
use studio_kit_ports::sources::{SourcesChanged, SourcesChangedFuture, SourcesOf};

use super::model_types::GEAR;
use super::org_scope::PARAM as ORGANIZATION;

const KIT: &str = "components";
const PREVIEWS_ROUTE: &str = "/studio-components-catalog/v1/screen-previews";
const SYNC_ROUTE: &str = "/studio-components-catalog/v1/project-catalogue/sync";

/// Whether an answer says the gear is not here, or its kit does not apply:
/// nothing to say, not a failure.
fn absent(answer: &Answer) -> bool {
    matches!(answer.status, 404 | 503)
        || (!answer.ok()
            && answer
                .body
                .to_string()
                .contains(studio_kit_ports::claims::KIT_NOT_INSTALLED))
}

/// The query of a route read in `organization` (none: the caller's home).
pub(super) fn previews_query(q: &PreviewsQuery) -> Vec<(String, String)> {
    let mut query = vec![("component".to_owned(), q.component.clone())];
    if let Some(org) = &q.organization {
        query.push((ORGANIZATION.to_owned(), org.clone()));
    }
    query
}

fn previews(api: Api, q: PreviewsQuery) -> PreviewsFuture {
    Box::pin(async move {
        let answer = api.get_answer(PREVIEWS_ROUTE, &previews_query(&q)).await?;
        if absent(&answer) {
            return Ok(Vec::new());
        }
        if !answer.ok() {
            return Err(answer.refusal());
        }
        Ok(studio_kit_ports::signals::items_of(answer.body))
    })
}

inventory::submit! {
    ScreenPreviews {
        id: "screen-previews",
        kit: KIT,
        gear: GEAR,
        order: 10,
        read: previews,
    }
}

/// The query of the sync of `of`'s own catalogue.
pub(super) fn sync_query(of: &SourcesOf) -> Vec<(String, String)> {
    vec![
        ("project_id".to_owned(), of.tenant.clone()),
        (ORGANIZATION.to_owned(), of.organization.clone()),
    ]
}

fn reread(api: Api, of: SourcesOf) -> SourcesChangedFuture {
    Box::pin(async move {
        let answer = api
            .post_answer(SYNC_ROUTE, &sync_query(&of), &json!({}))
            .await?;
        if absent(&answer) || answer.ok() {
            return Ok(());
        }
        Err(answer.refusal())
    })
}

inventory::submit! {
    SourcesChanged {
        id: "catalogue",
        kit: KIT,
        gear: GEAR,
        order: 10,
        run: reread,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_previews_and_the_sync_are_registered_for_the_kit() {
        assert!(
            studio_kit_ports::previews::registrations().any(|r| r.kit == KIT && r.gear == GEAR)
        );
        assert!(studio_kit_ports::sources::on_change().any(|r| r.kit == KIT && r.gear == GEAR));
    }

    #[test]
    fn the_reads_name_the_organization_asked_for() {
        let q = PreviewsQuery {
            component: "shop-mfe".to_owned(),
            organization: Some("o1".to_owned()),
        };
        assert_eq!(
            previews_query(&q),
            [
                ("component".to_owned(), "shop-mfe".to_owned()),
                ("organization_id".to_owned(), "o1".to_owned())
            ]
        );
        let platform = PreviewsQuery {
            organization: None,
            ..q
        };
        assert_eq!(previews_query(&platform).len(), 1);
        let of = SourcesOf {
            organization: "o1".to_owned(),
            tenant: "p1".to_owned(),
        };
        assert_eq!(
            sync_query(&of),
            [
                ("project_id".to_owned(), "p1".to_owned()),
                ("organization_id".to_owned(), "o1".to_owned())
            ]
        );
    }
}
