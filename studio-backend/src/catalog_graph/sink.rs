//! The store catalogue nodes live in: the graph-storage gear, or an in-memory
//! fallback when the `graph` feature is off.
//!
//! Shared by the kits' gears that keep records in the catalogue graph. Each
//! asks for its store through the port's `store`
//! (`studio_kit_ports::catalog_graph::store`), which the core answers with
//! `build` under the model's store, and reads and writes only the node
//! types it owns. The types it registers and lists are the linked
//! vocabularies' (`GraphVocabulary`, read through [`super::held`]); a record
//! kept apart from the nodes is described by the call ([`Apart`]).

#[cfg(feature = "graph")]
use std::collections::BTreeSet;
#[cfg(feature = "graph")]
use std::ops::Range;
use std::sync::Arc;

use anyhow::anyhow;
use async_trait::async_trait;
use serde_json::Value;
#[cfg(feature = "graph")]
use serde_json::json;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;

#[cfg(feature = "graph")]
use studio_kit_ports::catalog_graph::{
    Apart, CatalogNodeView, GraphNodeType, GtsEdge, GtsNode, Kept, graph_edge_type_id,
    graph_node_type_id, leaf_type_id,
};
use studio_kit_ports::catalog_graph::{CatalogSink, MemorySink};

/// The store for `gear`: the real graph-storage gear (when the `graph`
/// feature is on and its client is published), otherwise the in-memory
/// fallback, so the gear still runs.
///
/// `own_tenant_only` answers every read with the context tenant's own nodes
/// alone. graph-storage keeps the scope the PDP returned on a read, and
/// Studio's PDP admits the context tenant AND every organization the caller
/// is a member of (with their subtrees, where the hierarchy is asked for).
/// That is visibility, not ownership: a catalogue read in one tenant must not
/// list a node another tenant wrote under the same deterministic key. A gear
/// that keeps one catalogue per tenant and reads the platform's beside an
/// organization's (ADR-0042) asks for this.
pub(super) fn build(hub: &ClientHub, gear: &str, own_tenant_only: bool) -> Arc<dyn CatalogSink> {
    #[cfg(feature = "graph")]
    {
        match hub.get::<dyn graph_storage_sdk::GraphStorageClientV1>() {
            Ok(client) => {
                tracing::info!("{gear}: using the graph-storage gear as the catalog store");
                return Arc::new(GraphSink::new(client, own_tenant_only));
            }
            Err(e) => tracing::warn!(
                error = %e,
                "{gear}: graph-storage client unavailable — using the in-memory store"
            ),
        }
    }
    let _ = (hub, gear, own_tenant_only);
    Arc::new(MemorySink::default())
}

/// Every node type the linked vocabularies register, once each, in their
/// order.
#[cfg(feature = "graph")]
fn vocabulary_node_types() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for vocabulary in super::held::vocabularies() {
        for t in vocabulary.node_types {
            if !out.contains(t) {
                out.push(t);
            }
        }
    }
    out
}

/// The node type a graph-storage type id is, among the linked vocabularies',
/// so a node read back keeps its typed identity.
#[cfg(feature = "graph")]
fn vocabulary_type_of(graph_type: &str) -> Option<&'static str> {
    vocabulary_node_types()
        .into_iter()
        .find(|t| graph_node_type_id(t) == graph_type)
}

/// The graph's filter for records kept apart: the subject's, within the
/// days, as `apart` names the fields. `None` when it asks for none.
#[cfg(feature = "graph")]
fn apart_filter(apart: &Apart, subject: Option<&str>, days: Option<&Range<i64>>) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let (Kept::Daily { day, .. }, Some(days)) = (apart.kept, days) {
        parts.push(format!(
            "payload/{day} ge {} and payload/{day} lt {}",
            days.start, days.end
        ));
    }
    if let Some(name) = subject {
        // OData quotes a quote by doubling it.
        parts.push(format!(
            "payload/{} eq '{}'",
            apart.subject,
            name.replace('\'', "''")
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" and "))
}

/// Human name for a node, from the curated payload. Used by the graph backend.
#[cfg(feature = "graph")]
fn node_name(value: &Value) -> String {
    for key in ["title", "name"] {
        if let Some(s) = value.get(key).and_then(Value::as_str) {
            return s.to_string();
        }
    }
    String::new()
}

/// The real graph-storage backend. Behind the `graph` feature (the gear is).
#[cfg(feature = "graph")]
pub(crate) struct GraphSink {
    client: Arc<dyn graph_storage_sdk::GraphStorageClientV1>,
    /// Keep only the rows the context tenant owns (`build`'s
    /// `own_tenant_only`).
    own_tenant_only: bool,
}

#[cfg(feature = "graph")]
impl GraphSink {
    pub(crate) fn new(
        client: Arc<dyn graph_storage_sdk::GraphStorageClientV1>,
        own_tenant_only: bool,
    ) -> Self {
        Self {
            client,
            own_tenant_only,
        }
    }

    /// Whether a row a read returned is one this read should answer with.
    fn owned(&self, ctx: &SecurityContext, row: &graph_storage_sdk::models::NodeRow) -> bool {
        !self.own_tenant_only || row.envelope.tenant_id == ctx.subject_tenant_id()
    }
}

/// The graph-storage gear embeds every node during ingest. A catalogue sync can
/// contain thousands of crate-version nodes, so one all-in-one request makes
/// the in-process ONNX provider retain an unbounded embedding batch and can
/// OOM an otherwise healthy backend. Keep the batch deliberately below the
/// artifact graph's generic ingest size: catalogue versions have no urgency
/// and bounded memory is more valuable than maximum throughput.
#[cfg(feature = "graph")]
const NODE_INGEST_CHUNK: usize = 32;

