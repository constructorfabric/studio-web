//! The rules for platform administrators managed inside Studio, over the
//! in-memory records: who may, who can be revoked, and what the audit keeps.

use studio_kit_ports::audit::Outcome;
use uuid::Uuid;

use super::*;
use crate::audit::AuditRecorder;

const ME: &str = "00000000-0000-0000-0000-0000000000ad";
const OTHER: &str = "00000000-0000-0000-0000-0000000000b0";
const NEWCOMER: &str = "00000000-0000-0000-0000-0000000000c0";

fn ctx() -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(0x5e))
        .subject_tenant_id(Uuid::from_u128(0x0a))
        .build()
        .unwrap()
}

fn admin() -> Caller {
    Caller {
        person: Uuid::parse_str(ME).unwrap(),
        administrator: true,
    }
}

fn nobody() -> Caller {
    Caller {
        person: Uuid::parse_str(NEWCOMER).unwrap(),
        administrator: false,
    }
}

/// Every event, as written.
#[derive(Default)]
struct All(Mutex<Vec<AuditEvent>>);

#[async_trait]
impl AuditRecorder for All {
    async fn record(&self, _: &SecurityContext, events: Vec<AuditEvent>) -> Result<()> {
        self.0.lock().unwrap().extend(events);
        Ok(())
    }
}

impl All {
    fn trail(&self) -> Vec<(String, Outcome)> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|e| (e.action.clone(), e.outcome))
            .collect()
    }
}

/// Fails every event: the audit's store is down.
struct Down;

#[async_trait]
impl AuditRecorder for Down {
    async fn record(&self, _: &SecurityContext, _: Vec<AuditEvent>) -> Result<()> {
        anyhow::bail!("the audit store is down")
    }
}

/// Me (named by the installation as `kc-me`), one more person who has signed
/// in (`kc-newcomer`, `new@example.com` verified), and nobody else an
/// administrator.
fn records() -> Arc<MemoryAdmins> {
    let records = MemoryAdmins::default();
    records.people.lock().unwrap().extend([
        (ME.to_owned(), vec!["kc-me".to_owned()], vec![]),
        (OTHER.to_owned(), vec!["kc-other".to_owned()], vec![]),
        (
            NEWCOMER.to_owned(),
            vec!["kc-newcomer".to_owned()],
            vec!["new@example.com".to_owned()],
        ),
    ]);
    records.members.lock().unwrap().push(RootMember {
        person_id: ME.to_owned(),
        subjects: vec!["kc-me".to_owned()],
        display_name: Some("Me".to_owned()),
        email: None,
        since_epoch_ms: 1,
    });
    Arc::new(records)
}

fn admins(records: &Arc<MemoryAdmins>, audit: Audit) -> PlatformAdmins {
    PlatformAdmins::new(records.clone(), records.clone(), &["kc-me".to_owned()]).with_audit(audit)
}

#[tokio::test]
async fn the_installations_administrator_is_listed_as_such_and_cannot_be_revoked() {
    let records = records();
    let all = Arc::new(All::default());
    let rules = admins(&records, Audit::fixed(all.clone()));
    let list = rules.list(&admin()).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].source, SOURCE_INSTALLATION);
    assert!(!list[0].revocable());

    // Even with somebody else beside them: the next start would seed them again.
    rules
        .grant(&ctx(), &admin(), &Target::Subject("kc-other".to_owned()))
        .await
        .unwrap();
    let refused = rules.revoke(&ctx(), &admin(), ME).await.unwrap_err();
    assert!(matches!(refused, Refusal::Installation), "{refused:?}");
    assert!(refused.message().contains("STUDIO_PLATFORM_ADMINS"));
    assert_eq!(rules.list(&admin()).await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_granted_administrator_says_who_granted_it_and_can_be_revoked() {
    let records = records();
    let all = Arc::new(All::default());
    let rules = admins(&records, Audit::fixed(all.clone()));
    let made = rules
        .grant(
            &ctx(),
            &admin(),
            &Target::Email("New@Example.com ".to_owned()),
        )
        .await
        .unwrap();
    assert_eq!(made.person_id, NEWCOMER);
    assert_eq!(made.source, SOURCE_GRANTED);
    assert_eq!(made.granted_by.as_deref(), Some(ME));
    assert!(made.granted_at_epoch_ms.is_some());

    rules.revoke(&ctx(), &admin(), NEWCOMER).await.unwrap();
    assert_eq!(rules.list(&admin()).await.unwrap().len(), 1);
    assert!(records.grants.lock().unwrap().is_empty());
    assert_eq!(
        all.trail(),
        [
            (PLATFORM_ADMIN_GRANTED.to_owned(), Outcome::Attempted),
            (PLATFORM_ADMIN_GRANTED.to_owned(), Outcome::Done),
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Attempted),
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Done),
        ]
    );
    // The address is never written into the trail.
    assert!(
        all.0
            .lock()
            .unwrap()
            .iter()
            .all(|e| !e.detail.to_string().contains("example.com"))
    );
}

