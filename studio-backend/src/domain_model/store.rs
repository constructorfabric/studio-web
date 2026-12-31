//! The store the domain model's objects live in.
//!
//! The real store is the graph-storage gear ([`GraphStorageBackend`], behind the
//! `graph` feature); [`InMemoryDomainStore`] is the fallback when that gear is
//! not linked or its client is unavailable, so the create/read loop still runs.
//!
//! Every domain type is registered as a graph type derived from a graph-storage
//! family (see [`super::gts`]); an object is a node keyed on a deterministic
//! instance id, so creating "the same" object twice upserts. The registered
//! type is open, so an object may carry fields the ontology has not (yet)
//! declared — which is what makes extending a type a pure ontology edit.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use toolkit_security::SecurityContext;

use super::mirror::DomainMirror;
use super::ontology::{EdgeType, NodeType, Ontology};

/// An object read back out of the store.
#[derive(Debug, Clone)]
pub struct ObjectNode {
    /// Our GTS node type id (`gts.cf.studio.domain.team.v1~`).
    pub type_id: String,
    /// Deterministic instance id.
    pub instance_id: String,
    /// The object payload.
    pub value: Value,
}

/// A node to upsert in a batch, addressed by an explicit key. `type_id` is our
/// type id; the store applies the graph-type derivation. Used by the model-graph
/// sync (object-type nodes) where keys are computed by the caller.
#[derive(Debug, Clone)]
pub struct NodeUpsert {
    /// Compare-and-set on the node's stored version. `Some(0)` means **the
    /// node must not exist**: a live node's version is 1 or more, so the store
    /// refuses the write when one is already there. That is the only mutual
    /// exclusion available here — graph-storage takes an expected version on
    /// write but reports none on read, so a read-then-write CAS cannot be
    /// formed. A refusal surfaces as [`VERSION_TAKEN`].
    pub expected_version: Option<i64>,
    pub type_id: String,
    pub node_key: String,
    pub name: Option<String>,
    pub payload: Value,
}

/// An edge to upsert in a batch, endpoints addressed by node key. The optional
/// `discriminator` distinguishes parallel edges of the same type between the
/// same endpoints (e.g. two named relations both `declares` A -> B), so they
/// are stored as distinct edges rather than collapsing to one.
#[derive(Debug, Clone)]
pub struct EdgeUpsert {
    pub type_id: String,
    pub from: String,
    pub to: String,
    pub discriminator: Option<String>,
    pub payload: Option<Value>,
}

/// An edge read back from the graph: our type id and endpoint node keys.
#[derive(Debug, Clone)]
pub struct EdgeView {
    pub type_id: String,
    pub from: String,
    pub to: String,
    /// Which declared relation the edge is (`delivers`), from its
    /// discriminator. `None` when it was written without one, and then it
    /// answers for every relation of its verb.
    pub relation: Option<String>,
    /// The graph's key for the edge, when it came from the graph.
    pub key: Option<String>,
}

/// One step of a query along a relation: what [`DomainStore::neighbours`]
/// follows.
#[derive(Debug, Clone, Copy)]
pub struct Hop<'a> {
    /// Our edge type id (`gts.cf.studio.domainrel.owns.v1~`).
    pub edge_type_id: &'a str,
    /// The declared relation's name. An edge naming another relation of the
    /// same verb is not followed; one naming none is.
    pub relation: Option<&'a str>,
    /// The types the far end may be.
    pub node_type_ids: &'a [String],
    /// Follow the edge from its target back to its source.
    pub reverse: bool,
}

impl Hop<'_> {
    /// Does `e` belong to this hop, leaving one of `seeds` in its direction?
    /// Answers the neighbour it reaches.
    pub fn reaches<'e>(&self, e: &'e EdgeView, seeds: &HashSet<&str>) -> Option<&'e str> {
        if e.type_id != self.edge_type_id {
            return None;
        }
        if let (Some(want), Some(is)) = (self.relation, e.relation.as_deref())
            && want != is
        {
            return None;
        }
        let (near, far) = if self.reverse {
            (&e.to, &e.from)
        } else {
            (&e.from, &e.to)
        };
        seeds.contains(near.as_str()).then_some(far.as_str())
    }
}

/// The payload field a deleted object carries. Graph-storage never lets a
/// deleted node's key be written again (its tombstone is permanent until a
/// purge that is not built), and an object's key is derived from its type and
/// key, so deleting the node would forbid ever creating that object again.
/// Deleting marks it instead, and every read leaves it out.
pub const DELETED_FIELD: &str = "_deleted";

/// False for an object marked deleted.
pub fn is_live(value: &Value) -> bool {
    !value
        .get(DELETED_FIELD)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// The objects one hop out of a set of seeds along one edge type, with the
/// edges that reach them — what [`DomainStore::neighbours`] answers.
#[derive(Debug, Clone, Default)]
pub struct Neighbourhood {
    /// The hop's edges, deduplicated, each turned to run from the seed to the
    /// neighbour (so a reverse hop's edges read target → source).
    pub edges: Vec<EdgeView>,
    /// The objects those edges reach, of the asked node types only.
    pub nodes: Vec<ObjectNode>,
    /// The graph stopped early (a traversal budget), so some neighbours are
    /// missing.
    pub truncated: bool,
}

/// What [`DomainStore::read_edges_whole`] answers.
#[derive(Debug, Clone, Default)]
pub struct EdgeRead {
    /// The edges read, deduplicated.
    pub edges: Vec<EdgeView>,
    /// Seeds whose own walk the graph's budget still cut: some of their
    /// edges are missing from `edges`.
    pub cut: Vec<String>,
}

/// The marker an upsert refused by its compare-and-set carries, so a caller
/// can tell "another writer got there first" from a real failure without
/// matching on the storage gear's own wording.
pub const VERSION_TAKEN: &str = "domain-model: node version already taken";

/// True for the refusal above.
pub fn is_version_taken(e: &anyhow::Error) -> bool {
    e.to_string().contains(VERSION_TAKEN)
}

/// The marker a write the graph refused at admission carries: one ingest is
/// atomic, so a refusal (a payload that does not validate, a missing
/// endpoint, a denied caller) stored nothing. Any other failure — a deadline,
/// an outage — may have come after the graph committed, and the read model
/// can then no longer tell what the graph holds.
pub const WRITE_REFUSED: &str = "domain-model: the graph refused the write, nothing was stored";

/// True for the refusal above, or for a compare-and-set refusal: either way
/// nothing reached the graph.
pub fn wrote_nothing(e: &anyhow::Error) -> bool {
    let text = e.to_string();
    text.contains(WRITE_REFUSED) || text.contains(VERSION_TAKEN)
}

/// The marker a write the graph gave up on for its deadline carries. The
/// batch may still have landed (see [`WRITE_REFUSED`]); a caller with a large
/// batch can try again in smaller ones, each of which fits the deadline.
pub const WRITE_DEADLINE: &str = "domain-model: the graph write ran out of time";

/// True for the deadline above.
pub fn is_write_deadline(e: &anyhow::Error) -> bool {
    e.to_string().contains(WRITE_DEADLINE)
}

/// What [`DomainStore::delete_relation`] answers when it cannot tell whether
/// the relation is there: the walk that looks for the edge was cut by the
/// graph's budget before it reached it. Nothing was removed.
pub const RELATION_UNSEEN: &str = "domain-model: the relation was not found within the graph's traversal budget, so nothing was removed";

/// True for the answer above.
pub fn is_relation_unseen(e: &anyhow::Error) -> bool {
    e.to_string().contains(RELATION_UNSEEN)
}

/// What [`DomainStore::delete_relation`] removed, so the read model can drop
/// exactly the rows the graph dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationRemoval {
    /// The graph has no such edge: the walk saw all of `from`'s edges of
    /// that relation and none reached `to`.
    Absent,
    /// The edge naming the relation (or, with no relation asked, every edge
    /// of the verb between the two). An older edge naming none may remain.
    Named,
    /// No edge named the relation; an older one naming none stood for it,
    /// and that one went.
    Unnamed,
}

impl RelationRemoval {
    /// Was there an edge to remove?
    pub fn removed(self) -> bool {
        self != Self::Absent
    }
}

/// True when an object belongs to `scope`. `None` matches everything; the
/// scope is tagged on the payload as `_scope` when the object is created.
fn in_scope(value: &serde_json::Value, scope: Option<&str>) -> bool {
    match scope {
        None => true,
        Some(s) => value.get("_scope").and_then(serde_json::Value::as_str) == Some(s),
    }
}

