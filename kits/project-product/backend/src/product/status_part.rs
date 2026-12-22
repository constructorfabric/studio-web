//! The product kit's part of a project's status (the core's project status
//! port, ADR-0079 §4): the product record, the engine's last verdict kept on
//! it, and the saved description's revision, read for the status; and how
//! the kit words them ([`StatusWords`]): the step of composing the product,
//! a product that does not resolve as a reason the project is blocked, and
//! the Product stage of the delivery path. The core assembles them and names
//! no kit.

use async_trait::async_trait;
use toolkit::client_hub::ClientHub;

use super::port::ProjectProducts;
use crate::plural::plural;
use studio_kit_ports::path::{DeliveryFacts, KitStage, StageState};
use studio_kit_ports::project::{PathStage, ProjectKitParts};
use studio_kit_ports::reach::Reached;
use studio_kit_ports::status::{
    CheckFacts, Level, PathStep, ProductFacts, StatusContributor, StatusFacts, StatusPart,
    StatusSignal, StatusSource, StatusWords, Unread, product_record_facts,
};

inventory::submit! {
    StatusContributor {
        gear: "studio-product",
        order: 20,
        source: &ProductStatus,
    }
}

struct ProductStatus;

#[async_trait]
impl StatusSource for ProductStatus {
    async fn read(&self, hub: &ClientHub, reached: &Reached) -> StatusPart {
        let (ctx, project) = (reached.caller(), reached.tenant());
        let Ok(port) = hub.get::<dyn ProjectProducts>() else {
            return StatusPart::default();
        };
        let scope = project.to_string();
        let product = async {
            let record = port.product_record(ctx, &scope).await.ok()?;
            Some(product_record_facts(record.as_ref()))
        };
        // The saved description's revision, as the delivery path reads it.
        let revision = async {
            match port.latest_description(ctx, project).await.ok()? {
                Some(d) => Some(d.revision.max(1)),
                None => port
                    .saved_description(ctx, &scope)
                    .await
                    .ok()
                    .flatten()
                    .map(|_| 0),
            }
        };
        let (product, revision) = tokio::join!(product, revision);
        let (product, product_check) = match product {
            Some((facts, check)) => (Some(facts), check),
            None => (None, None),
        };
        StatusPart {
            product,
            product_check,
            product_revision: revision,
            ..StatusPart::default()
        }
    }
}

// The parts of a project's status and path the product kit owns. `kind`
// (what the product is) is a step a next step may be done by; what Studio
// proposes for it is still the portal's, so no project's status says it.
inventory::submit! {
    ProjectKitParts {
        kit: "project-product",
        steps: &["kind", "product"],
        signals: &["product"],
        stages: &[PathStage {
            id: "product",
            number: 5,
            title: "Product",
            tab: "product",
        }],
        opens: &[("kind", "components"), ("product", "components")],
        words: Some(&ProductWords),
    }
}

/// The project tab the product is composed in.
const TAB: &str = "components";

fn plural_s(n: u32, one: &str) -> String {
    plural(n, one, &format!("{one}s"))
}

/// The product kit's words.
pub struct ProductWords;

impl StatusWords for ProductWords {
    fn steps(&self, f: &StatusFacts) -> Vec<PathStep> {
        vec![product_step(f.part.product)]
    }

    fn signals(&self, f: &StatusFacts) -> Vec<StatusSignal> {
        let Some(product) = f.part.product.filter(|p| p.resolves == Some(false)) else {
            return Vec::new();
        };
        vec![StatusSignal {
            key: "product",
            level: Level::Blocked,
            order: 20,
            phrase: "product does not resolve".into(),
            detail: Some(plural_s(product.errors, "error")),
            action_label: "Open Product",
            action_target: TAB,
        }]
    }

    fn unread(&self, f: &StatusFacts) -> Vec<Unread> {
        f.part
            .product
            .is_none()
            .then_some(Unread {
                order: 40,
                name: "product",
            })
            .into_iter()
            .collect()
    }

