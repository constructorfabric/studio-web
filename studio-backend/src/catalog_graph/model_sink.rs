//! The catalogue kept as domain objects (ADR-0066 §8a,
//! `gears.<gear>.config.storage.catalog`).
//!
//! Each node type a running gear registers ([`HeldNodeTypes`](studio_kit_ports::catalog_graph::HeldNodeTypes)) is a model
//! type, kept by the gear that writes it (`held_by`), so the domain query
//! reads it beside everything else and the generic object writes refuse it.
//! The relations the gears register between them ([`HeldRelations`]) are
//! model relations.
//!
//! The first touch of a tenant copies what the graph store held — every node
//! and every record a gear keeps by day — records it with a `sync-state`
//! marker, and retires the graph store's copies so nothing is kept twice.
//! Relations are not copied: nothing reads them through the store, and the
//! next sync writes them again. Which records a gear keeps by day, and which
//! types a later version of the move carries that the first did not, the gear
//! says ([`HeldMoves`]). The markers of both versions of the move
//! (`catalog-moved-v1`, `catalog-moved-v2`) are read as they were written,
//! and so are the ids the first one gave the records it carried.
//!
//! Records kept in the graph store whatever the storage ([`Kept::InGraph`])
//! are left there: the model's store hands them to the graph store.
//!
//! Which types a page lists is an organization's choice over the model's
//! types: [`CatalogSink::node_types`] answers with them.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use tracing::{info, warn};
use uuid::Uuid;

use super::held;
use crate::domain_model::port::{DomainObjects, OwnedObject, TypeNeed};
use studio_kit_ports::catalog_graph::{
    Apart, CatalogNodeView, CatalogSink, GraphNodeType, GtsEdge, GtsNode, HeldMoves, HeldRelations,
    Kept, ModelEntity, ModelRelation, graph_node_type_id,
};

/// The catalogue's own id of a node, kept on its object.
const CATALOG_ID: &str = "catalog_id";
/// The tenant that wrote it: a read in one tenant answers with its own.
const CATALOG_TENANT: &str = "catalog_tenant";

fn entity_of(type_id: &str) -> Option<&'static str> {
    types().into_iter().find(|t| t.0 == type_id).map(|t| t.1)
}

fn type_of_entity(entity: &str) -> Option<&'static str> {
    types().into_iter().find(|t| t.1 == entity).map(|t| t.0)
}

fn object_id(instance_id: &str) -> String {
    format!("cat-{instance_id}")
}

/// Every catalogue node type and its model type, as the running kits' gears
/// register them (`HeldNodeTypes`): the core names none.
fn types() -> Vec<&'static ModelEntity> {
    held::node_types()
        .into_iter()
        .filter(|h| crate::composition::contributes(h.gear))
        .flat_map(|h| h.entities.iter())
        .collect()
}

/// Every relation between catalogue node types, and the model types a
/// search reads, as the running kits' gears register them
/// ([`HeldRelations`]).
fn relations() -> impl Iterator<Item = &'static HeldRelations> {
    held::relations()
        .into_iter()
        .filter(|h| crate::composition::contributes(h.gear))
}

fn relation_of(edge_type: &str) -> Option<&'static ModelRelation> {
    relations()
        .flat_map(|h| h.relations.iter())
        .find(|r| r.0 == edge_type)
}

fn searchable(entity: &str) -> bool {
    relations().any(|h| h.searchable.contains(&entity))
}

/// How the running kits' gears say their nodes move ([`HeldMoves`]).
fn moves() -> impl Iterator<Item = &'static HeldMoves> {
    held::moves()
        .into_iter()
        .filter(|h| crate::composition::contributes(h.gear))
}

/// The records the running gears keep by day apart from their nodes
/// ([`Kept::Daily`]).
fn daily() -> impl Iterator<Item = &'static Apart> {
    moves().filter_map(|h| h.daily)
}

/// The records kept by day of `type_id`, if it is such a type.
fn daily_of(type_id: &str) -> Option<&'static Apart> {
    daily().find(|a| a.type_id == type_id)
}

