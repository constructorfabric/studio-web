//! The kit-runtime port and the registry under it, on fixture kits in place
//! of the built-in ones ([`RUNTIME_KITS`]): the Inbox sources a kit brings,
//! its model in and out of the organization's, what the port answers a
//! kit's function ([`PortObjects`]), and the claimed-route gate. Each kit
//! crate's function is held to its own `kit.json` in its crate.

use std::sync::{Arc, LazyLock};

use async_trait::async_trait;

use axum::Router;
use serde_json::json;
use studio_kit_ports::runtime::KitObjects;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OpenApiRegistryImpl, OperationBuilder};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::*;
use crate::domain_model::port::kit_entity_id;
use crate::kit_registry::installed::{KitInstaller, PLATFORM_TENANT, service_context};
use crate::kit_registry::models::FixedModels;
use crate::kit_registry::service::{builtin_catalogue, official_catalogue};
use crate::kit_registry::testing::{
    ADMIN, Admins, DEAL, FakeKitSet, Memory, ORG, PLATFORM_ADMIN, PROJECT, caller, installer_over,
    runtime_of, use_kit_set,
};

/// A base kit at the organization and its projects that brings a model:
/// its own type, two fields of Project, and a query Inbox source over them;
/// it claims a write on studio-kits and lists two reads.
const PLAN: &str = "fx-plan";
/// Its type, its field of Project, and its Inbox source.
const PLAN_TYPE: &str = "fx-stage";
const PLAN_FIELD: &str = "fx_stage";
const PLAN_SOURCE: &str = "fx-plan-waiting";
/// A kit an organization or a project takes on its own, with two
/// `endpoint` Inbox sources.
const PROBE: &str = "fx-probe";
/// Two base kits that turn on one of the sources Studio reads itself each
/// ([`studio_sources`]); the first brings a model.
const PULLS: &str = "fx-pulls";
const REVIEWS: &str = "fx-reviews";
/// A kit only an organization takes, with two `endpoint` Inbox sources: one
/// its `every_organization` names (an invitation from another
/// organization), which reaches organizations without the kit, and one
/// that does not.
const SHARE: &str = "fx-share";

/// Two of the sources Studio reads itself, as this build registers them
/// (`studio_kit_ports::inbox::sources`), sorted: [`PULLS`] turns the first
/// on, [`REVIEWS`] the second. `None` when the build registers fewer.
fn studio_sources() -> Option<[&'static str; 2]> {
    let mut ids: Vec<&'static str> = studio_kit_ports::inbox::sources().map(|s| s.id).collect();
    ids.sort_unstable();
    ids.dedup();
    match ids.as_slice() {
        [first, second, ..] => Some([*first, *second]),
        _ => None,
    }
}

/// `body`, kept for the test binary's life, as a fixture kit set holds it.
fn leak(body: serde_json::Value) -> &'static str {
    Box::leak(body.to_string().into_boxed_str())
}

/// A fixture `kit.json`: `slug`, named `name`, on `levels`, with `more`.
fn fixture_kit(slug: &str, name: &str, levels: &[&str], more: serde_json::Value) -> &'static str {
    let mut kit = json!({
        "manifest_version": "1",
        "slug": slug,
        "version": "0.1.0",
        "name": name,
        "description": "A fixture kit of the kit-runtime tests.",
        "publisher": "Fixture",
        "levels": levels,
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        kit[key] = value.clone();
    }
    leak(kit)
}

