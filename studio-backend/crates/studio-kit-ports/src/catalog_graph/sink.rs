//! The catalogue store's contract, and the in-memory store a test and a
//! deployment without graph-storage use. The core's stores (graph-storage,
//! the domain model) are behind [`super::store`]. Moved from the core's
//! `catalog_graph::sink` (#1201).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use anyhow::anyhow;
use async_trait::async_trait;
use serde_json::Value;
use toolkit_security::SecurityContext;

use super::gts::{self, GtsEdge, GtsNode};

/// Where catalog nodes and edges are written and read. Two implementations: the
/// real graph-storage gear, and an in-memory fallback.
#[async_trait]
pub trait CatalogSink: Send + Sync {
    async fn register_types(&self, ctx: &SecurityContext) -> anyhow::Result<()>;
    /// Whether what one tenant writes is invisible to another, as in
    /// graph-storage. Only then can the catalogue read the platform's tier
    /// (ADR-0042) beside an organization's: a store that holds every tenant's
    /// nodes in one place would answer both reads with the same nodes.
    fn tenant_scoped(&self) -> bool {
        false
    }
    async fn upsert(
        &self,
        ctx: &SecurityContext,
        nodes: &[GtsNode],
        edges: &[GtsEdge],
    ) -> anyhow::Result<()>;
    async fn list(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
    ) -> anyhow::Result<Vec<GtsNode>>;
    /// Remove one node by instance id. Reverting an override is deleting the
    /// node that carries it, so a catalogue that can only upsert is a
    /// catalogue whose overrides are one-way.
    ///
    /// A removed node must be writable again under the same key: catalogue
    /// keys are deterministic, and a component that returns to its source
    /// comes back under the id it had.
    async fn delete(&self, ctx: &SecurityContext, instance_id: &str) -> anyhow::Result<()>;
    /// Every node type the graph holds for this tenant — not only the ones
    /// this gear registered. Which of them are components is a judgement an
    /// organization makes, and it cannot make it over a list it cannot see.
    async fn node_types(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<GraphNodeType>>;
    /// Nodes of arbitrary types, named by their graph-storage ids.
    ///
    /// The typed [`Self::list`] can only return the types this build knows,
    /// because a [`GtsNode`] carries a `&'static str`. Once an organization
    /// decides what a component is, that is no longer enough: the Components
    /// page has to list nodes of a type this build has never compiled in.
    ///
    /// Stops at `limit` and says so. A tenant can mark any type, including one
    /// with a hundred thousand instances, and a page that tried to render all
    /// of them would be a denial of service the organization aimed at itself.
    async fn list_of_types(
        &self,
        ctx: &SecurityContext,
        graph_types: &[String],
        limit: usize,
    ) -> anyhow::Result<(Vec<CatalogNodeView>, bool)>;
    /// How many nodes of one type the graph holds, counted up to `cap`.
    ///
    /// Counted, not asked for: graph-storage's contract has no count, and its
    /// `node` table is its own business, not ours to query. So this pages a
    /// projection and stops at `cap`, returning `(count, hit_the_cap)` — an
    /// exact number for the types a person is deciding about, and an honest
    /// floor for the ones with more nodes than a page could ever show.
    async fn count_of_type(
        &self,
        ctx: &SecurityContext,
        graph_type: &str,
        cap: usize,
    ) -> anyhow::Result<(usize, bool)>;
    /// Write component snapshots (see `super::history`). Apart from
    /// [`Self::upsert`] because a snapshot is not a catalogue node: nothing
    /// that lists the catalogue may see one, and nothing in one is embedded.
    async fn write_snapshots(
        &self,
        _ctx: &SecurityContext,
        _nodes: &[GtsNode],
    ) -> anyhow::Result<()> {
        Ok(())
    }
    /// Snapshot payloads with `from_day <= day < to_day`, of one component
    /// or of every one. Unordered.
    async fn snapshots(
        &self,
        _ctx: &SecurityContext,
        _component: Option<&str>,
        _from_day: i64,
        _to_day: i64,
    ) -> anyhow::Result<Vec<Value>> {
        Ok(Vec::new())
    }
    /// Write screen previews (see `components_catalog::previews`). Apart from
    /// [`Self::upsert`] for the reason snapshots are: a picture is not a
    /// catalogue node, and nothing in one is embedded.
    async fn write_previews(
        &self,
        _ctx: &SecurityContext,
        _nodes: &[GtsNode],
    ) -> anyhow::Result<()> {
        Ok(())
    }
    /// One component's screen preview payloads, every build's. Unordered.
    async fn previews(
        &self,
        _ctx: &SecurityContext,
        _component: &str,
    ) -> anyhow::Result<Vec<Value>> {
        Ok(Vec::new())
    }
    /// Remove screen previews by instance id.
    async fn delete_previews(
        &self,
        _ctx: &SecurityContext,
        _instance_ids: &[String],
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

/// A node of any type, typed only by its id — what a catalogue that no longer
/// decides which types are components has to be able to return.
#[derive(Clone, Debug)]
pub struct CatalogNodeView {
    /// The leaf GTS id of the node's type.
    pub type_id: String,
    pub instance_id: String,
    pub value: Value,
}

/// One node type as graph-storage holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphNodeType {
    /// The id graph-storage stores it under, ancestry and all.
    pub type_id: String,
    /// The leaf of that id — how every other surface names the type, and the
    /// key the studio's per-type records use.
    pub leaf_id: String,
    /// The families and bases, which exist to be derived from and cannot hold
    /// an instance. Never a component; listed so the page can say why.
    pub is_abstract: bool,
}

/// In-memory store, keyed by instance id so a re-sync upserts. Resets on
/// restart; the catalog is cheap to re-sync.
///
/// One map for every tenant by default -- the fallback a deployment without
/// graph-storage runs on. [`MemorySink::tenant_scoped`] keeps each tenant's
/// nodes apart, as graph-storage does, for what has to tell them apart (the
/// platform's tier beside an organization's, ADR-0042).
#[derive(Default)]
pub struct MemorySink {
    nodes: Mutex<HashMap<String, GtsNode>>,
    snapshots: Mutex<HashMap<String, Value>>,
    previews: Mutex<HashMap<String, Value>>,
    scoped: bool,
}

impl MemorySink {
    /// A store that keeps each tenant's nodes apart.
    pub fn tenant_scoped() -> Self {
        Self {
            scoped: true,
            ..Self::default()
        }
    }

    /// The map key of `instance_id` written in `ctx`'s tenant.
    fn key(&self, ctx: &SecurityContext, instance_id: &str) -> String {
        if self.scoped {
            format!("{}/{instance_id}", ctx.subject_tenant_id())
        } else {
            instance_id.to_owned()
        }
    }

    /// Whether a stored key is `ctx`'s tenant's.
    fn mine(&self, ctx: &SecurityContext, key: &str) -> bool {
        !self.scoped || key.starts_with(&format!("{}/", ctx.subject_tenant_id()))
    }
}

#[async_trait]
impl CatalogSink for MemorySink {
    async fn register_types(&self, _ctx: &SecurityContext) -> anyhow::Result<()> {
        Ok(())
    }

    fn tenant_scoped(&self) -> bool {
        self.scoped
    }

    async fn upsert(
        &self,
        ctx: &SecurityContext,
        nodes: &[GtsNode],
        _edges: &[GtsEdge],
    ) -> anyhow::Result<()> {
        let mut map = self
            .nodes
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        for n in nodes {
            map.insert(self.key(ctx, &n.instance_id), n.clone());
        }
        Ok(())
    }

    async fn list(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
    ) -> anyhow::Result<Vec<GtsNode>> {
        let map = self
            .nodes
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        Ok(map
            .iter()
            .filter(|(k, _)| self.mine(ctx, k))
            .map(|(_, n)| n)
            .filter(|n| type_filter.is_none_or(|t| n.type_id.contains(t)))
            .cloned()
            .collect())
    }

    async fn delete(&self, ctx: &SecurityContext, instance_id: &str) -> anyhow::Result<()> {
        let mut map = self
            .nodes
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        map.remove(&self.key(ctx, instance_id));
        Ok(())
    }

    /// The types this store has actually seen. It has no ontology of its own,
    /// so "registered" and "has a node" are the same question here — which is
    /// the honest answer for a fallback store, not a smaller one.
    async fn node_types(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<GraphNodeType>> {
        let map = self
            .nodes
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        let mut seen: BTreeMap<String, GraphNodeType> = BTreeMap::new();
        for node in map
            .iter()
            .filter(|(k, _)| self.mine(ctx, k))
            .map(|(_, n)| n)
        {
            let type_id = gts::graph_type_id(node.type_id);
            seen.entry(type_id.clone()).or_insert(GraphNodeType {
                leaf_id: gts::leaf_type_id(&type_id),
                type_id,
                is_abstract: false,
            });
        }
        Ok(seen.into_values().collect())
    }

    async fn list_of_types(
        &self,
        ctx: &SecurityContext,
        graph_types: &[String],
        limit: usize,
    ) -> anyhow::Result<(Vec<CatalogNodeView>, bool)> {
        let map = self
            .nodes
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        let wanted: std::collections::HashSet<&str> =
            graph_types.iter().map(String::as_str).collect();
        let mut out: Vec<CatalogNodeView> = map
            .iter()
            .filter(|(k, _)| self.mine(ctx, k))
            .map(|(_, n)| n)
            .filter(|n| wanted.contains(gts::graph_type_id(n.type_id).as_str()))
            .map(|n| CatalogNodeView {
                type_id: n.type_id.to_string(),
                instance_id: n.instance_id.clone(),
                value: n.value.clone(),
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
    ) -> anyhow::Result<(usize, bool)> {
        let map = self
            .nodes
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        let total = map
            .iter()
            .filter(|(k, _)| self.mine(ctx, k))
            .map(|(_, n)| n)
            .filter(|n| gts::graph_type_id(n.type_id) == graph_type)
            .count();
        Ok((total.min(cap), total > cap))
    }

    async fn write_snapshots(
        &self,
        _ctx: &SecurityContext,
        nodes: &[GtsNode],
    ) -> anyhow::Result<()> {
        let mut map = self
            .snapshots
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        for n in nodes {
            map.insert(n.instance_id.clone(), n.value.clone());
        }
        Ok(())
    }

    async fn snapshots(
        &self,
        _ctx: &SecurityContext,
        component: Option<&str>,
        from_day: i64,
        to_day: i64,
    ) -> anyhow::Result<Vec<Value>> {
        let map = self
            .snapshots
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        Ok(map
            .values()
            .filter(|v| {
                let day = v.get("day").and_then(Value::as_i64).unwrap_or(-1);
                (from_day..to_day).contains(&day)
                    && component
                        .is_none_or(|c| v.get("component").and_then(Value::as_str) == Some(c))
            })
            .cloned()
            .collect())
    }

    async fn write_previews(&self, ctx: &SecurityContext, nodes: &[GtsNode]) -> anyhow::Result<()> {
        let mut map = self
            .previews
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        for n in nodes {
            map.insert(self.key(ctx, &n.instance_id), n.value.clone());
        }
        Ok(())
    }

    async fn previews(&self, ctx: &SecurityContext, component: &str) -> anyhow::Result<Vec<Value>> {
        let map = self
            .previews
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        Ok(map
            .iter()
            .filter(|(k, v)| {
                self.mine(ctx, k) && v.get("component").and_then(Value::as_str) == Some(component)
            })
            .map(|(_, v)| v.clone())
            .collect())
    }

    async fn delete_previews(
        &self,
        ctx: &SecurityContext,
        instance_ids: &[String],
    ) -> anyhow::Result<()> {
        let mut map = self
            .previews
            .lock()
            .map_err(|_| anyhow!("catalog store lock poisoned"))?;
        for id in instance_ids {
            map.remove(&self.key(ctx, id));
        }
        Ok(())
    }
}
