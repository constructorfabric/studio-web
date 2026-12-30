//! The owner grant as a projection of membership (ADR-0040), on Postgres.
//!
//! What these guard is the seam the two past bugs came through: a grant and a
//! membership written on different keys, and a grant written by somebody other
//! than the gear that owns the membership. Account-management is an in-memory
//! document store here, because the grant's whole life is a read-modify-write
//! of one tenant-metadata document.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use account_management_sdk::{
    AccountManagementClient, CreateTenantRequest, IdpNewUser, IdpServiceAccountCredentials,
    IdpServiceAccountSummary, IdpUser, IdpUserPatch, ListUsersQuery, MetadataEntry, Tenant,
    TenantId, TenantStatus, UpdateTenantRequest, UpsertMetadataRequest,
};
use async_trait::async_trait;
use gts::GtsTypeId;
use serde_json::{Value, json};
use time::OffsetDateTime;
use toolkit_canonical_errors::CanonicalError;
use toolkit_db::migration_runner::run_migrations_for_testing;
use toolkit_db::sea_orm_migration::MigratorTrait;
use toolkit_db::{ConnectOpts, DBProvider, connect_db};
use toolkit_odata::{ODataQuery, Page};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::migrations::Migrator;
use super::rest::UserProfileError;
use super::service::{IdentityService, LoginView};
use super::store::{IdentityStore, PgStore};

/// Account-management as far as the access config needs it: tenants that
/// exist, and one metadata document per tenant.
#[derive(Default)]
struct Documents {
    docs: Mutex<HashMap<Uuid, (Value, i64)>>,
    next_concurrent_write: Mutex<Option<Value>>,
}

impl Documents {
    fn grants(&self, org: Uuid) -> Vec<Value> {
        self.docs
            .lock()
            .unwrap()
            .get(&org)
            .and_then(|(doc, _)| doc.get("grants").cloned())
            .and_then(|g| g.as_array().cloned())
            .unwrap_or_default()
    }

    fn put(&self, org: Uuid, doc: Value) {
        let mut docs = self.docs.lock().unwrap();
        let version = docs.get(&org).map_or(1, |(_, version)| version + 1);
        docs.insert(org, (doc, version));
    }

    fn owner_keys(&self, org: Uuid) -> Vec<String> {
        self.grants(org)
            .iter()
            .filter(|g| g["roleKey"] == "owner" && g["scopeType"] == "org")
            .map(|g| g["subjectId"].as_str().unwrap().to_owned())
            .collect()
    }
}

fn entry((value, version): (Value, i64)) -> MetadataEntry {
    MetadataEntry::new(
        GtsTypeId::new(crate::access_config::ACCESS_METADATA_TYPE),
        value,
        OffsetDateTime::now_utc(),
        version,
    )
}