    fn delivery_stages(&self, f: &DeliveryFacts<'_>) -> Vec<KitStage> {
        vec![product_stage(f.product, f.revision, f.check)]
    }
}

/// The step of composing the product: gears picked, and a product that
/// resolves. One that does not resolve is drawn failed on the strip.
fn product_step(product: Option<ProductFacts>) -> PathStep {
    let flow = product
        .and_then(|p| p.resolves)
        .is_some_and(|ok| !ok)
        .then_some("failed");
    let d = |done, status: String| PathStep {
        id: "product",
        stage: "product",
        says_stage: false,
        title: "Compose the product",
        done,
        status,
        tab: TAB,
        action: "Open Product",
        flow,
    };
    let Some(p) = product else {
        return d(None, "Could not read the product.".into());
    };
    if p.gears == 0 {
        return d(Some(false), "No gears picked yet.".into());
    }
    let gears = plural_s(p.gears, "gear");
    match p.resolves {
        None => d(Some(false), format!("{gears} picked, not previewed yet.")),
        Some(true) => {
            let saved = if p.written {
                ", saved to the repository"
            } else {
                ""
            };
            d(Some(true), format!("{gears}, resolves{saved}."))
        }
        Some(false) => d(
            Some(false),
            format!(
                "{gears} as configured, does not resolve ({}).",
                plural_s(p.errors, "error")
            ),
        ),
    }
}

/// Stage 5: the product configured (gears picked, resolving) and saved.
pub fn product_stage(
    product: Option<&ProductFacts>,
    revision: Option<i64>,
    check: Option<&CheckFacts>,
) -> KitStage {
    let Some(p) = product else {
        return KitStage::new(
            "product",
            StageState::Unknown,
            "Could not read the product.",
        );
    };
    let gears = plural(p.gears, "gear", "gears");
    // The verdict on the saved text when one was kept for it, else the last
    // preview of the product as configured.
    // Which one speaks is said: the saved revision's check and the preview of
    // the product as configured count different errors (Studio-web on the
    // stand, 2026-11-30: 49 for revision 22, 8 as configured), and the page
    // header shows the second.
    let verdict = match (check, revision) {
        (Some(c), Some(r)) if c.revision == Some(r) => Some((c.ok, c.errors, Some(r))),
        _ => p.resolves.map(|ok| (ok, p.errors, None)),
    };
    let saved = revision.is_some() || p.written;
    if p.gears == 0 && !saved {
        return KitStage::new("product", StageState::Todo, "No gears picked yet.")
            .with_action("open_product", "Compose the product");
    }
    if let Some((false, errors, of)) = verdict {
        let errors = plural(errors, "error", "errors");
        return KitStage::new(
            "product",
            StageState::Failed,
            match of {
                Some(r) => format!("{gears}; revision {r} as saved does not resolve ({errors})."),
                None => format!("{gears} as configured, does not resolve ({errors})."),
            },
        )
        .with_action("open_product", "Fix the product");
    }
    let checked = match verdict {
        Some(_) => ", resolves",
        None => ", not checked yet",
    };
    match revision {
        Some(0) => KitStage::new(
            "product",
            StageState::Done,
            "The product is described in the project's repository.",
        ),
        Some(r) if p.gears == 0 => KitStage::new(
            "product",
            StageState::Done,
            format!("Saved as revision {r}."),
        ),
        Some(r) => KitStage::new(
            "product",
            StageState::Done,
            format!("{gears}{checked}, saved as revision {r}."),
        ),
        None if p.written => KitStage::new(
            "product",
            StageState::Done,
            format!("{gears}{checked}, saved to the repository."),
        ),
        None => KitStage::new(
            "product",
            StageState::Todo,
            format!("{gears}{checked}, not saved to product.gdl yet."),
        )
        .with_action("save_product", "Save to product.gdl"),
    }
}

#[cfg(test)]
#[path = "status_part_tests.rs"]
mod tests;