/// The domain-object store contract: register the types, create objects and
/// relations against them, and read the objects back.
#[async_trait]
pub trait DomainStore: Send + Sync {
    /// Register only the meta layer (the model + object_type nodes and the
    /// inherits/declares edges). Split out of [`Self::register_types`] because
    /// the model is *read back* from those types before there is an ontology to
    /// register the domain types from — the bootstrap has to start somewhere.
    async fn register_meta_types(&self, ctx: &SecurityContext) -> anyhow::Result<()>;

    /// Register the domain node and edge types. Idempotent — a byte-identical
    /// re-registration converges — so it is safe to call before every write.
    ///
    /// Returns the type ids whose *stored* schema differs from the one this
    /// model would register. Graph-storage treats a registered type's schema as
    /// immutable, so those keep what they were first registered with; the
    /// difference is reported rather than being either silently swallowed or
    /// fatal. See [`crate::domain_model::service::DomainModelService`] on why a
    /// model edit can produce one.
    async fn register_types(
        &self,
        ctx: &SecurityContext,
        node_types: &[NodeType],
        edge_types: &[EdgeType],
    ) -> anyhow::Result<Vec<String>>;

    /// Create (or upsert) one relation between two existing objects.
    ///
    /// `discriminator` names *which* declared relation this is, so two
    /// relations of the same verb between the same pair stay distinct edges
    /// rather than collapsing into one.
    async fn create_relation(
        &self,
        ctx: &SecurityContext,
        edge_type_id: &str,
        from: &str,
        to: &str,
        discriminator: Option<&str>,
        payload: Option<Value>,
    ) -> anyhow::Result<()>;

    /// One object by its instance id, whatever its type. `None` when the graph
    /// has no such node. Used to type-check a relation's endpoints against the
    /// model before writing it.
    async fn get_object(
        &self,
        ctx: &SecurityContext,
        instance_id: &str,
    ) -> anyhow::Result<Option<ObjectNode>>;

    /// The objects of the given (our) type ids, optionally narrowed to one
    /// workspace/project `scope`. `limit` caps how many are returned; `None`
    /// drains every page, which is only safe where the caller knows the set is
    /// small (the model graph is one node per entity).
    ///
    /// The scope filter belongs here rather than at the caller: it has to be
    /// applied while paging, or a bounded read would filter one page instead of
    /// the set and answer nothing for a scope that starts further in.
    async fn list_objects(
        &self,
        ctx: &SecurityContext,
        type_ids: &[String],
        scope: Option<&str>,
        limit: Option<usize>,
    ) -> anyhow::Result<Vec<ObjectNode>>;

