//! A gear reaches its own records as itself (#1080): a member the PDP gives
//! nothing on a project still gets the records through the gear, which has
//! already authorized the project on its own route.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::access::{Access, AccessError, GearsKeepTheirOwn, ObjectPolicy, is_gear_itself};
use super::port::{DomainObjects, KeptByGear, Objects, OwnedObject, TypeNeed, as_gear, is_refusal};
use super::service::DomainModelService;
use super::store::InMemoryDomainStore;

const ORG: Uuid = Uuid::from_u128(7);
/// A kit's gear, which the kits' records know (`KitGear`, read from what
/// the build links): any linked one, none named. A build that links no kit
/// has none to read the root as, and the tests that need one end there.
fn kit_gear() -> Option<&'static str> {
    inventory::iter::<studio_kit_ports::composition::KitGear>
        .into_iter()
        .map(|g| g.gear)
        .next()
}
const PROJECT: Uuid = Uuid::from_u128(70);

/// A member of the organization on the `roles` model with no grant here.
fn member() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_type("user")
        .subject_tenant_id(ORG)
        .token_scopes(vec!["*".to_string()])
        .bearer_token("member-token".to_string())
        .build()
        .expect("test security context")
}

/// What the PDP answers that member: no grant carries `domain.view`.
struct NoGrant;

#[async_trait]
impl ObjectPolicy for NoGrant {
    async fn access(
        &self,
        _ctx: &SecurityContext,
        _action: &str,
        _entity: Option<&str>,
    ) -> Result<Access, AccessError> {
        Err(AccessError::Denied)
    }
}

fn need() -> TypeNeed {
    TypeNeed {
        declared_by: "studio-test".to_owned(),
        id: "test-extraction".into(),
        name: "Test Extraction".into(),
        description: "A gear's record.".into(),
        extends: Some("record".into()),
        bucket: Some("operations".into()),
        fields: vec![("path".into(), "string".into(), String::new())],
        relations: Vec::new(),
        held_by: Some("studio-test".into()),
        searchable: false,
    }
}

#[test]
fn the_gears_context_keeps_the_tenant_and_drops_the_callers_token() {
    let gear = as_gear(&member()).unwrap();
    assert_eq!(gear.subject_tenant_id(), ORG);
    assert!(gear.bearer_token().is_none());
    assert!(is_gear_itself(&gear));
}

#[tokio::test]
async fn a_member_without_a_grant_gets_a_gears_records_through_the_gear() {
    let service = Arc::new(
        DomainModelService::new(Arc::new(InMemoryDomainStore::default()))
            .with_policy(Arc::new(GearsKeepTheirOwn(Arc::new(NoGrant)))),
    );
    let callers: Arc<dyn DomainObjects> = Arc::new(Objects(service.clone()));
    let gears = KeptByGear::wrap(callers.clone());

    gears.ensure_type(&member(), &need()).await.unwrap();
    let written = gears
        .put_objects(
            &member(),
            "test-extraction",
            vec![OwnedObject {
                id: "ext-1".into(),
                scope: PROJECT.to_string(),
                payload: json!({ "path": "epics/GRN-6.md" }),
            }],
        )
        .await
        .unwrap();
    assert_eq!(written, 1);

    // As the caller, the PDP asks again and the member has no grant.
    match callers
        .list_in(&member(), "test-extraction", &PROJECT.to_string())
        .await
    {
        Ok(rows) => assert!(rows.is_empty(), "the PDP admitted {rows:?}"),
        Err(e) => assert!(is_refusal(&e), "{e:#}"),
    }

    let rows = gears
        .list_in(&member(), "test-extraction", &PROJECT.to_string())
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].payload["path"], "epics/GRN-6.md");
}