/// The kits of these tests: [`PLAN`], [`PROBE`], [`PULLS`], [`REVIEWS`]
/// and the standard fixture project type [`DEAL`]. Studio has [`PLAN`],
/// [`PULLS`] and [`REVIEWS`] by default; [`PROBE`] and [`DEAL`] are taken
/// on their own.
static RUNTIME_KITS: LazyLock<FakeKitSet> = LazyLock::new(|| {
    let both = ["organization", "project"];
    let plan = fixture_kit(
        PLAN,
        "Plan",
        &both,
        json!({
            "model": {
                "types": [{
                    "name": PLAN_TYPE,
                    "label": "Stage",
                    "description": "A stage a project moves through.",
                    "fields": [
                        { "name": "order", "type": "integer", "description": "Where the stage sits" }
                    ]
                }],
                "fields": [
                    { "on": "project", "name": PLAN_FIELD, "type": "draft | done",
                      "description": "The stage the project is in" },
                    { "on": "project", "name": "fx_stage_owner", "type": "string?",
                      "description": "Who moves the project on" }
                ]
            },
            "inbox": [{
                "id": PLAN_SOURCE,
                "label": "A project waiting in its stage on its owner",
                "query": {
                    "type": "project",
                    "where": { "fx_stage_owner": { "_eq": "$me" } },
                    "fields": ["name", "tenant_id", "parent_tenant_id", PLAN_FIELD]
                },
                "title": "{name} waits in its stage",
                "workspace_field": "parent_tenant_id"
            }],
            "permissions": {
                "reads": [
                    "GET /studio-kits/v1/fx-plan/stage",
                    "GET /studio-kits/v1/fx-plan/stages"
                ],
                "writes": ["PUT /studio-kits/v1/fx-plan/stage"]
            },
            "gears": [
                { "gear": GEAR, "routes": ["PUT /studio-kits/v1/fx-plan/stage"] }
            ]
        }),
    );
    let probe = fixture_kit(
        PROBE,
        "Probe",
        &both,
        json!({
            "inbox": [
                { "id": "fx-probe-deploys", "label": "A probe you asked for failed",
                  "kind": "endpoint", "path": "/studio-fx-probe/v1/inbox/deploys" },
                { "id": "fx-probe-sign-in", "label": "Your probe sign-in runs out",
                  "kind": "endpoint", "path": "/studio-fx-probe/v1/inbox/sign-in" }
            ],
            "permissions": {
                "reads": [
                    "GET /studio-fx-probe/v1/inbox/deploys",
                    "GET /studio-fx-probe/v1/inbox/sign-in"
                ]
            }
        }),
    );
    let share = fixture_kit(
        SHARE,
        "Share",
        &["organization"],
        json!({
            "inbox": [
                { "id": "fx-share-invites", "label": "Another organization invites yours",
                  "kind": "endpoint", "path": "/studio-fx-share/v1/inbox/invites" },
                { "id": "fx-share-given", "label": "A share you gave changed",
                  "kind": "endpoint", "path": "/studio-fx-share/v1/inbox/given" }
            ],
            "permissions": {
                "reads": [
                    "GET /studio-fx-share/v1/inbox/invites",
                    "GET /studio-fx-share/v1/inbox/given"
                ]
            },
            "every_organization": { "inbox": ["fx-share-invites"] }
        }),
    );
    let studio_source = |which: usize| -> serde_json::Value {
        match studio_sources() {
            Some(ids) => json!([{ "id": ids[which], "label": "Waiting on you", "kind": "studio" }]),
            None => json!([]),
        }
    };
    let pulls = fixture_kit(
        PULLS,
        "Pulls",
        &both,
        json!({
            "model": {
                "types": [{
                    "name": "fx-pull",
                    "label": "Pull",
                    "description": "A change waiting to be taken.",
                    "fields": [
                        { "name": "title", "type": "string", "required": true, "description": "What it changes" }
                    ]
                }]
            },
            "inbox": studio_source(0)
        }),
    );
    let reviews = fixture_kit(
        REVIEWS,
        "Reviews",
        &["project"],
        json!({ "inbox": studio_source(1) }),
    );
    let studio = leak(json!({
        "edition": crate::composition::EDITION_STUDIO,
        "kits": {
            "required": [],
            "default": [PLAN, PULLS, REVIEWS],
            "optional": [PROBE, DEAL, SHARE]
        }
    }));
    let glasshouse = leak(json!({
        "edition": crate::composition::EDITION_GLASSHOUSE,
        "kits": {}
    }));
    FakeKitSet::new(
        &[
            plan,
            probe,
            pulls,
            reviews,
            share,
            FakeKitSet::standard().body(DEAL),
        ],
        &[],
        &[
            (crate::composition::EDITION_STUDIO, studio),
            (crate::composition::EDITION_GLASSHOUSE, glasshouse),
        ],
    )
});

fn setup() -> (
    Arc<KitInstaller>,
    Arc<dyn crate::domain_model::port::DomainObjects>,
) {
    let port = crate::domain_model::port::in_memory();
    (installer_over(port.clone()), port)
}

