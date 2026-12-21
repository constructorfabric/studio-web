use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use studio_kit_ports::reach::Voucher;
use studio_kit_ports::runtime::{DOMAIN_EDIT_REQUIRED, KitObject, KitScope};

use super::*;

/// This test binary's voucher: the core's, which the fakes stand in for.
fn voucher() -> &'static Voucher {
    static V: OnceLock<&'static Voucher> = OnceLock::new();
    V.get_or_init(|| Voucher::take().expect("nothing else in this binary takes it"))
}

/// The core's proof that `ctx` reaches the organization.
fn in_org(ctx: &SecurityContext) -> Reached {
    Reached::vouch(voucher(), ctx, ORG).unwrap()
}

const ORG: Uuid = Uuid::from_u128(0x0e9);
const PROJECT: Uuid = Uuid::from_u128(0x9e0);
const ADMIN: Uuid = Uuid::from_u128(0xad);

/// The kit's state in memory: whether it applies, the project's object, and
/// whether a write is refused. The real one is studio-kits' over the
/// organization's model, tested in the core
/// (`kit_registry/project_lifecycle_kit_tests.rs`).
#[derive(Default)]
struct Memory {
    installed: bool,
    refuse_writes: bool,
    project: Mutex<Option<Value>>,
}

#[async_trait]
impl KitObjects for Memory {
    async fn applies(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kit: &str,
    ) -> Result<Option<KitScope>, Refusal> {
        assert_eq!(kit, SLUG);
        Ok(self
            .installed
            .then(|| KitScope::new(voucher(), kit, ORG, project, ctx.clone())))
    }

    async fn project_object(&self, _: &KitScope) -> Result<Option<Value>, Refusal> {
        Ok(self.project.lock().unwrap().clone())
    }

    async fn put_project_object(&self, _: &KitScope, payload: Value) -> Result<(), Refusal> {
        if self.refuse_writes {
            return Err(Refusal::Forbidden(DOMAIN_EDIT_REQUIRED));
        }
        *self.project.lock().unwrap() = Some(payload);
        Ok(())
    }

    async fn list(&self, _: &KitScope, _: &str) -> Result<Vec<KitObject>, Refusal> {
        Ok(Vec::new())
    }

    async fn upsert(&self, _: &KitScope, _: &str, _: &str, _: Value) -> Result<(), Refusal> {
        unreachable!("Project lifecycle writes the project's own object only")
    }

    async fn delete(&self, _: &KitScope, _: &str) -> Result<(), Refusal> {
        unreachable!("Project lifecycle deletes nothing")
    }

    async fn projects_where(
        &self,
        reached: &Reached,
        kit: &str,
        field: &str,
        any_of: &[String],
    ) -> Result<Option<Vec<Value>>, Refusal> {
        assert_eq!((reached.tenant(), kit, field), (ORG, SLUG, "phase"));
        if !self.installed {
            return Ok(None);
        }
        Ok(Some(
            self.project
                .lock()
                .unwrap()
                .iter()
                .filter(|p| {
                    p["phase"]
                        .as_str()
                        .is_some_and(|ph| any_of.iter().any(|s| s == ph))
                })
                .cloned()
                .collect(),
        ))
    }
}

fn caller(subject: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(subject)
        .subject_type("user")
        .subject_tenant_id(ORG)
        .token_scopes(vec!["*".into()])
        .build()
        .unwrap()
}

fn over(memory: Memory) -> (Arc<Memory>, ProjectLifecycle) {
    let memory = Arc::new(memory);
    let lifecycle = ProjectLifecycle::new(Arc::clone(&memory) as Arc<dyn KitObjects>);
    (memory, lifecycle)
}