#[async_trait]
impl AccountManagementClient for Documents {
    async fn create_tenant(
        &self,
        _: &SecurityContext,
        _: CreateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn get_tenant(&self, _: &SecurityContext, id: Uuid) -> Result<Tenant, CanonicalError> {
        let now = OffsetDateTime::now_utc();
        Ok(Tenant {
            id: TenantId(id),
            name: "Acme".to_owned(),
            status: TenantStatus::Active,
            tenant_type: None,
            parent_id: None,
            self_managed: false,
            depth: 1,
            child_count: 0,
            created_at: now,
            updated_at: now,
            deleted_at: None,
        })
    }
    async fn list_children(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<Tenant>, CanonicalError> {
        unimplemented!()
    }
    async fn update_tenant(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: UpdateTenantRequest,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn suspend_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn unsuspend_tenant(
        &self,
        _: &SecurityContext,
        _: Uuid,
    ) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn delete_tenant(&self, _: &SecurityContext, _: Uuid) -> Result<Tenant, CanonicalError> {
        unimplemented!()
    }
    async fn create_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: IdpNewUser,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!()
    }
    async fn get_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!()
    }
    async fn list_users(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: ListUsersQuery,
    ) -> Result<Page<IdpUser>, CanonicalError> {
        unimplemented!()
    }
    async fn delete_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
    ) -> Result<(), CanonicalError> {
        unimplemented!()
    }
    async fn update_user(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: Uuid,
        _: IdpUserPatch,
    ) -> Result<IdpUser, CanonicalError> {
        unimplemented!()
    }
    async fn create_service_account(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: String,
        _: Vec<String>,
    ) -> Result<IdpServiceAccountCredentials, CanonicalError> {
        unimplemented!()
    }
    async fn list_service_accounts(
        &self,
        _: &SecurityContext,
        _: Uuid,
    ) -> Result<Vec<IdpServiceAccountSummary>, CanonicalError> {
        unimplemented!()
    }
    async fn rotate_service_account_secret(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &str,
    ) -> Result<IdpServiceAccountCredentials, CanonicalError> {
        unimplemented!()
    }
    async fn revoke_service_account(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &str,
    ) -> Result<(), CanonicalError> {
        unimplemented!()
    }
    async fn get_metadata(
        &self,
        _: &SecurityContext,
        tenant: Uuid,
        _: GtsTypeId,
    ) -> Result<MetadataEntry, CanonicalError> {
        self.docs
            .lock()
            .unwrap()
            .get(&tenant)
            .cloned()
            .map(entry)
            .ok_or_else(|| {
                UserProfileError::not_found("no access config")
                    .with_resource(tenant.to_string())
                    .create()
            })
    }
    async fn resolve_metadata(
        &self,
        _: &SecurityContext,
        tenant: Uuid,
        _: GtsTypeId,
    ) -> Result<Option<MetadataEntry>, CanonicalError> {
        Ok(self.docs.lock().unwrap().get(&tenant).cloned().map(entry))
    }
    async fn list_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &ODataQuery,
    ) -> Result<Page<MetadataEntry>, CanonicalError> {
        unimplemented!()
    }
    async fn upsert_metadata(
        &self,
        _: &SecurityContext,
        tenant: Uuid,
        request: UpsertMetadataRequest,
    ) -> Result<MetadataEntry, CanonicalError> {
        let mut docs = self.docs.lock().unwrap();
        let mut version = docs.get(&tenant).map_or(0, |(_, version)| *version);
        if let Some(concurrent) = self.next_concurrent_write.lock().unwrap().take() {
            version += 1;
            docs.insert(tenant, (concurrent, version));
        }
        if request
            .expected_version
            .is_some_and(|expected| expected != version)
        {
            return Err(UserProfileError::aborted("access config changed")
                .with_reason("METADATA_VERSION_MISMATCH")
                .create());
        }
        let written = (request.value, version + 1);
        docs.insert(tenant, written.clone());
        Ok(entry(written))
    }
    async fn delete_metadata(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: GtsTypeId,
    ) -> Result<(), CanonicalError> {
        unimplemented!()
    }
}

async fn service() -> (IdentityService, Arc<PgStore>, Arc<Documents>) {
    let dsn = crate::test_pg::migrated_database("studio_user_grants", |dsn| async move {
        let db = connect_db(&dsn, ConnectOpts::default())
            .await
            .expect("connect");
        run_migrations_for_testing(&db, Migrator::migrations())
            .await
            .expect("run migrations");
    })
    .await;
    let db = connect_db(
        &dsn,
        ConnectOpts {
            max_conns: Some(1),
            min_conns: Some(1),
            ..Default::default()
        },
    )
    .await
    .expect("connect");
    let store = Arc::new(PgStore::new(Arc::new(DBProvider::<anyhow::Error>::new(db))));
    let am = Arc::new(Documents::default());
    let service = IdentityService::new(store.clone(), am.clone());
    (service, store, am)
}

fn caller(subject: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(subject)
        .subject_type("user")
        .subject_tenant_id(Uuid::from_u128(1))
        .token_scopes(vec!["studio".into()])
        .bearer_token("t0ken".to_string())
        .build()
        .unwrap()
}