/// A kit gear reads the platform's tier as its reader of the root
/// (ADR-0079 Amendment 3, `TenantReach::as_gear_reading_root`): a read is
/// admitted as the gear's own is, and a write through it is refused. The
/// gear's own identity, which only a proof of the root makes there, writes.
#[tokio::test]
async fn a_kit_gears_reader_of_the_root_reads_and_writes_nothing() {
    use crate::organizations::kit_records;
    use studio_kit_ports::connectors::PLATFORM_ROOT_TENANT;
    let Some(gear) = kit_gear() else {
        return;
    };
    let policy = GearsKeepTheirOwn(Arc::new(NoGrant));

    let reader = kit_records::root_reader_context(gear).unwrap();
    assert!(is_gear_itself(&reader));
    assert!(
        policy
            .access(&reader, super::access::READ, None)
            .await
            .is_ok()
    );
    assert!(matches!(
        policy.access(&reader, super::access::WRITE, None).await,
        Err(AccessError::Denied)
    ));

    let own = kit_records::gear_context(gear, PLATFORM_ROOT_TENANT).unwrap();
    assert!(
        policy
            .access(&own, super::access::WRITE, None)
            .await
            .is_ok()
    );
}

/// A `DomainObjects` method `KeptByGear` does not forward falls to the
/// trait's default, which answers "not offered here" or nothing at all: the
/// gear's call then fails or comes back empty without a word. Every method the
/// trait declares is forwarded.
#[test]
fn every_port_method_is_forwarded_as_the_gear() {
    let src = include_str!("port.rs");
    let fns = |block: &str| -> std::collections::BTreeSet<String> {
        block
            .split("async fn ")
            .skip(1)
            .filter_map(|rest| rest.split(['(', '<']).next())
            .map(|name| name.trim().to_owned())
            .collect()
    };
    let body = |start: &str| -> &str {
        let at = src
            .find(start)
            .unwrap_or_else(|| panic!("no `{start}` in port.rs"));
        let rest = &src[at..];
        &rest[..rest
            .find(
                "
}
",
            )
            .unwrap_or(rest.len())]
    };
    let declared = fns(body("pub trait DomainObjects"));
    let forwarded = fns(body("impl DomainObjects for KeptByGear"));
    let missing: Vec<_> = declared.difference(&forwarded).collect();
    assert!(
        declared.len() > 10,
        "the scan found the trait: {declared:?}"
    );
    assert!(
        missing.is_empty(),
        "KeptByGear does not forward {missing:?}"
    );
}

/// The objects port a kit's crate reaches the model through
/// (`KitObjectsPort`) keeps a gear's record to the gear: the generic object
/// writes, a kit's plain calls on the port, neither forge one nor remove it.
/// The type is this test's own, held by `studio-test` (as studio-documents
/// holds `studio-document`, whose crate tests its records against the port's
/// in-memory double and leaves this refusal to the core).
#[tokio::test]
async fn the_kits_objects_port_refuses_a_held_record_to_the_generic_writes() {
    use studio_kit_ports::objects::OrgObjects;

    let ctx = SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(ORG)
        .token_scopes(vec!["*".to_string()])
        .build()
        .expect("test security context");
    let port: Arc<dyn OrgObjects> =
        Arc::new(super::port::KitObjectsPort(super::port::in_memory(), None));
    let gear = studio_kit_ports::objects::KeptByGear::wrap(Arc::clone(&port));
    gear.ensure_type(&ctx, &need()).await.unwrap();
    gear.put_objects(
        &ctx,
        "test-extraction",
        vec![OwnedObject {
            id: "ext-kept".into(),
            scope: PROJECT.to_string(),
            payload: json!({ "path": "kept.md" }),
        }],
    )
    .await
    .unwrap();

    let forged = port
        .upsert(
            &ctx,
            "test-extraction",
            "forged",
            json!({ "path": "forged.md" }),
        )
        .await
        .unwrap_err();
    assert!(
        forged.to_string().contains("kept by studio-test"),
        "{forged}"
    );

    let (stored, _) = port
        .query(
            &ctx,
            json!({"type": "test-extraction", "where": {"path": {"_eq": "kept.md"}}}),
        )
        .await
        .unwrap();
    assert_eq!(stored.len(), 1, "{stored:?}");
    // The caller's own organization, proven, as a kit's gear would pass it.
    let org =
        studio_kit_ports::reach::Reached::vouch(crate::org_scope::voucher(), &ctx, ORG).unwrap();
    let removed = port
        .delete(&ctx, &org, &stored[0].instance_id)
        .await
        .unwrap_err();
    assert!(removed.to_string().contains("kept by"), "{removed}");
}