/// Edges are not embedded, so they can safely use a larger chunk after every
/// endpoint has been written.
#[cfg(feature = "graph")]
const EDGE_INGEST_CHUNK: usize = 256;

/// The payload of a catalogue node that is gone from its source.
///
/// Removing a catalogue node cannot be a graph-storage delete. The gear's
/// delete is a tombstone, and "a tombstoned `node_key` is not reusable before
/// purge" (graph-storage DESIGN § Soft Delete Contract, rule 4) — while v1 has
/// neither purge nor undelete (both p2). Every catalogue key is deterministic,
/// a uuid5 of a name in the source, so a node that leaves its source and
/// comes back, or a field schema reverted and then saved again, needs the key
/// it had. After a tombstone that key can never be written again, and the
/// ingest that tries aborts its whole batch.
///
/// So the catalogue retires a node instead: it overwrites the payload with
/// this marker, keeping the key live, and every read of this sink skips it.
/// The next ingest of the key replaces the marker with the node again —
/// an ordinary upsert, which is exactly what the gear's contract offers.
#[cfg(feature = "graph")]
const RETIRED_MARKER: &str = "studio_catalog_retired";

#[cfg(feature = "graph")]
fn retired_payload() -> Value {
    json!({ RETIRED_MARKER: true })
}

