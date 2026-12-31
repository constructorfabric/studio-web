//! A project's graph in graph-storage, for the engine ([`Storage`]).
//!
//! The graph lies in the project's own tenant. It is read as the person or
//! service asking, about that tenant (`in_tenant`): graph-storage asks the PDP
//! whether they reach it. It is written as the kit's gear, whoever asked:
//! graph-storage lets only its first writer replace a scope. The core gives
//! that identity on its proof that the asker reaches the project
//! (`TenantReach::as_gear`, ADR-0079 Amendment 3).

use std::sync::Arc;
use std::time::Duration;

use graph_storage_sdk::GraphStorageClientV1;
use graph_storage_sdk::models::{
    self, EdgeSpec, IngestOptions, IngestRequest, NodeSpec, OnExisting, ReplaceScope, SearchMode,
    SearchRequest, TraverseRequest, TypeRegistration, TypeRegistrationOptions,
};
use serde_json::Value;
use spec_graph_engine::graph::Payload;
use spec_graph_engine::ontology;
use spec_graph_engine::storage::{
    Batch, Direction, Link, Row, Storage, StorageError, Walk, Walked,
};
use studio_kit_ports::reach::{self, Reached};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::{CanonicalError, InvalidArgument};
use toolkit_odata::{CursorV1, ODataQuery, Page};
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The most rows graph-storage gives at once by default.
const PAGE: u64 = 200;
/// Candidates each arm of a search brings, at least.
const CANDIDATES: u32 = 20;
/// The most the graph storage lets each of its two searches (by words, by meaning) bring.
const MOST_CANDIDATES: u32 = 50;
/// Before a write that ran out of time is sent again.
const AGAIN: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(20)];

/// Whose the graphs are in graph-storage. Never to change: the core makes the
/// writer's id from it, and a graph written under another could not be
/// replaced any more.
const GEAR: &str = "studio-spec-graph";

pub struct ProjectGraph {
    client: Arc<dyn GraphStorageClientV1>,
    ctx: SecurityContext,
    /// `None`: opened to read.
    writer: Option<SecurityContext>,
}

impl ProjectGraph {
    /// To read; `None` where the deployment has no graph-storage.
    pub fn of(hub: &ClientHub, ctx: SecurityContext, project_id: Uuid) -> Option<Self> {
        let client = hub.get::<dyn GraphStorageClientV1>().ok()?;
        Some(Self {
            client: client.in_tenant(project_id),
            ctx,
            writer: None,
        })
    }

    /// To read as `ctx` and write as the gear, in the project `reached` proves.
    pub async fn to_write(
        hub: &ClientHub,
        ctx: SecurityContext,
        reached: &Reached,
    ) -> anyhow::Result<Self> {
        let project = reached.tenant();
        let graph = Self::of(hub, ctx, project)
            .ok_or_else(|| anyhow::anyhow!("graph-storage is not part of this deployment"))?;
        let writer = reach::as_gear(hub, reached, GEAR, project).await?;
        Ok(Self {
            writer: Some(writer),
            ..graph
        })
    }

    fn writer(&self) -> Result<&SecurityContext, StorageError> {
        self.writer
            .as_ref()
            .ok_or_else(|| StorageError::Other("the graph was opened to read".into()))
    }
}

fn failed(e: CanonicalError) -> StorageError {
    match e {
        CanonicalError::DeadlineExceeded { .. } => StorageError::OutOfTime,
        // its text is the same for every refusal: what was wrong is beside it
        CanonicalError::InvalidArgument { ctx, detail, .. } => {
            StorageError::Other(format!("{detail}: {}", refused(ctx)).into())
        }
        e => StorageError::Other(Box::new(e)),
    }
}

fn refused(why: InvalidArgument) -> String {
    match why {
        InvalidArgument::FieldViolations { field_violations } => field_violations
            .iter()
            .map(|v| format!("{}: {}", v.field, v.description))
            .collect::<Vec<_>>()
            .join("; "),
        InvalidArgument::Format { format } => format,
        InvalidArgument::Constraint { constraint } => constraint,
    }
}

/// As [`failed`], for a call about one node or edge.
fn failed_at(key: &str, e: CanonicalError) -> StorageError {
    match e {
        CanonicalError::NotFound { .. } => StorageError::Missing(key.to_owned()),
        e => failed(e),
    }
}

fn payload(value: Option<Value>) -> Payload {
    match value {
        Some(Value::Object(fields)) => fields,
        _ => Payload::new(),
    }
}

fn value(payload: Payload) -> Option<Value> {
    Some(Value::Object(payload))
}

/// A listing to its end: `read` gives a page of it.
async fn every_page<T, F>(read: impl Fn(ODataQuery) -> F) -> Result<Vec<T>, StorageError>
where
    F: Future<Output = Result<Page<T>, CanonicalError>>,
{
    let mut out = Vec::new();
    let mut query = ODataQuery::default().with_limit(PAGE);
    loop {
        let page = read(query).await.map_err(failed)?;
        out.extend(page.items);
        let Some(next) = page.page_info.next_cursor else {
            return Ok(out);
        };
        let next = CursorV1::decode(&next).map_err(|e| StorageError::Other(e.into()))?;
        query = ODataQuery::default().with_limit(PAGE).with_cursor(next);
    }
}

