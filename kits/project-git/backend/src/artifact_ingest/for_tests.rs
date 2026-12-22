//! The rollups' reads over a real domain model, for the core's guards on what
//! the portal's reads cost (studio-web#1077). The kit cannot reach the core,
//! so the core's test hands the objects port in on a ClientHub and measures
//! the statements this side's reads become.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use credstore_sdk::{
    CredStoreClientV1, CredStoreError, GetSecretResponse, SecretRef, SecretValue, SharingMode,
    WriteOptions, WritePrecondition,
};
use serde_json::Value;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;

use studio_kit_ports::rollups::RowSignalSource;

use super::graph::{GraphStore, GtsNode, InMemoryGraphStore};
use super::gts;
use super::model_store::{ModelGraph, ModelGraphStore};
use super::service::IngestService;

/// The portal's reads over the objects port on `hub`, each as the kit reads
/// it and as it read before, and a writer of artifacts into the same model.
/// The organization `ctx` acts in is moved into the model first, as the
/// start-up sweep moves it.
pub async fn reads_over_model(hub: Arc<ClientHub>, ctx: &SecurityContext) -> anyhow::Result<Reads> {
    let store = Arc::new(ModelGraphStore::new(
        Arc::new(InMemoryGraphStore::default()),
        hub,
    ));
    anyhow::ensure!(
        store.make_ready(ctx).await?,
        "the organization did not move into the model"
    );
    let graph: Arc<dyn GraphStore> = Arc::new(ModelGraph(store));
    let over = |graph: Arc<dyn GraphStore>| {
        Arc::new(IngestService::new(
            Arc::new(NoSecrets),
            HashMap::new(),
            graph,
            None,
            None,
            None,
        ))
    };
    Ok(Reads {
        narrowed: over(Arc::clone(&graph)),
        whole: over(Arc::new(Whole(Arc::clone(&graph)))),
        artifacts: Artifacts(graph),
    })
}

/// What [`reads_over_model`] hands back: each read as the kit reads it
/// (`whole: false`), or as it read before studio-web#1077 (`whole: true`),
/// every object of the types it folds.
pub struct Reads {
    narrowed: Arc<IngestService>,
    whole: Arc<IngestService>,
    /// Writes artifacts into the model both read.
    pub artifacts: Artifacts,
}

impl Reads {
    fn service(&self, whole: bool) -> Arc<IngestService> {
        Arc::clone(if whole { &self.whole } else { &self.narrowed })
    }

    /// The projects table's rows (`GET /studio-organizations/v1/rollups`).
    #[must_use]
    pub fn rows(&self, whole: bool) -> Arc<dyn RowSignalSource> {
        self.service(whole)
    }

    /// The open pull requests of several projects, as the Overview's
    /// Delivery block lists them.
    #[must_use]
    pub fn open_pulls(
        &self,
        whole: bool,
    ) -> Arc<dyn studio_kit_ports::artifacts::OpenPullRequests> {
        self.service(whole)
    }

    /// The pull requests of a workspace that may be open, as a person's
    /// Inbox reads them: their ids.
    pub async fn inbox_pulls(
        &self,
        ctx: &SecurityContext,
        scope: &str,
        whole: bool,
    ) -> anyhow::Result<Vec<String>> {
        let service = self.service(whole);
        let nodes = if whole {
            service
                .list_in_scope(ctx, Some("pull_request"), scope)
                .await?
        } else {
            service.open_pulls_in_scope(ctx, scope).await?
        };
        Ok(nodes.into_iter().map(|n| n.instance_id).collect())
    }

    /// One page of a project's activity feed, as `GET /activity` answers it
    /// without the documents gear's names: `cursor` is a page's
    /// `next_cursor`, `None` for the first.
    pub async fn activity_page(
        &self,
        ctx: &SecurityContext,
        project: &str,
        cursor: Option<&str>,
        limit: usize,
        whole: bool,
    ) -> anyhow::Result<ActivityPage> {
        let cursor = cursor
            .map(|c| {
                super::activity::FeedCursor::decode(c).ok_or_else(|| anyhow::anyhow!("no cursor"))
            })
            .transpose()?;
        let (page, targets) = self
            .service(whole)
            .feed_page(ctx, project, cursor.as_ref().map(|c| &c.after), limit)
            .await?;
        let (feed, total, next_cursor) =
            super::rest::feed_of_page(page, targets, cursor.as_ref(), &|_| None);
        Ok(ActivityPage {
            ids: feed.events.iter().map(|e| e.id.clone()).collect(),
            events: feed.events.iter().map(|e| format!("{e:?}")).collect(),
            documents: feed.documents.iter().map(|d| format!("{d:?}")).collect(),
            total,
            next_cursor,
        })
    }
}

