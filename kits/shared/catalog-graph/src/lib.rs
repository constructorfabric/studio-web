//! The catalogue graph's vocabulary, shared by the kits that keep records in
//! it (`docs/design/core-names-no-kit.md`, wave 3d): the Components kit's
//! studio-components-catalog and the Project product kit's studio-product.
//!
//! - [`gts`]: the node and edge types, their deterministic instance ids, the
//!   schemas each gear registers, and the records kept apart from the nodes
//!   (a component's daily [`gts::SNAPSHOTS`], a screen's
//!   [`gts::SCREEN_PREVIEWS`]);
//! - [`moves`]: what the move of the catalogue into the model reads of its
//!   first version, so the ids it wrote stay readable;
//! - [`SnapshotsAndPreviews`]: the snapshot and preview calls, over the
//!   store's calls for records kept apart.
//!
//! The store is the core's, behind the catalogue-graph port
//! (`studio_kit_ports::catalog_graph`), and names none of this: the graph
//! store learns the types it registers and lists from this crate's
//! registration (`GraphVocabulary`), the model the types and relations each
//! gear writes from the gear's own (`HeldNodeTypes`, `HeldRelations`,
//! `HeldMoves`), and a call for records kept apart carries their description
//! (`Apart`).

use std::ops::Range;

use async_trait::async_trait;
use serde_json::Value;
use studio_kit_ports::catalog_graph::CatalogSink;
use toolkit_security::SecurityContext;

pub mod gts;
pub mod moves;

use gts::GtsNode;

/// A component's snapshots and a screen's previews, kept apart from the
/// catalogue's nodes ([`gts::SNAPSHOTS`], [`gts::SCREEN_PREVIEWS`]), through
/// the store's calls for such records. Every store answers them: the trait is
/// implemented for every [`CatalogSink`].
#[async_trait]
pub trait SnapshotsAndPreviews: CatalogSink {
    /// Write component snapshots. Apart from [`CatalogSink::upsert`] because
    /// a snapshot is not a catalogue node: nothing that lists the catalogue
    /// may see one, and nothing in one is embedded.
    async fn write_snapshots(
        &self,
        ctx: &SecurityContext,
        nodes: &[GtsNode],
    ) -> anyhow::Result<()> {
        self.write_apart(ctx, &gts::SNAPSHOTS, nodes).await
    }

    /// Snapshot payloads with `from_day <= day < to_day`, of one component
    /// or of every one. Unordered.
    async fn snapshots(
        &self,
        ctx: &SecurityContext,
        component: Option<&str>,
        from_day: i64,
        to_day: i64,
    ) -> anyhow::Result<Vec<Value>> {
        let days: Range<i64> = from_day..to_day;
        self.read_apart(ctx, &gts::SNAPSHOTS, component, Some(days))
            .await
    }

    /// Write screen previews. Apart from [`CatalogSink::upsert`] for the
    /// reason snapshots are: a picture is not a catalogue node, and nothing
    /// in one is embedded. Kept in the graph store whatever the catalogue's
    /// storage.
    async fn write_previews(&self, ctx: &SecurityContext, nodes: &[GtsNode]) -> anyhow::Result<()> {
        self.write_apart(ctx, &gts::SCREEN_PREVIEWS, nodes).await
    }

    /// One component's screen preview payloads, every build's. Unordered.
    async fn previews(&self, ctx: &SecurityContext, component: &str) -> anyhow::Result<Vec<Value>> {
        self.read_apart(ctx, &gts::SCREEN_PREVIEWS, Some(component), None)
            .await
    }

    /// Remove screen previews by instance id.
    async fn delete_previews(
        &self,
        ctx: &SecurityContext,
        instance_ids: &[String],
    ) -> anyhow::Result<()> {
        self.delete_apart(ctx, &gts::SCREEN_PREVIEWS, instance_ids)
            .await
    }
}