#[tokio::test]
async fn an_installed_kit_s_inbox_sources_apply_to_the_organization() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let (installer, _) = setup();
    let member = caller(Uuid::from_u128(0x3e), ORG);
    let sources = installer.inbox_sources(&member, ORG).await.unwrap();
    let ours: Vec<_> = sources.iter().filter(|s| s.kit_slug == PLAN).collect();
    assert_eq!(ours.len(), 1, "{sources:?}");
    assert_eq!(ours[0].kit_name, "Plan");
    assert_eq!(ours[0].source.id, PLAN_SOURCE);
    // Every other source is Studio's own, turned on by its built-in kit, or an
    // `endpoint` source of a kit a project may have on its own: its route
    // answers where it applies.
    assert!(
        sources
            .iter()
            .filter(|s| s.kit_slug != PLAN)
            .all(|s| matches!(s.source.kind(), "endpoint" | "studio")),
        "{sources:?}"
    );

    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    installer.uninstall_base(&platform, PLAN).await.unwrap();
    assert!(
        installer
            .inbox_sources(&member, ORG)
            .await
            .unwrap()
            .iter()
            .all(|s| s.kit_slug != PLAN)
    );

    // A query source of a kit installed nowhere is never listed; a kit's
    // endpoint sources are, before and after an organization installs it,
    // once each.
    let probe = |sources: &[crate::kit_registry::inbox::KitInboxSource]| {
        let mut ids: Vec<String> = sources
            .iter()
            .filter(|s| s.kit_slug == PROBE)
            .map(|s| s.source.id.clone())
            .collect();
        ids.sort();
        ids
    };
    let before = installer.inbox_sources(&member, ORG).await.unwrap();
    assert_eq!(probe(&before), ["fx-probe-deploys", "fx-probe-sign-in"]);
    installer
        .install_for_organization(&platform, ORG, PROBE, None)
        .await
        .unwrap();
    let after = installer.inbox_sources(&member, ORG).await.unwrap();
    assert_eq!(probe(&after), ["fx-probe-deploys", "fx-probe-sign-in"]);
}

/// ADR-0086 Amendment 4: what another organization sent this one reaches it
/// whether it installed the kit or not, where the kit's `every_organization`
/// names the source; the kit's other sources wait for an install.
#[tokio::test]
async fn a_source_that_reaches_every_organization_is_listed_without_its_kit() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let (installer, _) = setup();
    let member = caller(Uuid::from_u128(0x3e), ORG);
    let share = |sources: &[crate::kit_registry::inbox::KitInboxSource]| {
        let mut ids: Vec<String> = sources
            .iter()
            .filter(|s| s.kit_slug == SHARE)
            .map(|s| s.source.id.clone())
            .collect();
        ids.sort();
        ids
    };
    let before = installer.inbox_sources(&member, ORG).await.unwrap();
    assert_eq!(share(&before), ["fx-share-invites"]);
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    installer
        .install_for_organization(&platform, ORG, SHARE, None)
        .await
        .unwrap();
    let after = installer.inbox_sources(&member, ORG).await.unwrap();
    assert_eq!(share(&after), ["fx-share-given", "fx-share-invites"]);
}

/// A platform administrator's home is the platform's tenant, where no kit's
/// overlay is applied: a kit's query would be refused there, and the Inbox
/// said "not everything could be read" for it.
#[tokio::test]
async fn the_platform_tenant_lists_no_kit_query_sources() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let (installer, _) = setup();
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    let sources = installer
        .inbox_sources(&platform, PLATFORM_TENANT)
        .await
        .unwrap();
    assert!(
        sources
            .iter()
            .all(|s| matches!(s.source.kind(), "endpoint" | "studio")),
        "{sources:?}"
    );
    assert!(sources.iter().all(|s| s.kit_slug != PLAN), "{sources:?}");
}

