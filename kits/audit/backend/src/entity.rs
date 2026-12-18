//! The store's tables (ADR-0092 D7, D8). The schema is the migration's
//! (`migrations.rs`); these are the rows the store reads and writes through
//! toolkit-db's secure queries.
//!
//! `audit_events` and `audit_chain_heads` are scoped by organization, the
//! chain an event belongs to: the platform's own events are a chain of their
//! own, under the platform's root. `audit_months` is the store's own index of
//! the months it has kept events in; inserting one makes its partition.

use sea_orm::entity::prelude::*;
use toolkit_db::secure::Scopable;
use uuid::Uuid;

pub mod events {
    use super::{DeriveEntityModel, Scopable, Uuid};
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "audit_events")]
    #[secure(tenant_col = "organization", no_owner, no_type, no_resource)]
    pub struct Model {
        /// The event's own id (UUIDv7): a resent event is absorbed by it.
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        /// When it happened; the partition key, so part of the key.
        #[sea_orm(primary_key, auto_increment = false)]
        pub at: TimeDateTimeWithTimeZone,
        /// The chain: the organization the event is filed under.
        pub organization: Uuid,
        /// Gapless within the organization.
        pub seq: i64,
        /// SHA-256 of the previous event's hash and this event's canonical
        /// JSON (`chain::link`).
        pub hash: String,
        pub tenant: Uuid,
        /// The canonical person (ADR-0025), when the recorder resolved one.
        pub person: Option<String>,
        pub actor: Uuid,
        pub gear: String,
        pub action: String,
        pub outcome: String,
        /// The event as kept and hashed: its fields, `organization`, `person`
        /// and `seq`.
        #[sea_orm(column_type = "JsonBinary")]
        pub event: Json,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("audit_events has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod heads {
    use super::{DeriveEntityModel, Scopable, Uuid};
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "audit_chain_heads")]
    #[secure(tenant_col = "organization", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub organization: Uuid,
        /// The last `seq` kept for the organization; 0 before its first.
        pub seq: i64,
        /// That event's hash; `chain::GENESIS` before the first.
        pub hash: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("audit_chain_heads has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod months {
    use super::{DeriveEntityModel, Scopable};
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "audit_months")]
    #[secure(unrestricted)]
    pub struct Model {
        /// The first day of a month the store has kept an event in.
        #[sea_orm(primary_key, auto_increment = false)]
        pub month: TimeDate,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("audit_months has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}