#[test]
fn the_phase_lifecycle_is_the_kit_s() {
    let l = lifecycle();
    assert_eq!(l.states, ["idea", "discovery", "build", "run"]);
    assert_eq!(l.initial.as_deref(), Some("idea"));
    // No phase yet: any starts it.
    assert!(l.allows(None, "build"));
    assert!(l.allows(Some("idea"), "discovery"));
    assert!(l.allows(Some("build"), "build"), "staying is not a move");
    assert!(l.allows(Some("build"), "idea"));
    assert!(!l.allows(Some("idea"), "run"));
    assert!(!l.allows(Some("idea"), "nowhere"));
    assert_eq!(
        l.next(Some("discovery")),
        [
            ("build".to_owned(), "build".to_owned()),
            ("rethink".to_owned(), "idea".to_owned())
        ]
    );
}

#[tokio::test]
async fn a_project_s_phase_moves_along_the_lifecycle_only() {
    let (memory, lifecycle) = over(Memory {
        installed: true,
        ..Memory::default()
    });
    let admin = caller(ADMIN);

    let none = lifecycle.project_phase(&admin, PROJECT).await.unwrap();
    assert!(none.installed);
    assert_eq!(none.phase, None);
    let set = lifecycle
        .set_project_phase(&admin, PROJECT, "idea", None)
        .await
        .unwrap();
    assert_eq!(set.phase.as_deref(), Some("idea"));
    assert_eq!(set.owner, Some(ADMIN.to_string()), "the caller owns it");
    assert!(set.since.is_some());
    // A project with no object yet gets one, its id in `tenant_id`.
    assert_eq!(
        memory.project.lock().unwrap().as_ref().unwrap()["tenant_id"],
        PROJECT.to_string()
    );
    assert!(matches!(
        lifecycle
            .set_project_phase(&admin, PROJECT, "run", None)
            .await,
        Err(Refusal::Precondition("phase", _, NO_SUCH_TRANSITION))
    ));
    assert!(matches!(
        lifecycle
            .set_project_phase(&admin, PROJECT, "nowhere", None)
            .await,
        Err(Refusal::Invalid(_))
    ));
    let moved = lifecycle
        .set_project_phase(&admin, PROJECT, "discovery", Some("someone"))
        .await
        .unwrap();
    assert_eq!(moved.owner.as_deref(), Some("someone"));
    let (applies, rows) = lifecycle.project_phases(&in_org(&admin)).await.unwrap();
    assert!(applies);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, PROJECT.to_string());
    assert_eq!(rows[0].1, "discovery");
    let by_project = lifecycle.phases_in(&in_org(&admin)).await.unwrap().unwrap();
    assert_eq!(
        by_project.get(&PROJECT).map(String::as_str),
        Some("discovery")
    );
}

#[tokio::test]
async fn where_the_kit_does_not_apply_no_phase_is_read_or_written() {
    let (_, lifecycle) = over(Memory::default());
    let admin = caller(ADMIN);
    let gone = lifecycle.project_phase(&admin, PROJECT).await.unwrap();
    assert!(!gone.installed);
    assert_eq!(gone.states, lifecycle_states());
    assert!(matches!(
        lifecycle
            .set_project_phase(&admin, PROJECT, "build", None)
            .await,
        Err(Refusal::KitNotInstalled(k)) if k == SLUG
    ));
    let (applies, rows) = lifecycle.project_phases(&in_org(&admin)).await.unwrap();
    assert!(!applies && rows.is_empty());
    assert_eq!(lifecycle.phases_in(&in_org(&admin)).await.unwrap(), None);
}

#[tokio::test]
async fn a_refused_write_is_the_port_s_403() {
    let (_, lifecycle) = over(Memory {
        installed: true,
        refuse_writes: true,
        ..Memory::default()
    });
    assert!(matches!(
        lifecycle
            .set_project_phase(&caller(ADMIN), PROJECT, "idea", None)
            .await,
        Err(Refusal::Forbidden(DOMAIN_EDIT_REQUIRED))
    ));
}

fn lifecycle_states() -> Vec<String> {
    lifecycle().states
}
