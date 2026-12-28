//! SeaORM entities for the identity gear's own database.
//!
//! Four tables. The data is GLOBAL (a person spans organizations), so every row
//! carries the platform-root tenant id and is scoped to it — toolkit-db's secure
//! runner requires a tenant scope, and "one shared partition = the root tenant"
//! is exactly our model. Primary keys are deterministic v5 UUIDs of the natural
//! key so an upsert targets the PK and the key itself is the uniqueness
//! constraint; the `user` id is a fresh v4, the Studio-owned identifier.

use uuid::Uuid;

/// The single partition every identity row lives in.
pub const ROOT_TENANT: Uuid = Uuid::from_u128(1);

/// Namespace for deterministic v5 keys. Stable across releases; never secret.
pub const KEY_NS: Uuid = Uuid::from_u128(0xcf57_0000_0000_5000_9000_0000_0000_0001);

pub fn login_id(provider: &str, subject: &str) -> Uuid {
    Uuid::new_v5(&KEY_NS, format!("login|{provider}|{subject}").as_bytes())
}
pub fn membership_id(user_id: Uuid, org_id: Uuid) -> Uuid {
    Uuid::new_v5(&KEY_NS, format!("membership|{user_id}|{org_id}").as_bytes())
}
pub fn alias_id(kind: &str, external_id: &str) -> Uuid {
    Uuid::new_v5(&KEY_NS, format!("alias|{kind}|{external_id}").as_bytes())
}