/// A page of the activity feed ([`Reads::activity_page`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityPage {
    /// The events' ids, in the page's order.
    pub ids: Vec<String>,
    /// The events, whole, in the page's order.
    pub events: Vec<String>,
    /// The documents they name.
    pub documents: Vec<String>,
    pub total: u64,
    pub next_cursor: Option<String>,
}

/// The model's store with the rows' inputs read whole (the trait's default).
struct Whole(Arc<dyn GraphStore>);

#[async_trait]
impl GraphStore for Whole {
    async fn upsert_nodes(&self, ctx: &SecurityContext, nodes: &[GtsNode]) -> anyhow::Result<()> {
        self.0.upsert_nodes(ctx, nodes).await
    }

    async fn upsert_edges(
        &self,
        ctx: &SecurityContext,
        edges: &[super::graph::GtsEdge],
    ) -> anyhow::Result<()> {
        self.0.upsert_edges(ctx, edges).await
    }

    async fn delete_nodes(
        &self,
        ctx: &SecurityContext,
        nodes: &[GtsNode],
    ) -> anyhow::Result<usize> {
        self.0.delete_nodes(ctx, nodes).await
    }

    async fn list(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
    ) -> anyhow::Result<Arc<Vec<GtsNode>>> {
        self.0.list(ctx, type_filter).await
    }

    async fn list_relations(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<Vec<super::graph::GtsEdgeView>> {
        self.0.list_relations(ctx).await
    }

    async fn list_in_projects(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
        projects: &[String],
    ) -> anyhow::Result<HashMap<String, Vec<GtsNode>>> {
        self.0.list_in_projects(ctx, type_filter, projects).await
    }

    async fn list_in_scope(
        &self,
        ctx: &SecurityContext,
        type_filter: Option<&str>,
        scope: &str,
    ) -> anyhow::Result<Vec<GtsNode>> {
        self.0.list_in_scope(ctx, type_filter, scope).await
    }
}

/// Writes artifacts as a sync writes them.
pub struct Artifacts(Arc<dyn GraphStore>);

impl Artifacts {
    /// Keep `items`, each `(kind, id, payload)`: `kind` an artifact type's
    /// leaf (`pull_request`, `comment`, `spec_finding`, `repo`, ...).
    pub async fn put(
        &self,
        ctx: &SecurityContext,
        items: Vec<(&str, String, Value)>,
    ) -> anyhow::Result<()> {
        let nodes = items
            .into_iter()
            .map(|(kind, instance_id, value)| {
                let type_id = gts::ALL_NODE_TYPES
                    .into_iter()
                    .find(|t| gts::resolve_listable_types(Some(kind)).contains(t))
                    .ok_or_else(|| anyhow::anyhow!("no artifact type {kind}"))?;
                Ok(GtsNode {
                    type_id,
                    instance_id,
                    value,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        self.0.upsert_nodes(ctx, &nodes).await
    }
}

/// No secrets: the rollups read none.
struct NoSecrets;

#[async_trait]
impl CredStoreClientV1 for NoSecrets {
    async fn get(
        &self,
        _ctx: &SecurityContext,
        _key: &SecretRef,
    ) -> Result<Option<GetSecretResponse>, CredStoreError> {
        Ok(None)
    }

    async fn put_opts(
        &self,
        _ctx: &SecurityContext,
        _key: &SecretRef,
        _value: SecretValue,
        _sharing: SharingMode,
        _precondition: WritePrecondition,
        _opts: WriteOptions,
    ) -> Result<(), CredStoreError> {
        Ok(())
    }

    async fn create_opts(
        &self,
        _ctx: &SecurityContext,
        _key: &SecretRef,
        _value: SecretValue,
        _sharing: SharingMode,
        _opts: WriteOptions,
    ) -> Result<(), CredStoreError> {
        Ok(())
    }
}