#[tokio::test]
async fn studio_s_own_inbox_sources_come_and_go_with_their_kits() {
    let Some([pulls_source, reviews_source]) = studio_sources() else {
        // This build registers fewer than two of Studio's own sources: no
        // fixture kit turns one on.
        return;
    };
    let _kits = use_kit_set(&RUNTIME_KITS);
    let (installer, _) = setup();
    let member = caller(Uuid::from_u128(0x3e), ORG);
    let studio = |sources: Vec<crate::kit_registry::inbox::KitInboxSource>| {
        let mut ids: Vec<(String, String)> = sources
            .into_iter()
            .filter(|s| s.source.kind() == "studio")
            .map(|s| (s.kit_slug, s.source.id))
            .collect();
        ids.sort();
        ids
    };
    let pair = |kit: &str, id: &str| (kit.to_owned(), id.to_owned());
    // Both kits are base kits: every organization has both sources.
    assert_eq!(
        studio(installer.inbox_sources(&member, ORG).await.unwrap()),
        [pair(PULLS, pulls_source), pair(REVIEWS, reviews_source)]
    );
    // Without one there is no source of its; the other stays, and nothing
    // is restarted for it.
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    installer.uninstall_base(&platform, REVIEWS).await.unwrap();
    assert_eq!(
        studio(installer.inbox_sources(&member, ORG).await.unwrap()),
        [pair(PULLS, pulls_source)]
    );
    // Without the other either, none of Studio's own.
    installer.uninstall_base(&platform, PULLS).await.unwrap();
    assert!(studio(installer.inbox_sources(&member, ORG).await.unwrap()).is_empty());
    // A kit that brings a model is the organization's: a project cannot take
    // it while the organization's model does not carry it, so nothing turns
    // its source on behind the organization's back.
    let admin = caller(ADMIN, ORG);
    assert!(matches!(
        installer
            .install_for_project(&admin, PROJECT, PULLS, None)
            .await,
        Err(Refusal::ModelKitNotForProject(slug)) if slug == PULLS
    ));
    assert!(studio(installer.inbox_sources(&member, ORG).await.unwrap()).is_empty());
    // The organization installs it for itself: its source is back, and goes
    // again when the organization removes it.
    installer
        .install_for_organization(&admin, ORG, PULLS, None)
        .await
        .unwrap();
    assert_eq!(
        studio(installer.inbox_sources(&member, ORG).await.unwrap()),
        [pair(PULLS, pulls_source)]
    );
    installer
        .uninstall_for_organization(&admin, ORG, PULLS)
        .await
        .unwrap();
    assert!(studio(installer.inbox_sources(&member, ORG).await.unwrap()).is_empty());
}

#[tokio::test]
async fn a_kit_s_model_comes_and_goes_with_the_kit() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let (installer, port) = setup();
    let runtime = runtime_of(&installer);
    let org = service_context(ORG).unwrap();
    let admin = caller(ADMIN, ORG);

    // A built-in kit is a base kit by default: the organization's model gets
    // its overlay when the organization is read.
    assert!(installer.reconcile_models(ORG).await.unwrap().is_empty());
    let carried = port.kit_models(&org).await.unwrap();
    assert!(carried.contains_key(PLAN), "{carried:?}");
    assert!(
        runtime
            .applies_to_project(&admin, PROJECT, PLAN)
            .await
            .unwrap()
    );
    assert!(
        runtime
            .applies_to_organization(&admin, ORG, PLAN)
            .await
            .unwrap()
    );

    // A kit that brings a model is the organization's: the organization's
    // model already carries this one, so a project may take its screens,
    // and the model stays as it was.
    let before = port.kit_models(&org).await.unwrap();
    installer
        .install_for_project(&admin, PROJECT, PLAN, None)
        .await
        .expect("the organization's model carries the kit");
    assert_eq!(port.kit_models(&org).await.unwrap(), before);
    installer
        .uninstall_for_project(&admin, PROJECT, PLAN)
        .await
        .unwrap();
    assert_eq!(port.kit_models(&org).await.unwrap(), before);

    // The platform takes the base kit away: the model loses the fields, and
    // the kit applies nowhere.
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    installer.uninstall_base(&platform, PLAN).await.unwrap();
    installer.reconcile_models(ORG).await.unwrap();
    assert!(!port.kit_models(&org).await.unwrap().contains_key(PLAN));
    assert!(
        !runtime
            .applies_to_project(&admin, PROJECT, PLAN)
            .await
            .unwrap()
    );
    assert!(
        !runtime
            .applies_to_organization(&admin, ORG, PLAN)
            .await
            .unwrap()
    );

    // The organization installs it for itself: back, at once.
    installer
        .install_for_organization(&admin, ORG, PLAN, None)
        .await
        .unwrap();
    assert!(port.kit_models(&org).await.unwrap().contains_key(PLAN));
    // And uninstalls it: gone again, at once.
    installer
        .uninstall_for_organization(&admin, ORG, PLAN)
        .await
        .unwrap();
    assert!(!port.kit_models(&org).await.unwrap().contains_key(PLAN));
}

