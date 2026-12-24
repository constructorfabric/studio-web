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

/// An organization's export to one SIEM connection (ADR-0092 D13).
pub mod exports {
    use super::{DeriveEntityModel, Scopable, Uuid};
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "audit_exports")]
    #[secure(tenant_col = "organization", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub organization: Uuid,
        pub connection_id: Uuid,
        pub enabled: bool,
        /// The last `seq` of the chain delivered (or set aside).
        pub position: i64,
        pub delivered_total: i64,
        pub dead_letters: i64,
        /// Tries in a row that did not land.
        pub failures: i32,
        pub next_attempt_at: TimeDateTimeWithTimeZone,
        pub last_attempt_at: Option<TimeDateTimeWithTimeZone>,
        pub last_delivered_at: Option<TimeDateTimeWithTimeZone>,
        pub last_error: Option<String>,
        pub created_by: Uuid,
        pub created_at: TimeDateTimeWithTimeZone,
        pub updated_at: TimeDateTimeWithTimeZone,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("audit_exports has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

/// An event a receiver refused on its own, set aside by its export.
pub mod dead_letters {
    use super::{DeriveEntityModel, Scopable, Uuid};
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "audit_export_dead_letters")]
    #[secure(tenant_col = "organization", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub organization: Uuid,
        pub export_id: Uuid,
        pub seq: i64,
        pub event_id: String,
        pub error: String,
        pub at: TimeDateTimeWithTimeZone,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("audit_export_dead_letters has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

/// What a rule found over the trail (#1310).
pub mod alerts {
    use super::{DeriveEntityModel, Scopable, Uuid};
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "audit_alerts")]
    #[secure(tenant_col = "organization", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub organization: Uuid,
        /// The rule's id.
        pub rule: String,
        /// What the rule counted by: a person, a session.
        pub key: String,
        /// When the last event that tripped it happened.
        pub at: TimeDateTimeWithTimeZone,
        pub first_seq: i64,
        pub last_seq: i64,
        /// `[{seq, id}]`: the events that tripped it.
        #[sea_orm(column_type = "JsonBinary")]
        pub events: Json,
        pub summary: String,
        /// `open` or `resolved`.
        pub state: String,
        pub resolved_by: Option<Uuid>,
        pub resolved_at: Option<TimeDateTimeWithTimeZone>,
        pub note: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("audit_alerts has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

/// How far the rules have read an organization's chain.
pub mod alert_cursors {
    use super::{DeriveEntityModel, Scopable, Uuid};
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "audit_alert_cursors")]
    #[secure(tenant_col = "organization", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub organization: Uuid,
        pub seq: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("audit_alert_cursors has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

/// An organization's own alert rules.
pub mod alert_rules {
    use super::{DeriveEntityModel, Scopable, Uuid};
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "audit_alert_rules")]
    #[secure(tenant_col = "organization", no_owner, no_type, no_resource)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub organization: Uuid,
        #[sea_orm(column_type = "JsonBinary")]
        pub rules: Json,
        pub updated_by: Uuid,
        pub updated_at: TimeDateTimeWithTimeZone,
    }

    #[derive(Copy, Clone, Debug, EnumIter)]
    pub enum Relation {}

    impl RelationTrait for Relation {
        fn def(&self) -> RelationDef {
            unreachable!("audit_alert_rules has no relations")
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}
