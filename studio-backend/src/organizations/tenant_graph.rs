//! A deleted project's graph, offboarded through the graph-storage gear
//! ([`super::tenant_delete::ProjectGraphs`]).
//!
//! graph-storage keys every node, edge and type by tenant. A project is a
//! tenant of its own, so what was written in its tenant outlives the project
//! unless the gear is told to offboard it (`GraphStorageClientV1::
//! offboard_tenant`). The gear accepts that only for a tenant the platform
//! has marked deleted (`TENANT_NOT_DELETED` otherwise) and only from a caller
//! granted the tenant's `offboard` permission. Its first call fences the
//! tenant and the gear's worker deletes the rows in batches in the
//! background, finishing whether or not anybody asks again; a repeated call
//! is safe and answers the same record. So one call per deletion is enough,
//! and there is nothing to loop on: asking again only reads the record.
//!
//! Asked as Studio (the organizations gear's service subject) with the
//! project as its home: the PDP clamps a service to its home tenant, and the
//! home is the tenant offboarded.

use std::sync::Arc;

use async_trait::async_trait;
use graph_storage_sdk::GraphStorageClientV1;
use graph_storage_sdk::models::{OffboardRequest, TenantOffboarding};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::tenant_delete::{GraphRemoval, ProjectGraphs};

/// The graph-storage client, as offboarding asks it.
pub struct GraphStorageOffboarding {
    pub client: Arc<dyn GraphStorageClientV1>,
}

/// Studio, acting in `project`.
fn as_studio_in(project: Uuid) -> anyhow::Result<SecurityContext> {
    SecurityContext::builder()
        .subject_id(super::logo::SERVICE_SUBJECT_ID)
        .subject_type("service")
        .subject_tenant_id(project)
        .token_scopes(vec!["*".to_owned()])
        .build()
        .map_err(|e| anyhow::anyhow!("cannot build Studio's context: {e}"))
}

/// The record, as counts.
pub(crate) fn removal_of(record: &TenantOffboarding) -> GraphRemoval {
    GraphRemoval {
        complete: record.is_complete(),
        nodes: record.removed.nodes,
        edges: record.removed.edges,
        types: record.removed.types,
        rows: record.removed.total(),
        failures: record.failures,
    }
}