/// A kit this deployment does not run is installed without its model: neither
/// the reconcile nor an install writes its layer, and switching it on brings
/// the layer back at the next reconcile.
#[test]
fn a_switched_off_kit_is_installed_without_its_model() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (installer, port) = setup();
    let org = service_context(ORG).unwrap();
    let admin = caller(ADMIN, ORG);
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    let off = || crate::composition::Composition::Only(Default::default());
    crate::composition::with(off(), || {
        rt.block_on(async {
            assert!(installer.reconcile_models(ORG).await.unwrap().is_empty());
            assert!(!port.kit_models(&org).await.unwrap().contains_key(PLAN));
            installer.uninstall_base(&platform, PLAN).await.unwrap();
            installer
                .install_for_organization(&admin, ORG, PLAN, None)
                .await
                .unwrap();
            assert!(!port.kit_models(&org).await.unwrap().contains_key(PLAN));
        })
    });
    rt.block_on(async {
        assert!(installer.reconcile_models(ORG).await.unwrap().is_empty());
        assert!(port.kit_models(&org).await.unwrap().contains_key(PLAN));
    });
}

/// The model port, counting what the kits ask of it.
struct Counting {
    inner: Arc<dyn crate::domain_model::port::DomainObjects>,
    syncs: std::sync::atomic::AtomicUsize,
    model_reads: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl crate::domain_model::port::DomainObjects for Counting {
    async fn upsert(
        &self,
        ctx: &SecurityContext,
        entity: &str,
        key: &str,
        payload: serde_json::Value,
    ) -> anyhow::Result<String> {
        self.inner.upsert(ctx, entity, key, payload).await
    }
    async fn list(
        &self,
        ctx: &SecurityContext,
        entity: &str,
    ) -> anyhow::Result<Vec<crate::domain_model::port::StoredObject>> {
        self.inner.list(ctx, entity).await
    }
    async fn query(
        &self,
        ctx: &SecurityContext,
        body: serde_json::Value,
    ) -> anyhow::Result<(Vec<crate::domain_model::port::StoredObject>, usize)> {
        self.inner.query(ctx, body).await
    }
    async fn sync_kit_model(
        &self,
        ctx: &SecurityContext,
        slug: &str,
        version: &str,
        overlay: Option<&crate::domain_model::port::KitOverlay>,
    ) -> anyhow::Result<crate::domain_model::port::KitModelChange> {
        self.syncs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.sync_kit_model(ctx, slug, version, overlay).await
    }
    async fn kit_models(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        self.model_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.kit_models(ctx).await
    }
}

/// What Dev showed (#1077): every read of the kits synced every kit's model
/// (a model read, a type listing per kit, a warning per conflict). A read
/// that finds the kits the model was last brought in step with touches the
/// model not at all; a base kit's change still reaches it on the next read.
#[tokio::test]
async fn reading_the_kits_twice_with_nothing_changed_writes_nothing() {
    use crate::domain_model::port::DomainObjects;
    use std::sync::atomic::Ordering;

    let _kits = use_kit_set(&RUNTIME_KITS);
    let mut library = builtin_catalogue();
    library.extend(official_catalogue());
    let counting = Arc::new(Counting {
        inner: crate::domain_model::port::in_memory(),
        syncs: Default::default(),
        model_reads: Default::default(),
    });
    let installer = Arc::new(
        KitInstaller::new(library, Arc::new(Memory::default()), Arc::new(Admins))
            .with_models(Arc::new(FixedModels(counting.clone()))),
    );
    let runtime = runtime_of(&installer);
    let org = service_context(ORG).unwrap();
    let member = caller(Uuid::from_u128(0x3e), ORG);
    let admin = caller(ADMIN, ORG);

    // The first read brings the base kits' models in.
    installer.inbox_sources(&member, ORG).await.unwrap();
    assert!(counting.syncs.load(Ordering::SeqCst) > 0);
    assert!(counting.kit_models(&org).await.unwrap().contains_key(PLAN));

    // Every read after it, of whatever kind, leaves the model alone.
    counting.syncs.store(0, Ordering::SeqCst);
    counting.model_reads.store(0, Ordering::SeqCst);
    installer.models_in_step(ORG).await.unwrap();
    installer.inbox_sources(&member, ORG).await.unwrap();
    // What a kit's function reads (a project's own object), through the port.
    assert!(
        runtime
            .applies_to_project(&admin, PROJECT, PLAN)
            .await
            .unwrap()
    );
    let (_, at) = runtime.org_ctx(&admin, PROJECT).await.unwrap();
    runtime.models_in_step(ORG).await.unwrap();
    runtime.project_object(&at, PROJECT).await.unwrap();
    assert_eq!(
        counting.syncs.load(Ordering::SeqCst),
        0,
        "nothing was written"
    );
    assert_eq!(
        counting.model_reads.load(Ordering::SeqCst),
        0,
        "the model was not even read"
    );

    // The platform takes a base kit away: the next read takes its model out
    // of the organization's (ADR-0070), and the one after leaves it again.
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    installer.uninstall_base(&platform, PLAN).await.unwrap();
    installer.models_in_step(ORG).await.unwrap();
    assert!(counting.syncs.load(Ordering::SeqCst) > 0);
    assert!(!counting.kit_models(&org).await.unwrap().contains_key(PLAN));
    counting.syncs.store(0, Ordering::SeqCst);
    installer.models_in_step(ORG).await.unwrap();
    assert_eq!(counting.syncs.load(Ordering::SeqCst), 0);

    // Concurrent first reads of another organization reconcile once.
    let other = Uuid::from_u128(0x0e2);
    let before = counting.model_reads.load(Ordering::SeqCst);
    let reads = (0..6).map(|_| installer.models_in_step(other));
    for r in futures_util::future::join_all(reads).await {
        r.unwrap();
    }
    assert_eq!(
        counting.model_reads.load(Ordering::SeqCst) - before,
        1,
        "one reconciliation, not one per read"
    );
}

#[tokio::test]
async fn the_port_reads_and_writes_the_project_s_own_object() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let (installer, _) = setup();
    let runtime = runtime_of(&installer);
    let admin = caller(ADMIN, ORG);
    installer.reconcile_models(ORG).await.unwrap();