/// Whether `gear` writes nodes of `type_id`: a gear that registered its
/// types those, a gear that registered none the rest. Only those are moved
/// and held by it.
fn owns_type(gear: &str, type_id: &str) -> bool {
    let held = held::node_types();
    match held.iter().find(|h| h.gear == gear) {
        Some(own) => own.type_ids.contains(&type_id),
        None => !held.iter().any(|h| h.type_ids.contains(&type_id)),
    }
}

/// The payload fields every catalogue model type declares besides the
/// catalogue's own: those the records kept by day are read by, a day and a
/// subject, as every linked gear describes them. On every type, so a type's
/// declaration does not depend on which of them a gear keeps by day.
fn daily_fields() -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for apart in held::moves().into_iter().filter_map(|h| h.daily) {
        let Kept::Daily { day, .. } = apart.kept else {
            continue;
        };
        for (name, kind) in [(day, "integer?"), (apart.subject, "string?")] {
            if !out.iter().any(|f| f.0 == name) {
                out.push((name.to_owned(), kind.to_owned(), String::new()));
            }
        }
    }
    out
}

/// The types `gear` declares for the catalogue: all of them, held where it
/// writes them.
pub(crate) fn needs_of(gear: &str) -> Vec<TypeNeed> {
    types()
        .into_iter()
        .map(|(type_id, entity, name, description)| TypeNeed {
            declared_by: gear.to_owned(),
            id: (*entity).to_owned(),
            name: (*name).to_owned(),
            description: (*description).to_owned(),
            extends: Some("record".to_owned()),
            bucket: Some("catalog".to_owned()),
            fields: [
                (CATALOG_ID.to_owned(), "string".to_owned(), String::new()),
                (
                    CATALOG_TENANT.to_owned(),
                    "string".to_owned(),
                    String::new(),
                ),
            ]
            .into_iter()
            .chain(daily_fields())
            .collect(),
            relations: relations()
                .flat_map(|h| h.relations.iter())
                .filter(|r| r.2 == *entity)
                .map(|r| (r.1.to_owned(), r.3.to_owned(), r.4.to_owned()))
                .collect(),
            held_by: owns_type(gear, type_id).then(|| gear.to_owned()),
            searchable: searchable(entity),
        })
        .collect()
}

pub(crate) struct ModelSink {
    legacy: Arc<dyn CatalogSink>,
    hub: Option<Arc<ClientHub>>,
    #[cfg(test)]
    fixed: Option<Arc<dyn DomainObjects>>,
    gear: String,
    /// The strategy went back to the graph store: what the model holds moves
    /// back on first touch, and the graph store answers.
    returning: bool,
    typed: Mutex<HashSet<Uuid>>,
    moved: Mutex<HashSet<Uuid>>,
}