impl<S: CatalogSink + ?Sized> SnapshotsAndPreviews for S {}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use studio_kit_ports::catalog_graph::{GraphVocabulary, MemorySink};
    use uuid::Uuid;

    use super::*;

    fn in_tenant(tenant: u128) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(1))
            .subject_tenant_id(Uuid::from_u128(tenant))
            .build()
            .unwrap()
    }

    fn snapshot(component: &str, day: i64) -> GtsNode {
        gts::component_snapshot_node(
            component,
            &format!("d{day}"),
            json!({"component": component, "day": day, "date": format!("d{day}")}),
        )
    }

    #[tokio::test]
    async fn snapshots_are_read_by_day_and_component() {
        let sink: Arc<dyn CatalogSink> = Arc::new(MemorySink::default());
        let ctx = in_tenant(1);
        sink.write_snapshots(
            &ctx,
            &[
                snapshot("auth", 10),
                snapshot("auth", 11),
                snapshot("core", 10),
            ],
        )
        .await
        .unwrap();
        assert_eq!(
            sink.snapshots(&ctx, Some("auth"), 10, 11)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(sink.snapshots(&ctx, None, 0, 100).await.unwrap().len(), 3);
        // A snapshot is not a catalogue node.
        assert!(sink.list(&ctx, None).await.unwrap().is_empty());
        assert!(sink.previews(&ctx, "auth").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_screens_previews_are_its_tenants_and_go_by_id() {
        let sink: Arc<dyn CatalogSink> = Arc::new(MemorySink::tenant_scoped());
        let (org, other) = (in_tenant(1), in_tenant(2));
        let picture = gts::screen_preview_node(
            "@acme/people-mfe",
            "abc",
            "/people",
            json!({"component": "@acme/people-mfe", "commit": "abc", "route": "/people", "image": "data:,x"}),
        );
        sink.write_previews(&org, std::slice::from_ref(&picture))
            .await
            .unwrap();
        let read = sink.previews(&org, "@acme/people-mfe").await.unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0]["route"], "/people");
        assert!(
            sink.previews(&other, "@acme/people-mfe")
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            sink.snapshots(&org, None, i64::MIN, i64::MAX)
                .await
                .unwrap()
                .is_empty()
        );
        sink.delete_previews(&org, std::slice::from_ref(&picture.instance_id))
            .await
            .unwrap();
        assert!(
            sink.previews(&org, "@acme/people-mfe")
                .await
                .unwrap()
                .is_empty()
        );
    }

    /// The graph store registers and lists what this vocabulary registers:
    /// every node type but the records kept apart, and every type's schema.
    #[test]
    fn the_vocabulary_registers_itself_with_the_graph_store() {
        let vocabulary = inventory::iter::<GraphVocabulary>
            .into_iter()
            .find(|v| v.node_types.contains(&gts::GEAR_TYPE))
            .expect("the catalogue's vocabulary is registered");
        assert_eq!(vocabulary.node_types, gts::ALL_NODE_TYPES);
        for apart in [&gts::SNAPSHOTS, &gts::SCREEN_PREVIEWS] {
            assert!(!vocabulary.node_types.contains(&apart.type_id));
        }
        let ids: Vec<String> = (vocabulary.schemas)()
            .iter()
            .map(|s| s["$id"].as_str().unwrap_or_default().to_owned())
            .collect();
        for t in gts::ALL_NODE_TYPES
            .into_iter()
            .chain([gts::COMPONENT_SNAPSHOT_TYPE, gts::SCREEN_PREVIEW_TYPE])
            .chain(gts::ALL_EDGE_TYPES)
        {
            assert!(
                ids.contains(&format!("gts://{}", gts::graph_type_id(t))),
                "{t} is not registered"
            );
        }
        assert_eq!(
            ids.len(),
            gts::ALL_NODE_TYPES.len() + 2 + gts::ALL_EDGE_TYPES.len()
        );
    }

    /// What the graph store calls a record kept apart.
    #[test]
    fn a_record_kept_apart_is_named_by_its_payload() {
        assert_eq!(
            (gts::SNAPSHOTS.name)(&json!({"component": "auth", "date": "2026-09-20"})),
            "auth @ 2026-09-20"
        );
        assert_eq!(
            (gts::SCREEN_PREVIEWS.name)(
                &json!({"component": "people-mfe", "route": "/people", "commit": "abc"})
            ),
            "people-mfe /people @ abc"
        );
    }
}