impl Storage for ProjectGraph {
    async fn register_types(&self) -> Result<(), StorageError> {
        let types = ontology::ontology()
            .schemas()
            .map(|(id, schema)| TypeRegistration {
                type_id: id.to_owned(),
                schema: schema.clone(),
            })
            .collect();
        let options = TypeRegistrationOptions {
            on_existing: OnExisting::Update,
            ..TypeRegistrationOptions::default()
        };
        self.client
            .register_types_with(self.writer()?, types, options)
            .await
            .map(|_| ())
            .map_err(failed)
    }

    async fn nodes(&self, types: &str) -> Result<Vec<Row>, StorageError> {
        let types = [types.to_owned()];
        let rows = every_page(|query| self.client.project_nodes(&self.ctx, &types, query)).await?;
        let row = |n: models::NodeRow| Row {
            key: n.node_key,
            type_id: n.type_id,
            name: n.name,
            payload: payload(n.payload),
        };
        Ok(rows.into_iter().map(row).collect())
    }

    async fn node(&self, key: &str) -> Result<Row, StorageError> {
        let found = self
            .client
            .get_node(&self.ctx, &key.to_owned(), Some(1))
            .await;
        found.map(row).map_err(|e| failed_at(key, e))
    }

    async fn edge(&self, key: &str) -> Result<Payload, StorageError> {
        let found = self.client.get_edge(&self.ctx, &key.to_owned()).await;
        found
            .map(|e| payload(e.payload))
            .map_err(|e| failed_at(key, e))
    }

    async fn walk(&self, walk: Walk) -> Result<Walked, StorageError> {
        let request = TraverseRequest {
            seeds: walk.seeds,
            depth: walk.depth,
            edge_type_patterns: walk.edge_types,
            node_type_patterns: walk.node_types,
            max_nodes: Some(walk.max_nodes),
            direction: Some(match walk.direction {
                Direction::In => models::Direction::Incoming,
                Direction::Out => models::Direction::Outgoing,
                Direction::Either => models::Direction::Either,
            }),
            ..TraverseRequest::default()
        };
        let found = self
            .client
            .traverse(&self.ctx, request)
            .await
            .map_err(failed)?;
        Ok(Walked {
            nodes: found.nodes.into_iter().map(row).collect(),
            edges: found
                .edges
                .into_iter()
                .map(|e| Link {
                    key: e.edge_key,
                    type_id: e.edge_type_id,
                    src: e.src,
                    dst: e.dst,
                })
                .collect(),
            truncated: found.truncated.is_some(),
        })
    }

    async fn search(
        &self,
        query: &str,
        types: &[String],
        limit: u32,
    ) -> Result<Vec<Row>, StorageError> {
        let request = SearchRequest {
            mode: SearchMode::Hybrid,
            query: Some(query.to_owned()),
            arm_limit: limit.clamp(CANDIDATES, MOST_CANDIDATES),
            limit,
            type_patterns: types.to_vec(),
        };
        let found = self
            .client
            .search(&self.ctx, request)
            .await
            .map_err(failed)?;
        let row = |hit: models::SearchHit| Row {
            key: hit.node_key,
            type_id: hit.type_id,
            name: hit.name,
            payload: Payload::new(),
        };
        Ok(found.hits.into_iter().map(row).collect())
    }

    async fn write(&self, batch: Batch) -> Result<(), StorageError> {
        let request = IngestRequest {
            nodes: batch
                .nodes
                .into_iter()
                .map(|n| NodeSpec {
                    node_key: n.key,
                    type_id: n.type_id,
                    name: n.name,
                    payload: value(n.payload),
                    expected_version: None,
                })
                .collect(),
            edges: batch
                .edges
                .into_iter()
                .map(|e| EdgeSpec {
                    type_id: e.type_id,
                    src_node_key: e.src,
                    dst_node_key: e.dst,
                    discriminator: e.discriminator,
                    payload: value(e.payload),
                })
                .collect(),
            options: IngestOptions {
                create_phantoms: Some(true),
                ..IngestOptions::default()
            },
            replace_scope: batch.replace.map(|r| ReplaceScope {
                attribute: "scope".to_owned(),
                value: r.scope,
                generation: r.generation,
            }),
            idempotency_key: None,
        };
        // too busy to embed what it was given: once more, the same
        let mut waits = AGAIN.iter();
        loop {
            let written = self.client.ingest(self.writer()?, request.clone()).await;
            match (written.map_err(failed), waits.next()) {
                (Err(StorageError::OutOfTime), Some(wait)) => tokio::time::sleep(*wait).await,
                (written, _) => return written.map(|_| ()),
            }
        }
    }

    async fn delete_node(&self, key: &str) -> Result<(), StorageError> {
        let gone = self
            .client
            .delete_node(self.writer()?, &key.to_owned())
            .await;
        gone.map(|_| ()).map_err(|e| failed_at(key, e))
    }

    async fn delete_edge(&self, key: &str) -> Result<(), StorageError> {
        let gone = self
            .client
            .delete_edge(self.writer()?, &key.to_owned())
            .await;
        gone.map(|_| ()).map_err(|e| failed_at(key, e))
    }
}

fn row(n: models::NodeView) -> Row {
    Row {
        key: n.node_key,
        type_id: n.type_id,
        name: n.name,
        payload: payload(n.payload),
    }
}

#[cfg(test)]
#[path = "graph_tests.rs"]
pub(crate) mod tests;