impl ModelSink {
    pub(crate) fn new(legacy: Arc<dyn CatalogSink>, hub: Arc<ClientHub>, gear: &str) -> Self {
        Self {
            legacy,
            hub: Some(hub),
            #[cfg(test)]
            fixed: None,
            gear: gear.to_owned(),
            returning: false,
            typed: Mutex::default(),
            moved: Mutex::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_port(
        legacy: Arc<dyn CatalogSink>,
        port: Arc<dyn DomainObjects>,
        gear: &str,
    ) -> Self {
        Self {
            legacy,
            hub: None,
            fixed: Some(port),
            gear: gear.to_owned(),
            returning: false,
            typed: Mutex::default(),
            moved: Mutex::default(),
        }
    }

    fn port(&self) -> Option<Arc<dyn DomainObjects>> {
        #[cfg(test)]
        if let Some(port) = &self.fixed {
            return Some(Arc::clone(port));
        }
        let port = self.hub.as_ref()?.get::<dyn DomainObjects>().ok();
        if port.is_none() {
            warn!(gear = %self.gear, "the catalogue is kept in the domain model, but it is not available — using the graph store");
        }
        port
    }

    /// Whether this gear writes nodes of `type_id`: those it registered
    /// ([`HeldNodeTypes`](studio_kit_ports::catalog_graph::HeldNodeTypes)), or, for a gear that registered none, the rest.
    /// Only those are moved and held by it.
    fn owns(&self, type_id: &str) -> bool {
        owns_type(&self.gear, type_id)
    }

    fn needs(&self) -> Vec<TypeNeed> {
        needs_of(&self.gear)
    }

    /// How this gear says its nodes move, if it said ([`HeldMoves`]).
    fn own_moves(&self) -> Option<&'static HeldMoves> {
        held::moves().into_iter().find(|h| h.gear == self.gear)
    }

    /// The model, ready for `ctx`'s tenant: its types, and what the graph
    /// store held for it. `None` keeps the graph store for this call.
    /// The graph store, with the model's catalogue moved back into it first
    /// (`storage.catalog` set back): never one-way, never kept twice.
    pub(crate) fn returning(legacy: Arc<dyn CatalogSink>, hub: Arc<ClientHub>, gear: &str) -> Self {
        Self {
            returning: true,
            ..Self::new(legacy, hub, gear)
        }
    }

    #[cfg(test)]
    pub(crate) fn returning_with_port(
        legacy: Arc<dyn CatalogSink>,
        port: Arc<dyn DomainObjects>,
        gear: &str,
    ) -> Self {
        Self {
            returning: true,
            ..Self::with_port(legacy, port, gear)
        }
    }

    /// Move what the model holds of this gear's catalogue for the caller's
    /// tenant back into the graph store, and out of the model.
    async fn back_to_graph(&self, ctx: &SecurityContext) {
        let tenant = ctx.subject_tenant_id();
        if self
            .moved
            .lock()
            .map(|m| m.contains(&tenant))
            .unwrap_or(true)
        {
            return;
        }
        let Some(port) = self.port() else {
            return;
        };
        let markers = [
            format!("catalog-moved-v1:{}:{tenant}", self.gear),
            format!("catalog-moved-v2:{}:{tenant}", self.gear),
        ];
        let p = port.as_ref();
        let result = async {
            let (done, _) = p
                .query(ctx, json!({"type": "sync-state", "where": {"id": {"_in": markers}}, "limit": 2}))
                .await?;
            if !done.iter().any(|o| o.payload.get("status").and_then(Value::as_str) == Some("done"))
            {
                return anyhow::Ok(0usize);
            }
            let available: HashSet<_> = p.entity_types(ctx).await?.into_iter().map(|(id, _)| id).collect();
            let entities: Vec<&str> = types().into_iter().filter(|t| self.owns(t.0) && available.contains(t.1)).map(|t| t.1).collect();
            let rows = self.read(ctx, p, &entities, None).await?;
            let mut nodes = Vec::new();
            let mut apart: Vec<(&'static Apart, GtsNode)> = Vec::new();
            for (entity, instance_id, value) in rows {
                let Some(type_id) = type_of_entity(&entity) else { continue };
                let node = GtsNode { type_id, instance_id, value };
                match daily_of(type_id) {
                    Some(kind) => apart.push((kind, node)),
                    None => nodes.push(node),
                }
            }
            self.legacy.upsert(ctx, &nodes, &[]).await?;
            for kind in daily() {
                let of_kind: Vec<GtsNode> = apart
                    .iter()
                    .filter(|(k, _)| std::ptr::eq(*k, kind))
                    .map(|(_, n)| n.clone())
                    .collect();
                if !of_kind.is_empty() {
                    self.legacy.write_apart(ctx, kind, &of_kind).await?;
                }
            }
            for entity in &entities {
                let ids: Vec<String> = nodes
                    .iter()
                    .chain(apart.iter().map(|(_, n)| n))
                    .filter(|n| entity_of(n.type_id) == Some(*entity))
                    .map(|n| object_id(&n.instance_id))
                    .collect();
                if !ids.is_empty() {
                    p.remove_objects(ctx, entity, ids).await?;
                }
            }
            p.put_objects(
                ctx,
                "sync-state",
                markers.iter().map(|id| OwnedObject {
                    id: id.clone(),
                    scope: String::new(),
                    payload: json!({"status": "returned", "message": format!("{} catalogue moved back to the graph store", self.gear)}),
                }).collect(),
            )
            .await?;
            anyhow::Ok(nodes.len() + apart.len())
        }
        .await;
        match result {
            Ok(n) => {
                if n > 0 {
                    info!(gear = %self.gear, tenant = %tenant, nodes = n, "catalogue moved back to the graph store");
                }
                if let Ok(mut m) = self.moved.lock() {
                    m.insert(tenant);
                }
            }
            Err(e) => warn!(gear = %self.gear, error = %e, "the catalogue could not move back yet"),
        }
    }

    async fn ready(&self, ctx: &SecurityContext) -> Result<Option<Arc<dyn DomainObjects>>> {
        // A kit gear's reader of the platform's root moves nothing either
        // way: until the root's catalogue is moved (by the sweep, or by a
        // writer's first call) it reads the graph store, where it still is.
        let reader = reads_root_only(ctx);
        if self.returning {
            if reader {
                return Ok(None);
            }
            self.back_to_graph(ctx).await;
            return Ok(None);
        }
        let Some(port) = self.port() else {
            return Ok(None);
        };
        let tenant = ctx.subject_tenant_id();
        if !self
            .typed
            .lock()
            .map(|t| t.contains(&tenant))
            .unwrap_or(false)
        {
            // Relations name their targets, so every type is there first.
            let needs = self.needs();
            for n in &needs {
                let plain = TypeNeed {
                    relations: Vec::new(),
                    ..n.clone()
                };
                port.ensure_type(ctx, &plain).await?;
            }
            for n in needs.iter().filter(|n| !n.relations.is_empty()) {
                port.ensure_type(ctx, n).await?;
            }
            if let Ok(mut t) = self.typed.lock() {
                t.insert(tenant);
            }
        }
        if self
            .moved
            .lock()
            .map(|m| m.contains(&tenant))
            .unwrap_or(false)
        {
            return Ok(Some(port));
        }
        let marker = format!("catalog-moved-v2:{}:{tenant}", self.gear);
        let (done, _) = port
            .query(
                ctx,
                json!({"type": "sync-state", "where": {"id": {"_eq": marker}}, "limit": 1}),
            )
            .await?;
        let done = done
            .first()
            .is_some_and(|o| o.payload.get("status").and_then(Value::as_str) == Some("done"));
        if !done && reader {
            return Ok(None);
        }
        if !done {
            // v1 did not map every type the gear now holds: its completion
            // marker must not hide those legacy rows forever. Only the types
            // the gear names as added since (`moved_on_upgrade`) move on
            // upgrade; old records kept by day or late legacy writes cannot overwrite a
            // newer authoritative domain copy.
            let old_marker = format!("catalog-moved-v1:{}:{tenant}", self.gear);
            let (previous, _) = port
                .query(
                    ctx,
                    json!({"type":"sync-state", "where":{"id":{"_eq":old_marker}}, "limit":1}),
                )
                .await?;
            let upgraded = previous
                .first()
                .is_some_and(|o| o.payload.get("status").and_then(Value::as_str) == Some("done"));
            let own = self.own_moves();
            let added: &[&str] = own.map(|m| m.moved_on_upgrade).unwrap_or_default();
            let mut nodes = self.legacy.list(ctx, None).await?;
            nodes.retain(|n| self.owns(n.type_id) && (!upgraded || added.contains(&n.type_id)));
            // The gear's records kept by day move too, under the id the
            // first version of the move gave them: a tenant that version
            // finished has them in the model already.
            let kept = own.and_then(|m| m.daily).filter(|a| self.owns(a.type_id));
            let dated: Vec<GtsNode> = match kept {
                Some(apart) if !upgraded => {
                    let Kept::Daily { first_move_id, .. } = apart.kept else {
                        unreachable!("a gear's records kept by day are kept by day")
                    };
                    self.legacy
                        .read_apart(ctx, apart, None, Some(i64::MIN..i64::MAX))
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .map(|v| GtsNode {
                            type_id: apart.type_id,
                            instance_id: first_move_id(&v),
                            value: v,
                        })
                        .collect()
                }
                _ => Vec::new(),
            };
            let mut pending = Vec::new();
            for node in &nodes {
                if upgraded && let Some(entity) = entity_of(node.type_id) {
                    let (existing, _) = port.query(ctx, json!({"type": entity, "where":{"id":{"_eq":object_id(&node.instance_id)}}, "limit":1})).await?;
                    if !existing.is_empty() {
                        continue;
                    }
                }
                pending.push(node.clone());
            }
            self.write(ctx, port.as_ref(), &pending).await?;
            self.write(ctx, port.as_ref(), &dated).await?;
            port.put_objects(
                ctx,
                "sync-state",
                vec![OwnedObject {
                    id: marker,
                    scope: String::new(),
                    payload: json!({"status": "done", "message": format!("{} catalogue moved into the domain model", self.gear)}),
                }],
            )
            .await?;
            info!(gear = %self.gear, tenant = %tenant, nodes = nodes.len(), "catalogue moved into the domain model");
            // The graph store's copies go, so nothing is kept twice. Retiring
            // a node is a read and a write each, and a catalogue has thousands
            // of versions, so it runs behind the call.
            let legacy = Arc::clone(&self.legacy);
            let retire_ctx = ctx.clone();
            let ids: Vec<String> = nodes.iter().map(|n| n.instance_id.clone()).collect();
            tokio::spawn(async move {
                for id in ids {
                    if let Err(e) = legacy.delete(&retire_ctx, &id).await {
                        warn!(error = %e, "the graph store's catalogue copies could not all be retired");
                        break;
                    }
                }
            });
        }
        if let Ok(mut m) = self.moved.lock() {
            m.insert(tenant);
        }
        Ok(Some(port))
    }

    async fn write(
        &self,
        ctx: &SecurityContext,
        port: &dyn DomainObjects,
        nodes: &[GtsNode],
    ) -> Result<()> {
        let tenant = ctx.subject_tenant_id();
        let mut by: std::collections::BTreeMap<&'static str, Vec<OwnedObject>> = Default::default();
        for n in nodes {
            let Some(entity) = entity_of(n.type_id) else {
                continue;
            };
            let mut payload = match &n.value {
                Value::Object(m) => Value::Object(m.clone()),
                other => json!({"value": other}),
            };
            payload[CATALOG_ID] = json!(n.instance_id);
            payload[CATALOG_TENANT] = json!(tenant);
            by.entry(entity).or_default().push(OwnedObject {
                id: object_id(&n.instance_id),
                scope: String::new(),
                payload,
            });
        }
        for (entity, objects) in by {
            for chunk in objects.chunks(500) {
                port.put_objects(ctx, entity, chunk.to_vec()).await?;
            }
        }
        Ok(())
    }

    /// The nodes of `entities` the tenant wrote, as the catalogue names them.
    async fn read(
        &self,
        ctx: &SecurityContext,
        port: &dyn DomainObjects,
        entities: &[&str],
        limit: Option<usize>,
    ) -> Result<Vec<(String, String, Value)>> {
        let tenant = ctx.subject_tenant_id();
        let mut out = Vec::new();
        for entity in entities {
            let mut body = json!({
                "type": entity,
                "where": {"catalog_tenant": {"_eq": tenant}},
                "order_by": [{"field": "id"}],
            });
            if type_of_entity(entity).is_none() {
                // A model type the catalogue did not write: every object.
                body["where"] = json!({});
            }
            if let Some(l) = limit {
                body["limit"] = json!(l + 1);
            }
            let (rows, _) = port.query(ctx, body).await?;
            for o in rows {
                let mut v = o.payload;
                let id = v
                    .get(CATALOG_ID)
                    .and_then(Value::as_str)
                    .map_or_else(|| o.instance_id.clone(), str::to_owned);
                if let Some(m) = v.as_object_mut() {
                    for f in [CATALOG_ID, CATALOG_TENANT, "_scope"] {
                        m.remove(f);
                    }
                }
                out.push(((*entity).to_owned(), id, v));
            }
        }
        Ok(out)
    }
}

/// Whether `ctx` reads the platform's root only: a kit gear's reader of it
/// (`TenantReach::as_gear_reading_root`, ADR-0079 Amendment 3).
fn reads_root_only(ctx: &SecurityContext) -> bool {
    crate::organizations::kit_records::reads_root_only(ctx)
}

/// Refuses a write as a kit gear's reader of the platform's root: it reads
/// the platform's tier for every organization, and writing that tier takes a
/// platform administrator's proof.
fn writes(ctx: &SecurityContext) -> Result<()> {
    anyhow::ensure!(
        !reads_root_only(ctx),
        "a reader of the platform's catalogue writes nothing there"
    );
    Ok(())
}

#[async_trait]
impl CatalogSink for ModelSink {
    async fn register_types(&self, ctx: &SecurityContext) -> Result<()> {
        if self.ready(ctx).await?.is_none() {
            return self.legacy.register_types(ctx).await;
        }
        Ok(())
    }

    fn tenant_scoped(&self) -> bool {
        true
    }

    async fn upsert(
        &self,
        ctx: &SecurityContext,
        nodes: &[GtsNode],
        edges: &[GtsEdge],
    ) -> Result<()> {
        writes(ctx)?;
        let Some(port) = self.ready(ctx).await? else {
            return self.legacy.upsert(ctx, nodes, edges).await;
        };
        self.write(ctx, port.as_ref(), nodes).await?;
        let links: Vec<(String, String, String, String)> = edges
            .iter()
            .filter_map(|e| {
                let r = relation_of(e.type_id)?;
                Some((
                    r.2.to_owned(),
                    r.1.to_owned(),
                    object_id(&e.from),
                    object_id(&e.to),
                ))
            })
            .collect();
        if !links.is_empty() {
            port.link_objects(ctx, links).await?;
        }
        Ok(())
    }

    async fn list(&self, ctx: &SecurityContext, type_filter: Option<&str>) -> Result<Vec<GtsNode>> {
        let Some(port) = self.ready(ctx).await? else {
            return self.legacy.list(ctx, type_filter).await;
        };
        let entities: Vec<&str> = types()
            .into_iter()
            .filter(|t| daily_of(t.0).is_none())
            .filter(|t| type_filter.is_none_or(|f| t.0.contains(f)))
            .map(|t| t.1)
            .collect();
        Ok(self
            .read(ctx, port.as_ref(), &entities, None)
            .await?
            .into_iter()
            .filter_map(|(entity, instance_id, value)| {
                Some(GtsNode {
                    type_id: type_of_entity(&entity)?,
                    instance_id,
                    value,
                })
            })
            .collect())
    }

    async fn delete(&self, ctx: &SecurityContext, instance_id: &str) -> Result<()> {
        writes(ctx)?;
        let Some(port) = self.ready(ctx).await? else {
            return self.legacy.delete(ctx, instance_id).await;
        };
        let id = object_id(instance_id);
        for &(_, entity, ..) in types() {
            let (found, _) = port
                .query(
                    ctx,
                    json!({"type": entity, "where": {"id": {"_eq": id}}, "limit": 1}),
                )
                .await?;
            if !found.is_empty() {
                port.remove_objects(ctx, entity, vec![id]).await?;
                return Ok(());
            }
        }
        Ok(())
    }

    async fn node_types(&self, ctx: &SecurityContext) -> Result<Vec<GraphNodeType>> {
        let Some(port) = self.ready(ctx).await? else {
            return self.legacy.node_types(ctx).await;
        };
        Ok(port
            .entity_types(ctx)
            .await?
            .into_iter()
            .map(|(entity, is_abstract)| GraphNodeType {
                type_id: entity.clone(),
                leaf_id: entity,
                is_abstract,
            })
            .collect())
    }

    async fn list_of_types(
        &self,
        ctx: &SecurityContext,
        graph_types: &[String],
        limit: usize,
    ) -> Result<(Vec<CatalogNodeView>, bool)> {
        let Some(port) = self.ready(ctx).await? else {
            return self.legacy.list_of_types(ctx, graph_types, limit).await;
        };
        let entities: Vec<String> = graph_types
            .iter()
            .map(|t| {
                types()
                    .into_iter()
                    .find(|x| graph_node_type_id(x.0) == *t || x.0 == t)
                    .map_or_else(|| t.clone(), |x| x.1.to_owned())
            })
            .collect();
        let refs: Vec<&str> = entities.iter().map(String::as_str).collect();
        let mut out: Vec<CatalogNodeView> = self
            .read(ctx, port.as_ref(), &refs, Some(limit))
            .await?
            .into_iter()
            .map(|(entity, instance_id, value)| CatalogNodeView {
                type_id: type_of_entity(&entity).map_or(entity, str::to_owned),
                instance_id,
                value,
            })
            .collect();
        out.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
        let truncated = out.len() > limit;
        out.truncate(limit);
        Ok((out, truncated))
    }

    async fn count_of_type(
        &self,
        ctx: &SecurityContext,
        graph_type: &str,
        cap: usize,
    ) -> Result<(usize, bool)> {
        let Some(port) = self.ready(ctx).await? else {
            return self.legacy.count_of_type(ctx, graph_type, cap).await;
        };
        let entity = types()
            .into_iter()
            .find(|x| graph_node_type_id(x.0) == graph_type || x.0 == graph_type)
            .map_or(graph_type, |x| x.1);
        let mut body = json!({"type": entity, "limit": 1});
        if type_of_entity(entity).is_some() {
            body["where"] = json!({"catalog_tenant": {"_eq": ctx.subject_tenant_id()}});
        }
        let (_, total) = port.query(ctx, body).await?;
        Ok((total.min(cap), total > cap))
    }

    async fn write_apart(
        &self,
        ctx: &SecurityContext,
        apart: &Apart,
        nodes: &[GtsNode],
    ) -> Result<()> {
        writes(ctx)?;
        if let Kept::InGraph = apart.kept {
            // A tenant on the model registers no graph types
            // (`register_types` above): the type is registered where the
            // record is written.
            self.legacy.register_types(ctx).await?;
            return self.legacy.write_apart(ctx, apart, nodes).await;
        }
        let Some(port) = self.ready(ctx).await? else {
            return self.legacy.write_apart(ctx, apart, nodes).await;
        };
        self.write(ctx, port.as_ref(), nodes).await
    }

    async fn read_apart(
        &self,
        ctx: &SecurityContext,
        apart: &Apart,
        subject: Option<&str>,
        days: Option<Range<i64>>,
    ) -> Result<Vec<Value>> {
        let Kept::Daily { day, .. } = apart.kept else {
            return self.legacy.read_apart(ctx, apart, subject, days).await;
        };
        let Some(port) = self.ready(ctx).await? else {
            return self.legacy.read_apart(ctx, apart, subject, days).await;
        };
        let mut w = Map::new();
        w.insert(
            CATALOG_TENANT.into(),
            json!({"_eq": ctx.subject_tenant_id()}),
        );
        if let Some(s) = subject {
            w.insert(apart.subject.into(), json!({"_eq": s}));
        }
        if let Some(days) = days {
            let range = json!([{day: {"_gte": days.start}}, {day: {"_lt": days.end}}]);
            w.insert("_and".into(), range);
        }
        let filter = Value::Object(w);
        let mut out = Vec::new();
        // Kept as the model type the gear's node type becomes, while the
        // gear that keeps them runs.
        let entities: Vec<&str> = daily()
            .filter(|a| a.type_id == apart.type_id)
            .filter_map(|a| entity_of(a.type_id))
            .collect();
        for entity in entities {
            let (rows, _) = port
                .query(ctx, json!({"type": entity, "where": filter.clone()}))
                .await?;
            out.extend(rows.into_iter().map(|o| {
                let mut v = o.payload;
                if let Some(m) = v.as_object_mut() {
                    for f in [CATALOG_ID, CATALOG_TENANT, "_scope"] {
                        m.remove(f);
                    }
                }
                v
            }));
        }
        Ok(out)
    }

    async fn delete_apart(
        &self,
        ctx: &SecurityContext,
        apart: &Apart,
        instance_ids: &[String],
    ) -> Result<()> {
        writes(ctx)?;
        if let Kept::Daily { .. } = apart.kept
            && let Some(port) = self.ready(ctx).await?
        {
            if let Some(entity) = entity_of(apart.type_id) {
                let ids: Vec<String> = instance_ids.iter().map(|id| object_id(id)).collect();
                if !ids.is_empty() {
                    port.remove_objects(ctx, entity, ids).await?;
                }
            }
            return Ok(());
        }
        self.legacy.delete_apart(ctx, apart, instance_ids).await
    }
}

#[async_trait]
impl crate::model_sweep::TenantMover for ModelSink {
    fn name(&self) -> &str {
        &self.gear
    }
    /// The catalogue is per organization: only the organization's own visit.
    async fn prepare(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<()> {
        if tenant == ctx.subject_tenant_id() {
            self.ready(ctx).await?;
        }
        Ok(())
    }
}
