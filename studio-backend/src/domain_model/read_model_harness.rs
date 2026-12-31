//! The read model of objects as a test of a kit's reads needs it, behind the
//! core's `assembly-tests` feature (`cf_studio_backend::assembly_tests`).
//!
//! A kit reads the model through the objects port, and what its reads cost
//! is the core's read model's statements and rows: a test of the two
//! together needs the core and the kit, which only the assembly links
//! (`studio-backend/assembly/tests/`). Never in a build of the binary.

use std::sync::Arc;

use toolkit::client_hub::ClientHub;
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::sea_orm_migration::MigratorTrait;
use toolkit_db::{ConnectOpts, DBProvider, connect_db};
use toolkit_security::SecurityContext;

use super::super::migrations::Migrator;
use super::super::port::{KitObjectsPort, Objects};
use super::super::service::DomainModelService;
use super::super::store::{DomainStore, InMemoryDomainStore};
use super::{DomainMirror, FillState, IndexedDomainStore, fill_tenant};
use crate::test_sql::{Recorder, Tally};

/// The model's store with its rows in a PostgreSQL database of its own (one
/// server per test process), its objects port on a ClientHub, and every
/// statement the rows' pool runs counted.
pub struct ReadModel {
    recorder: Recorder,
    hub: Arc<ClientHub>,
    inner: Arc<InMemoryDomainStore>,
    mirror: Arc<DomainMirror>,
    service: Arc<DomainModelService>,
}

impl ReadModel {
    /// A fresh database named after `name`, migrated, with the objects port
    /// over it ([`Self::hub`]).
    pub async fn new(name: &str) -> Self {
        let dsn = crate::test_pg::migrated_database(name, |dsn| async move {
            let conn = connect_db(&dsn, ConnectOpts::default())
                .await
                .unwrap_or_else(|e| panic!("connect to {dsn} failed: {e}"));
            run_migrations_for_testing(&conn, Migrator::migrations())
                .await
                .expect("run migrations");
        })
        .await;
        let (recorder, db) = Recorder::connect(&dsn).await;
        let mirror = Arc::new(DomainMirror::new(DBProvider::<anyhow::Error>::new(db).db()));
        let inner = Arc::new(InMemoryDomainStore::default());
        let service = Arc::new(DomainModelService::new(Arc::new(IndexedDomainStore::new(
            inner.clone(),
            mirror.clone(),
        ))));
        let hub = Arc::new(ClientHub::new());
        hub.register::<dyn studio_kit_ports::objects::OrgObjects>(Arc::new(KitObjectsPort(
            Arc::new(Objects(Arc::clone(&service))),
            None,
        )));
        Self {
            recorder,
            hub,
            inner,
            mirror,
            service,
        }
    }

    /// The ClientHub the objects port is on, for the kit's reads.
    pub fn hub(&self) -> Arc<ClientHub> {
        Arc::clone(&self.hub)
    }

    /// Fill `ctx`'s organization from the store into the rows, as its fill
    /// does once it completes: its reads then read the rows.
    pub async fn fill(&self, ctx: &SecurityContext) {
        let model = self.service.tenant_model(ctx).await.expect("model");
        fill_tenant(
            self.inner.as_ref() as &dyn DomainStore,
            &self.mirror,
            &FillState::default(),
            ctx,
            &model,
        )
        .await
        .expect("fill");
    }

    /// Forget the statements counted so far.
    pub fn clear(&self) {
        self.recorder.clear();
    }

    /// The statements counted since [`Self::clear`], and their rows.
    pub async fn tally(&self) -> Tally {
        self.recorder.tally().await
    }
}