#[tokio::test]
async fn the_last_administrator_cannot_be_revoked_not_even_by_themselves() {
    let records = records();
    let all = Arc::new(All::default());
    // Nobody named by the installation: the one administrator was granted.
    let rules = PlatformAdmins::new(records.clone(), records.clone(), &[])
        .with_audit(Audit::fixed(all.clone()));
    let refused = rules.revoke(&ctx(), &admin(), ME).await.unwrap_err();
    assert!(matches!(refused, Refusal::LastAdministrator), "{refused:?}");
    assert_eq!(rules.list(&admin()).await.unwrap().len(), 1);
    assert_eq!(
        all.trail(),
        [
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Attempted),
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Refused),
        ]
    );
}

#[tokio::test]
async fn somebody_who_is_not_an_administrator_is_refused_and_the_refusal_is_audited() {
    let records = records();
    let all = Arc::new(All::default());
    let rules = admins(&records, Audit::fixed(all.clone()));
    assert!(matches!(
        rules.list(&nobody()).await,
        Err(Refusal::Forbidden)
    ));
    assert!(matches!(
        rules
            .grant(&ctx(), &nobody(), &Target::Person(NEWCOMER.to_owned()))
            .await,
        Err(Refusal::Forbidden)
    ));
    assert!(matches!(
        rules.revoke(&ctx(), &nobody(), ME).await,
        Err(Refusal::Forbidden)
    ));
    assert_eq!(records.members.lock().unwrap().len(), 1);
    assert_eq!(
        all.trail(),
        [
            (PLATFORM_ADMIN_GRANTED.to_owned(), Outcome::Attempted),
            (PLATFORM_ADMIN_GRANTED.to_owned(), Outcome::Refused),
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Attempted),
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Refused),
        ]
    );
}

