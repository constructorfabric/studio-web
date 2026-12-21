//! The catalogue as domain objects: the move out of the graph store, reads by
//! type, deletes, snapshots, counts, and who may write.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;

use serde_json::json;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::model_sink::ModelSink;
use crate::domain_model::port::{DomainObjects, in_memory};
use studio_kit_ports::catalog_graph::gts::{self as cgts, GtsEdge, GtsNode};
use studio_kit_ports::catalog_graph::{CatalogSink, MemorySink};

fn ctx(tenant: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(1))
        .subject_tenant_id(tenant)
        .token_scopes(vec!["*".to_string()])
        .build()
        .expect("test security context")
}

fn gear(name: &str) -> GtsNode {
    GtsNode {
        type_id: cgts::GEAR_TYPE,
        instance_id: format!("{}cf.studio.gear.{name}.v1", cgts::GEAR_TYPE),
        value: json!({"name": name}),
    }
}

fn version(name: &str, num: &str) -> GtsNode {
    GtsNode {
        type_id: cgts::CRATE_VERSION_TYPE,
        instance_id: format!("{}cf.studio.v.{name}.{num}", cgts::CRATE_VERSION_TYPE),
        value: json!({"crate": name, "num": num}),
    }
}

fn rig() -> (ModelSink, Arc<MemorySink>, Arc<dyn DomainObjects>) {
    let legacy = Arc::new(MemorySink::tenant_scoped());
    let port = in_memory();
    let sink = ModelSink::with_port(
        legacy.clone(),
        Arc::clone(&port),
        "studio-components-catalog",
    );
    (sink, legacy, port)
}