pub mod user {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_user")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub display_name: Option<String>,
        pub email: Option<String>,
        pub avatar_url: Option<String>,
        pub locale: Option<String>,
        /// The UI's own remembered choices, as a JSON object of short strings.
        ///
        /// TEXT rather than JSONB because this Model derives `Eq`, which
        /// `serde_json::Value` does not implement. Nothing here queries into
        /// the document — it is read whole and written whole — so the column
        /// type buys nothing that would pay for dropping the derive.
        pub ui_preferences: Option<String>,
        pub merged_into: Option<Uuid>,
        /// When the person last made a request, recorded at most every few
        /// minutes. `None` until they are seen after `m0005`.
        pub last_seen_at: Option<OffsetDateTime>,
        pub created_at: OffsetDateTime,
        pub updated_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod login {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_login")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of (provider, subject).
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub provider: String,
        pub subject: String,
        pub user_id: Uuid,
        pub verified: bool,
        pub linked_at: OffsetDateTime,
        /// The address the identity provider holds for this sign-in, as last
        /// read; `email_verified` says whether the provider vouches for it.
        pub email: Option<String>,
        pub email_verified: bool,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod membership {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_membership")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of (user_id, org_id).
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub user_id: Uuid,
        pub org_id: Uuid,
        pub role: String,
        /// `active` or `suspended` (ADR-0011 §2). A membership that is not
        /// active is still a membership: the row says the person belongs here
        /// and what they would hold if reinstated, while granting nothing
        /// meanwhile. Leaving deletes the row; suspension does not.
        pub status: String,
        pub source: String,
        pub created_at: OffsetDateTime,
        pub updated_at: OffsetDateTime,
        /// How the organization describes this person (company, department,
        /// title, manager). Org-scoped on purpose: see `m0005`.
        pub affiliation: Option<String>,
        pub department: Option<String>,
        pub title: Option<String>,
        pub reports_to: Option<Uuid>,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod avatar {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    /// A person's photo, one per person.
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_avatar")]
    #[secure(tenant_col = "tenant_id", resource_col = "user_id", no_owner, no_type)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub user_id: Uuid,
        pub tenant_id: Uuid,
        pub content_type: String,
        pub bytes: Vec<u8>,
        /// SHA-256 of `bytes`, hex; names the version a URL points at.
        pub digest: String,
        pub updated_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod alias {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_alias")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of (kind, external_id).
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub kind: String,
        pub external_id: String,
        pub user_id: Uuid,
        pub confidence: String,
        pub added_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod invitation {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    /// A pending membership: an organization, an address, a role, and a secret
    /// that turns them into one.
    ///
    /// The token is stored as a digest, never as itself, so a read of this
    /// table yields nothing usable (see `invitations::mint_token`).
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_invitation")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub org_id: Uuid,
        /// Normalized, and the only thing an acceptance is matched against.
        pub email: String,
        pub role: String,
        /// SHA-256 of the token. Unique, so a token identifies one invitation.
        pub token_digest: String,
        /// The person who sent it.
        pub invited_by: Uuid,
        pub created_at: OffsetDateTime,
        pub expires_at: OffsetDateTime,
        /// Set once, by the acceptance. Its presence is what makes an
        /// invitation single-use.
        pub accepted_at: Option<OffsetDateTime>,
        pub accepted_by: Option<Uuid>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod organization_request {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    /// A person asking to own an organization that does not exist yet
    /// (ADR-0051 §3). Its id is the id the organization gets on approval.
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_organization_request")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        /// The person, never a login (ADR-0025).
        pub requested_by: Uuid,
        pub name: String,
        pub note: String,
        /// `pending`, `approved`, `rejected` or `withdrawn`.
        pub status: String,
        pub decided_by: Option<Uuid>,
        pub decided_at: Option<OffsetDateTime>,
        pub reason: Option<String>,
        /// Set with `approved`: the organization the request became.
        pub organization_id: Option<Uuid>,
        pub created_at: OffsetDateTime,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

/// What a person did with one item of their inbox: done, or snoozed until a
/// time. The items themselves are not stored — they are read from the facts
/// (review requests, pull requests) every time — so a mark is all that is
/// theirs to keep.
pub mod inbox_mark {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_inbox_mark")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of `(user, item_key)`: one mark per item.
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub user_id: Uuid,
        pub item_key: String,
        /// `done` or `snoozed`.
        pub state: String,
        pub until: Option<OffsetDateTime>,
        pub updated_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

/// Hours a person is available in one week of one organization (#785).
pub mod capacity_availability {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_capacity_availability")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of `(org, person, week)`.
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub org_id: Uuid,
        /// `github:<login>` or a Studio person id.
        pub person: String,
        /// The week's Monday, `YYYY-MM-DD`.
        pub week: String,
        pub hours: f64,
        pub updated_by: String,
        pub updated_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

/// Hours of a person given to a project in one week (#785).
pub mod capacity_allocation {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_capacity_allocation")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of `(org, person, project, week)`.
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub org_id: Uuid,
        pub person: String,
        pub project_id: Uuid,
        pub week: String,
        pub hours: f64,
        pub updated_by: String,
        pub updated_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

/// A person's platform role (ADR-0081 §1).
pub mod platform_role {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_platform_role")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of `(person, role)`.
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub person_id: Uuid,
        pub role: String,
        pub granted_by: String,
        pub granted_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

/// A platform resource granted to one organization (ADR-0081 §2).
pub mod platform_grant {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_platform_grant")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of `(kind, resource, organization)`.
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub kind: String,
        pub resource: String,
        pub org_id: Uuid,
        pub granted_by: String,
        pub granted_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

/// One published version of an audience's terms (ADR-0081 §3).
pub mod terms {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_terms")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of `(audience, version)`.
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub audience: String,
        pub version: i32,
        pub title: String,
        pub body: String,
        pub published_by: String,
        pub published_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

/// The version of an audience's terms a person accepted in an organization
/// (ADR-0081 §3).
pub mod terms_acceptance {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_terms_acceptance")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// v5 of `(person, organization, audience)`: the latest accepted.
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        pub person_id: Uuid,
        pub org_id: Uuid,
        pub audience: String,
        pub version: i32,
        pub accepted_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

/// Who made a person a platform administrator inside Studio, and when
/// (`m0010`). The membership of the platform root is what makes them one; this
/// row only remembers the grant, so the list can say who gave it. An
/// administrator the installation's configuration names has none.
pub mod platform_admin_grant {
    use sea_orm::entity::prelude::*;
    use time::OffsetDateTime;
    use toolkit_db::secure::Scopable;
    use uuid::Uuid;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Scopable)]
    #[sea_orm(table_name = "identity_platform_admin_grant")]
    #[secure(tenant_col = "tenant_id", resource_col = "id", no_owner, no_type)]
    pub struct Model {
        /// The person made an administrator: one grant per person.
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
        pub tenant_id: Uuid,
        /// The person who granted it.
        pub granted_by: String,
        pub granted_at: OffsetDateTime,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}