#[tokio::test]
async fn an_address_nobody_verified_or_an_unknown_subject_names_nobody() {
    let records = records();
    let rules = admins(&records, Audit::fixed(Arc::new(All::default())));
    for target in [
        Target::Email("stranger@example.com".to_owned()),
        Target::Subject("kc-stranger".to_owned()),
        Target::Person(Uuid::from_u128(0xdead).to_string()),
    ] {
        let refused = rules.grant(&ctx(), &admin(), &target).await.unwrap_err();
        assert!(matches!(refused, Refusal::NotFound(_)), "{refused:?}");
    }
    assert!(matches!(
        rules
            .grant(&ctx(), &admin(), &Target::Email("no-at-sign".to_owned()))
            .await,
        Err(Refusal::Invalid(_))
    ));
    assert_eq!(records.members.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn granting_an_administrator_again_writes_nothing() {
    let records = records();
    let all = Arc::new(All::default());
    let rules = admins(&records, Audit::fixed(all.clone()));
    let again = rules
        .grant(&ctx(), &admin(), &Target::Person(ME.to_owned()))
        .await
        .unwrap();
    assert_eq!(again.source, SOURCE_INSTALLATION);
    assert!(records.grants.lock().unwrap().is_empty());
    // Nothing written, and still audited, as unchanged.
    assert_eq!(
        all.trail(),
        [
            (PLATFORM_ADMIN_GRANTED.to_owned(), Outcome::Attempted),
            (PLATFORM_ADMIN_GRANTED.to_owned(), Outcome::Done),
        ]
    );
    assert!(
        all.0
            .lock()
            .unwrap()
            .iter()
            .all(|e| e.detail["unchanged"] == serde_json::json!(true))
    );
}

#[tokio::test]
async fn a_request_naming_nobody_or_two_people_is_refused_and_audited() {
    let records = records();
    let all = Arc::new(All::default());
    let rules = admins(&records, Audit::fixed(all.clone()));
    let refused = rules
        .grant(&ctx(), &admin(), &Target::Unclear)
        .await
        .unwrap_err();
    assert!(matches!(refused, Refusal::Invalid(_)), "{refused:?}");
    assert_eq!(
        all.trail(),
        [
            (PLATFORM_ADMIN_GRANTED.to_owned(), Outcome::Attempted),
            (PLATFORM_ADMIN_GRANTED.to_owned(), Outcome::Refused),
        ]
    );
}

#[tokio::test]
async fn a_merged_persons_id_makes_the_person_it_was_merged_into_one() {
    let records = records();
    records
        .merged
        .lock()
        .unwrap()
        .push((Uuid::from_u128(0x0dd).to_string(), OTHER.to_owned()));
    let rules = admins(&records, Audit::fixed(Arc::new(All::default())));
    let made = rules
        .grant(
            &ctx(),
            &admin(),
            &Target::Person(Uuid::from_u128(0x0dd).to_string()),
        )
        .await
        .unwrap();
    assert_eq!(made.person_id, OTHER);
}

/// A realm user who never opened Studio is provisioned only once the grant's
/// attempt is kept.
// On tokio's paused clock: the guaranteed audit retries against its 2 s
// deadline (`studio_kit_ports::audit`), which then takes no real time.
#[tokio::test(start_paused = true)]
async fn nobody_is_provisioned_before_the_guaranteed_audit_keeps_the_grant() {
    const FRESH: &str = "00000000-0000-0000-0000-0000000000f0";
    let records = records();
    records
        .realm
        .lock()
        .unwrap()
        .push(("kc-fresh".to_owned(), FRESH.to_owned()));
    let guarded = admins(&records, Audit::fixed(Arc::new(Down)).guaranteed(true));
    let refused = guarded
        .grant(&ctx(), &admin(), &Target::Subject("kc-fresh".to_owned()))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, Refusal::AuditUnavailable(_)),
        "{refused:?}"
    );
    assert!(
        !records
            .people
            .lock()
            .unwrap()
            .iter()
            .any(|(p, _, _)| p == FRESH)
    );

    let open = admins(&records, Audit::fixed(Arc::new(All::default())));
    let made = open
        .grant(&ctx(), &admin(), &Target::Subject("kc-fresh".to_owned()))
        .await
        .unwrap();
    assert_eq!(made.person_id, FRESH);
}

/// The memory records, with a revoke elsewhere landing during this one's, or
/// a grant store that cannot remove.
struct Racing {
    records: Arc<MemoryAdmins>,
    /// `remove` ends every membership, as a racing revoke would leave it.
    wipe: bool,
    grants_fail: bool,
}

#[async_trait]
impl RootMembers for Racing {
    async fn members(&self) -> Result<Vec<RootMember>> {
        self.records.members().await
    }
    async fn canonical_person(&self, person_id: &str) -> Result<Option<String>> {
        self.records.canonical_person(person_id).await
    }
    async fn person_of_subject(&self, subject: &str) -> Result<Option<String>> {
        self.records.person_of_subject(subject).await
    }
    async fn realm_has(&self, subject: &str) -> Result<bool> {
        self.records.realm_has(subject).await
    }
    async fn provision(&self, subject: &str) -> Result<String> {
        self.records.provision(subject).await
    }
    async fn people_with_verified_email(&self, email: &str) -> Result<Vec<String>> {
        self.records.people_with_verified_email(email).await
    }
    async fn add(&self, person_id: &str) -> Result<()> {
        RootMembers::add(self.records.as_ref(), person_id).await
    }
    async fn remove(&self, person_id: &str) -> Result<()> {
        if self.wipe {
            self.records.members.lock().unwrap().clear();
            return Ok(());
        }
        RootMembers::remove(self.records.as_ref(), person_id).await
    }
}