    let (org, at) = runtime.org_ctx(&admin, PROJECT).await.unwrap();
    assert_eq!(org, ORG, "a project's model is its organization's");
    assert!(runtime.models().is_some());
    assert_eq!(runtime.project_object(&at, PROJECT).await.unwrap(), None);

    runtime
        .put_project_object(
            &at,
            PROJECT,
            json!({ "tenant_id": PROJECT.to_string(), PLAN_FIELD: "draft" }),
        )
        .await
        .unwrap();
    let (_, payload) = runtime
        .project_object(&at, PROJECT)
        .await
        .unwrap()
        .expect("written");
    assert_eq!(payload[PLAN_FIELD], "draft");
    assert_eq!(payload["tenant_id"], PROJECT.to_string());
}

/// Where a kit does not apply, the port answers a kit's function no scope;
/// where it does, the scope is the project's in its organization, and the
/// kit's project object and its own objects are the organization's model's.
#[tokio::test]
async fn the_port_scopes_a_kit_s_objects_to_the_project_where_the_kit_applies() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let (installer, _) = setup();
    let admin = caller(ADMIN, ORG);
    let objects = PortObjects(runtime_of(&installer));
    // A project type nobody installed applies nowhere.
    assert!(
        objects
            .applies(&admin, PROJECT, DEAL)
            .await
            .unwrap()
            .is_none()
    );

    installer
        .install_for_project(&admin, PROJECT, DEAL, None)
        .await
        .expect("a project type installs for one project");
    let scope = objects
        .applies(&admin, PROJECT, DEAL)
        .await
        .unwrap()
        .expect("the kit applies to the project");
    assert_eq!(
        scope.organization(),
        ORG,
        "a project's model is its organization's"
    );
    assert_eq!((scope.kit(), scope.project()), (DEAL, PROJECT));

    // Its fields of the project are the project's own object's.
    objects
        .put_project_object(
            &scope,
            json!({ "tenant_id": PROJECT.to_string(), "target": "A target" }),
        )
        .await
        .unwrap();
    let object = objects
        .project_object(&scope)
        .await
        .unwrap()
        .expect("written");
    assert_eq!(object["target"], "A target");
    assert_eq!(object["tenant_id"], PROJECT.to_string());

    // Its own type's objects, in the project's scope: written, listed and
    // deleted by the type's name in the kit's overlay.
    objects
        .upsert(
            &scope,
            "fx-deal-item",
            "first",
            json!({ "title": "Something found" }),
        )
        .await
        .unwrap();
    let stored = objects.list(&scope, "fx-deal-item").await.unwrap();
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert_eq!(stored[0].payload["title"], "Something found");
    objects
        .delete(&scope, &stored[0].instance_id)
        .await
        .unwrap();
    assert!(
        objects
            .list(&scope, "fx-deal-item")
            .await
            .unwrap()
            .is_empty()
    );
}