    /// Upsert a batch of nodes (any registered type), returning the count. Used
    /// by the model-graph sync to materialize object-type nodes.
    async fn upsert_nodes(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<u64>;

    /// [`Self::upsert_nodes`] for a rewrite that changes no prose: the stored
    /// vectors are kept rather than recomputed.
    ///
    /// Renaming a payload key across ten thousand objects would otherwise
    /// re-embed every one of them, for a change that touches none of the paths
    /// that are embedded. The lexical index is rebuilt either way — that one is
    /// composed from the payload on every write.
    async fn upsert_nodes_keeping_vectors(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<u64>;

    /// Upsert a batch of edges (any registered type), returning the count.
    async fn upsert_edges(
        &self,
        ctx: &SecurityContext,
        edges: &[EdgeUpsert],
    ) -> anyhow::Result<u64>;

    /// Read the edges incident to the given node keys back out of the graph, as
    /// endpoint-keyed [`EdgeView`]s. Used to read the model and object graphs
    /// back. Deduplicated: an edge between two seeds is returned once.
    async fn read_edges(
        &self,
        ctx: &SecurityContext,
        seeds: &[String],
    ) -> anyhow::Result<Vec<EdgeView>>;

    /// [`Self::read_edges`] for a reader that must have every edge (the read
    /// model's fill): a walk the graph's budget cuts is walked again over
    /// fewer seeds, and the seeds whose edges still could not be read whole
    /// are named. The default reads them whole.
    async fn read_edges_whole(
        &self,
        ctx: &SecurityContext,
        seeds: &[String],
    ) -> anyhow::Result<EdgeRead> {
        Ok(EdgeRead {
            edges: self.read_edges(ctx, seeds).await?,
            cut: Vec::new(),
        })
    }

    /// The objects of the hop's node types reached from `seeds` by one edge
    /// of the hop, with those edges. One call per relation and nesting level
    /// of a query, for every row at once, rather than one read per row.
    ///
    /// The hop's `relation`, when given, keeps only the edges of that
    /// declared relation: two relations of one verb share an edge type, and
    /// the discriminator is what tells them apart.
    ///
    /// The default reads the edges and then each endpoint. The graph backend
    /// answers it with one typed traversal, which returns the payloads too.
    async fn neighbours(
        &self,
        ctx: &SecurityContext,
        seeds: &[String],
        hop: Hop<'_>,
    ) -> anyhow::Result<Neighbourhood> {
        let from: HashSet<&str> = seeds.iter().map(String::as_str).collect();
        let mut edges: Vec<EdgeView> = Vec::new();
        let mut seen_edges: HashSet<(String, String)> = HashSet::new();
        for e in self.read_edges(ctx, seeds).await? {
            let Some(far) = hop.reaches(&e, &from) else {
                continue;
            };
            let near = if hop.reverse { &e.to } else { &e.from };
            if seen_edges.insert((near.clone(), far.to_string())) {
                edges.push(EdgeView {
                    type_id: e.type_id.clone(),
                    from: near.clone(),
                    to: far.to_string(),
                    relation: e.relation.clone(),
                    key: e.key.clone(),
                });
            }
        }
        let mut nodes: Vec<ObjectNode> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for e in &edges {
            if !seen.insert(e.to.as_str()) {
                continue;
            }
            if let Some(n) = self.get_object(ctx, &e.to).await?
                && hop.node_type_ids.contains(&n.type_id)
            {
                nodes.push(n);
            }
        }
        Ok(Neighbourhood {
            edges,
            nodes,
            truncated: false,
        })
    }

    /// Remove the relation `from` → `to` of `edge_type_id`. With `relation`,
    /// the edge naming that declared relation, or when there is none, an
    /// older edge naming no relation (which stands for every relation of its
    /// verb). Without, every edge of the verb between the two. Answers what
    /// went; [`RELATION_UNSEEN`] when the graph could not say.
    async fn delete_relation(
        &self,
        _ctx: &SecurityContext,
        _edge_type_id: &str,
        _from: &str,
        _to: &str,
        _relation: Option<&str>,
    ) -> anyhow::Result<RelationRemoval> {
        anyhow::bail!("this domain store cannot remove relations")
    }

    /// Objects of `type_ids` the text finds, best first. The graph runs its
    /// hybrid search; a store without one finds nothing.
    async fn search(
        &self,
        _ctx: &SecurityContext,
        _text: &str,
        _type_ids: &[String],
        _limit: u32,
    ) -> anyhow::Result<Vec<ObjectNode>> {
        Ok(Vec::new())
    }

    /// The Postgres mirror that answers queries for the caller's tenant, when
    /// one is there and complete (ADR-0066). `None` means "read the graph";
    /// a store with a mirror starts filling it then, from the objects of
    /// `ontology` (the tenant's model), so a later read finds it.
    async fn read_model(
        &self,
        _ctx: &SecurityContext,
        _ontology: &Ontology,
    ) -> Option<Arc<DomainMirror>> {
        None
    }
}

// ── In-memory fallback ────────────────────────────────────────────────────

use std::collections::HashMap;
use std::sync::Mutex;

/// In-memory store: keyed by instance id, so a re-create upserts. Not
/// persistent — resets on restart. The fallback for a build without the
/// graph-storage gear.
#[derive(Default)]
pub struct InMemoryDomainStore {
    nodes: Mutex<HashMap<String, ObjectNode>>,
    /// Keyed by `type|from|to|relation` so a re-create upserts rather than
    /// duplicates.
    edges: Mutex<HashMap<String, EdgeView>>,
}

impl InMemoryDomainStore {
    /// A copy of everything stored, for a test that sets one organization up
    /// once and tries several things on copies of it.
    #[cfg(test)]
    pub(crate) fn fork(&self) -> Self {
        Self {
            nodes: Mutex::new(self.nodes.lock().expect("domain store lock").clone()),
            edges: Mutex::new(self.edges.lock().expect("domain store lock").clone()),
        }
    }

    fn edge_entry(
        type_id: &str,
        from: &str,
        to: &str,
        relation: Option<&str>,
    ) -> (String, EdgeView) {
        (
            format!(
                "{}|{}",
                super::gts::edge_key(type_id, from, to),
                relation.unwrap_or("")
            ),
            EdgeView {
                type_id: type_id.to_string(),
                from: from.to_string(),
                to: to.to_string(),
                relation: relation.map(str::to_string),
                key: None,
            },
        )
    }
}

#[async_trait]
impl DomainStore for InMemoryDomainStore {
    async fn register_meta_types(&self, _ctx: &SecurityContext) -> anyhow::Result<()> {
        Ok(())
    }

    async fn register_types(
        &self,
        _ctx: &SecurityContext,
        node_types: &[NodeType],
        edge_types: &[EdgeType],
    ) -> anyhow::Result<Vec<String>> {
        tracing::info!(
            nodes = node_types.len(),
            edges = edge_types.len(),
            "studio-domain-model: in-memory type registration (no-op)"
        );
        Ok(Vec::new())
    }

    async fn create_relation(
        &self,
        _ctx: &SecurityContext,
        edge_type_id: &str,
        from: &str,
        to: &str,
        discriminator: Option<&str>,
        _payload: Option<Value>,
    ) -> anyhow::Result<()> {
        let (key, edge) = Self::edge_entry(edge_type_id, from, to, discriminator);
        self.edges
            .lock()
            .map_err(|_| anyhow::anyhow!("domain store lock poisoned"))?
            .insert(key, edge);
        Ok(())
    }

    async fn delete_relation(
        &self,
        _ctx: &SecurityContext,
        edge_type_id: &str,
        from: &str,
        to: &str,
        relation: Option<&str>,
    ) -> anyhow::Result<RelationRemoval> {
        let mut map = self
            .edges
            .lock()
            .map_err(|_| anyhow::anyhow!("domain store lock poisoned"))?;
        let pair = |e: &EdgeView| e.type_id == edge_type_id && e.from == from && e.to == to;
        let before = map.len();
        // The named edge (or with no name asked, every edge of the pair).
        map.retain(|_, e| !(pair(e) && (relation.is_none() || e.relation.as_deref() == relation)));
        if map.len() != before {
            return Ok(RelationRemoval::Named);
        }
        // Then an older edge naming none, which stands for the relation.
        map.retain(|_, e| !(pair(e) && e.relation.is_none()));
        Ok(if map.len() == before {
            RelationRemoval::Absent
        } else {
            RelationRemoval::Unnamed
        })
    }

    async fn get_object(
        &self,
        _ctx: &SecurityContext,
        instance_id: &str,
    ) -> anyhow::Result<Option<ObjectNode>> {
        Ok(self
            .nodes
            .lock()
            .map_err(|_| anyhow::anyhow!("domain store lock poisoned"))?
            .get(instance_id)
            .filter(|n| is_live(&n.value))
            .cloned())
    }

    async fn list_objects(
        &self,
        _ctx: &SecurityContext,
        type_ids: &[String],
        scope: Option<&str>,
        limit: Option<usize>,
    ) -> anyhow::Result<Vec<ObjectNode>> {
        let map = self
            .nodes
            .lock()
            .map_err(|_| anyhow::anyhow!("domain store lock poisoned"))?;
        let rows = map
            .values()
            .filter(|n| type_ids.iter().any(|t| t == &n.type_id))
            .filter(|n| in_scope(&n.value, scope) && is_live(&n.value))
            .cloned();
        Ok(match limit {
            Some(n) => rows.take(n).collect(),
            None => rows.collect(),
        })
    }

    async fn upsert_nodes_keeping_vectors(
        &self,
        ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<u64> {
        self.upsert_nodes(ctx, nodes).await
    }

    async fn upsert_nodes(
        &self,
        _ctx: &SecurityContext,
        nodes: &[NodeUpsert],
    ) -> anyhow::Result<u64> {
        let mut map = self
            .nodes
            .lock()
            .map_err(|_| anyhow::anyhow!("domain store lock poisoned"))?;
        for n in nodes {
            if n.expected_version == Some(0) && map.contains_key(&n.node_key) {
                return Err(anyhow::anyhow!("{VERSION_TAKEN}: {}", n.node_key));
            }
            map.insert(
                n.node_key.clone(),
                ObjectNode {
                    type_id: n.type_id.clone(),
                    instance_id: n.node_key.clone(),
                    value: n.payload.clone(),
                },
            );
        }
        Ok(nodes.len() as u64)
    }

    async fn upsert_edges(
        &self,
        _ctx: &SecurityContext,
        edges: &[EdgeUpsert],
    ) -> anyhow::Result<u64> {
        let mut map = self
            .edges
            .lock()
            .map_err(|_| anyhow::anyhow!("domain store lock poisoned"))?;
        for e in edges {
            let (key, edge) =
                Self::edge_entry(&e.type_id, &e.from, &e.to, e.discriminator.as_deref());
            map.insert(key, edge);
        }
        Ok(edges.len() as u64)
    }

    /// Incident either way, as the graph's depth-1 traversal is.
    async fn read_edges(
        &self,
        _ctx: &SecurityContext,
        seeds: &[String],
    ) -> anyhow::Result<Vec<EdgeView>> {
        let seeds: HashSet<&str> = seeds.iter().map(String::as_str).collect();
        let map = self
            .edges
            .lock()
            .map_err(|_| anyhow::anyhow!("domain store lock poisoned"))?;
        Ok(map
            .values()
            .filter(|e| seeds.contains(e.from.as_str()) || seeds.contains(e.to.as_str()))
            .cloned()
            .collect())
    }
}

// ── Real graph-storage backend ────────────────────────────────────────────

#[cfg(feature = "graph")]
mod graph_backend {
    use std::sync::Arc;

    use async_trait::async_trait;
    use serde_json::Value;
    use toolkit_security::SecurityContext;

    use graph_storage_sdk::GraphStorageClientV1;
    use graph_storage_sdk::models::{
        Direction, EdgeSpec, IngestOptions, IngestRequest, NodeSpec, OnExisting, TraverseRequest,
        TypeRegistration, TypeRegistrationOptions,
    };
    use toolkit_canonical_errors::CanonicalError;
    use toolkit_odata::ODataQuery;

    use super::super::gts;
    use super::super::ontology::{EdgeType, NodeType};
    use super::{DomainStore, EdgeUpsert, EdgeView, Neighbourhood, NodeUpsert, ObjectNode};

    /// Nodes/edges per ingest batch, well under the gear's ceiling.
    const LIST_PAGE: u32 = 200;
    /// Seeds per traversal when reading edges back. One request carries the
    /// whole chunk, so this trades request size against round trips rather than
    /// against work done per node.
    const TRAVERSE_SEEDS: usize = 250;

    /// A traversed edge as the store hands it on.
    fn edge_view(e: graph_storage_sdk::models::EdgeRef) -> EdgeView {
        EdgeView {
            type_id: gts::our_type_from_graph(&e.edge_type_id),
            from: e.src,
            to: e.dst,
            relation: e.discriminator.filter(|d| !d.is_empty()),
            key: Some(e.edge_key),
        }
    }

    /// True when the graph failed a walk rather than refused it: `unknown` /
    /// `internal` (its catch-all for a failed statement), a deadline, or an
    /// exhausted resource. Each can come from the walk's size alone.
    ///
    /// graph-storage 0.4 resolves a hop's endpoints with one `IN` list of
    /// every node the hop's edges touch, up to twice
    /// `traversal_max_edges_scanned` (100 000) ids, and Postgres takes at
    /// most 65 535 bound parameters per statement. 250 seeds around a few
    /// artifact hubs pass that, the statement is refused, and the gear
    /// answers `unknown: internal error` with the cause only in its own log.
    /// That kept a stand's read model unfilled for good: every refill failed
    /// on the same chunk. Fewer seeds touch fewer endpoints, so the chunk is
    /// walked again in halves, as a cut one is.
    fn failed_on_size(e: &CanonicalError) -> bool {
        matches!(
            e,
            CanonicalError::Unknown { .. }
                | CanonicalError::Internal { .. }
                | CanonicalError::DeadlineExceeded { .. }
                | CanonicalError::ResourceExhausted { .. }
        )
    }

    /// Every edge of `seeds`, walking them [`TRAVERSE_SEEDS`] at a time.
    ///
    /// A chunk whose walk the budget cuts, or the graph fails on its size
    /// ([`failed_on_size`]), is split in two and each half walked again,
    /// down to single seeds; a seed whose own walk is still cut or failed has
    /// its edges `list`ed page by page instead (an artifact hub). A seed
    /// whose listing fails too is reported in `cut` when its walk was cut,
    /// and fails the read when its walk failed: then nothing says how many
    /// edges it has. Halving costs about two walks per level, against one
    /// walk per seed for re-walking a chunk seed by seed.
    pub(super) async fn read_whole<W, WF, L, LF>(
        seeds: &[String],
        mut walk: W,
        mut list: L,
    ) -> anyhow::Result<super::EdgeRead>
    where
        W: FnMut(Vec<String>) -> WF,
        WF: std::future::Future<Output = Result<(Vec<EdgeView>, bool), CanonicalError>>,
        L: FnMut(String) -> LF,
        LF: std::future::Future<Output = anyhow::Result<Vec<EdgeView>>>,
    {
        let mut read = super::EdgeRead::default();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut keep = |read: &mut super::EdgeRead, edges: Vec<EdgeView>| {
            for e in edges {
                let fresh = match &e.key {
                    Some(k) => seen.insert(k.clone()),
                    None => true,
                };
                if fresh {
                    read.edges.push(e);
                }
            }
        };
        let mut pending: Vec<Vec<String>> = seeds
            .chunks(TRAVERSE_SEEDS)
            .rev()
            .map(<[String]>::to_vec)
            .collect();
        let (mut walks, mut failed) = (0usize, 0usize);
        while let Some(chunk) = pending.pop() {
            walks += 1;
            let (edges, cut, failure) = match walk(chunk.clone()).await {
                Ok((edges, cut)) => (edges, cut, None),
                Err(e) if failed_on_size(&e) => {
                    failed += 1;
                    if failed == 1 {
                        tracing::warn!(
                            seeds = chunk.len(),
                            error = %e,
                            "studio-domain-model: the graph failed a walk of the read model's fill; walking it again over fewer seeds"
                        );
                    }
                    (Vec::new(), true, Some(e))
                }
                Err(e) => {
                    return Err(anyhow::anyhow!(
                        "graph-storage traversal of {} seeds: {e}",
                        chunk.len()
                    ));
                }
            };
            if cut && chunk.len() > 1 {
                // Walked again in halves; this walk's edges come back with
                // them.
                let (a, b) = chunk.split_at(chunk.len() / 2);
                pending.push(b.to_vec());
                pending.push(a.to_vec());
                continue;
            }
            if cut {
                // One node with more edges than one walk carries, or than
                // one walk can resolve: its edges are listed instead. On the
                // stand two such nodes kept an organization's read model
                // unfilled for good.
                let seed = chunk.into_iter().next().unwrap_or_default();
                match list(seed.clone()).await {
                    Ok(listed) => keep(&mut read, listed),
                    Err(listing) => match failure {
                        Some(walked) => {
                            return Err(anyhow::anyhow!(
                                "graph-storage traversal of {seed}: {walked}; its edge listing failed too: {listing:#} (graph-storage logs the walk's cause as `unexpected graph-storage failure`)"
                            ));
                        }
                        None => {
                            tracing::debug!(%seed, error = %format!("{listing:#}"), "studio-domain-model: a hub's edges could not be listed");
                            read.cut.push(seed);
                            keep(&mut read, edges);
                        }
                    },
                }
                continue;
            }
            keep(&mut read, edges);
        }
        tracing::debug!(
            seeds = seeds.len(),
            walks,
            failed,
            edges = read.edges.len(),
            cut = read.cut.len(),
            "studio-domain-model: edges read whole"
        );
        Ok(read)
    }

    pub struct GraphStorageBackend {
        client: Arc<dyn GraphStorageClientV1>,
    }

    impl GraphStorageBackend {
        pub fn new(client: Arc<dyn GraphStorageClientV1>) -> Self {
            Self { client }
        }

        /// One node batch. `embed` false keeps the stored vectors, for a
        /// rewrite that changes nothing they are computed from.
        async fn write_nodes(
            &self,
            ctx: &SecurityContext,
            nodes: &[NodeUpsert],
            embed: bool,
        ) -> anyhow::Result<u64> {
            if nodes.is_empty() {
                return Ok(0);
            }
            let specs: Vec<NodeSpec> = nodes
                .iter()
                .map(|n| NodeSpec {
                    node_key: n.node_key.clone(),
                    type_id: gts::graph_type_id(&n.type_id),
                    name: n.name.clone().filter(|s| !s.is_empty()),
                    payload: Some(n.payload.clone()),
                    expected_version: n.expected_version,
                })
                .collect();
            let res = self
                .client
                .ingest(ctx, ingest_with(specs, Vec::new(), embed))
                .await
                .map_err(|e| {
                    // A compare-and-set refusal is a race, not a fault: the
                    // caller retries against the new state. Everything else is
                    // reported as itself.
                    if e.to_string().contains("expected version") {
                        anyhow::anyhow!("{}: {e}", super::VERSION_TAKEN)
                    } else {
                        write_error("graph-storage node batch ingest", &e)
                    }
                })?;
            Ok(res.counts.nodes_inserted + res.counts.nodes_updated)
        }

        /// The edges of `edge_type_id` from `from` to `to`, by one depth-1
        /// walk outgoing from `from`, narrowed in the graph to `relation`'s
        /// discriminator when one is given. The flag says the walk was cut
        /// by the graph's budget, so an edge not found may still be there.
        async fn edges_between(
            &self,
            ctx: &SecurityContext,
            edge_type_id: &str,
            from: &str,
            to: &str,
            relation: Option<&str>,
        ) -> anyhow::Result<(Vec<graph_storage_sdk::models::EdgeRef>, bool)> {
            let res = self
                .client
                .traverse(
                    ctx,
                    TraverseRequest {
                        seeds: vec![from.to_string()],
                        depth: 1,
                        edge_type_patterns: vec![gts::graph_type_id(edge_type_id)],
                        direction: Some(Direction::Outgoing),
                        edge_discriminators: relation
                            .map(|r| vec![r.to_string()])
                            .unwrap_or_default(),
                        ..Default::default()
                    },
                )
                .await
                .map_err(|e| anyhow::anyhow!("graph-storage traversal: {e}"))?;
            let found = res
                .edges
                .into_iter()
                .filter(|e| e.src == from && e.dst == to)
                .collect();
            Ok((found, res.truncated.is_some()))
        }

        async fn delete_edges(
            &self,
            ctx: &SecurityContext,
            edges: &[graph_storage_sdk::models::EdgeRef],
        ) -> anyhow::Result<()> {
            for e in edges {
                self.client
                    .delete_edge(ctx, &e.edge_key)
                    .await
                    .map_err(|e| anyhow::anyhow!("graph-storage edge delete: {e}"))?;
            }
            Ok(())
        }

        fn unseen(
            edge_type_id: &str,
            from: &str,
            to: &str,
            relation: Option<&str>,
        ) -> anyhow::Error {
            tracing::warn!(
                edge_type_id,
                from,
                to,
                relation,
                "studio-domain-model: the walk for a relation to delete was cut by the traversal budget; nothing removed"
            );
            anyhow::anyhow!("{} ({edge_type_id} {from} -> {to})", super::RELATION_UNSEEN)
        }
    }

    /// A failed ingest, marked [`super::WRITE_REFUSED`] when the gear refused
    /// it before writing. An ingest is one transaction, so a refusal stored
    /// nothing; a deadline or an outage may have come after the commit.
    fn write_error(what: &str, e: &CanonicalError) -> anyhow::Error {
        let refused = matches!(
            e,
            CanonicalError::InvalidArgument { .. }
                | CanonicalError::NotFound { .. }
                | CanonicalError::AlreadyExists { .. }
                | CanonicalError::PermissionDenied { .. }
                | CanonicalError::FailedPrecondition { .. }
                | CanonicalError::Aborted { .. }
                | CanonicalError::OutOfRange { .. }
                | CanonicalError::Unauthenticated { .. }
        );
        if refused {
            anyhow::anyhow!("{what}: {}: {e}", super::WRITE_REFUSED)
        } else if matches!(e, CanonicalError::DeadlineExceeded { .. }) {
            anyhow::anyhow!("{what}: {}: {e}", super::WRITE_DEADLINE)
        } else {
            anyhow::anyhow!("{what}: {e}")
        }
    }

    /// True for graph-storage's refusal to re-register a type id under a
    /// different schema — the one refusal that is a *state* of the deployment
    /// rather than a fault: the registered schema is immutable, so the type
    /// keeps the one it has until a migration replaces it.
    fn is_schema_conflict(e: &impl std::fmt::Display) -> bool {
        e.to_string()
            .contains("already registered with a different schema")
    }

    /// True when graph-storage refused ONE type's change, as opposed to
    /// failing the call: the candidate is not provably compatible
    /// (`aborted`), a stored row does not validate against it
    /// (`invalid_argument`), or the type has more rows than an update may
    /// scan (`out_of_range`). Each is a fact about that type in this tenant,
    /// so the type keeps the schema it has and the others go on; an outage
    /// (`unavailable`, `internal`, a deadline) is still an error.
    fn is_refused_change(e: &CanonicalError) -> bool {
        matches!(
            e,
            CanonicalError::Aborted { .. }
                | CanonicalError::InvalidArgument { .. }
                | CanonicalError::OutOfRange { .. }
                | CanonicalError::AlreadyExists { .. }
        ) || is_schema_conflict(e)
    }

    /// How every domain registration asks: update a stored type in place
    /// rather than refuse it (`on_existing: Update`), and admit a change the
    /// schemas cannot prove compatible when the tenant's stored rows still
    /// validate (`revalidate`). The second is what lets an `index` path reach
    /// a type registered before it: the path needs a typed property, and a
    /// typed property narrows what the payload accepts. The scan behind it
    /// runs once per type, the first time the new schema meets the stored
    /// one; after that the two are identical and nothing is scanned.
    fn registration_options() -> TypeRegistrationOptions {
        TypeRegistrationOptions {
            on_existing: OnExisting::Update,
            revalidate: true,
            ..Default::default()
        }
    }

    fn ingest_one(nodes: Vec<NodeSpec>, edges: Vec<EdgeSpec>) -> IngestRequest {
        ingest_with(nodes, edges, true)
    }

    fn ingest_with(nodes: Vec<NodeSpec>, edges: Vec<EdgeSpec>, embed: bool) -> IngestRequest {
        IngestRequest {
            nodes,
            edges,
            options: IngestOptions {
                // An edge endpoint must already exist: a phantom would hide a
                // caller creating a relation before its objects.
                create_phantoms: Some(false),
                report_per_item: false,
                // Domain objects are small structured records; the graph can
                // still embed them for search, but it is not the point here.
                // `false` keeps the stored vectors rather than clearing them.
                embed: Some(embed),
            },
            replace_scope: None,
            idempotency_key: None,
        }
    }

    /// What one [`DomainStore::list_objects`] call asks for.
    struct ObjectRead<'a> {
        patterns: Vec<String>,
        reverse: Vec<(String, String)>,
        scope: Option<&'a str>,
        limit: Option<usize>,
    }

    enum ReadError {
        /// The projection refused the `$filter` itself: a path the selected
        /// types do not all declare. Nothing was read.
        FilterRefused(CanonicalError),
        Failed(anyhow::Error),
    }

    /// `payload/_scope eq '<scope>'`, quoted the `OData` way (a quote is
    /// doubled), so a scope is always one literal and never filter syntax.
    fn scope_filter(scope: &str) -> anyhow::Result<toolkit_odata::ast::Expr> {
        let raw = format!(
            "payload/{} eq '{}'",
            gts::SCOPE_FIELD,
            scope.replace('\'', "''")
        );
        Ok(toolkit_odata::parse_filter_string(&raw)
            .map_err(|e| anyhow::anyhow!("scope filter `{raw}`: {e}"))?
            .into_expr())
    }

    /// `row` as this tenant's object of `read`, or `None`.
    ///
    /// The projection answers every tenant the caller reaches (a platform
    /// administrator reaches them all, a member of two organizations both),
    /// but a tenant's model and records are its own: another tenant's node
    /// with the same key would stand in for this one's.
    fn own_row(
        ctx: &SecurityContext,
        read: &ObjectRead<'_>,
        row: graph_storage_sdk::models::NodeRow,
    ) -> Option<ObjectNode> {
        if row.envelope.tenant_id != ctx.subject_tenant_id() {
            return None;
        }
        let (_, our_type) = read.reverse.iter().find(|(g, _)| *g == row.type_id)?;
        let value = row.payload.unwrap_or_else(|| serde_json::json!({}));
        // Checked here even when filtered: the filter is the graph's reading
        // of the same rule, and this one is ours.
        if !super::in_scope(&value, read.scope) || !super::is_live(&value) {
            return None;
        }
        Some(ObjectNode {
            type_id: our_type.clone(),
            instance_id: row.node_key,
            value,
        })
    }

    /// The key whose rows the next page may have skipped for `tenant`, given
    /// one page's `(tenant, node_key)` rows in order.
    ///
    /// The projection pages on `node_key` alone, and a key is the same in
    /// every tenant (a model's type nodes are named by the type). A caller
    /// reaching several tenants gets one row per tenant for each key, and the
    /// next page starts after the last key: the rows of that key that did not
    /// fit are never served. For this tenant only its own row of the last key
    /// can be lost, and only when the page ended in that key's run without
    /// it. On the stand (2026-11-24) an administrator's read of an
    /// organization's model lost `glossary-decision` this way, and the next
    /// edit stored the model without it.
    pub(super) fn straddled_key(
        rows: &[(uuid::Uuid, String)],
        tenant: uuid::Uuid,
    ) -> Option<String> {
        let (_, last) = rows.last()?;
        let run = rows.iter().rev().take_while(|(_, k)| k == last);
        let mut others = false;
        for (t, _) in run {
            if *t == tenant {
                return None;
            }
            others = true;
        }
        others.then(|| last.clone())
    }

    /// Pages one hub's edge listing may take before it is given up as cut:
    /// at the listing's page size, far more edges than any node here holds.
    const EDGE_LIST_PAGES: usize = 1_000;

    impl GraphStorageBackend {
        /// Every edge of node `key` in this tenant, from the graph's edge
        /// listing a page at a time: what a walk cannot carry whole.
        async fn edges_listed(
            &self,
            ctx: &SecurityContext,
            key: &str,
        ) -> anyhow::Result<Vec<graph_storage_sdk::models::EdgeView>> {
            let mut out = Vec::new();
            let mut cursor: Option<String> = None;
            for _ in 0..EDGE_LIST_PAGES {
                let page = self
                    .client
                    .list_node_edges(
                        ctx,
                        graph_storage_sdk::models::NodeEdgesRequest {
                            node_key: key.to_owned(),
                            cursor: cursor.take(),
                            ..Default::default()
                        },
                    )
                    .await
                    .map_err(|e| anyhow::anyhow!("graph-storage edge listing: {e}"))?;
                out.extend(
                    page.items
                        .into_iter()
                        .filter(|e| e.envelope.tenant_id == ctx.subject_tenant_id()),
                );
                match page.next_cursor {
                    Some(next) => cursor = Some(next),
                    None => return Ok(out),
                }
            }
            anyhow::bail!("{key} has more than {EDGE_LIST_PAGES} pages of edges")
        }

        /// This tenant's objects of `read` keyed `key`, asked for by the key
        /// alone ([`straddled_key`]). No payload filter rides along: the rows
        /// are narrowed here, as every row is.
        async fn rows_keyed(
            &self,
            ctx: &SecurityContext,
            read: &ObjectRead<'_>,
            key: &str,
        ) -> Result<Vec<ObjectNode>, ReadError> {
            let raw = format!("node_key eq '{}'", key.replace('\'', "''"));
            let filter = toolkit_odata::parse_filter_string(&raw)
                .map_err(|e| ReadError::Failed(anyhow::anyhow!("key filter `{raw}`: {e}")))?
                .into_expr();
            let page = self
                .client
                .project_nodes(
                    ctx,
                    &read.patterns,
                    ODataQuery::default()
                        .with_filter(filter)
                        .with_limit(u64::from(LIST_PAGE)),
                )
                .await
                .map_err(|e| {
                    ReadError::Failed(anyhow::anyhow!("graph-storage domain projection: {e}"))
                })?;
            Ok(page
                .items
                .into_iter()
                .filter(|r| r.node_key == key)
                .filter_map(|row| own_row(ctx, read, row))
                .collect())
        }

        /// Page the projection to the end (or to `limit`), keeping the
        /// tenant's live objects in scope. With a filter, every page sends it
        /// again: a cursor is bound to the filter it was minted under.
        async fn read_objects(
            &self,
            ctx: &SecurityContext,
            read: &ObjectRead<'_>,
            filter: Option<toolkit_odata::ast::Expr>,
        ) -> Result<Vec<ObjectNode>, ReadError> {
            let filtered = filter.is_some();
            let with_filter = |q: ODataQuery| match &filter {
                Some(f) => q.with_filter(f.clone()),
                None => q,
            };
            let mut out: Vec<ObjectNode> = Vec::new();
            // Ask for no more than what is still wanted, so a bounded read costs
            // one page rather than draining the type.
            let page_size = |taken: usize| -> u32 {
                match read.limit {
                    // With a scope narrowed here a page yields fewer rows than
                    // it costs, so narrowing the request would just add round
                    // trips: ask for full pages and stop on the count instead.
                    Some(_) if read.scope.is_some() && !filtered => LIST_PAGE,
                    Some(n) => u32::try_from(n.saturating_sub(taken))
                        .unwrap_or(LIST_PAGE)
                        .clamp(1, LIST_PAGE),
                    None => LIST_PAGE,
                }
            };
            let started = std::time::Instant::now();
            let mut pages = 0u32;
            let mut query = with_filter(ODataQuery::default().with_limit(u64::from(page_size(0))));
            loop {
                let page = match self
                    .client
                    .project_nodes(ctx, &read.patterns, query.clone())
                    .await
                {
                    Ok(page) => page,
                    Err(e @ CanonicalError::InvalidArgument { .. }) if filtered && pages == 0 => {
                        return Err(ReadError::FilterRefused(e));
                    }
                    Err(e) => {
                        return Err(ReadError::Failed(anyhow::anyhow!(
                            "graph-storage domain projection: {e}"
                        )));
                    }
                };
                pages += 1;
                let rows: Vec<(uuid::Uuid, String)> = page
                    .items
                    .iter()
                    .map(|r| (r.envelope.tenant_id, r.node_key.clone()))
                    .collect();
                out.extend(
                    page.items
                        .into_iter()
                        .filter_map(|row| own_row(ctx, read, row)),
                );
                if read.limit.is_some_and(|n| out.len() >= n) {
                    break;
                }
                let Some(next) = page.page_info.next_cursor else {
                    break;
                };
                if let Some(key) = straddled_key(&rows, ctx.subject_tenant_id()) {
                    out.extend(self.rows_keyed(ctx, read, &key).await?);
                }
                let cursor = toolkit_odata::CursorV1::decode(&next).map_err(|e| {
                    ReadError::Failed(anyhow::anyhow!(
                        "graph-storage returned an undecodable cursor: {e}"
                    ))
                })?;
                query = with_filter(
                    ODataQuery::default()
                        .with_limit(u64::from(page_size(out.len())))
                        .with_cursor(cursor),
                );
            }
            if let Some(n) = read.limit {
                out.truncate(n);
            }
            tracing::debug!(
                objects = out.len(),
                pages,
                filtered,
                elapsed_ms = started.elapsed().as_millis(),
                "studio-domain-model: projection read"
            );
            Ok(out)
        }
    }

    #[async_trait]
    impl DomainStore for GraphStorageBackend {
        async fn register_meta_types(&self, ctx: &SecurityContext) -> anyhow::Result<()> {
            let batch: Vec<TypeRegistration> = gts::meta_type_registrations()
                .into_iter()
                .map(|(type_id, schema)| TypeRegistration { type_id, schema })
                .collect();
            self.client
                .register_types_with(ctx, batch, registration_options())
                .await
                .map_err(|e| {
                    anyhow::anyhow!(
                        "register domain meta types: {}",
                        crate::graph_error::explain(&e)
                    )
                })?;
            Ok(())
        }

        async fn register_types(
            &self,
            ctx: &SecurityContext,
            node_types: &[NodeType],
            edge_types: &[EdgeType],
        ) -> anyhow::Result<Vec<String>> {
            let mut batch: Vec<TypeRegistration> = Vec::new();
            for nt in node_types {
                batch.push(TypeRegistration {
                    type_id: gts::graph_type_id(&nt.type_id),
                    schema: gts::node_registration_schema(&nt.type_id, &nt.payload),
                });
            }
            for et in edge_types {
                batch.push(TypeRegistration {
                    type_id: gts::graph_type_id(&et.type_id),
                    // Stable schema (no endpoint traits): a relation verb is
                    // reused across models with different endpoints, and
                    // graph-storage treats a registered type's schema as
                    // immutable — baking src/dst types in would make a model
                    // swap conflict. The endpoint typing is still computed and
                    // surfaced by GET /relations from the active ontology.
                    schema: gts::derived_schema(&et.type_id),
                });
            }
            // The meta layer: the object_type node + inherits/declares edges the
            // model-graph sync writes into.
            for (type_id, schema) in gts::meta_type_registrations() {
                batch.push(TypeRegistration { type_id, schema });
            }
            // One batch is the fast path and the normal one. It aborts whole,
            // though, and one refused type in it would otherwise take down
            // every write for the whole model — so a failed batch falls back
            // to registering type by type, which isolates the refusals to the
            // types that actually drifted. A refused type keeps the schema it
            // has: it is written to as before, and a scoped read of it walks
            // instead of filtering (see `list_objects`).
            let options = registration_options();
            match self
                .client
                .register_types_with(ctx, batch.clone(), options.clone())
                .await
            {
                Ok(_) => Ok(Vec::new()),
                Err(batch_err) => {
                    let mut pinned: Vec<String> = Vec::new();
                    for one in batch {
                        let type_id = one.type_id.clone();
                        if let Err(e) = self
                            .client
                            .register_types_with(ctx, vec![one], options.clone())
                            .await
                        {
                            if is_refused_change(&e) {
                                tracing::warn!(
                                    type_id = %type_id,
                                    error = %crate::graph_error::explain(&e),
                                    "studio-domain-model: the stored type keeps its schema"
                                );
                                pinned.push(type_id);
                            } else {
                                return Err(anyhow::anyhow!("register domain types: {e}"));
                            }
                        }
                    }
                    if pinned.is_empty() {
                        // The batch failed for a reason no single registration
                        // reproduces; report the original rather than "fine".
                        return Err(anyhow::anyhow!("register domain types: {batch_err}"));
                    }
                    Ok(pinned)
                }
            }
        }

        async fn create_relation(
            &self,
            ctx: &SecurityContext,
            edge_type_id: &str,
            from: &str,
            to: &str,
            discriminator: Option<&str>,
            payload: Option<Value>,
        ) -> anyhow::Result<()> {
            let edge = EdgeSpec {
                type_id: gts::graph_type_id(edge_type_id),
                src_node_key: from.to_string(),
                dst_node_key: to.to_string(),
                discriminator: discriminator.map(str::to_string),
                payload,
            };
            self.client
                .ingest(ctx, ingest_one(Vec::new(), vec![edge]))
                .await
                .map_err(|e| write_error("graph-storage domain relation ingest", &e))?;
            Ok(())
        }

        /// The edge is found by a depth-1 walk from its source, because a
        /// delete names the edge's key and only a read reports it. A deleted
        /// edge comes back when the same relation is created again.
        ///
        /// The walk carries only the relation asked for — its verb, its
        /// discriminator, outgoing from `from` — so on a busy node it spends
        /// its budget on that relation's edges and not on every edge the node
        /// has. When the budget still cuts it short of `to`, the answer is
        /// [`super::RELATION_UNSEEN`]: "not found" would be a guess, and the
        /// read model would drop a row the graph keeps.
        async fn delete_relation(
            &self,
            ctx: &SecurityContext,
            edge_type_id: &str,
            from: &str,
            to: &str,
            relation: Option<&str>,
        ) -> anyhow::Result<super::RelationRemoval> {
            use super::RelationRemoval;
            let named = relation.filter(|r| !r.is_empty());
            // The named edge; with no name asked, every edge of the verb.
            let (found, truncated) = self
                .edges_between(ctx, edge_type_id, from, to, named)
                .await?;
            let found: Vec<_> = found
                .into_iter()
                .filter(|e| named.is_none() || e.discriminator.as_deref() == named)
                .collect();
            // A cut walk that found the named edge found the one edge that
            // name can be (its key is derived from the pair and the name).
            if truncated && (found.is_empty() || named.is_none()) {
                return Err(Self::unseen(edge_type_id, from, to, relation));
            }
            if !found.is_empty() {
                self.delete_edges(ctx, &found).await?;
                return Ok(RelationRemoval::Named);
            }
            if named.is_none() {
                return Ok(RelationRemoval::Absent);
            }
            // No edge names the relation. An older edge naming none stands
            // for it; the discriminator filter cannot select "none", so this
            // walk carries every edge of the verb and is the expensive one —
            // which is why it runs only when the named edge is not there.
            let (found, truncated) = self
                .edges_between(ctx, edge_type_id, from, to, None)
                .await?;
            let unnamed: Vec<_> = found
                .into_iter()
                .filter(|e| e.discriminator.as_deref().is_none_or(str::is_empty))
                .collect();
            if !unnamed.is_empty() {
                self.delete_edges(ctx, &unnamed).await?;
                return Ok(RelationRemoval::Unnamed);
            }
            if truncated {
                return Err(Self::unseen(edge_type_id, from, to, relation));
            }
            Ok(RelationRemoval::Absent)
        }

        async fn get_object(
            &self,
            ctx: &SecurityContext,
            instance_id: &str,
        ) -> anyhow::Result<Option<ObjectNode>> {
            // The caller wants the node's type and payload, not its edges;
            // one is the smallest adjacency the gear accepts (0 is refused).
            match self
                .client
                .get_node(ctx, &instance_id.to_string(), Some(1))
                .await
            {
                // Only this tenant's, as in `list_objects`.
                Ok(view) if view.envelope.tenant_id != ctx.subject_tenant_id() => Ok(None),
                Ok(view) => Ok(Some(ObjectNode {
                    type_id: gts::our_type_from_graph(&view.type_id),
                    instance_id: view.node_key,
                    value: view.payload.unwrap_or_else(|| serde_json::json!({})),
                })
                .filter(|n| super::is_live(&n.value))),
                Err(toolkit_canonical_errors::CanonicalError::NotFound { .. }) => Ok(None),
                Err(e) => Err(anyhow::anyhow!("graph-storage node read: {e}")),
            }
        }

        /// A scoped read asks the graph for the scope (`payload/_scope eq …`,
        /// the path every domain node type declares in `index`), so it costs
        /// the scope's objects rather than every object of the type. When the
        /// projection refuses the filter — a type registered before the path
        /// was declared, which kept its schema (`register_types`' `pinned`) —
        /// the read walks the type and narrows here, as it always did.
        async fn list_objects(
            &self,
            ctx: &SecurityContext,
            type_ids: &[String],
            scope: Option<&str>,
            limit: Option<usize>,
        ) -> anyhow::Result<Vec<ObjectNode>> {
            if type_ids.is_empty() {
                return Ok(Vec::new());
            }
            let read = ObjectRead {
                // Map each requested our-type-id to its graph type, keeping the
                // reverse so a row's graph type resolves back to our id.
                patterns: type_ids.iter().map(|t| gts::graph_type_id(t)).collect(),
                reverse: type_ids
                    .iter()
                    .map(|t| (gts::graph_type_id(t), t.clone()))
                    .collect(),
                scope,
                limit,
            };
            if let Some(s) = scope {
                match self.read_objects(ctx, &read, Some(scope_filter(s)?)).await {
                    Ok(out) => return Ok(out),
                    Err(ReadError::FilterRefused(e)) => tracing::debug!(
                        error = %e,
                        types = ?read.patterns,
                        "studio-domain-model: the scope filter is not admitted for these types; walking them"
                    ),
                    Err(ReadError::Failed(e)) => return Err(e),
                }
            }
            match self.read_objects(ctx, &read, None).await {
                Ok(out) => Ok(out),
                Err(ReadError::FilterRefused(e)) => {
                    Err(anyhow::anyhow!("graph-storage domain projection: {e}"))
                }
                Err(ReadError::Failed(e)) => Err(e),
            }
        }

        async fn upsert_nodes_keeping_vectors(
            &self,
            ctx: &SecurityContext,
            nodes: &[NodeUpsert],
        ) -> anyhow::Result<u64> {
            self.write_nodes(ctx, nodes, false).await
        }

        async fn upsert_nodes(
            &self,
            ctx: &SecurityContext,
            nodes: &[NodeUpsert],
        ) -> anyhow::Result<u64> {
            self.write_nodes(ctx, nodes, true).await
        }

        async fn upsert_edges(
            &self,
            ctx: &SecurityContext,
            edges: &[EdgeUpsert],
        ) -> anyhow::Result<u64> {
            if edges.is_empty() {
                return Ok(0);
            }
            let specs: Vec<EdgeSpec> = edges
                .iter()
                .map(|e| EdgeSpec {
                    type_id: gts::graph_type_id(&e.type_id),
                    src_node_key: e.from.clone(),
                    dst_node_key: e.to.clone(),
                    discriminator: e.discriminator.clone(),
                    payload: e.payload.clone(),
                })
                .collect();
            let res = self
                .client
                .ingest(ctx, ingest_one(Vec::new(), specs))
                .await
                .map_err(|e| write_error("graph-storage edge batch ingest", &e))?;
            Ok(res.counts.edges_inserted + res.counts.edges_updated)
        }

        /// One depth-1 traversal per chunk of seeds, not one node read per seed.
        ///
        /// This used to be a `get_node` per seed, which made the read cost one
        /// round trip per object: on 14 657 objects the instance-graph endpoint
        /// spent 26 s, effectively all of it waiting. The gear takes the whole
        /// seed set in a single `traverse` and answers 1 000 nodes with their
        /// edges in ~117 ms, so the batch primitive is what this should have
        /// used from the start.
        async fn read_edges(
            &self,
            ctx: &SecurityContext,
            seeds: &[String],
        ) -> anyhow::Result<Vec<EdgeView>> {
            let mut out: Vec<EdgeView> = Vec::new();
            // An edge between two seeds is reachable from both, and two seeds
            // can land in different chunks, so identical edges are collapsed.
            let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            for chunk in seeds.chunks(TRAVERSE_SEEDS) {
                let res = self
                    .client
                    .traverse(
                        ctx,
                        TraverseRequest {
                            seeds: chunk.to_vec(),
                            depth: 1,
                            ..Default::default()
                        },
                    )
                    .await
                    .map_err(|e| anyhow::anyhow!("graph-storage traversal: {e}"))?;
                if let Some(reason) = res.truncated {
                    tracing::warn!(
                        seeds = chunk.len(),
                        ?reason,
                        "studio-domain-model: traversal truncated; some edges not shown"
                    );
                }
                // graph-storage 0.3 reports each edge's discriminator: the
                // declared relation it is.
                for e in res.edges {
                    if seen.insert(e.edge_key.clone()) {
                        out.push(EdgeView {
                            type_id: gts::our_type_from_graph(&e.edge_type_id),
                            from: e.src,
                            to: e.dst,
                            relation: e.discriminator.filter(|d| !d.is_empty()),
                            key: Some(e.edge_key),
                        });
                    }
                }
            }
            Ok(out)
        }

        /// Chunks as [`Self::read_edges`] walks them, through
        /// [`read_whole`]: a chunk the budget cuts, or one the graph fails
        /// to answer, is walked again in halves; a single seed still cut or
        /// failed has its edges listed page by page instead.
        async fn read_edges_whole(
            &self,
            ctx: &SecurityContext,
            seeds: &[String],
        ) -> anyhow::Result<super::EdgeRead> {
            read_whole(
                seeds,
                |chunk| async move {
                    let res = self
                        .client
                        .traverse(
                            ctx,
                            TraverseRequest {
                                seeds: chunk,
                                depth: 1,
                                ..Default::default()
                            },
                        )
                        .await?;
                    let cut = res.truncated.is_some();
                    Ok::<_, CanonicalError>((res.edges.into_iter().map(edge_view).collect(), cut))
                },
                |seed| async move {
                    Ok::<_, anyhow::Error>(
                        self.edges_listed(ctx, &seed)
                            .await?
                            .into_iter()
                            .map(|e| EdgeView {
                                type_id: gts::our_type_from_graph(&e.edge_type_id),
                                from: e.src,
                                to: e.dst,
                                relation: e.discriminator.filter(|d| !d.is_empty()),
                                key: Some(e.edge_key),
                            })
                            .collect(),
                    )
                },
            )
            .await
        }

        async fn search(
            &self,
            ctx: &SecurityContext,
            text: &str,
            type_ids: &[String],
            limit: u32,
        ) -> anyhow::Result<Vec<ObjectNode>> {
            use graph_storage_sdk::models::{SearchMode, SearchRequest};
            let response = self
                .client
                .search(
                    ctx,
                    SearchRequest {
                        mode: SearchMode::Hybrid,
                        query: Some(text.to_owned()),
                        arm_limit: limit.max(50),
                        limit,
                        type_patterns: type_ids.iter().map(|t| gts::graph_type_id(t)).collect(),
                    },
                )
                .await
                .map_err(|e| anyhow::anyhow!("graph-storage search: {e}"))?;
            let mut out = Vec::with_capacity(response.hits.len());
            for hit in response.hits {
                if let Some(node) = self.get_object(ctx, &hit.node_key).await? {
                    out.push(node);
                }
            }
            Ok(out)
        }

        /// One traversal per chunk of seeds, restricted to the edge type, the
        /// relation's discriminator, the hop's direction and the target node
        /// types, so the graph walks only the relation asked for and hands the
        /// payloads back with it. The edges it leaves out spend none of the
        /// walk's budget.
        async fn neighbours(
            &self,
            ctx: &SecurityContext,
            seeds: &[String],
            hop: super::Hop<'_>,
        ) -> anyhow::Result<Neighbourhood> {
            let edge_type_id = hop.edge_type_id;
            let node_type_ids = hop.node_type_ids;
            let edge_pattern = gts::graph_type_id(edge_type_id);
            let node_patterns: Vec<String> = node_type_ids
                .iter()
                .map(|t| gts::graph_type_id(t))
                .collect();
            let mut out = Neighbourhood::default();
            let mut seen_edges: std::collections::HashSet<(String, String)> =
                std::collections::HashSet::new();
            let mut seen_nodes: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            for chunk in seeds.chunks(TRAVERSE_SEEDS) {
                let res = self
                    .client
                    .traverse(
                        ctx,
                        TraverseRequest {
                            seeds: chunk.to_vec(),
                            depth: 1,
                            edge_type_patterns: vec![edge_pattern.clone()],
                            node_type_patterns: node_patterns.clone(),
                            // Only the way the hop goes, and only the relation
                            // asked for: edges left out spend none of the
                            // walk's budget.
                            direction: Some(if hop.reverse {
                                Direction::Incoming
                            } else {
                                Direction::Outgoing
                            }),
                            edge_discriminators: hop
                                .relation
                                .map(|r| vec![r.to_string()])
                                .unwrap_or_default(),
                            ..Default::default()
                        },
                    )
                    .await
                    .map_err(|e| anyhow::anyhow!("graph-storage traversal: {e}"))?;
                out.truncated |= res.truncated.is_some();
                // The walk already went one way along one relation; the hop
                // still checks each edge, and turns a reverse one round.
                let from: std::collections::HashSet<&str> =
                    chunk.iter().map(String::as_str).collect();
                let mut reached: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for e in res.edges {
                    let view = EdgeView {
                        type_id: gts::our_type_from_graph(&e.edge_type_id),
                        from: e.src,
                        to: e.dst,
                        relation: e.discriminator.filter(|d| !d.is_empty()),
                        key: Some(e.edge_key),
                    };
                    let Some(far) = hop.reaches(&view, &from) else {
                        continue;
                    };
                    let far = far.to_string();
                    let near = if hop.reverse {
                        view.to.clone()
                    } else {
                        view.from.clone()
                    };
                    reached.insert(far.clone());
                    if seen_edges.insert((near.clone(), far.clone())) {
                        out.edges.push(EdgeView {
                            type_id: edge_type_id.to_string(),
                            from: near,
                            to: far,
                            relation: view.relation,
                            key: view.key,
                        });
                    }
                }
                // Seeds survive the node-type filter, so a node is kept only
                // when an edge reached it and its type is one that was asked.
                for n in res.nodes {
                    if !reached.contains(&n.node_key)
                        || !node_type_ids.contains(&gts::our_type_from_graph(&n.type_id))
                        || !seen_nodes.insert(n.node_key.clone())
                    {
                        continue;
                    }
                    let value = n.payload.unwrap_or_else(|| serde_json::json!({}));
                    if !super::is_live(&value) {
                        continue;
                    }
                    out.nodes.push(ObjectNode {
                        type_id: gts::our_type_from_graph(&n.type_id),
                        instance_id: n.node_key,
                        value,
                    });
                }
            }
            Ok(out)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{CanonicalError, EdgeView, read_whole, straddled_key};
        use uuid::Uuid;

        /// One edge per seed, from the seed to a node of its own.
        fn edge_of(seed: &str) -> EdgeView {
            EdgeView {
                type_id: "rel".to_owned(),
                from: seed.to_owned(),
                to: format!("{seed}-far"),
                relation: None,
                key: Some(format!("e-{seed}")),
            }
        }

        fn seeds(n: usize) -> Vec<String> {
            (0..n).map(|i| format!("s{i}")).collect()
        }

        /// The stand's failure: a walk over many seeds fails as `internal`
        /// (graph-storage's answer to a statement Postgres refused), and the
        /// fill used to fail with it every time. Halved, every edge is read.
        #[tokio::test]
        async fn a_walk_the_graph_fails_on_its_size_is_walked_again_in_halves() {
            let all = seeds(600);
            let walks = std::cell::Cell::new(0usize);
            let read = read_whole(
                &all,
                |chunk: Vec<String>| {
                    walks.set(walks.get() + 1);
                    async move {
                        if chunk.len() > 100 {
                            Err(CanonicalError::internal("too many bound parameters").create())
                        } else {
                            Ok((chunk.iter().map(|s| edge_of(s)).collect(), false))
                        }
                    }
                },
                |_seed: String| async { Err::<Vec<EdgeView>, _>(anyhow::anyhow!("not listed")) },
            )
            .await
            .expect("read whole");
            assert_eq!(read.edges.len(), 600, "every seed's edge");
            assert!(read.cut.is_empty());
            assert!(walks.get() > 3, "walked again over fewer seeds");
        }

        /// A single seed the graph cannot walk (a hub) has its edges listed.
        #[tokio::test]
        async fn a_seed_the_graph_cannot_walk_has_its_edges_listed() {
            let all = seeds(10);
            let read = read_whole(
                &all,
                |chunk: Vec<String>| async move {
                    if chunk.iter().any(|s| s == "s3") {
                        Err(CanonicalError::internal("hub").create())
                    } else {
                        Ok((chunk.iter().map(|s| edge_of(s)).collect(), false))
                    }
                },
                |seed: String| async move {
                    Ok::<_, anyhow::Error>(vec![edge_of(&seed), edge_of("extra")])
                },
            )
            .await
            .expect("read whole");
            assert_eq!(read.edges.len(), 11, "nine walked, the hub's two listed");
            assert!(read.cut.is_empty());
        }

        /// A seed whose walk failed and whose listing failed too fails the
        /// read, naming both: nothing says how many edges it has.
        #[tokio::test]
        async fn a_seed_neither_walked_nor_listed_fails_the_read_with_both_causes() {
            let all = seeds(4);
            let err = read_whole(
                &all,
                |chunk: Vec<String>| async move {
                    if chunk.iter().any(|s| s == "s1") {
                        Err(CanonicalError::internal("hub").create())
                    } else {
                        Ok((chunk.iter().map(|s| edge_of(s)).collect(), false))
                    }
                },
                |_seed: String| async {
                    Err::<Vec<EdgeView>, _>(anyhow::anyhow!("listing refused"))
                },
            )
            .await
            .expect_err("the hub is unreadable");
            let text = format!("{err:#}");
            assert!(
                text.contains("s1") && text.contains("listing refused"),
                "{text}"
            );
        }

        /// A refusal is not about size: it fails the read at once, unsplit.
        #[tokio::test]
        async fn a_refused_walk_fails_the_read_without_splitting() {
            let all = seeds(300);
            let walks = std::cell::Cell::new(0usize);
            let res = read_whole(
                &all,
                |_chunk: Vec<String>| {
                    walks.set(walks.get() + 1);
                    async {
                        Err::<(Vec<EdgeView>, bool), _>(
                            CanonicalError::service_unavailable().create(),
                        )
                    }
                },
                |_seed: String| async { Err::<Vec<EdgeView>, _>(anyhow::anyhow!("not listed")) },
            )
            .await;
            assert!(res.is_err());
            assert_eq!(walks.get(), 1);
        }

        #[test]
        fn a_page_ending_in_other_tenants_rows_of_a_key_is_read_again_for_it() {
            let (ours, a, b) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
            let row = |t: Uuid, k: &str| (t, k.to_owned());
            // The stand's page: root's and another's `glossary-decision` type
            // node last, the organization's own on the page after.
            let cut = [row(ours, "1"), row(a, "2"), row(a, "3"), row(b, "3")];
            assert_eq!(straddled_key(&cut, ours).as_deref(), Some("3"));
            // Its own row of the last key came: nothing was skipped for it.
            let whole = [row(a, "2"), row(b, "3"), row(ours, "3")];
            assert_eq!(straddled_key(&whole, ours), None);
            // Only this tenant's rows: one row per key, nothing to lose.
            let alone = [row(ours, "1"), row(ours, "2")];
            assert_eq!(straddled_key(&alone, ours), None);
            assert_eq!(straddled_key(&[], ours), None);
        }
    }
}

#[cfg(feature = "graph")]
pub use graph_backend::GraphStorageBackend;
