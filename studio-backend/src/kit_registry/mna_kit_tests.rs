//! M&A due diligence's crate (`kits/mna/backend/`, #1201) over this
//! registry's kit-runtime port: its routes pass the claimed-route gate, and
//! its deal and items go through [`PortObjects`] into the organization's
//! model over the installer, where the kit applies and only there. The
//! function's own rules are tested in the crate, over memory.

use std::sync::Arc;

use async_trait::async_trait;
use mna_kit::{DealPatch, DealProjects, Kind, Mna, SLUG};
use serde_json::json;
use studio_kit_ports::project::{ConfiguredSource, ProjectConfig};
use studio_kit_ports::runtime::{KitObjects, Refusal};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::runtime::{PortAccess, PortObjects, mount, port_refused};
use super::testing::{ADMIN, ORG, PROJECT, anyone, caller, installer_over, runtime_of};

/// The project's owner: the deal lead.
const LEAD: Uuid = Uuid::from_u128(0x1ead);

struct Owned;

#[async_trait]
impl DealProjects for Owned {
    async fn config(&self, _: &SecurityContext, _: Uuid) -> Result<Option<ProjectConfig>, String> {
        Ok(Some(ProjectConfig {
            owner_id: Some(LEAD.to_string()),
            sources: Vec::new(),
        }))
    }

    async fn contributors(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &ConfiguredSource,
    ) -> Result<Vec<(String, u64)>, String> {
        Err("no checkout here".into())
    }
}

async fn setup(install: bool) -> (Mna, Arc<dyn KitObjects>) {
    let installer = installer_over(crate::domain_model::port::in_memory());
    if install {
        installer
            .install_for_project(&caller(ADMIN, ORG), PROJECT, SLUG, None)
            .await
            .expect("a project type installs for one project");
    }
    let objects: Arc<dyn KitObjects> = Arc::new(PortObjects(runtime_of(&installer)));
    (Mna::new(Arc::clone(&objects), Arc::new(Owned)), objects)
}

/// Every route the kit's function serves is one its kit.json claims: the
/// claimed-route gate studio-kits mounts it through lets it in.
#[tokio::test]
async fn the_kit_s_routes_pass_the_claimed_route_gate() {
    let (mna, _) = setup(false).await;
    let routes = mna_kit::routes(Arc::new(mna), Arc::new(PortAccess(anyone())), port_refused);
    let openapi = toolkit::api::OpenApiRegistryImpl::new();
    let _mounted: axum::Router = mount(SLUG, &routes, axum::Router::new(), &openapi)
        .expect("every route of M&A due diligence is claimed");
}

/// The crate's function is one of the kit functions studio-kits starts.
#[test]
fn the_crate_s_function_is_registered() {
    assert!(
        super::runtime::functions().iter().any(|f| f.kit == SLUG),
        "mna-kit registers its KitFunction"
    );
}

#[tokio::test]
async fn where_the_kit_does_not_apply_the_port_answers_no_scope() {
    let (mna, objects) = setup(false).await;
    let lead = caller(LEAD, ORG);
    assert!(
        objects
            .applies(&lead, PROJECT, SLUG)
            .await
            .unwrap()
            .is_none()
    );
    assert!(!mna.deal(&lead, PROJECT).await.unwrap().installed);
    assert!(matches!(
        mna.save_item(&lead, PROJECT, Kind::Finding, None, &json!({})).await,
        Err(Refusal::KitNotInstalled(k)) if k == SLUG
    ));
}

#[tokio::test]
async fn a_deal_and_its_items_are_the_organization_s_model_s() {
    let (mna, objects) = setup(true).await;
    let lead = caller(LEAD, ORG);
    let scope = objects
        .applies(&lead, PROJECT, SLUG)
        .await
        .unwrap()
        .expect("the kit applies to the project");
    assert_eq!(
        scope.organization(),
        ORG,
        "a project's model is its organization's"
    );

    let deal = mna
        .update_deal(
            &lead,
            PROJECT,
            DealPatch {
                target: Some("Acme Robotics".into()),
                recommendation: Some("proceed".into()),
                ..DealPatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(deal.target.as_deref(), Some("Acme Robotics"));
    let signed = mna.sign_off(&lead, PROJECT).await.unwrap();
    assert_eq!(signed.signed_off_by, Some(LEAD.to_string()));
    // The deal's fields are the project's own object's.
    let object = objects
        .project_object(&scope)
        .await
        .unwrap()
        .expect("written");
    assert_eq!(object["target"], "Acme Robotics");
    assert_eq!(object["tenant_id"], PROJECT.to_string());

    let finding = mna
        .save_item(
            &lead,
            PROJECT,
            Kind::Finding,
            None,
            &json!({"title": "No tests", "severity": "high"}),
        )
        .await
        .unwrap();
    // Stored as the kit's own type, `mna-finding`, in the project's scope.
    let stored = objects.list(&scope, "finding").await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].payload["item_id"], finding.id);
    assert_eq!(
        mna.items(&lead, PROJECT, Kind::Finding)
            .await
            .unwrap()
            .len(),
        1
    );
    mna.delete_item(&lead, PROJECT, Kind::Finding, &finding.id)
        .await
        .unwrap();
    assert!(
        mna.items(&lead, PROJECT, Kind::Finding)
            .await
            .unwrap()
            .is_empty()
    );
}

/// A refusal of the core's own that the port has no variant for is answered
/// as studio-kits answers it; the port's own are the core's same variants.
#[test]
fn a_refusal_is_answered_as_studio_kits_answers_it() {
    let kit = port_refused(Refusal::KitNotInstalled(SLUG.into()));
    let core = super::rest::refused(super::installed::Refusal::KitNotInstalled(SLUG.into()));
    assert_eq!(format!("{kit:?}"), format!("{core:?}"));
    let forbidden = port_refused(Refusal::Forbidden(mna_kit::DEAL_LEAD_REQUIRED));
    assert!(format!("{forbidden:?}").contains("DEAL_LEAD_REQUIRED"));
}