/// Every project of the organization whose field of a kit holds one of the
/// values asked, read from the organization's model while the kit applies
/// there; nothing once the platform takes the base kit away.
#[tokio::test]
async fn the_port_finds_projects_by_a_kit_s_field_where_the_kit_applies() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let (installer, _) = setup();
    let admin = caller(ADMIN, ORG);
    let objects = PortObjects(runtime_of(&installer));
    let scope = objects
        .applies(&admin, PROJECT, PLAN)
        .await
        .unwrap()
        .expect("a base kit applies");
    objects
        .put_project_object(
            &scope,
            json!({ "tenant_id": PROJECT.to_string(), PLAN_FIELD: "draft" }),
        )
        .await
        .unwrap();
    let reached =
        studio_kit_ports::reach::Reached::vouch(crate::org_scope::voucher(), &admin, ORG).unwrap();
    let draft = ["draft".to_owned()];
    let rows = objects
        .projects_where(&reached, PLAN, PLAN_FIELD, &draft)
        .await
        .unwrap()
        .expect("the kit applies to the organization");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["tenant_id"], PROJECT.to_string());
    assert_eq!(rows[0][PLAN_FIELD], "draft");
    assert_eq!(
        objects
            .projects_where(&reached, PLAN, PLAN_FIELD, &["done".to_owned()])
            .await
            .unwrap(),
        Some(Vec::new())
    );

    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    installer.uninstall_base(&platform, PLAN).await.unwrap();
    installer.reconcile_models(ORG).await.unwrap();
    assert!(
        objects
            .applies(&admin, PROJECT, PLAN)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        objects
            .projects_where(&reached, PLAN, PLAN_FIELD, &draft)
            .await
            .unwrap(),
        None
    );
}

/// A refusal of the core's own that the port has no variant for is answered
/// as studio-kits answers it; the port's own are the core's same variants.
#[test]
fn a_kit_function_s_refusal_is_answered_as_studio_kits_answers_it() {
    let kit = port_refused(port::Refusal::KitNotInstalled(DEAL.into()));
    let core = refused(Refusal::KitNotInstalled(DEAL.into()));
    assert_eq!(format!("{kit:?}"), format!("{core:?}"));
    let forbidden = port_refused(port::Refusal::Forbidden("FX_LEAD_REQUIRED"));
    assert!(format!("{forbidden:?}").contains("FX_LEAD_REQUIRED"));
}

#[test]
fn a_kit_serves_its_claimed_writes_and_its_listed_reads_only() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let serves = super::super::claims::kit_serves;
    // The plan claims `PUT …/stage` on studio-kits and lists its two reads.
    assert!(serves(PLAN, GEAR, "PUT", "/studio-kits/v1/fx-plan/stage"));
    assert!(serves(PLAN, GEAR, "GET", "/studio-kits/v1/fx-plan/stages"));
    // Not on another gear, not another kit's, not a route nobody claims.
    assert!(!serves(
        PLAN,
        "studio-fx-elsewhere",
        "PUT",
        "/studio-kits/v1/fx-plan/stage"
    ));
    assert!(serves(DEAL, GEAR, "PUT", "/studio-kits/v1/fx-deal/deal"));
    assert!(!serves(PLAN, GEAR, "PUT", "/studio-kits/v1/fx-deal/deal"));
    assert!(!serves(
        PLAN,
        GEAR,
        "DELETE",
        "/studio-kits/v1/fx-plan/stage"
    ));
    assert!(!serves(
        "fx-no-such-kit",
        GEAR,
        "GET",
        "/studio-kits/v1/fx-plan/stage"
    ));
}

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

async fn nothing() -> StatusCode {
    StatusCode::NO_CONTENT
}