#[tokio::test]
async fn what_the_graph_store_held_moves_on_the_first_touch() {
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    legacy
        .upsert(&ctx(org), &[gear("auth"), gear("core")], &[])
        .await
        .unwrap();

    let gears = sink.list(&ctx(org), Some("gear.v1")).await.unwrap();
    let mut names: Vec<&str> = gears
        .iter()
        .map(|n| n.value["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["auth", "core"]);
    assert!(
        gears
            .iter()
            .all(|n| n.type_id == cgts::GEAR_TYPE && n.instance_id.contains("cf.studio.gear."))
    );

    let (objects, _) = port
        .query(&ctx(org), json!({"type": "gear"}))
        .await
        .unwrap();
    assert_eq!(objects.len(), 2, "each gear is a model object");

    legacy
        .upsert(&ctx(org), &[gear("late")], &[])
        .await
        .unwrap();
    assert_eq!(
        sink.list(&ctx(org), Some("gear.v1")).await.unwrap().len(),
        2,
        "moved once"
    );
}

#[tokio::test]
async fn a_sync_writes_nodes_and_relations_and_a_delete_removes_one() {
    let org = Uuid::new_v4();
    let (sink, _, _) = rig();
    let g = gear("auth");
    let v = version("auth", "1.0.0");
    let edge = GtsEdge {
        type_id: cgts::REL_HAS_VERSION,
        from: g.instance_id.clone(),
        to: v.instance_id.clone(),
    };
    sink.upsert(&ctx(org), &[g.clone(), v.clone()], &[edge])
        .await
        .unwrap();
    assert_eq!(sink.list(&ctx(org), None).await.unwrap().len(), 2);
    assert_eq!(
        sink.count_of_type(&ctx(org), cgts::CRATE_VERSION_TYPE, 10)
            .await
            .unwrap(),
        (1, false)
    );

    sink.delete(&ctx(org), &v.instance_id).await.unwrap();
    assert!(
        sink.list(&ctx(org), Some("crate_version"))
            .await
            .unwrap()
            .is_empty()
    );
    sink.upsert(&ctx(org), std::slice::from_ref(&v), &[])
        .await
        .unwrap();
    assert_eq!(
        sink.list(&ctx(org), Some("crate_version"))
            .await
            .unwrap()
            .len(),
        1,
        "the key is writable again"
    );
}

#[tokio::test]
async fn a_tenant_reads_its_own_catalogue() {
    let (sink, _, _) = rig();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    sink.upsert(&ctx(a), &[gear("mine")], &[]).await.unwrap();
    assert!(
        sink.list(&ctx(b), Some("gear.v1"))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn snapshots_are_read_by_day_and_component() {
    let org = Uuid::new_v4();
    let (sink, _, _) = rig();
    let snap = |c: &str, day: i64| GtsNode {
        type_id: cgts::COMPONENT_SNAPSHOT_TYPE,
        instance_id: format!("snap:{c}:{day}"),
        value: json!({"component": c, "day": day, "date": "d"}),
    };
    sink.write_snapshots(
        &ctx(org),
        &[snap("auth", 10), snap("auth", 11), snap("core", 10)],
    )
    .await
    .unwrap();
    assert_eq!(
        sink.snapshots(&ctx(org), Some("auth"), 10, 11)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        sink.snapshots(&ctx(org), None, 0, 100).await.unwrap().len(),
        3
    );
}

#[tokio::test]
async fn the_catalogue_is_its_gears_and_refused_to_the_generic_writes() {
    let org = Uuid::new_v4();
    let (sink, _, port) = rig();
    sink.upsert(&ctx(org), &[gear("auth")], &[]).await.unwrap();
    let refused = port
        .upsert(&ctx(org), "gear", "forged", json!({"name": "forged"}))
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("kept by studio-components-catalog"),
        "{refused}"
    );
    let types = sink.node_types(&ctx(org)).await.unwrap();
    assert!(
        types.iter().any(|t| t.leaf_id == "gear"),
        "components are chosen among the model's types"
    );
}

#[tokio::test]
async fn switching_back_returns_the_catalogue_to_the_graph_store() {
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    sink.upsert(&ctx(org), &[gear("auth"), version("auth", "1.0.0")], &[])
        .await
        .unwrap();
    assert!(legacy.list(&ctx(org), None).await.unwrap().is_empty());

    let back = ModelSink::returning_with_port(
        legacy.clone(),
        Arc::clone(&port),
        "studio-components-catalog",
    );
    let listed = back.list(&ctx(org), None).await.unwrap();
    assert_eq!(
        listed.len(),
        2,
        "the graph store answers with what came back"
    );
    let (left, _) = port
        .query(&ctx(org), json!({"type": "gear"}))
        .await
        .unwrap();
    assert!(left.is_empty(), "the model keeps no copy");
}

#[tokio::test]
async fn every_catalogue_component_type_survives_the_model_storage_boundary() {
    // SERVICE_TYPE used to be absent from ModelSink's mapping. Reads sent its
    // graph GTS id to the domain query as an unknown type; writes dropped it.
    let org = Uuid::new_v4();
    let (sink, _, _) = rig();
    let nodes: Vec<_> = cgts::ALL_NODE_TYPES
        .into_iter()
        .enumerate()
        .map(|(at, type_id)| GtsNode {
            type_id,
            instance_id: format!("catalog-boundary-{at}"),
            value: json!({"name": format!("Component {at}")}),
        })
        .collect();
    sink.upsert(&ctx(org), &nodes, &[]).await.unwrap();
    let graph_types: Vec<_> = cgts::ALL_NODE_TYPES
        .into_iter()
        .map(cgts::graph_type_id)
        .collect();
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
async fn upgrading_a_completed_v1_catalogue_migrates_services_without_replaying_other_sources() {
    use crate::domain_model::port::OwnedObject;
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    let service = GtsNode {
        type_id: cgts::SERVICE_TYPE,
        instance_id: "service-existing".into(),
        value: json!({"name":"Existing service", "image":"service:1"}),
    };
    legacy
        .upsert(&ctx(org), &[service.clone(), gear("late-legacy-copy")], &[])
        .await
        .unwrap();
    legacy
        .write_snapshots(
            &ctx(org),
            &[GtsNode {
                type_id: cgts::COMPONENT_SNAPSHOT_TYPE,
                instance_id: "old-snapshot".into(),
                value: json!({"component":"old", "day":1, "fields":{}}),
            }],
        )
        .await
        .unwrap();
    port.put_objects(
        &ctx(org),
        "sync-state",
        vec![OwnedObject {
            id: format!("catalog-moved-v1:studio-components-catalog:{org}"),
            scope: String::new(),
            payload: json!({"status":"done"}),
        }],
    )
    .await
    .unwrap();
    let rows = sink
        .list(&ctx(org), Some(cgts::SERVICE_TYPE))
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].instance_id, service.instance_id);
    assert_eq!(rows[0].value, service.value);
    assert!(
        sink.list(&ctx(org), Some(cgts::GEAR_TYPE))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        sink.snapshots(&ctx(org), None, i64::MIN, i64::MAX)
            .await
            .unwrap()
            .is_empty()
    );
    // Retrying an incomplete v2 migration must not overwrite a domain copy
    // updated after v1 with the older still-live legacy service.
    let mut current = service.value.clone();
    current["image"] = json!("service:2");
    current["catalog_id"] = json!(service.instance_id);
    current["catalog_tenant"] = json!(org);
    port.put_objects(
        &ctx(org),
        "catalog-service",
        vec![OwnedObject {
            id: format!("cat-{}", service.instance_id),
            scope: String::new(),
            payload: current,
        }],
    )
    .await
    .unwrap();
    legacy
        .upsert(&ctx(org), std::slice::from_ref(&service), &[])
        .await
        .unwrap();
    port.put_objects(
        &ctx(org),
        "sync-state",
        vec![OwnedObject {
            id: format!("catalog-moved-v2:studio-components-catalog:{org}"),
            scope: String::new(),
            payload: json!({"status":"pending"}),
        }],
    )
    .await
    .unwrap();
    let retry = ModelSink::with_port(legacy.clone(), port.clone(), "studio-components-catalog");
    let kept = retry
        .list(&ctx(org), Some(cgts::SERVICE_TYPE))
        .await
        .unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].value["image"], "service:2");
    // A restart reads the v2 marker and cannot copy late v1 sources again.
    let restarted = ModelSink::with_port(legacy.clone(), port.clone(), "studio-components-catalog");
    assert_eq!(
        restarted
            .list(&ctx(org), Some(cgts::SERVICE_TYPE))
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        restarted
            .list(&ctx(org), Some(cgts::GEAR_TYPE))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_v1_catalogue_can_return_to_graph_storage_without_needing_the_new_service_type() {
    use crate::domain_model::port::{OwnedObject, TypeNeed};
    let org = Uuid::new_v4();
    let (sink, legacy, port) = rig();
    port.ensure_type(
        &ctx(org),
        &TypeNeed {
            declared_by: "studio-components-catalog".into(),
            id: "gear".into(),
            name: "Gear".into(),
            extends: Some("record".into()),
            held_by: Some("studio-components-catalog".into()),
            fields: vec![
                ("catalog_id".into(), "string".into(), String::new()),
                ("catalog_tenant".into(), "string".into(), String::new()),
            ],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let original = gear("v1-existing");
    let mut payload = original.value.clone();
    payload["catalog_id"] = json!(original.instance_id);
    payload["catalog_tenant"] = json!(org);
    port.put_objects(
        &ctx(org),
        "gear",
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
            id: format!("catalog-moved-v1:studio-components-catalog:{org}"),
            scope: String::new(),
            payload: json!({"status":"done"}),
        }],
    )
    .await
    .unwrap();
    let back =
        ModelSink::returning_with_port(legacy.clone(), port.clone(), "studio-components-catalog");
    let returned = back.list(&ctx(org), Some(cgts::GEAR_TYPE)).await.unwrap();
    assert_eq!(returned.len(), 1);
    assert_eq!(returned[0].instance_id, original.instance_id);
    // Switching forward again must migrate the returned gear, not mistake the
    // old v1 marker for a completed source and only look for services.
    let forward = sink.list(&ctx(org), Some(cgts::GEAR_TYPE)).await.unwrap();
    assert_eq!(forward.len(), 1);
    assert_eq!(forward[0].instance_id, original.instance_id);
}

/// Screen previews are kept in the graph store whatever the catalogue's
/// storage. Before 2026-11-30 the model sink had no preview methods: the
/// trait's defaults dropped every upload and read nothing back, so the
/// product map never showed a picture.
#[tokio::test]
async fn screen_previews_are_kept_and_read_back_through_the_model_sink() {
    let org = Uuid::new_v4();
    let (sink, legacy, _port) = rig();
    let picture = GtsNode {
        type_id: cgts::SCREEN_PREVIEW_TYPE,
        instance_id: format!("{}cf.studio.preview.people.v1", cgts::SCREEN_PREVIEW_TYPE),
        value: json!({"component": "@acme/people-mfe", "commit": "abc", "route": "/people", "image": "data:,x"}),
    };
    sink.write_previews(&ctx(org), std::slice::from_ref(&picture))
        .await
        .unwrap();

    let read = sink.previews(&ctx(org), "@acme/people-mfe").await.unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0]["route"], "/people");
    // Kept in the graph store, not as a model object.
    assert_eq!(
        legacy
            .previews(&ctx(org), "@acme/people-mfe")
            .await
            .unwrap()
            .len(),
        1
    );
    // Another organization sees none of them.
    assert!(
        sink.previews(&ctx(Uuid::new_v4()), "@acme/people-mfe")
            .await
            .unwrap()
            .is_empty()
    );

    sink.delete_previews(&ctx(org), std::slice::from_ref(&picture.instance_id))
        .await
        .unwrap();
    assert!(
        sink.previews(&ctx(org), "@acme/people-mfe")
            .await
            .unwrap()
            .is_empty()
    );
}