#[async_trait]
impl AdminGrantStore for Racing {
    async fn grants(&self) -> Result<Vec<AdminGrant>> {
        self.records.grants().await
    }
    async fn put(&self, grant: &AdminGrant) -> Result<()> {
        self.records.put(grant).await
    }
    async fn remove(&self, person_id: &str) -> Result<()> {
        if self.grants_fail {
            anyhow::bail!("the grant store is down");
        }
        AdminGrantStore::remove(self.records.as_ref(), person_id).await
    }
}

fn racing(
    records: &Arc<MemoryAdmins>,
    wipe: bool,
    grants_fail: bool,
    all: &Arc<All>,
) -> PlatformAdmins {
    let racing = Arc::new(Racing {
        records: records.clone(),
        wipe,
        grants_fail,
    });
    PlatformAdmins::new(racing.clone(), racing, &[]).with_audit(Audit::fixed(all.clone()))
}

#[tokio::test]
async fn a_revoke_that_raced_another_to_nobody_puts_the_membership_back() {
    let records = records();
    let open = admins(&records, Audit::fixed(Arc::new(All::default())));
    open.grant(&ctx(), &admin(), &Target::Subject("kc-other".to_owned()))
        .await
        .unwrap();
    let all = Arc::new(All::default());
    let rules = racing(&records, true, false, &all);
    let refused = rules.revoke(&ctx(), &admin(), OTHER).await.unwrap_err();
    assert!(matches!(refused, Refusal::LastAdministrator), "{refused:?}");
    let left: Vec<String> = records
        .members
        .lock()
        .unwrap()
        .iter()
        .map(|m| m.person_id.clone())
        .collect();
    assert_eq!(left, [OTHER]);
    // The grant is kept, so they still read as granted.
    assert_eq!(records.grants.lock().unwrap().len(), 1);
    assert_eq!(
        all.trail(),
        [
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Attempted),
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Refused),
        ]
    );
}

#[tokio::test]
async fn a_revoke_is_done_when_only_its_grant_record_stays_behind() {
    let records = records();
    let open = admins(&records, Audit::fixed(Arc::new(All::default())));
    open.grant(&ctx(), &admin(), &Target::Subject("kc-other".to_owned()))
        .await
        .unwrap();
    let all = Arc::new(All::default());
    let rules = racing(&records, false, true, &all);
    rules.revoke(&ctx(), &admin(), OTHER).await.unwrap();
    assert_eq!(records.members.lock().unwrap().len(), 1);
    assert_eq!(
        all.trail(),
        [
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Attempted),
            (PLATFORM_ADMIN_REVOKED.to_owned(), Outcome::Done),
        ]
    );
}

/// ADR-0092 D2: where the edition guarantees the audit, a change whose attempt
/// is not kept is refused and changes nothing.
// On tokio's paused clock: the guaranteed audit retries against its 2 s
// deadline (`studio_kit_ports::audit`), which then takes no real time.
#[tokio::test(start_paused = true)]
async fn a_grant_or_revoke_the_guaranteed_audit_cannot_keep_changes_nothing() {
    let records = records();
    let open = admins(&records, Audit::fixed(Arc::new(All::default())));
    open.grant(&ctx(), &admin(), &Target::Subject("kc-other".to_owned()))
        .await
        .unwrap();

    let guarded = admins(&records, Audit::fixed(Arc::new(Down)).guaranteed(true));
    let refused = guarded
        .grant(&ctx(), &admin(), &Target::Subject("kc-newcomer".to_owned()))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, Refusal::AuditUnavailable(_)),
        "{refused:?}"
    );
    let refused = guarded.revoke(&ctx(), &admin(), OTHER).await.unwrap_err();
    assert!(
        matches!(refused, Refusal::AuditUnavailable(_)),
        "{refused:?}"
    );
    let people: Vec<String> = open
        .list(&admin())
        .await
        .unwrap()
        .into_iter()
        .map(|a| a.person_id)
        .collect();
    assert_eq!(people, [ME, OTHER]);
}
