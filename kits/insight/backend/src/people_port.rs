//! The People page's figures through the core's work-signals port
//! (`studio_kit_ports::signals::PeopleFigures`): the core's studio-user asks
//! this registration, as the person, and it reads `POST /people/figures`,
//! so the page names no kit.

use serde_json::{Value, json};
use studio_kit_ports::mcp::{Answer, Api};
use studio_kit_ports::signals::{FiguresFuture, FiguresQuery, PeopleFigures};

const ROUTE: &str = "/studio-insight/v1/people/figures";

/// The body of the read for `q`.
fn body(q: &FiguresQuery) -> Value {
    json!({ "organization_id": q.organization, "logins": q.logins, "days": q.days })
}

/// Whether an answer says the gear is not here, its upstream is not set up,
/// or its kit does not apply: no figures to show, not a failure.
fn absent(answer: &Answer) -> bool {
    matches!(answer.status, 404 | 503)
        || (!answer.ok()
            && answer
                .body
                .to_string()
                .contains(studio_kit_ports::claims::KIT_NOT_INSTALLED))
}

fn figures(api: Api, q: FiguresQuery) -> FiguresFuture {
    Box::pin(async move {
        let answer = api.post_answer(ROUTE, &[], &body(&q)).await?;
        if absent(&answer) {
            return Ok(Value::Null);
        }
        if !answer.ok() {
            return Err(answer.refusal());
        }
        Ok(answer.body)
    })
}

inventory::submit! {
    PeopleFigures {
        id: "insight",
        kit: "insight",
        gear: "studio-insight",
        order: 10,
        read: figures,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_figures_are_registered_and_ask_what_people_asked() {
        assert!(
            studio_kit_ports::signals::figures()
                .any(|r| r.kit == "insight" && r.gear == "studio-insight")
        );
        let q = FiguresQuery {
            organization: "o1".to_owned(),
            logins: vec!["ann".to_owned()],
            days: 90,
        };
        assert_eq!(
            body(&q),
            json!({ "organization_id": "o1", "logins": ["ann"], "days": 90 })
        );
    }
}
