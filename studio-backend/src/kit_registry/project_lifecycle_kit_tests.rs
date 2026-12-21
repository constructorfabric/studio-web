//! Project lifecycle's crate (`kits/project-lifecycle/backend/`, #1201) over
//! this registry's kit-runtime port: its routes pass the claimed-route gate,
//! and a project's phase goes through [`PortObjects`] into the organization's
//! model over the installer, where the kit applies and only there. The
//! function's own rules are tested in the crate, over memory.

use std::sync::Arc;

use project_lifecycle_kit::{NO_SUCH_TRANSITION, ProjectLifecycle, SLUG};
use studio_kit_ports::project::ProjectPhases;
use studio_kit_ports::runtime::{KitObjects, Refusal};

use super::installed::{KitInstaller, PLATFORM_TENANT};
use super::runtime::{PortAccess, PortObjects, mount, port_refused};
use super::testing::{
    ADMIN, ORG, PLATFORM_ADMIN, PROJECT, anyone, caller, installer_over, runtime_of,
};

fn setup() -> (Arc<KitInstaller>, ProjectLifecycle) {
    let installer = installer_over(crate::domain_model::port::in_memory());
    let objects: Arc<dyn KitObjects> = Arc::new(PortObjects(runtime_of(&installer)));
    (installer, ProjectLifecycle::new(objects))
}

/// Every route the kit's function serves is one its kit.json claims: the
/// claimed-route gate studio-kits mounts it through lets it in.
#[test]
fn the_kit_s_routes_pass_the_claimed_route_gate() {
    let (_, lifecycle) = setup();
    let routes = project_lifecycle_kit::routes(
        Arc::new(lifecycle),
        Arc::new(PortAccess(anyone())),
        port_refused,
    );
    let openapi = toolkit::api::OpenApiRegistryImpl::new();
    let _mounted: axum::Router = mount(SLUG, &routes, axum::Router::new(), &openapi)
        .expect("every route of Project lifecycle is claimed");
}

/// The crate's function is one of the kit functions studio-kits starts.
#[test]
fn the_crate_s_function_is_registered() {
    assert!(
        super::runtime::functions().iter().any(|f| f.kit == SLUG),
        "project-lifecycle-kit registers its KitFunction"
    );
}

#[tokio::test]
async fn a_project_s_phase_is_the_organization_s_model_s_where_the_kit_applies() {
    let (installer, lifecycle) = setup();
    let admin = caller(ADMIN, ORG);

    // A built-in kit is a base kit by default: it applies, with no phase yet.
    let none = lifecycle.project_phase(&admin, PROJECT).await.unwrap();
    assert!(none.installed);
    assert_eq!(none.phase, None);
    let set = lifecycle
        .set_project_phase(&admin, PROJECT, "idea", None)
        .await
        .unwrap();
    assert_eq!(set.phase.as_deref(), Some("idea"));
    assert_eq!(set.owner, Some(ADMIN.to_string()), "the caller owns it");
    assert!(set.since.is_some());
    assert!(matches!(
        lifecycle
            .set_project_phase(&admin, PROJECT, "run", None)
            .await,
        Err(Refusal::Precondition("phase", _, NO_SUCH_TRANSITION))
    ));
    lifecycle
        .set_project_phase(&admin, PROJECT, "discovery", Some("someone"))
        .await
        .unwrap();
    // Every project's phase, read from the organization's model.
    let reached =
        studio_kit_ports::reach::Reached::vouch(crate::org_scope::voucher(), &admin, ORG).unwrap();
    let (applies, rows) = lifecycle.project_phases(&reached).await.unwrap();
    assert!(applies);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, PROJECT.to_string());
    assert_eq!(rows[0].1, "discovery");
    assert_eq!(rows[0].2.as_deref(), Some("someone"));
    let by_project = lifecycle.phases_in(&reached).await.unwrap().unwrap();
    assert_eq!(
        by_project.get(&PROJECT).map(String::as_str),
        Some("discovery")
    );

    // The platform takes the base kit away: no phase is read or written.
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    installer.uninstall_base(&platform, SLUG).await.unwrap();
    installer.reconcile_models(ORG).await.unwrap();
    let gone = lifecycle.project_phase(&admin, PROJECT).await.unwrap();
    assert!(!gone.installed);
    assert!(matches!(
        lifecycle
            .set_project_phase(&admin, PROJECT, "build", None)
            .await,
        Err(Refusal::KitNotInstalled(_))
    ));
    let (applies, rows) = lifecycle.project_phases(&reached).await.unwrap();
    assert!(!applies && rows.is_empty());
    assert_eq!(lifecycle.phases_in(&reached).await.unwrap(), None);
}
