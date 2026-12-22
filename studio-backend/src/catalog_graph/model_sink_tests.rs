//! The catalogue as domain objects: the move out of the graph store, reads by
//! type, deletes, records kept apart, counts, and who may write. On the
//! fixtures' types ([`super::fixtures`]), not a kit's.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;

use serde_json::json;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::fixtures::{
    self, DATED, GEAR, ITEM_TYPE, LATE_TYPE, NODE_TYPES, PART_TYPE, PICTURES, dated, has_part,
    item, part, picture,
};
use super::model_sink::ModelSink;
use crate::domain_model::port::{DomainObjects, in_memory};
use studio_kit_ports::catalog_graph::{CatalogSink, GtsNode, MemorySink, graph_node_type_id};

fn ctx(tenant: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_string()])
        .build()
        .expect("test security context")
}

fn rig() -> (ModelSink, Arc<MemorySink>, Arc<dyn DomainObjects>) {
    let legacy = Arc::new(MemorySink::tenant_scoped());
    let port = in_memory();
    let sink = ModelSink::with_port(legacy.clone(), Arc::clone(&port), GEAR);
    (sink, legacy, port)
}

#[tokio::test]
async fn what_the_graph_store_held_moves_on_the_first_touch() {
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    legacy
        .upsert(&ctx(org), &[item("auth"), item("core")], &[])
        .await
        .unwrap();

    let items = sink.list(&ctx(org), Some("item.v1")).await.unwrap();
    let mut names: Vec<&str> = items
        .iter()
        .map(|n| n.value["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["auth", "core"]);
    assert!(
        items
            .iter()
            .all(|n| n.type_id == ITEM_TYPE && n.instance_id.starts_with("item:"))
    );

    let (objects, _) = port
        .query(&ctx(org), json!({"type": "fixture-item"}))
        .await
        .unwrap();
    assert_eq!(objects.len(), 2, "each item is a model object");

    legacy
        .upsert(&ctx(org), &[item("late")], &[])
        .await
        .unwrap();
    assert_eq!(
        sink.list(&ctx(org), Some("item.v1")).await.unwrap().len(),
        2,
        "moved once"
    );
}

/// The first move carries a gear's records kept by day under the id its
/// first version gave them, as the gear describes it: a tenant that version
/// finished has them under those ids already, and they stay readable.
#[tokio::test]
async fn the_first_move_carries_the_records_kept_by_day_under_their_first_ids() {
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    legacy
        .write_apart(&ctx(org), &DATED, &[dated("auth", 3), dated("core", 4)])
        .await
        .unwrap();
    // Not a node: a list leaves them out.
    assert!(sink.list(&ctx(org), None).await.unwrap().is_empty());

    let (objects, _) = port
        .query(&ctx(org), json!({"type": "fixture-dated"}))
        .await
        .unwrap();
    let mut ids: Vec<&str> = objects
        .iter()
        .map(|o| o.payload["catalog_id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["first:auth:3", "first:core:4"]);
    let read = sink
        .read_apart(&ctx(org), &DATED, Some("auth"), Some(0..10))
        .await
        .unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0], json!({"subject": "auth", "day": 3}));
}

#[tokio::test]
async fn a_sync_writes_nodes_and_relations_and_a_delete_removes_one() {
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, _, _) = rig();
    let i = item("auth");
    let p = part("auth-1");
    let edge = has_part(&i, &p);
    sink.upsert(&ctx(org), &[i.clone(), p.clone()], &[edge])
        .await
        .unwrap();
    assert_eq!(sink.list(&ctx(org), None).await.unwrap().len(), 2);
    assert_eq!(
        sink.count_of_type(&ctx(org), PART_TYPE, 10).await.unwrap(),
        (1, false)
    );

    sink.delete(&ctx(org), &p.instance_id).await.unwrap();
    assert!(
        sink.list(&ctx(org), Some("part.v1"))
            .await
            .unwrap()
            .is_empty()
    );
    sink.upsert(&ctx(org), std::slice::from_ref(&p), &[])
        .await
        .unwrap();
    assert_eq!(
        sink.list(&ctx(org), Some("part.v1")).await.unwrap().len(),
        1,
        "the key is writable again"
    );
}

#[tokio::test]
async fn a_tenant_reads_its_own_catalogue() {
    let _held = fixtures::held();
    let (sink, _, _) = rig();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    sink.upsert(&ctx(a), &[item("mine")], &[]).await.unwrap();
    assert!(
        sink.list(&ctx(b), Some("item.v1"))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn records_kept_by_day_are_read_by_day_and_subject() {
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, _, _) = rig();
    sink.write_apart(
        &ctx(org),
        &DATED,
        &[dated("auth", 10), dated("auth", 11), dated("core", 10)],
    )
    .await
    .unwrap();
    assert_eq!(
        sink.read_apart(&ctx(org), &DATED, Some("auth"), Some(10..11))
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        sink.read_apart(&ctx(org), &DATED, None, Some(0..100))
            .await
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn the_catalogue_is_its_gears_and_refused_to_the_generic_writes() {
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, _, port) = rig();
    sink.upsert(&ctx(org), &[item("auth")], &[]).await.unwrap();
    let refused = port
        .upsert(
            &ctx(org),
            "fixture-item",
            "forged",
            json!({"name": "forged"}),
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains(&format!("kept by {GEAR}")),
        "{refused}"
    );
    let types = sink.node_types(&ctx(org)).await.unwrap();
    assert!(
        types.iter().any(|t| t.leaf_id == "fixture-item"),
        "what a page lists is chosen among the model's types"
    );
}

#[tokio::test]
async fn switching_back_returns_the_catalogue_to_the_graph_store() {
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    sink.upsert(&ctx(org), &[item("auth"), part("auth-1")], &[])
        .await
        .unwrap();
    assert!(legacy.list(&ctx(org), None).await.unwrap().is_empty());

    let back = ModelSink::returning_with_port(legacy.clone(), Arc::clone(&port), GEAR);
    let listed = back.list(&ctx(org), None).await.unwrap();
    assert_eq!(
        listed.len(),
        2,
        "the graph store answers with what came back"
    );
    let (left, _) = port
        .query(&ctx(org), json!({"type": "fixture-item"}))
        .await
        .unwrap();
    assert!(left.is_empty(), "the model keeps no copy");
}

/// Records kept by day go back with the catalogue, through the graph store's
/// calls for them.
#[tokio::test]
async fn switching_back_returns_the_records_kept_by_day_too() {
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    sink.write_apart(&ctx(org), &DATED, &[dated("auth", 7)])
        .await
        .unwrap();
    let back = ModelSink::returning_with_port(legacy.clone(), Arc::clone(&port), GEAR);
    assert!(back.list(&ctx(org), None).await.unwrap().is_empty());
    assert_eq!(
        legacy
            .read_apart(&ctx(org), &DATED, Some("auth"), Some(0..10))
            .await
            .unwrap(),
        vec![json!({"subject": "auth", "day": 7})]
    );
}

#[tokio::test]
async fn every_node_type_survives_the_model_storage_boundary() {
    // A type once absent from ModelSink's mapping: reads sent its graph GTS
    // id to the domain query as an unknown type; writes dropped it.
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, _, _) = rig();
    let nodes: Vec<_> = NODE_TYPES
        .into_iter()
        .enumerate()
        .map(|(at, type_id)| GtsNode {
            type_id,
            instance_id: format!("catalog-boundary-{at}"),
            value: json!({"name": format!("Node {at}")}),
        })
        .collect();
    sink.upsert(&ctx(org), &nodes, &[]).await.unwrap();
    let graph_types: Vec<_> = NODE_TYPES.into_iter().map(graph_node_type_id).collect();
    let (rows, truncated) = sink
        .list_of_types(&ctx(org), &graph_types, 100)
        .await
        .unwrap();
    assert!(!truncated);
    assert_eq!(rows.len(), nodes.len());
    for node in nodes {
        let found = rows
            .iter()
            .find(|r| r.instance_id == node.instance_id)
            .unwrap();
        assert_eq!(found.type_id, node.type_id);
        assert_eq!(found.value, node.value);
    }
}

#[tokio::test]
async fn upgrading_a_completed_v1_catalogue_migrates_the_added_types_without_replaying_other_sources()
 {
    use crate::domain_model::port::OwnedObject;
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    let late = GtsNode {
        type_id: LATE_TYPE,
        instance_id: "late-existing".into(),
        value: json!({"name":"Existing late node", "image":"late:1"}),
    };
    legacy
        .upsert(&ctx(org), &[late.clone(), item("late-legacy-copy")], &[])
        .await
        .unwrap();
    legacy
        .write_apart(&ctx(org), &DATED, &[dated("old", 1)])
        .await
        .unwrap();
    port.put_objects(
        &ctx(org),
        "sync-state",
        vec![OwnedObject {
            id: format!("catalog-moved-v1:{GEAR}:{org}"),
            scope: String::new(),
            payload: json!({"status":"done"}),
        }],
    )
    .await
    .unwrap();
    let rows = sink.list(&ctx(org), Some(LATE_TYPE)).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].instance_id, late.instance_id);
    assert_eq!(rows[0].value, late.value);
    assert!(
        sink.list(&ctx(org), Some(ITEM_TYPE))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        sink.read_apart(&ctx(org), &DATED, None, Some(i64::MIN..i64::MAX))
            .await
            .unwrap()
            .is_empty()
    );
    // Retrying an incomplete v2 migration must not overwrite a domain copy
    // updated after v1 with the older still-live legacy node.
    let mut current = late.value.clone();
    current["image"] = json!("late:2");
    current["catalog_id"] = json!(late.instance_id);
    current["catalog_tenant"] = json!(org);
    port.put_objects(
        &ctx(org),
        "fixture-late",
        vec![OwnedObject {
            id: format!("cat-{}", late.instance_id),
            scope: String::new(),
            payload: current,
        }],
    )
    .await
    .unwrap();
    legacy
        .upsert(&ctx(org), std::slice::from_ref(&late), &[])
        .await
        .unwrap();
    port.put_objects(
        &ctx(org),
        "sync-state",
        vec![OwnedObject {
            id: format!("catalog-moved-v2:{GEAR}:{org}"),
            scope: String::new(),
            payload: json!({"status":"pending"}),
        }],
    )
    .await
    .unwrap();
    let retry = ModelSink::with_port(legacy.clone(), port.clone(), GEAR);
    let kept = retry.list(&ctx(org), Some(LATE_TYPE)).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].value["image"], "late:2");
    // A restart reads the v2 marker and cannot copy late v1 sources again.
    let restarted = ModelSink::with_port(legacy.clone(), port.clone(), GEAR);
    assert_eq!(
        restarted
            .list(&ctx(org), Some(LATE_TYPE))
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        restarted
            .list(&ctx(org), Some(ITEM_TYPE))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_v1_catalogue_can_return_to_graph_storage_without_needing_the_added_type() {
    use crate::domain_model::port::{OwnedObject, TypeNeed};
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    port.ensure_type(
        &ctx(org),
        &TypeNeed {
            declared_by: GEAR.into(),
            id: "fixture-item".into(),
            name: "Item".into(),
            extends: Some("record".into()),
            held_by: Some(GEAR.into()),
            fields: vec![
                ("catalog_id".into(), "string".into(), String::new()),
                ("catalog_tenant".into(), "string".into(), String::new()),
            ],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let original = item("v1-existing");
    let mut payload = original.value.clone();
    payload["catalog_id"] = json!(original.instance_id);
    payload["catalog_tenant"] = json!(org);
    port.put_objects(
        &ctx(org),
        "fixture-item",
        vec![OwnedObject {
            id: format!("cat-{}", original.instance_id),
            scope: String::new(),
            payload,
        }],
    )
    .await
    .unwrap();
    port.put_objects(
        &ctx(org),
        "sync-state",
        vec![OwnedObject {
            id: format!("catalog-moved-v1:{GEAR}:{org}"),
            scope: String::new(),
            payload: json!({"status":"done"}),
        }],
    )
    .await
    .unwrap();
    let back = ModelSink::returning_with_port(legacy.clone(), port.clone(), GEAR);
    let returned = back.list(&ctx(org), Some(ITEM_TYPE)).await.unwrap();
    assert_eq!(returned.len(), 1);
    assert_eq!(returned[0].instance_id, original.instance_id);
    // Switching forward again must migrate the returned item, not mistake the
    // old v1 marker for a completed source and only look for the added types.
    let forward = sink.list(&ctx(org), Some(ITEM_TYPE)).await.unwrap();
    assert_eq!(forward.len(), 1);
    assert_eq!(forward[0].instance_id, original.instance_id);
}

/// Records kept in the graph store whatever the catalogue's storage. Before
/// 2026-11-30 the model sink had no such calls: the trait's defaults dropped
/// every upload and read nothing back, so the product map never showed a
/// picture.
#[tokio::test]
async fn records_kept_in_the_graph_store_are_kept_and_read_back_through_the_model_sink() {
    let _held = fixtures::held();
    let org = Uuid::new_v4();
    let (sink, legacy, _port) = rig();
    let picture = picture("people", "/people");
    sink.write_apart(&ctx(org), &PICTURES, std::slice::from_ref(&picture))
        .await
        .unwrap();

    let read = sink
        .read_apart(&ctx(org), &PICTURES, Some("people"), None)
        .await
        .unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0]["route"], "/people");
    // Kept in the graph store, not as a model object.
    assert_eq!(
        legacy
            .read_apart(&ctx(org), &PICTURES, Some("people"), None)
            .await
            .unwrap()
            .len(),
        1
    );
    // Another organization sees none of them.
    assert!(
        sink.read_apart(&ctx(Uuid::new_v4()), &PICTURES, Some("people"), None)
            .await
            .unwrap()
            .is_empty()
    );

    sink.delete_apart(
        &ctx(org),
        &PICTURES,
        std::slice::from_ref(&picture.instance_id),
    )
    .await
    .unwrap();
    assert!(
        sink.read_apart(&ctx(org), &PICTURES, Some("people"), None)
            .await
            .unwrap()
            .is_empty()
    );
}

/// A kit gear's reader of the platform's root (ADR-0079 Amendment 3,
/// `TenantReach::as_gear_reading_root`) reads the platform's catalogue and
/// writes nothing there: no node, no delete, no record kept apart. It moves
/// nothing either: until a writer moved the root's catalogue, it reads the
/// graph store, where the catalogue still is.
#[tokio::test]
async fn a_reader_of_the_root_reads_the_platforms_catalogue_and_writes_nothing() {
    use studio_kit_ports::connectors::PLATFORM_ROOT_TENANT as ROOT;
    let _held = fixtures::held();
    // Any kit gear's reader of the root is one: the store does not ask which.
    let kit_gear = inventory::iter::<studio_kit_ports::composition::KitGear>
        .into_iter()
        .next()
        .expect("a kit gear is linked")
        .gear;
    let reader = crate::organizations::kit_records::root_reader_context(kit_gear).unwrap();
    let (sink, legacy, _) = rig();
    legacy
        .upsert(&ctx(ROOT), &[item("auth")], &[])
        .await
        .unwrap();

    assert_eq!(sink.list(&reader, Some("item.v1")).await.unwrap().len(), 1);
    assert_eq!(
        legacy
            .list(&ctx(ROOT), Some("item.v1"))
            .await
            .unwrap()
            .len(),
        1,
        "the reader moved nothing"
    );

    sink.upsert(&ctx(ROOT), &[item("core")], &[]).await.unwrap();
    assert_eq!(sink.list(&reader, Some("item.v1")).await.unwrap().len(), 2);

    assert!(sink.upsert(&reader, &[item("forged")], &[]).await.is_err());
    assert!(
        sink.delete(&reader, &item("auth").instance_id)
            .await
            .is_err()
    );
    assert!(sink.write_apart(&reader, &DATED, &[]).await.is_err());
    assert!(sink.write_apart(&reader, &PICTURES, &[]).await.is_err());
    assert!(sink.delete_apart(&reader, &PICTURES, &[]).await.is_err());
    assert_eq!(
        sink.list(&ctx(ROOT), Some("item.v1")).await.unwrap().len(),
        2
    );
}

/// A catalogue model type declares the fields the records kept by day are
/// read by, as the linked gears describe them, besides the catalogue's own.
#[test]
fn a_catalogue_type_declares_the_fields_records_kept_by_day_are_read_by() {
    let _held = fixtures::held();
    let needs = super::model_sink::needs_of(GEAR);
    assert_eq!(needs.len(), 4);
    for need in needs {
        let fields: Vec<(&str, &str)> = need
            .fields
            .iter()
            .map(|(n, k, _)| (n.as_str(), k.as_str()))
            .collect();
        assert_eq!(
            fields,
            [
                ("catalog_id", "string"),
                ("catalog_tenant", "string"),
                ("day", "integer?"),
                ("subject", "string?"),
            ],
            "{}",
            need.id
        );
    }
}