/// Whether a payload read back is a retired node rather than a live one.
#[cfg(feature = "graph")]
fn is_retired(payload: Option<&Value>) -> bool {
    payload
        .and_then(|p| p.get(RETIRED_MARKER))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// The key graph-storage refused because it is tombstoned, when that is what
/// `error` says.
///
/// Keys this sink tombstoned before it learned to retire stay unwritable until
/// the gear can purge them. One of them must not keep the rest of a sync out
/// of the graph, so the sink skips it — and has to learn which key it was from
/// the detail, because the gear reports this refusal as a generic
/// `CAS_CONFLICT` abort with the key named only in the text.
#[cfg(feature = "graph")]
fn tombstoned_key(error: &toolkit_canonical_errors::CanonicalError) -> Option<String> {
    if !matches!(
        error,
        toolkit_canonical_errors::CanonicalError::Aborted { .. }
    ) {
        return None;
    }
    tombstoned_key_in(error.detail()).map(str::to_owned)
}

/// The backticked key in the gear's "node key `…` is tombstoned" detail.
#[cfg(feature = "graph")]
fn tombstoned_key_in(detail: &str) -> Option<&str> {
    if !detail.contains("is tombstoned") {
        return None;
    }
    let start = detail.find('`')? + 1;
    let len = detail[start..].find('`')?;
    Some(&detail[start..start + len]).filter(|k| !k.is_empty())
}

#[cfg(feature = "graph")]
fn node_batch(
    nodes: Vec<graph_storage_sdk::models::NodeSpec>,
    embed: bool,
) -> graph_storage_sdk::models::IngestRequest {
    use graph_storage_sdk::models::{IngestOptions, IngestRequest};
    IngestRequest {
        nodes,
        edges: Vec::new(),
        options: IngestOptions {
            create_phantoms: Some(false),
            report_per_item: false,
            embed: Some(embed),
        },
        replace_scope: None,
        idempotency_key: None,
    }
}

#[cfg(feature = "graph")]
#[async_trait]
impl CatalogSink for GraphSink {
    fn tenant_scoped(&self) -> bool {
        self.own_tenant_only
    }

    /// One atomic batch, idempotent: a byte-identical re-registration
    /// converges, and a compatible change to a stored type updates it
    /// (`on_existing: Update`). Each type derives from a graph-storage family —
    /// a free-form type has no chain to validate against and is refused.
    async fn register_types(&self, ctx: &SecurityContext) -> anyhow::Result<()> {
        use graph_storage_sdk::models::{OnExisting, TypeRegistration, TypeRegistrationOptions};
        let batch: Vec<TypeRegistration> = super::held::vocabularies()
            .into_iter()
            .flat_map(|vocabulary| (vocabulary.schemas)())
            .map(|schema| TypeRegistration {
                type_id: schema
                    .get("$id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim_start_matches("gts://")
                    .to_string(),
                schema,
            })
            .collect();
        let options = TypeRegistrationOptions {
            on_existing: OnExisting::Update,
            ..Default::default()
        };
        self.client
            .register_types_with(ctx, batch, options)
            .await
            .map_err(|e| {
                anyhow!(
                    "register catalog types: {}",
                    crate::graph_error::explain(&e)
                )
            })?;
        Ok(())
    }

    async fn upsert(
        &self,
        ctx: &SecurityContext,
        nodes: &[GtsNode],
        edges: &[GtsEdge],
    ) -> anyhow::Result<()> {
        use crate::pg_text::{str_without_nul, without_nul};
        use graph_storage_sdk::models::{EdgeSpec, IngestOptions, IngestRequest, NodeSpec};
        if nodes.is_empty() && edges.is_empty() {
            return Ok(());
        }
        // Nodes must be written before edges. With phantom creation disabled,
        // this preserves graph integrity even when the boundaries split a
        // gear from one of its many crate-version nodes. Re-running after a
        // transient failure is safe: both node keys and edge tuples upsert.
        let mut unwritable: BTreeSet<String> = BTreeSet::new();
        for chunk in nodes.chunks(NODE_INGEST_CHUNK) {
            let mut node_specs: Vec<NodeSpec> = chunk
                .iter()
                .map(|n| NodeSpec {
                    node_key: n.instance_id.clone(),
                    type_id: graph_node_type_id(n.type_id),
                    name: Some(str_without_nul(node_name(&n.value))),
                    payload: Some(without_nul(n.value.clone())),
                    expected_version: None,
                })
                .collect();
            // A key tombstoned before this sink retired instead of deleting
            // aborts the batch it is in. Drop it and write the rest; the gear
            // names one key per refusal, so this loops at most once per node.
            while !node_specs.is_empty() {
                match self
                    .client
                    .ingest(ctx, node_batch(node_specs.clone(), true))
                    .await
                {
                    Ok(_) => break,
                    Err(e) => match tombstoned_key(&e) {
                        Some(key) if node_specs.iter().any(|s| s.node_key == key) => {
                            tracing::warn!(
                                node_key = %key,
                                "catalog graph: graph-storage holds this key tombstoned and \
                                 cannot re-ingest it before purge; skipped"
                            );
                            node_specs.retain(|s| s.node_key != key);
                            unwritable.insert(key);
                        }
                        _ => return Err(anyhow!("graph-storage node ingest: {e}")),
                    },
                }
            }
        }
        // An edge to a node that was not written would be refused (phantoms are
        // off) and would take its batch with it.
        let edges: Vec<&GtsEdge> = edges
            .iter()
            .filter(|e| !unwritable.contains(&e.from) && !unwritable.contains(&e.to))
            .collect();

        for chunk in edges.chunks(EDGE_INGEST_CHUNK) {
            let edge_specs: Vec<EdgeSpec> = chunk
                .iter()
                .map(|e| EdgeSpec {
                    type_id: graph_edge_type_id(e.type_id),
                    src_node_key: e.from.clone(),
                    dst_node_key: e.to.clone(),
                    discriminator: None,
                    payload: None,
                })
                .collect();
            self.client
                .ingest(
                    ctx,
                    IngestRequest {
                        nodes: Vec::new(),
                        edges: edge_specs,
                        options: IngestOptions {
                            create_phantoms: Some(false),
                            report_per_item: false,
                            embed: Some(false),
                        },
                        replace_scope: None,
                        idempotency_key: None,
                    },
                )
                .await
                .map_err(|e| {
                    anyhow!(
                        "graph-storage edge ingest: {}",
                        crate::graph_error::explain(&e)
                    )
                })?;
        }
        Ok(())
    }

    async fn list(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
    ) -> anyhow::Result<Vec<GtsNode>> {
        use toolkit_odata::{CursorV1, ODataQuery};
        // The gear's `projection_max_page`; a larger `$top` is refused, not clamped.
        const PAGE: u64 = 200;
        let patterns: Vec<String> = vocabulary_node_types()
            .into_iter()
            .filter(|t| type_filter.is_none_or(|f| t.contains(f)))
            .map(graph_node_type_id)
            .collect();
        if patterns.is_empty() {
            return Ok(Vec::new());
        }
        let mut out: Vec<GtsNode> = Vec::new();
        let mut query = ODataQuery::default().with_limit(PAGE);
        loop {
            let page = self
                .client
                .project_nodes(ctx, &patterns, query.clone())
                .await
                .map_err(|e| anyhow!("graph-storage projection: {e}"))?;
            for row in page.items {
                if is_retired(row.payload.as_ref()) || !self.owned(ctx, &row) {
                    continue;
                }
                let Some(type_id) = vocabulary_type_of(&row.type_id) else {
                    continue;
                };
                out.push(GtsNode {
                    type_id,
                    instance_id: row.node_key,
                    value: row.payload.unwrap_or_else(|| json!({})),
                });
            }
            let Some(next) = page.page_info.next_cursor else {
                break;
            };
            let cursor = CursorV1::decode(&next)
                .map_err(|e| anyhow!("graph-storage returned an undecodable cursor: {e}"))?;
            query = ODataQuery::default().with_limit(PAGE).with_cursor(cursor);
        }
        Ok(out)
    }

    /// A retire, not a graph-storage delete — see [`RETIRED_MARKER`] for why a
    /// tombstone would make the key unwritable. Idempotent: removing a node
    /// that is absent or already retired is what "revert to the built-in"
    /// means when it was never overridden, and a caller should not have to
    /// know which.
    async fn delete(&self, ctx: &SecurityContext, instance_id: &str) -> anyhow::Result<()> {
        use graph_storage_sdk::models::NodeSpec;
        let key = instance_id.to_string();
        // The type is needed to write the key again: a same-key ingest may not
        // change it.
        let view = match self.client.get_node(ctx, &key, Some(1)).await {
            Ok(view) => view,
            Err(toolkit_canonical_errors::CanonicalError::NotFound { .. }) => return Ok(()),
            Err(e) => return Err(anyhow!("graph-storage read before retire: {e}")),
        };
        if is_retired(view.payload.as_ref()) {
            return Ok(());
        }
        let spec = NodeSpec {
            node_key: key,
            type_id: view.type_id,
            name: None,
            payload: Some(retired_payload()),
            expected_version: None,
        };
        // Not embedded: the marker has nothing to find, and skipping the
        // embedding makes the old vector stale, so it no longer ranks.
        self.client
            .ingest(ctx, node_batch(vec![spec], false))
            .await
            .map_err(|e| anyhow!("graph-storage retire: {e}"))?;
        Ok(())
    }

    async fn node_types(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<GraphNodeType>> {
        use graph_storage_sdk::models::{TypeKind, TypeQuery};
        // The ontology is hundreds of rows, not millions; a page this size
        // reads it in one or two calls without asking the gear for more than
        // its projection cap allows.
        const PAGE: u32 = 200;
        let mut out: Vec<GraphNodeType> = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = self
                .client
                .list_types(
                    ctx,
                    TypeQuery {
                        kind: Some(TypeKind::Node),
                        pattern: None,
                        top: Some(PAGE),
                        cursor: cursor.take(),
                    },
                )
                .await
                .map_err(|e| anyhow!("graph-storage list types: {e}"))?;
            for record in page.items {
                out.push(GraphNodeType {
                    leaf_id: leaf_type_id(&record.type_id),
                    type_id: record.type_id,
                    is_abstract: record.is_abstract,
                });
            }
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        Ok(out)
    }

    async fn list_of_types(
        &self,
        ctx: &SecurityContext,
        graph_types: &[String],
        limit: usize,
    ) -> anyhow::Result<(Vec<CatalogNodeView>, bool)> {
        use toolkit_odata::{CursorV1, ODataQuery};
        const PAGE: u64 = 200;
        if graph_types.is_empty() {
            return Ok((Vec::new(), false));
        }
        let mut out: Vec<CatalogNodeView> = Vec::new();
        let mut query = ODataQuery::default().with_limit(PAGE);
        loop {
            let page = self
                .client
                .project_nodes(ctx, graph_types, query.clone())
                .await
                .map_err(|e| anyhow!("graph-storage projection: {e}"))?;
            for row in page.items {
                if is_retired(row.payload.as_ref()) || !self.owned(ctx, &row) {
                    continue;
                }
                out.push(CatalogNodeView {
                    type_id: leaf_type_id(&row.type_id),
                    instance_id: row.node_key,
                    value: row.payload.unwrap_or_else(|| json!({})),
                });
            }
            if out.len() > limit {
                out.truncate(limit);
                return Ok((out, true));
            }
            let Some(next) = page.page_info.next_cursor else {
                break;
            };
            let cursor = CursorV1::decode(&next)
                .map_err(|e| anyhow!("graph-storage returned an undecodable cursor: {e}"))?;
            query = ODataQuery::default().with_limit(PAGE).with_cursor(cursor);
        }
        Ok((out, false))
    }

    async fn count_of_type(
        &self,
        ctx: &SecurityContext,
        graph_type: &str,
        cap: usize,
    ) -> anyhow::Result<(usize, bool)> {
        use toolkit_odata::{CursorV1, ODataQuery};
        const PAGE: u64 = 200;
        let patterns = [graph_type.to_string()];
        let mut total = 0usize;
        let mut query = ODataQuery::default().with_limit(PAGE);
        loop {
            let page = self
                .client
                .project_nodes(ctx, &patterns, query.clone())
                .await
                .map_err(|e| anyhow!("graph-storage projection: {e}"))?;
            total += page
                .items
                .iter()
                .filter(|row| !is_retired(row.payload.as_ref()) && self.owned(ctx, row))
                .count();
            if total >= cap {
                return Ok((cap, true));
            }
            let Some(next) = page.page_info.next_cursor else {
                break;
            };
            let cursor = CursorV1::decode(&next)
                .map_err(|e| anyhow!("graph-storage returned an undecodable cursor: {e}"))?;
            query = ODataQuery::default().with_limit(PAGE).with_cursor(cursor);
        }
        Ok((total, false))
    }

    /// Records kept by day go in batches as the catalogue's nodes do, not
    /// embedded; those kept in the graph store whatever the storage one per
    /// batch, since each may carry a picture and a batch of them would be a
    /// large request for no gain.
    async fn write_apart(
        &self,
        ctx: &SecurityContext,
        apart: &Apart,
        nodes: &[GtsNode],
    ) -> anyhow::Result<()> {
        use crate::pg_text::{str_without_nul, without_nul};
        use graph_storage_sdk::models::NodeSpec;
        let per_batch = match apart.kept {
            Kept::Daily { .. } => NODE_INGEST_CHUNK,
            Kept::InGraph => 1,
        };
        for chunk in nodes.chunks(per_batch) {
            let specs: Vec<NodeSpec> = chunk
                .iter()
                .map(|n| NodeSpec {
                    node_key: n.instance_id.clone(),
                    type_id: graph_node_type_id(n.type_id),
                    name: Some(str_without_nul((apart.name)(&n.value))),
                    payload: Some(without_nul(n.value.clone())),
                    expected_version: None,
                })
                .collect();
            self.client
                .ingest(ctx, node_batch(specs, false))
                .await
                .map_err(|e| {
                    anyhow!(
                        "graph-storage ingest of `{}` records: {}",
                        apart.type_id,
                        crate::graph_error::explain(&e)
                    )
                })?;
        }
        Ok(())
    }

    /// Filtered by the graph, on the paths the type indexes (its day and its
    /// subject), so a read costs the records it asks for rather than every
    /// one ever written. Records kept by day are every visible tenant's, as
    /// they always were; those kept in the graph store whatever the storage
    /// the owning tenant's when the store is, in small pages, since each may
    /// carry a picture.
    async fn read_apart(
        &self,
        ctx: &SecurityContext,
        apart: &Apart,
        subject: Option<&str>,
        days: Option<Range<i64>>,
    ) -> anyhow::Result<Vec<Value>> {
        use toolkit_odata::{CursorV1, ODataQuery};
        let (page_size, owned_only): (u64, bool) = match apart.kept {
            Kept::Daily { .. } => (200, false),
            Kept::InGraph => (50, true),
        };
        let filter = match apart_filter(apart, subject, days.as_ref()) {
            Some(raw) => Some(
                toolkit_odata::parse_filter_string(&raw)
                    .map_err(|e| anyhow!("`{}` filter `{raw}`: {e}", apart.type_id))?
                    .into_expr(),
            ),
            None => None,
        };
        let query_with = |cursor: Option<CursorV1>| {
            // A cursor is bound to the filter it was minted under, so every
            // page sends the filter again.
            let mut query = ODataQuery::default().with_limit(page_size);
            if let Some(f) = &filter {
                query = query.with_filter(f.clone());
            }
            if let Some(c) = cursor {
                query = query.with_cursor(c);
            }
            query
        };
        let patterns = [graph_node_type_id(apart.type_id)];
        let mut out: Vec<Value> = Vec::new();
        let mut query = query_with(None);
        loop {
            let page = self
                .client
                .project_nodes(ctx, &patterns, query)
                .await
                .map_err(|e| anyhow!("graph-storage projection of `{}`: {e}", apart.type_id))?;
            out.extend(
                page.items
                    .into_iter()
                    .filter(|row| !owned_only || self.owned(ctx, row))
                    .filter(|row| !is_retired(row.payload.as_ref()))
                    .filter_map(|row| row.payload),
            );
            let Some(next) = page.page_info.next_cursor else {
                break;
            };
            let cursor = CursorV1::decode(&next)
                .map_err(|e| anyhow!("graph-storage returned an undecodable cursor: {e}"))?;
            query = query_with(Some(cursor));
        }
        Ok(out)
    }

    async fn delete_apart(
        &self,
        ctx: &SecurityContext,
        _apart: &Apart,
        instance_ids: &[String],
    ) -> anyhow::Result<()> {
        for id in instance_ids {
            self.delete(ctx, id).await?;
        }
        Ok(())
    }
}

/// The graph-storage sink against a fake of the gear that keeps its
/// soft-delete rule: a tombstoned key refuses re-ingest before purge.
#[cfg(all(test, feature = "graph"))]
mod graph_sink_tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::super::fixtures::{self, DATED, HAS_PART, ITEM_TYPE, PICTURES, item, picture};
    use super::*;
    use graph_storage_sdk::GraphStorageClientV1;
    use graph_storage_sdk::models::{
        DeleteOutcome, EdgeKey, ElementEnvelope, GraphRevision, GtsTypeId, IngestCounts,
        IngestOutcome, IngestRequest, NeighborhoodRequest, NodeCount, NodeKey, NodeRow, NodeView,
        Page, RegisteredType, SearchRequest, SearchResponse, Subject, TraversalResponse,
        TraverseRequest, TypeQuery, TypeRecord, TypeRegistration, TypeRegistrationOptions,
    };
    use toolkit_canonical_errors::CanonicalError;
    use uuid::Uuid;

    /// Any resource error; the sink only reads its message.
    #[toolkit_canonical_errors::resource_error(gts_id!("cf.studio._.catalog_graph.v1~"))]
    struct CatalogGraphError;

    #[derive(Clone)]
    struct Row {
        type_id: String,
        payload: Value,
        tombstoned: bool,
        /// The tenant that wrote it, as the gear's envelope records it.
        tenant: Uuid,
    }

    #[derive(Default)]
    struct FakeGraph {
        nodes: Mutex<BTreeMap<String, Row>>,
        edges: Mutex<Vec<(String, String)>>,
        deletes: Mutex<usize>,
        /// The type ids registered, every batch's.
        registered: Mutex<Vec<String>>,
        /// The node batches ingested, by size.
        batches: Mutex<Vec<usize>>,
    }

    impl FakeGraph {
        fn tombstone(&self, key: &str, type_id: &str) {
            self.nodes.lock().unwrap().insert(
                key.to_owned(),
                Row {
                    type_id: type_id.to_owned(),
                    payload: json!({}),
                    tombstoned: true,
                    tenant: Uuid::nil(),
                },
            );
        }
    }

    fn envelope(key: &str, tenant: Uuid) -> ElementEnvelope {
        let subject = Subject {
            subject_id: Uuid::nil(),
            subject_type: None,
        };
        ElementEnvelope {
            tenant_id: tenant,
            key: key.to_owned(),
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            created_by: subject.clone(),
            updated_at: time::OffsetDateTime::UNIX_EPOCH,
            updated_by: subject,
            deleted_at: None,
            deleted_by: None,
            version: Some(1),
            graph_revision: GraphRevision {
                source_epoch: 0,
                revision: 0,
            },
        }
    }

    fn revision() -> GraphRevision {
        GraphRevision {
            source_epoch: 0,
            revision: 0,
        }
    }

    fn not_found(key: &str) -> CanonicalError {
        CatalogGraphError::not_found("not found")
            .with_resource(key.to_owned())
            .create()
    }

    #[async_trait]
    impl GraphStorageClientV1 for FakeGraph {
        async fn register_types_with(
            &self,
            _ctx: &SecurityContext,
            batch: Vec<TypeRegistration>,
            _options: TypeRegistrationOptions,
        ) -> Result<Vec<RegisteredType>, CanonicalError> {
            self.registered
                .lock()
                .unwrap()
                .extend(batch.into_iter().map(|t| t.type_id));
            Ok(Vec::new())
        }
        async fn count_nodes(
            &self,
            _ctx: &SecurityContext,
            _type_patterns: &[String],
            _query: toolkit_odata::ODataQuery,
        ) -> Result<NodeCount, CanonicalError> {
            unimplemented!()
        }
        async fn get_type(
            &self,
            _ctx: &SecurityContext,
            _type_id: &GtsTypeId,
        ) -> Result<TypeRecord, CanonicalError> {
            unimplemented!()
        }
        async fn list_types(
            &self,
            _ctx: &SecurityContext,
            _query: TypeQuery,
        ) -> Result<Page<TypeRecord>, CanonicalError> {
            unimplemented!()
        }

        /// Atomic like the gear: one tombstoned key and nothing is written.
        async fn ingest(
            &self,
            ctx: &SecurityContext,
            request: IngestRequest,
        ) -> Result<IngestOutcome, CanonicalError> {
            let mut nodes = self.nodes.lock().unwrap();
            if !request.nodes.is_empty() {
                self.batches.lock().unwrap().push(request.nodes.len());
            }
            for spec in &request.nodes {
                if nodes.get(&spec.node_key).is_some_and(|r| r.tombstoned) {
                    return Err(CatalogGraphError::aborted(format!(
                        "node key `{}` is tombstoned and cannot be re-ingested before purge",
                        spec.node_key
                    ))
                    .with_reason("CAS_CONFLICT")
                    .create());
                }
                assert!(
                    !nodes
                        .get(&spec.node_key)
                        .is_some_and(|r| r.type_id != spec.type_id),
                    "a same-key ingest may not change the type"
                );
                if let Some(payload) = &spec.payload {
                    assert!(!payload.to_string().contains("\\u0000"));
                }
            }
            for spec in &request.edges {
                for end in [&spec.src_node_key, &spec.dst_node_key] {
                    assert!(
                        nodes.get(end).is_some_and(|r| !r.tombstoned),
                        "edge endpoint `{end}` is not a live node"
                    );
                }
            }
            for spec in request.nodes {
                nodes.insert(
                    spec.node_key,
                    Row {
                        type_id: spec.type_id,
                        payload: spec.payload.unwrap_or_else(|| json!({})),
                        tombstoned: false,
                        tenant: ctx.subject_tenant_id(),
                    },
                );
            }
            self.edges.lock().unwrap().extend(
                request
                    .edges
                    .into_iter()
                    .map(|e| (e.src_node_key, e.dst_node_key)),
            );
            Ok(IngestOutcome {
                revision: revision(),
                replayed: false,
                counts: IngestCounts::default(),
                per_item_nodes: None,
                per_item_edges: None,
            })
        }

        async fn delete_node(
            &self,
            _ctx: &SecurityContext,
            node_key: &NodeKey,
        ) -> Result<DeleteOutcome, CanonicalError> {
            *self.deletes.lock().unwrap() += 1;
            let mut nodes = self.nodes.lock().unwrap();
            let row = nodes.get_mut(node_key).ok_or_else(|| not_found(node_key))?;
            row.tombstoned = true;
            Ok(DeleteOutcome {
                revision: revision(),
                tombstoned_nodes: 1,
                tombstoned_edges: 0,
            })
        }
        async fn delete_edge(
            &self,
            _ctx: &SecurityContext,
            _edge_key: &EdgeKey,
        ) -> Result<DeleteOutcome, CanonicalError> {
            unimplemented!()
        }

        async fn get_node(
            &self,
            _ctx: &SecurityContext,
            node_key: &NodeKey,
            _adjacency_limit: Option<u32>,
        ) -> Result<NodeView, CanonicalError> {
            let nodes = self.nodes.lock().unwrap();
            let row = nodes
                .get(node_key)
                .filter(|r| !r.tombstoned)
                .ok_or_else(|| not_found(node_key))?;
            Ok(NodeView {
                node_key: node_key.clone(),
                type_id: row.type_id.clone(),
                name: None,
                payload: Some(row.payload.clone()),
                has_embedding: false,
                labels: Vec::new(),
                adjacency: Vec::new(),
                adjacency_truncated: false,
                envelope: envelope(node_key, row.tenant),
            })
        }

        async fn project_nodes(
            &self,
            _ctx: &SecurityContext,
            type_patterns: &[String],
            _query: toolkit_odata::ODataQuery,
        ) -> Result<toolkit_odata::Page<NodeRow>, CanonicalError> {
            let nodes = self.nodes.lock().unwrap();
            let items = nodes
                .iter()
                .filter(|(_, r)| !r.tombstoned && type_patterns.contains(&r.type_id))
                .map(|(k, r)| NodeRow {
                    node_key: k.clone(),
                    type_id: r.type_id.clone(),
                    name: None,
                    payload: Some(r.payload.clone()),
                    envelope: envelope(k, r.tenant),
                })
                .collect();
            Ok(toolkit_odata::Page::new(
                items,
                toolkit_odata::PageInfo {
                    next_cursor: None,
                    prev_cursor: None,
                    limit: 200,
                },
            ))
        }

        async fn search(
            &self,
            _ctx: &SecurityContext,
            _request: SearchRequest,
        ) -> Result<SearchResponse, CanonicalError> {
            unimplemented!()
        }
        async fn traverse(
            &self,
            _ctx: &SecurityContext,
            _request: TraverseRequest,
        ) -> Result<TraversalResponse, CanonicalError> {
            unimplemented!()
        }
        async fn neighborhood(
            &self,
            _ctx: &SecurityContext,
            _request: NeighborhoodRequest,
        ) -> Result<TraversalResponse, CanonicalError> {
            unimplemented!()
        }
        async fn revision(&self, _ctx: &SecurityContext) -> Result<GraphRevision, CanonicalError> {
            Ok(revision())
        }
    }

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0xca9))
            .subject_type("service")
            .subject_tenant_id(Uuid::from_u128(0x7e4a49))
            .build()
            .expect("security context")
    }

    fn sink() -> (Arc<FakeGraph>, GraphSink) {
        let fake = Arc::new(FakeGraph::default());
        (fake.clone(), GraphSink::new(fake, false))
    }

    fn in_tenant(tenant: u128) -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0xca9))
            .subject_type("service")
            .subject_tenant_id(Uuid::from_u128(tenant))
            .build()
            .expect("security context")
    }

    /// The PDP admits more than the context tenant on a read -- every
    /// organization the caller is a member of -- and the fake answers every
    /// row, as such a scope would. A sink asked for its own tenant's nodes
    /// lists those alone; the shared one keeps what the scope admitted.
    #[tokio::test]
    async fn an_own_tenant_sink_lists_only_what_its_tenant_wrote() {
        let _held = fixtures::held();
        let fake = Arc::new(FakeGraph::default());
        let own = GraphSink::new(fake.clone(), true);
        let shared = GraphSink::new(fake.clone(), false);
        assert!(own.tenant_scoped() && !shared.tenant_scoped());
        let (root, org) = (in_tenant(1), in_tenant(0xc31));
        own.upsert(&root, &[item("cf-gears-ledger")], &[])
            .await
            .unwrap();
        own.upsert(&org, &[item("acme-billing")], &[])
            .await
            .unwrap();

        async fn listed(sink: &GraphSink, ctx: &SecurityContext) -> Vec<String> {
            let mut names: Vec<String> = sink
                .list(ctx, Some(ITEM_TYPE))
                .await
                .unwrap()
                .into_iter()
                .map(|n| n.value["name"].as_str().unwrap_or_default().to_owned())
                .collect();
            names.sort();
            names
        }
        assert_eq!(listed(&own, &root).await, vec!["cf-gears-ledger"]);
        assert_eq!(listed(&own, &org).await, vec!["acme-billing"]);
        assert_eq!(
            listed(&shared, &org).await,
            vec!["acme-billing", "cf-gears-ledger"]
        );
        let types = [graph_node_type_id(ITEM_TYPE)];
        let (of_type, _) = own.list_of_types(&org, &types, 10).await.unwrap();
        assert_eq!(of_type.len(), 1);
        assert_eq!(of_type[0].value["name"], "acme-billing");
        assert_eq!(
            own.count_of_type(&root, &types[0], 10).await.unwrap(),
            (1, false)
        );
    }

    async fn names(sink: &GraphSink) -> Vec<String> {
        let mut names: Vec<String> = sink
            .list(&ctx(), Some(ITEM_TYPE))
            .await
            .unwrap()
            .into_iter()
            .map(|n| n.value["name"].as_str().unwrap_or_default().to_owned())
            .collect();
        names.sort();
        names
    }

    /// The failure on the stand: a pruned node that came back to its source
    /// aborted every later sync, because its key had been tombstoned.
    #[tokio::test]
    async fn a_pruned_node_that_comes_back_is_stored_again() {
        let _held = fixtures::held();
        let (fake, sink) = sink();
        let ctx = ctx();
        sink.upsert(&ctx, &[item("alpha"), item("beta")], &[])
            .await
            .unwrap();

        sink.delete(&ctx, &item("alpha").instance_id).await.unwrap();
        assert_eq!(names(&sink).await, vec!["beta".to_owned()]);
        assert_eq!(
            *fake.deletes.lock().unwrap(),
            0,
            "a catalogue removal must never tombstone the key"
        );

        sink.upsert(&ctx, &[item("alpha"), item("beta")], &[])
            .await
            .unwrap();
        assert_eq!(
            names(&sink).await,
            vec!["alpha".to_owned(), "beta".to_owned()]
        );
    }

    #[tokio::test]
    async fn a_retired_node_is_neither_counted_nor_listed_by_type() {
        let _held = fixtures::held();
        let (_, sink) = sink();
        let ctx = ctx();
        sink.upsert(&ctx, &[item("alpha"), item("beta")], &[])
            .await
            .unwrap();
        sink.delete(&ctx, &item("alpha").instance_id).await.unwrap();
        let graph_type = graph_node_type_id(ITEM_TYPE);
        assert_eq!(
            sink.count_of_type(&ctx, &graph_type, 100).await.unwrap(),
            (1, false)
        );
        let (views, truncated) = sink
            .list_of_types(&ctx, std::slice::from_ref(&graph_type), 100)
            .await
            .unwrap();
        assert!(!truncated);
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].value["name"], "beta");
    }

    #[tokio::test]
    async fn removing_an_absent_or_retired_node_is_a_no_op() {
        let _held = fixtures::held();
        let (_, sink) = sink();
        let ctx = ctx();
        sink.delete(&ctx, "never-written").await.unwrap();
        sink.upsert(&ctx, &[item("alpha")], &[]).await.unwrap();
        let key = item("alpha").instance_id;
        sink.delete(&ctx, &key).await.unwrap();
        sink.delete(&ctx, &key).await.unwrap();
        assert!(names(&sink).await.is_empty());
    }

    /// A key tombstoned before this sink retired instead stays unwritable
    /// until the gear can purge it. It must cost that one node, not the
    /// whole sync.
    #[tokio::test]
    async fn a_key_already_tombstoned_is_skipped_with_its_edges_and_the_rest_is_stored() {
        let _held = fixtures::held();
        let (fake, sink) = sink();
        let ctx = ctx();
        let dead = item("dead");
        fake.tombstone(&dead.instance_id, &graph_node_type_id(ITEM_TYPE));
        let live = item("live");
        let edges = vec![
            GtsEdge {
                type_id: HAS_PART,
                from: live.instance_id.clone(),
                to: dead.instance_id.clone(),
            },
            GtsEdge {
                type_id: HAS_PART,
                from: live.instance_id.clone(),
                to: live.instance_id.clone(),
            },
        ];
        sink.upsert(&ctx, &[dead, live.clone()], &edges)
            .await
            .unwrap();
        assert_eq!(names(&sink).await, vec!["live".to_owned()]);
        assert_eq!(
            *fake.edges.lock().unwrap(),
            vec![(live.instance_id.clone(), live.instance_id)]
        );
    }

    #[tokio::test]
    async fn a_nul_in_a_catalogue_payload_is_dropped_before_the_gear() {
        let _held = fixtures::held();
        let (_, sink) = sink();
        let mut node = item("n");
        node.value["description"] = json!("a\u{0}b");
        sink.upsert(&ctx(), &[node], &[]).await.unwrap();
        let listed = sink.list(&ctx(), Some(ITEM_TYPE)).await.unwrap();
        assert_eq!(listed[0].value["description"], "ab");
    }

    /// The graph store registers every linked vocabulary's types, those of
    /// the records kept apart and the edges among them, and lists the node
    /// types alone: a record kept apart is not a node.
    #[tokio::test]
    async fn the_linked_vocabularies_are_registered_and_listed() {
        let _held = fixtures::held();
        let (fake, sink) = sink();
        sink.register_types(&ctx()).await.unwrap();
        let registered = fake.registered.lock().unwrap().clone();
        let expected: Vec<String> = (fixtures::VOCABULARY.schemas)()
            .iter()
            .map(|s| {
                s["$id"]
                    .as_str()
                    .unwrap()
                    .trim_start_matches("gts://")
                    .to_owned()
            })
            .collect();
        assert_eq!(registered, expected);
        assert!(registered.contains(&graph_edge_type_id(HAS_PART)));

        sink.upsert(&ctx(), &[item("a")], &[]).await.unwrap();
        sink.write_apart(&ctx(), &DATED, &[fixtures::dated("a", 1)])
            .await
            .unwrap();
        let listed = sink.list(&ctx(), None).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].type_id, ITEM_TYPE);
    }

    /// Records kept by day are written in batches, those kept in the graph
    /// store whatever the storage one at a time; a read of the latter answers
    /// with the reading tenant's own when the store is, and a removed one is
    /// retired like a node.
    #[tokio::test]
    async fn records_kept_apart_are_written_read_and_retired() {
        let _held = fixtures::held();
        let fake = Arc::new(FakeGraph::default());
        let sink = GraphSink::new(fake.clone(), true);
        let (org, other) = (in_tenant(1), in_tenant(2));
        let days: Vec<GtsNode> = (0..40).map(|d| fixtures::dated("a", d)).collect();
        sink.write_apart(&org, &DATED, &days).await.unwrap();
        let pictures = [picture("a", "/x"), picture("a", "/y")];
        sink.write_apart(&org, &PICTURES, &pictures).await.unwrap();
        sink.write_apart(&other, &PICTURES, &[picture("a", "/z")])
            .await
            .unwrap();
        assert_eq!(
            *fake.batches.lock().unwrap(),
            vec![NODE_INGEST_CHUNK, 40 - NODE_INGEST_CHUNK, 1, 1, 1]
        );
        // The fake filters nothing on the payload: the reads here are the
        // types' and the owner's.
        assert_eq!(
            sink.read_apart(&org, &DATED, None, Some(0..40))
                .await
                .unwrap()
                .len(),
            40
        );
        assert_eq!(
            sink.read_apart(&org, &PICTURES, Some("a"), None)
                .await
                .unwrap()
                .len(),
            2
        );
        sink.delete_apart(&org, &PICTURES, &[pictures[0].instance_id.clone()])
            .await
            .unwrap();
        let left = sink
            .read_apart(&org, &PICTURES, Some("a"), None)
            .await
            .unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0]["route"], "/y");
        assert_eq!(*fake.deletes.lock().unwrap(), 0, "retired, not tombstoned");
    }

    /// The graph's filter for records kept apart, on the fields their
    /// description names: for a daily record the filter the store has always
    /// sent, so a stored index still serves it.
    #[test]
    fn the_filter_for_records_kept_apart_names_their_fields() {
        assert_eq!(
            apart_filter(&DATED, Some("o'k"), Some(&(3..5))).as_deref(),
            Some("payload/day ge 3 and payload/day lt 5 and payload/subject eq 'o''k'")
        );
        assert_eq!(
            apart_filter(&DATED, None, Some(&(3..5))).as_deref(),
            Some("payload/day ge 3 and payload/day lt 5")
        );
        assert_eq!(
            apart_filter(&PICTURES, Some("a"), None).as_deref(),
            Some("payload/subject eq 'a'")
        );
        assert_eq!(apart_filter(&PICTURES, None, None), None);
    }

    #[test]
    fn the_tombstoned_key_is_read_from_the_gears_detail() {
        assert_eq!(
            tombstoned_key_in(
                "node key `78ad2322-2729-5c23-8770-c8a7074326a5` is tombstoned and cannot be \
                 re-ingested before purge"
            ),
            Some("78ad2322-2729-5c23-8770-c8a7074326a5")
        );
        assert_eq!(
            tombstoned_key_in("same source generation with different content"),
            None
        );
        assert_eq!(tombstoned_key_in("node key `` is tombstoned"), None);
    }

    #[test]
    fn only_an_abort_names_a_tombstoned_key() {
        let detail = "node key `k` is tombstoned and cannot be re-ingested before purge";
        let aborted = CatalogGraphError::aborted(detail)
            .with_reason("CAS_CONFLICT")
            .create();
        assert_eq!(tombstoned_key(&aborted).as_deref(), Some("k"));
        let other = CatalogGraphError::not_found(detail)
            .with_resource("k".to_owned())
            .create();
        assert_eq!(tombstoned_key(&other), None);
    }
}