#[async_trait]
impl ProjectGraphs for GraphStorageOffboarding {
    async fn offboard(&self, project: Uuid) -> anyhow::Result<GraphRemoval> {
        let ctx = as_studio_in(project)?;
        let record = self
            .client
            .offboard_tenant(&ctx, project, OffboardRequest::default())
            .await
            .map_err(|e| anyhow::anyhow!("graph-storage: {}", crate::graph_error::explain(&e)))?;
        Ok(removal_of(&record))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::Mutex;

    use graph_storage_sdk::models::{
        DeleteOutcome, EdgeKey, GraphRevision, GtsTypeId, IngestOutcome, IngestRequest,
        NeighborhoodRequest, NodeCount, NodeKey, NodeRow, NodeView, OffboardingCounts, Page,
        RegisteredType, SearchRequest, SearchResponse, TraversalResponse, TraverseRequest,
        TypeQuery, TypeRecord, TypeRegistration, TypeRegistrationOptions,
    };
    use time::OffsetDateTime;
    use toolkit_canonical_errors::CanonicalError;

    use super::*;

    const PROJECT: Uuid = Uuid::from_u128(0x101);

    fn record(complete: bool) -> TenantOffboarding {
        let mut removed = OffboardingCounts::default();
        removed.nodes = 7;
        removed.edges = 3;
        removed.types = 2;
        removed.meta = 1;
        TenantOffboarding {
            tenant_id: PROJECT,
            deletion_generation: None,
            fenced_at: OffsetDateTime::UNIX_EPOCH,
            completed_at: complete.then_some(OffsetDateTime::UNIX_EPOCH),
            removed,
            failures: 0,
            last_failure: None,
        }
    }

    /// Answers `offboard_tenant` with a record, or refuses; remembers who
    /// asked for which tenant. Every other method is not asked.
    struct Offboards {
        asked: Mutex<Vec<(Uuid, Option<String>, Uuid)>>,
        refuse: bool,
    }

    #[async_trait]
    impl GraphStorageClientV1 for Offboards {
        async fn offboard_tenant(
            &self,
            ctx: &SecurityContext,
            tenant: Uuid,
            _: OffboardRequest,
        ) -> Result<TenantOffboarding, CanonicalError> {
            self.asked.lock().unwrap().push((
                ctx.subject_tenant_id(),
                ctx.subject_type().map(str::to_owned),
                tenant,
            ));
            if self.refuse {
                return Err(CanonicalError::service_unavailable()
                    .with_detail("the database is down")
                    .create());
            }
            Ok(record(false))
        }

        async fn register_types_with(
            &self,
            _: &SecurityContext,
            _: Vec<TypeRegistration>,
            _: TypeRegistrationOptions,
        ) -> Result<Vec<RegisteredType>, CanonicalError> {
            unimplemented!()
        }
        async fn get_type(
            &self,
            _: &SecurityContext,
            _: &GtsTypeId,
        ) -> Result<TypeRecord, CanonicalError> {
            unimplemented!()
        }
        async fn list_types(
            &self,
            _: &SecurityContext,
            _: TypeQuery,
        ) -> Result<Page<TypeRecord>, CanonicalError> {
            unimplemented!()
        }
        async fn ingest(
            &self,
            _: &SecurityContext,
            _: IngestRequest,
        ) -> Result<IngestOutcome, CanonicalError> {
            unimplemented!()
        }
        async fn delete_node(
            &self,
            _: &SecurityContext,
            _: &NodeKey,
        ) -> Result<DeleteOutcome, CanonicalError> {
            unimplemented!()
        }
        async fn delete_edge(
            &self,
            _: &SecurityContext,
            _: &EdgeKey,
        ) -> Result<DeleteOutcome, CanonicalError> {
            unimplemented!()
        }
        async fn get_node(
            &self,
            _: &SecurityContext,
            _: &NodeKey,
            _: Option<u32>,
        ) -> Result<NodeView, CanonicalError> {
            unimplemented!()
        }
        async fn project_nodes(
            &self,
            _: &SecurityContext,
            _: &[String],
            _: toolkit_odata::ODataQuery,
        ) -> Result<toolkit_odata::Page<NodeRow>, CanonicalError> {
            unimplemented!()
        }
        async fn count_nodes(
            &self,
            _: &SecurityContext,
            _: &[String],
            _: toolkit_odata::ODataQuery,
        ) -> Result<NodeCount, CanonicalError> {
            unimplemented!()
        }
        async fn search(
            &self,
            _: &SecurityContext,
            _: SearchRequest,
        ) -> Result<SearchResponse, CanonicalError> {
            unimplemented!()
        }
        async fn traverse(
            &self,
            _: &SecurityContext,
            _: TraverseRequest,
        ) -> Result<TraversalResponse, CanonicalError> {
            unimplemented!()
        }
        async fn neighborhood(
            &self,
            _: &SecurityContext,
            _: NeighborhoodRequest,
        ) -> Result<TraversalResponse, CanonicalError> {
            unimplemented!()
        }
        async fn revision(&self, _: &SecurityContext) -> Result<GraphRevision, CanonicalError> {
            unimplemented!()
        }
    }

    #[tokio::test]
    async fn the_project_tenant_is_offboarded_as_studio_and_its_record_counted() {
        let client = Arc::new(Offboards {
            asked: Mutex::default(),
            refuse: false,
        });
        let port = GraphStorageOffboarding {
            client: client.clone(),
        };
        let removal = port.offboard(PROJECT).await.unwrap();
        assert_eq!(
            removal,
            GraphRemoval {
                complete: false,
                nodes: 7,
                edges: 3,
                types: 2,
                rows: 13,
                failures: 0
            }
        );
        assert_eq!(
            *client.asked.lock().unwrap(),
            vec![(PROJECT, Some("service".to_owned()), PROJECT)]
        );
        assert!(removal_of(&record(true)).complete);
    }

    #[tokio::test]
    async fn a_refusal_is_an_error_naming_graph_storage() {
        let port = GraphStorageOffboarding {
            client: Arc::new(Offboards {
                asked: Mutex::default(),
                refuse: true,
            }),
        };
        let error = port.offboard(PROJECT).await.unwrap_err();
        assert!(format!("{error:#}").contains("graph-storage"), "{error:#}");
    }
}