/// The platform's approval queue (ADR-0079 Amendment 3). An organization's
/// administrator, whom the model refuses any write of their own in the
/// platform's root, puts the organization's request there through the core,
/// on the core's proof of the organization: the core writes it as its own,
/// under that organization, whatever the payload names. Another
/// organization's proof neither replaces nor takes it out; the
/// organization's own takes it out.
#[tokio::test]
async fn an_organization_asks_the_platform_through_the_core_and_writes_nothing_else_there() {
    use crate::organizations::kit_records;
    use studio_kit_ports::connectors::PLATFORM_ROOT_TENANT as ROOT;
    use studio_kit_ports::objects::{APPROVAL_REQUEST, OrgObjects, approval_id};
    use studio_kit_ports::reach::Reached;

    const OTHER: Uuid = Uuid::from_u128(8);
    let port: Arc<dyn OrgObjects> = Arc::new(super::port::KitObjectsPort(
        super::port::in_memory_without_grants(),
        None,
    ));
    let admin = member();
    let org = Reached::vouch(crate::org_scope::voucher(), &admin, ORG).unwrap();
    let other = Reached::vouch(crate::org_scope::voucher(), &admin, OTHER).unwrap();
    let Some(gear) = kit_gear() else {
        return;
    };
    let reader = kit_records::root_reader_context(gear).unwrap();
    let need = TypeNeed {
        declared_by: gear.to_owned(),
        id: APPROVAL_REQUEST.to_owned(),
        fields: vec![
            ("kind".into(), "string".into(), String::new()),
            ("organization_id".into(), "string".into(), String::new()),
            ("name".into(), "string".into(), String::new()),
        ],
        ..TypeNeed::default()
    };
    port.ensure_type(&reader, &need).await.unwrap();

    // The administrator's own write in the root is refused.
    let own = crate::org_scope::acting_in(&admin, ROOT).unwrap();
    let refused = port
        .put_objects(
            &own,
            APPROVAL_REQUEST,
            vec![OwnedObject {
                id: "forged".into(),
                scope: String::new(),
                payload: json!({ "kind": "gear-publication", "name": "forged" }),
            }],
        )
        .await
        .unwrap_err();
    assert!(is_refusal(&refused), "{refused:#}");

    // Through the core, on the organization's proof: its own request.
    let id = port
        .submit_approval(
            &org,
            "gear-publication",
            "Ledger",
            json!({ "name": "ledger", "organization_id": OTHER.to_string() }),
        )
        .await
        .unwrap();
    assert_eq!(id, approval_id("gear-publication", ORG, "ledger"));
    let queue = || {
        let (port, reader) = (&port, &reader);
        async move {
            port.query(reader, json!({ "type": APPROVAL_REQUEST }))
                .await
                .unwrap()
                .0
        }
    };
    let rows = queue().await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].instance_id, id);
    assert_eq!(rows[0].payload["organization_id"], ORG.to_string());

    // Another organization's proof takes nothing of this one's, and writes
    // its own request only.
    port.withdraw_approval(&other, "gear-publication", "ledger")
        .await
        .unwrap();
    let rows = queue().await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].instance_id, id);
    let theirs = port
        .submit_approval(
            &other,
            "gear-publication",
            "abacus",
            json!({ "name": "abacus" }),
        )
        .await
        .unwrap();
    assert_eq!(theirs, approval_id("gear-publication", OTHER, "abacus"));
    assert_eq!(queue().await.len(), 2);

    // The organization's own proof takes its request out.
    port.withdraw_approval(&org, "gear-publication", "LEDGER")
        .await
        .unwrap();
    let rows = queue().await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].payload["organization_id"], OTHER.to_string());

    // A proof of the root is no organization's.
    let platform = Reached::vouch(crate::org_scope::voucher(), &admin, ROOT).unwrap();
    assert!(
        port.submit_approval(&platform, "gear-publication", "ledger", json!({}))
            .await
            .is_err()
    );
}