/// A kit gear's reader of the platform's root (ADR-0079 Amendment 3,
/// `TenantReach::as_gear_reading_root`) reads the platform's catalogue and
/// writes nothing there: no node, no delete, no snapshot, no picture. It
/// moves nothing either: until a writer moved the root's catalogue, it reads
/// the graph store, where the catalogue still is.
#[tokio::test]
async fn a_reader_of_the_root_reads_the_platforms_catalogue_and_writes_nothing() {
    use studio_kit_ports::connectors::PLATFORM_ROOT_TENANT as ROOT;
    let reader =
        crate::organizations::kit_records::root_reader_context("studio-components-catalog")
            .unwrap();
    let (sink, legacy, _) = rig();
    legacy
        .upsert(&ctx(ROOT), &[gear("auth")], &[])
        .await
        .unwrap();

    assert_eq!(sink.list(&reader, Some("gear.v1")).await.unwrap().len(), 1);
    assert_eq!(
        legacy
            .list(&ctx(ROOT), Some("gear.v1"))
            .await
            .unwrap()
            .len(),
        1,
        "the reader moved nothing"
    );

    sink.upsert(&ctx(ROOT), &[gear("core")], &[]).await.unwrap();
    assert_eq!(sink.list(&reader, Some("gear.v1")).await.unwrap().len(), 2);

    assert!(sink.upsert(&reader, &[gear("forged")], &[]).await.is_err());
    assert!(
        sink.delete(&reader, &gear("auth").instance_id)
            .await
            .is_err()
    );
    assert!(sink.write_snapshots(&reader, &[]).await.is_err());
    assert!(sink.write_previews(&reader, &[]).await.is_err());
    assert!(sink.delete_previews(&reader, &[]).await.is_err());
    assert_eq!(
        sink.list(&ctx(ROOT), Some("gear.v1")).await.unwrap().len(),
        2
    );
}