/// A kit function that serves `routes`, `(METHOD, path)`.
struct Serves(&'static [(&'static str, &'static str)]);

impl KitRoutes for Serves {
    fn register_rest(&self, mut router: Router, openapi: &dyn OpenApiRegistry) -> Router {
        for (i, (method, path)) in self.0.iter().enumerate() {
            let builder = match *method {
                "GET" => OperationBuilder::get(*path),
                "PUT" => OperationBuilder::put(*path),
                "POST" => OperationBuilder::post(*path),
                _ => OperationBuilder::delete(*path),
            };
            router = builder
                .operation_id(format!("studio_kits.test_{i}"))
                .summary("A test route")
                .tag("StudioKits")
                .authenticated()
                .require_license_features::<License>([])
                .handler(nothing)
                .no_content_response(StatusCode::NO_CONTENT, "Done")
                .register(router, openapi);
        }
        router
    }
}

#[test]
fn the_gate_mounts_a_kit_s_claimed_routes() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let openapi = OpenApiRegistryImpl::new();
    let routes = Serves(&[
        ("GET", "/studio-kits/v1/fx-plan/stage"),
        ("PUT", "/studio-kits/v1/fx-plan/stage"),
        ("GET", "/studio-kits/v1/fx-plan/stages"),
    ]);
    let _mounted: axum::Router =
        mount(PLAN, &routes, Router::new(), &openapi).expect("every route is claimed");
}

#[test]
fn the_gate_refuses_a_kit_s_unclaimed_route() {
    let _kits = use_kit_set(&RUNTIME_KITS);
    let openapi = OpenApiRegistryImpl::new();
    // A write the kit does not claim, and another kit's write.
    let routes = Serves(&[
        ("GET", "/studio-kits/v1/fx-plan/stage"),
        ("POST", "/studio-kits/v1/fx-plan/stage/undo"),
        ("PUT", "/studio-kits/v1/fx-deal/deal"),
    ]);
    let err = mount(PLAN, &routes, Router::new(), &openapi)
        .expect_err("an unclaimed route stops the gear")
        .to_string();
    assert!(
        err.contains("POST /studio-kits/v1/fx-plan/stage/undo")
            && err.contains("PUT /studio-kits/v1/fx-deal/deal")
            && !err.contains("GET /studio-kits/v1/fx-plan/stage,"),
        "{err}"
    );
}

#[test]
fn no_two_kit_functions_share_a_kit_or_an_order() {
    let mut kits = std::collections::BTreeSet::new();
    let mut orders = std::collections::BTreeSet::new();
    for f in functions() {
        assert!(kits.insert(f.kit), "two functions for the kit {}", f.kit);
        assert!(orders.insert(f.order), "{} takes order {}", f.kit, f.order);
        assert!(
            super::super::manifest::builtin_manifest(f.kit).is_some(),
            "{} is not a built-in kit",
            f.kit
        );
    }
}

/// A type the domain model refuses as not in use here reaches a kit's
/// function as its own refusal and is answered as the domain model answers
/// it (ADR-0070 Amendment 1), not as a missing `domain.edit`.
#[tokio::test]
async fn a_dormant_type_reaches_a_kit_function_as_the_domain_models_refusal() {
    use axum::response::IntoResponse;
    use http_body_util::BodyExt;
    use studio_kit_ports::model::TypeAbsence;

    let dormant = TypeAbsence::Dormant {
        entity: kit_entity_id(PLAN, PLAN_TYPE),
        kit: PLAN.into(),
    };
    let refused = anyhow::Error::from(crate::domain_model::port::AccessError::Absent(
        dormant.clone(),
    ));
    let answered = match write_refusal(refused) {
        port::Refusal::TypeAbsent(a) => {
            assert_eq!(a, dormant);
            port_refused(port::Refusal::TypeAbsent(a))
        }
        other => panic!("{other:?}"),
    };
    let response = answered.into_response();
    assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8_lossy(&body);
    assert!(
        body.contains("DOMAIN_TYPE_DORMANT") && body.contains(PLAN),
        "{body}"
    );

    // The PDP's refusal stays what it was.
    let denied = anyhow::Error::from(crate::domain_model::port::AccessError::Denied);
    assert!(matches!(
        write_refusal(denied),
        port::Refusal::Forbidden(port::DOMAIN_EDIT_REQUIRED)
    ));
}