/// A person with two sign-in methods: the one that created them, and a second
/// linked afterwards. Returns the person id.
async fn person_with_two_logins(
    service: &IdentityService,
    store: &PgStore,
    first: Uuid,
    second: Uuid,
) -> String {
    let person = service
        .resolve_or_provision("keycloak", &first.to_string(), None, None, true)
        .await
        .unwrap();
    store
        .upsert_login(&LoginView {
            provider: "keycloak".to_owned(),
            subject: second.to_string(),
            user_id: person.clone(),
            verified: true,
            linked_at_epoch_ms: 2_000,
            email: None,
            email_verified: false,
        })
        .await
        .unwrap();
    person
}

#[tokio::test]
async fn a_grant_key_set_leads_with_the_person_and_keeps_every_login() {
    let (service, store, _) = service().await;
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let person = person_with_two_logins(&service, &store, first, second).await;

    let keys = service.grant_keys_of(&second.to_string()).await.unwrap();
    assert_eq!(keys[0], person, "the person is the key a grant names");
    assert!(keys.contains(&first.to_string()));
    assert!(keys.contains(&second.to_string()));

    // Nobody provisioned: the subject is its own answer, and nothing is minted.
    let stranger = Uuid::new_v4().to_string();
    assert_eq!(
        service.grant_keys_of(&stranger).await.unwrap(),
        vec![stranger.clone()]
    );
    assert!(
        service
            .resolve_subject("keycloak", &stranger)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn creating_an_organization_grants_the_person_not_the_login() {
    let (service, store, am) = service().await;
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let person = person_with_two_logins(&service, &store, first, second).await;
    let org = Uuid::new_v4();

    service
        .record_creation(&caller(first), &first.to_string(), org)
        .await
        .unwrap();

    assert_eq!(am.owner_keys(org), vec![person.clone()]);
    let membership = store.memberships_of(&person).await.unwrap();
    assert_eq!(membership.len(), 1);
    assert_eq!(membership[0].role, "owner");
    // Whichever way the creator signs in, they may dispose of it and
    // administer it: the grant is on the person.
    assert!(service.may_dispose(&caller(second), org).await);
    assert!(
        service
            .may_administer(&caller(second), org, "people.manage")
            .await
    );
    // And somebody else may not.
    assert!(!service.may_dispose(&caller(Uuid::new_v4()), org).await);
}

/// Finishing an organization's creation is its creator's alone, and never
/// raises a membership: a member who names the organization is refused and
/// stays a member, without a grant; a suspended creator stays suspended; the
/// creator finishes the owner grant a failed first attempt left.
#[tokio::test]
async fn resuming_a_creation_is_for_its_creator_and_never_raises_a_membership() {
    let (service, store, am) = service().await;
    let org = Uuid::new_v4();
    let creator = Uuid::new_v4();
    service
        .record_creation(&caller(creator), &creator.to_string(), org)
        .await
        .unwrap();
    let owner = service
        .resolve_subject("keycloak", &creator.to_string())
        .await
        .unwrap()
        .expect("the creator");

    // A member of the organization, added the ordinary way.
    let member = Uuid::new_v4();
    service
        .record_assignment(
            &caller(creator),
            &member.to_string(),
            org,
            "member",
            Some("Mia"),
            None,
        )
        .await
        .unwrap();
    let person = service
        .resolve_subject("keycloak", &member.to_string())
        .await
        .unwrap()
        .expect("the member");
    assert!(
        !service
            .resume_creation(&caller(member), &member.to_string(), org)
            .await
            .unwrap(),
        "a member resumed somebody else's creation"
    );
    let kept = store.memberships_of(&person).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (kept[0].role.as_str(), kept[0].status.as_str()),
        ("member", "active")
    );
    assert_eq!(am.owner_keys(org), vec![owner.clone()]);

    // Somebody with no membership there at all, and a login never seen.
    let stranger = Uuid::new_v4();
    assert!(
        !service
            .resume_creation(&caller(stranger), &stranger.to_string(), org)
            .await
            .unwrap()
    );
    assert!(
        service
            .resolve_subject("keycloak", &stranger.to_string())
            .await
            .unwrap()
            .is_none(),
        "a refused resume provisioned somebody"
    );

    // The creator, whose first attempt stopped before the grant: finished.
    am.put(org, json!({ "model": "roles", "roles": [], "grants": [] }));
    assert!(
        service
            .resume_creation(&caller(creator), &creator.to_string(), org)
            .await
            .unwrap()
    );
    assert_eq!(am.owner_keys(org), vec![owner.clone()]);

    // A creator suspended since is not made active, nor granted, again.
    let mut standing = store.memberships_of(&owner).await.unwrap().pop().unwrap();
    standing.status = "suspended".into();
    store.upsert_membership(&standing).await.unwrap();
    am.put(org, json!({ "model": "roles", "roles": [], "grants": [] }));
    assert!(
        !service
            .resume_creation(&caller(creator), &creator.to_string(), org)
            .await
            .unwrap()
    );
    assert_eq!(
        store.memberships_of(&owner).await.unwrap()[0].status,
        "suspended"
    );
    assert!(am.owner_keys(org).is_empty());
}

#[tokio::test]
async fn owner_sync_keeps_a_grant_saved_concurrently() {
    let am = Documents::default();
    let org = Uuid::new_v4();
    am.put(org, json!({ "model": "roles", "roles": [], "grants": [] }));
    let concurrent = json!({
        "subjectType": "member", "subjectId": "editor", "roleKey": "editor", "scopeType": "org",
    });
    *am.next_concurrent_write.lock().unwrap() = Some(json!({
        "model": "roles", "roles": crate::access_config::default_roles(), "grants": [concurrent],
    }));
    crate::access_config::set_owner_grant(
        &am,
        &caller(Uuid::new_v4()),
        org,
        "Acme",
        &crate::access_config::GrantSubject {
            key: "owner",
            name: "Owner",
            legacy_keys: &[],
        },
        true,
    )
    .await
    .unwrap();
    assert_eq!(am.owner_keys(org), vec!["owner"]);
    assert!(am.grants(org).contains(&concurrent));
}

#[tokio::test]
async fn the_access_editor_refuses_a_write_racing_a_grant_change() {
    let am = Documents::default();
    let org = Uuid::new_v4();
    let ctx = caller(Uuid::new_v4());
    let initial = json!({
        "model": "tenant", "roles": crate::access_config::default_roles(),
        "grants": [{
            "subjectType": "member", "subjectId": "owner", "roleKey": "owner", "scopeType": "org",
        }],
    });
    am.put(org, initial.clone());
    let mut concurrent = initial.clone();
    concurrent["grants"].as_array_mut().unwrap().push(json!({
        "subjectType": "member", "subjectId": "reader", "roleKey": "viewer", "scopeType": "org",
    }));
    *am.next_concurrent_write.lock().unwrap() = Some(concurrent.clone());
    let mut draft = initial;
    draft["model"] = json!("roles");

    let first = crate::organizations::save_access_document(&am, &ctx, org, 1, draft.clone()).await;
    assert!(matches!(
        first,
        Err(crate::organizations::AccessChangeError::Stale)
    ));
    let second = crate::organizations::save_access_document(&am, &ctx, org, 1, draft).await;
    assert!(matches!(
        second,
        Err(crate::organizations::AccessChangeError::Stale)
    ));
    let stored = am
        .get_metadata(
            &ctx,
            org,
            GtsTypeId::new(crate::access_config::ACCESS_METADATA_TYPE),
        )
        .await
        .unwrap();
    assert_eq!(stored.version, 2);
    assert_eq!(stored.value, concurrent);
}

#[tokio::test]
async fn an_administrative_grant_requires_active_membership() {
    let (service, store, am) = service().await;
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let person = person_with_two_logins(&service, &store, first, second).await;
    let org = Uuid::new_v4();
    am.put(org, json!({
        "model": "roles", "roles": crate::access_config::default_roles(), "grants": [
            { "subjectType": "member", "subjectId": person, "roleKey": "admin", "scopeType": "org" },
        ],
    }));
    let ctx = caller(second);
    assert!(!service.may_administer(&ctx, org, "people.manage").await);
    service
        .record_membership(&person, &org.to_string(), "member", "test")
        .await
        .unwrap();
    assert!(service.may_administer(&ctx, org, "people.manage").await);

    let mut membership = store.memberships_of(&person).await.unwrap().pop().unwrap();
    membership.status = "suspended".into();
    store.upsert_membership(&membership).await.unwrap();
    assert!(!service.may_administer(&ctx, org, "people.manage").await);
}

#[tokio::test]
async fn a_demotion_takes_the_grant_from_the_person_and_from_every_login() {
    let (service, store, am) = service().await;
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let person = person_with_two_logins(&service, &store, first, second).await;
    let org = Uuid::new_v4();
    // What the older writers left: an owner grant on each login.
    am.put(
        org,
        json!({ "model": "tenant", "roles": [], "grants": [
            { "subjectType": "member", "subjectId": first.to_string(), "roleKey": "owner", "scopeType": "org" },
            { "subjectType": "member", "subjectId": second.to_string(), "roleKey": "owner", "scopeType": "org" },
            { "subjectType": "member", "subjectId": "somebody-else", "roleKey": "owner", "scopeType": "org" },
        ]}),
    );

    // Promote: the login grants fold into one on the person.
    service
        .sync_owner_grant(&caller(first), &person, org, true)
        .await
        .unwrap();
    let mut keys = am.owner_keys(org);
    keys.sort();
    let mut expected = vec![person.clone(), "somebody-else".to_owned()];
    expected.sort();
    assert_eq!(keys, expected);

    // Demote: nothing of theirs is left; nobody else's grant is touched.
    service
        .sync_owner_grant(&caller(first), &person, org, false)
        .await
        .unwrap();
    assert_eq!(am.owner_keys(org), vec!["somebody-else".to_owned()]);
}

#[tokio::test]
async fn an_assignment_writes_the_membership_and_the_grant_in_one_call() {
    let (service, store, am) = service().await;
    let org = Uuid::new_v4();
    let subject = Uuid::new_v4();

    service
        .record_assignment(
            &caller(Uuid::new_v4()),
            &subject.to_string(),
            org,
            "owner",
            Some("Ada"),
            None,
        )
        .await
        .unwrap();
    let person = service
        .resolve_subject("keycloak", &subject.to_string())
        .await
        .unwrap()
        .expect("provisioned by the assignment");
    assert_eq!(am.owner_keys(org), vec![person.clone()]);
    assert_eq!(am.grants(org)[0]["subjectName"], "Ada");

    // Re-assigned as a member: the row and the grant agree again.
    service
        .record_assignment(
            &caller(Uuid::new_v4()),
            &subject.to_string(),
            org,
            "member",
            None,
            None,
        )
        .await
        .unwrap();
    assert!(am.owner_keys(org).is_empty());
    assert_eq!(
        store.memberships_of(&person).await.unwrap()[0].role,
        "member"
    );
}

#[tokio::test]
async fn the_platform_root_never_gets_a_grant() {
    let (service, _, am) = service().await;
    let root = super::service::PLATFORM_ROOT_TENANT_ID;
    service
        .record_assignment(
            &caller(Uuid::new_v4()),
            &Uuid::new_v4().to_string(),
            root,
            "owner",
            None,
            None,
        )
        .await
        .unwrap();
    assert!(
        am.grants(root).is_empty(),
        "a document on the root is inherited by every organization"
    );
}

#[tokio::test]
async fn the_rekey_points_login_grants_at_their_person_once() {
    let (service, store, am) = service().await;
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let person = person_with_two_logins(&service, &store, first, second).await;
    let org = Uuid::new_v4();
    service
        .record_membership(&person, &org.to_string(), "member", "manual")
        .await
        .unwrap();
    am.put(
        org,
        json!({ "model": "roles", "roles": [], "grants": [
            { "id": "a", "subjectType": "member", "subjectId": first.to_string(), "roleKey": "editor", "scopeType": "project", "scopeId": "p1" },
            { "id": "b", "subjectType": "member", "subjectId": second.to_string(), "roleKey": "editor", "scopeType": "project", "scopeId": "p1" },
            { "id": "c", "subjectType": "member", "subjectId": second.to_string(), "roleKey": "viewer", "scopeType": "org" },
            { "id": "d", "subjectType": "member", "subjectId": "nobody-knows-me", "roleKey": "viewer", "scopeType": "org" },
            { "id": "e", "subjectType": "team", "subjectId": first.to_string(), "roleKey": "viewer", "scopeType": "org" },
        ]}),
    );

    let report = service.rekey_all_grants(&caller(first)).await.unwrap();
    assert_eq!(report.organizations, 1);
    assert_eq!(report.failed, 0);
    // Three rewritten, and the two project grants became one.
    assert_eq!(report.rewritten, 4);
    let ids: Vec<(String, String)> = am
        .grants(org)
        .iter()
        .map(|g| {
            (
                g["id"].as_str().unwrap().to_owned(),
                g["subjectId"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        ids,
        vec![
            ("a".to_owned(), person.clone()),
            ("c".to_owned(), person.clone()),
            ("d".to_owned(), "nobody-knows-me".to_owned()),
            ("e".to_owned(), first.to_string()),
        ]
    );

    let again = service.rekey_all_grants(&caller(first)).await.unwrap();
    assert_eq!(again.rewritten, 0, "a second run rewrites nothing");
}

#[tokio::test]
async fn a_merge_carries_the_grants_that_named_the_merged_person() {
    let (service, store, am) = service().await;
    let from = service
        .resolve_or_provision("keycloak", &Uuid::new_v4().to_string(), None, None, true)
        .await
        .unwrap();
    let into = service
        .resolve_or_provision("keycloak", &Uuid::new_v4().to_string(), None, None, true)
        .await
        .unwrap();
    let org = Uuid::new_v4();
    service
        .record_membership(&from, &org.to_string(), "owner", "manual")
        .await
        .unwrap();
    service
        .sync_owner_grant(&caller(Uuid::new_v4()), &from, org, true)
        .await
        .unwrap();

    let result = service
        .merge_with_grants(&caller(Uuid::new_v4()), &from, &into)
        .await
        .unwrap();
    assert_eq!(result.grants_moved, 1);
    assert_eq!(am.owner_keys(org), vec![into.clone()]);
    assert_eq!(store.memberships_of(&into).await.unwrap()[0].role, "owner");
}

#[tokio::test]
async fn an_approved_request_makes_the_person_who_asked_the_owner_not_the_administrator() {
    let (service, store, am) = service().await;
    let (asker, admin) = (Uuid::new_v4(), Uuid::new_v4());

    let request = service
        .file_org_request(&caller(asker), "Acme", "we build rockets")
        .await
        .unwrap()
        .unwrap();
    let org = request.id;
    let settled = service
        .settle_org_approval(&caller(admin), request.id, org)
        .await
        .unwrap()
        .unwrap();

    let person = service
        .resolve_subject("keycloak", &asker.to_string())
        .await
        .unwrap()
        .unwrap();
    let decider = service
        .resolve_subject("keycloak", &admin.to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.status, "approved");
    assert_eq!(settled.organization_id, Some(org));
    assert_eq!(settled.decided_by.as_deref(), Some(decider.as_str()));
    assert_eq!(am.owner_keys(org), vec![person.clone()]);
    let memberships = store.memberships_of(&person).await.unwrap();
    assert_eq!(memberships.len(), 1);
    assert_eq!(memberships[0].role, "owner");
    assert_eq!(memberships[0].source, "request");
    assert!(store.memberships_of(&decider).await.unwrap().is_empty());
    assert_eq!(
        service.self_made_ownerships(&caller(asker)).await.unwrap(),
        1
    );

    // Approving again is how a half-finished approval is finished; on a
    // finished one it changes nothing.
    let again = service
        .settle_org_approval(&caller(admin), request.id, org)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.status, "approved");
    assert_eq!(store.memberships_of(&person).await.unwrap().len(), 1);
    // And it can never become a second organization.
    assert!(
        service
            .settle_org_approval(&caller(admin), request.id, Uuid::new_v4())
            .await
            .unwrap()
            .is_err()
    );
}

#[tokio::test]
async fn a_person_has_one_pending_request_and_only_they_may_withdraw_it() {
    use super::org_requests::RequestRefusal;

    let (service, _, _) = service().await;
    let (asker, other) = (Uuid::new_v4(), Uuid::new_v4());

    let first = service
        .file_org_request(&caller(asker), "Acme", "")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        service
            .file_org_request(&caller(asker), "Acme again", "")
            .await
            .unwrap(),
        Err(RequestRefusal::AlreadyPending(first.id))
    );
    // Somebody else's request is not there, as far as they can tell.
    assert_eq!(
        service
            .withdraw_org_request(&caller(other), first.id)
            .await
            .unwrap(),
        Err(RequestRefusal::NotFound)
    );
    let withdrawn = service
        .withdraw_org_request(&caller(asker), first.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(withdrawn.status, "withdrawn");

    // Withdrawn, a new one may be filed; rejected, it cannot be approved.
    let second = service
        .file_org_request(&caller(asker), "Acme", "")
        .await
        .unwrap()
        .unwrap();
    let rejected = service
        .reject_org_request(&caller(other), second.id, Some("not a company"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rejected.status, "rejected");
    assert_eq!(rejected.reason.as_deref(), Some("not a company"));
    assert_eq!(
        service
            .settle_org_approval(&caller(other), second.id, second.id)
            .await
            .unwrap(),
        Err(RequestRefusal::NotPending("rejected".to_owned()))
    );

    let mine = service
        .org_requests_of_caller(&caller(asker))
        .await
        .unwrap();
    assert_eq!(mine.len(), 2);
    assert_eq!(mine[0].id, second.id, "newest first");
    let pending = service.org_requests(Some("pending")).await.unwrap();
    assert!(pending.is_empty());
}

/// A switched-on kit's privilege the seeded editor holds, whichever kit
/// declares it.
fn a_kit_privilege_editors_hold() -> &'static str {
    crate::access_config::kit_privileges()
        .into_iter()
        .find(|p| {
            p.roles
                .contains(&studio_kit_ports::access::SeededRole::Editor)
        })
        .map(|p| p.id)
        .expect("no switched-on kit declares a privilege the seeded editor holds")
}

/// A member privilege, the core's or a kit's, is every member's on the
/// tenant model and a grant's on the roles model.
#[tokio::test]
async fn a_member_privilege_is_every_members_on_the_tenant_model_and_a_grants_on_the_roles_model() {
    let kit_privilege = a_kit_privilege_editors_hold();
    let (service, store, am) = service().await;
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let person = person_with_two_logins(&service, &store, first, second).await;
    let ctx = caller(second);

    // The tenant model (no access document): every active member, nobody else.
    let tenant_org = Uuid::new_v4();
    assert!(!service.may_use(&ctx, tenant_org, "session.open").await);
    service
        .record_membership(&person, &tenant_org.to_string(), "member", "test")
        .await
        .unwrap();
    assert!(service.may_use(&ctx, tenant_org, "session.open").await);
    assert!(service.may_use(&ctx, tenant_org, kit_privilege).await);

    // The roles model: a viewer may not open a session, an editor may.
    let roles_org = Uuid::new_v4();
    let with_role = |role: &str| {
        json!({
            "model": "roles", "roles": crate::access_config::default_roles(), "grants": [
                { "subjectType": "member", "subjectId": person, "roleKey": role, "scopeType": "org" },
            ],
        })
    };
    am.put(roles_org, with_role("viewer"));
    service
        .record_membership(&person, &roles_org.to_string(), "member", "test")
        .await
        .unwrap();
    assert!(!service.may_use(&ctx, roles_org, "session.open").await);
    am.put(roles_org, with_role("editor"));
    assert!(service.may_use(&ctx, roles_org, "session.open").await);
    assert!(service.may_use(&ctx, roles_org, kit_privilege).await);
}

/// Whether the caller may administer an organization at all, what the portal
/// shows the organization's settings by: the owner on any model, an `admin`
/// on the roles model, a platform administrator anywhere; never a plain
/// member, nor a suspended owner.
#[tokio::test]
async fn administering_an_organization_is_the_owners_an_admins_on_roles_and_the_platforms() {
    let (service, store, am) = service().await;
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let person = person_with_two_logins(&service, &store, first, second).await;
    let ctx = caller(second);
    let grant = |role: &str, model: &str| {
        json!({
            "model": model, "roles": crate::access_config::default_roles(), "grants": [
                { "subjectType": "member", "subjectId": person, "roleKey": role, "scopeType": "org" },
            ],
        })
    };

    // Owner, on the tenant model.
    let owned = Uuid::new_v4();
    am.put(owned, grant("owner", "tenant"));
    assert!(
        !service.may_administer_organization(&ctx, owned).await,
        "not a member yet"
    );
    service
        .record_membership(&person, &owned.to_string(), "owner", "test")
        .await
        .unwrap();
    assert!(service.may_administer_organization(&ctx, owned).await);

    // A plain member, on the tenant model: no access document at all.
    let joined = Uuid::new_v4();
    service
        .record_membership(&person, &joined.to_string(), "member", "test")
        .await
        .unwrap();
    assert!(!service.may_administer_organization(&ctx, joined).await);

    // An administrator by membership role: on the roles model they administer;
    // on the tenant model, where ownership is the only arm, they do not.
    let roles_org = Uuid::new_v4();
    am.put(
        roles_org,
        json!({ "model": "roles", "roles": crate::access_config::default_roles(), "grants": [] }),
    );
    service
        .record_membership(&person, &roles_org.to_string(), "admin", "test")
        .await
        .unwrap();
    assert!(service.may_administer_organization(&ctx, roles_org).await);
    let tenant_admin = Uuid::new_v4();
    service
        .record_membership(&person, &tenant_admin.to_string(), "admin", "test")
        .await
        .unwrap();
    assert!(
        !service
            .may_administer_organization(&ctx, tenant_admin)
            .await
    );

    // A viewer on the roles model holds only `.view` privileges.
    let viewed = Uuid::new_v4();
    am.put(viewed, grant("viewer", "roles"));
    service
        .record_membership(&person, &viewed.to_string(), "member", "test")
        .await
        .unwrap();
    assert!(!service.may_administer_organization(&ctx, viewed).await);

    // A suspended owner administers nothing while it stands.
    let mut membership = store
        .memberships_of(&person)
        .await
        .unwrap()
        .into_iter()
        .find(|m| m.org_id == owned.to_string())
        .unwrap();
    membership.status = "suspended".into();
    store.upsert_membership(&membership).await.unwrap();
    assert!(!service.may_administer_organization(&ctx, owned).await);

    // A platform administrator administers every organization, a member of it or not.
    service
        .record_membership(
            &person,
            &super::service::PLATFORM_ROOT_TENANT_ID.to_string(),
            "member",
            "test",
        )
        .await
        .unwrap();
    for org in [owned, joined, tenant_admin, viewed, Uuid::new_v4()] {
        assert!(
            service.may_administer_organization(&ctx, org).await,
            "{org}"
        );
    }
}
