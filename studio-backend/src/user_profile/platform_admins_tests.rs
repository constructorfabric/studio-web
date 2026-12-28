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
    assert!(all.trail().is_empty());
    assert!(records.grants.lock().unwrap().is_empty());
}

/// ADR-0092 D2: where the edition guarantees the audit, a change whose attempt
/// is not kept is refused and changes nothing.
#[tokio::test]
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
