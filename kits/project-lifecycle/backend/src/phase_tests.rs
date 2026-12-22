//! The kit's function over both implementations of the kit-runtime port:
//! in process, as studio-kits starts it, and over REST, as a kit gear out of
//! process has it (`remote-tests`: `studio_kit_ports::remote` against
//! Studio's routes, served over the same memory). Each scenario runs over
//! both; the in-process path is the one it always was.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use studio_kit_ports::reach::Voucher;
use studio_kit_ports::runtime::{DOMAIN_EDIT_REQUIRED, KitObject, KitScope, ProjectAccess};
use toolkit::api::canonical_prelude::{CanonicalError, resource_error};

use super::*;

/// This test binary's voucher: the core's, which the fakes stand in for.
/// Over REST the gear's remote ports make their proofs with it too (one
/// process holds both sides here).
fn voucher() -> &'static Voucher {
    static V: OnceLock<&'static Voucher> = OnceLock::new();
    V.get_or_init(|| Voucher::take().expect("nothing else in this binary takes it"))
}

const ORG: Uuid = Uuid::from_u128(0x0e9);
const PROJECT: Uuid = Uuid::from_u128(0x9e0);
const ADMIN: Uuid = Uuid::from_u128(0xad);

#[resource_error(gts_id!("cf.studio.kits.registry.v1~"))]
struct NoSuchTenant;

/// The kit's state in memory: whether it applies, the project's object, and
/// whether a write is refused. The real one is studio-kits' over the
/// organization's model, tested in the core over fixture kits
/// (`kit_registry/runtime_tests.rs`).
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
        .bearer_token(format!("token-of-{subject}"))
        .build()
        .unwrap()
}

/// Who reaches what, as the core checks it: the admin reaches the
/// organization and its project, nobody else anything.
struct Members;

#[async_trait]
impl ProjectAccess for Members {
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, CanonicalError> {
        if ctx.subject_id() == ADMIN && (tenant == ORG || tenant == PROJECT) {
            return Ok(Reached::vouch(voucher(), ctx, tenant).unwrap());
        }
        Err(
            NoSuchTenant::not_found(format!("there is no {tenant} for this caller"))
                .with_resource(tenant.to_string())
                .create(),
        )
    }
}

/// Which implementation of the port the function runs over.
#[derive(Clone, Copy, Debug)]
enum Over {
    InProcess,
    #[cfg(feature = "remote-tests")]
    Rest,
}

/// The function over `memory`, as `over` has it, and how a caller is shown
/// to reach a tenant there.
struct Ports {
    memory: Arc<Memory>,
    lifecycle: ProjectLifecycle,
    access: Arc<dyn ProjectAccess>,
}

impl Ports {
    /// The proof that `ctx` reaches the organization: the core's in
    /// process, Studio's answer over REST.
    async fn in_org(&self, ctx: &SecurityContext) -> Reached {
        self.access.reach(ctx, ORG).await.unwrap()
    }
}

async fn over(kind: Over, memory: Memory) -> Ports {
    let memory = Arc::new(memory);
    let access: Arc<dyn ProjectAccess> = Arc::new(Members);
    match kind {
        Over::InProcess => Ports {
            lifecycle: ProjectLifecycle::new(Arc::clone(&memory) as Arc<dyn KitObjects>),
            memory,
            access,
        },
        #[cfg(feature = "remote-tests")]
        Over::Rest => remote::ports(memory, access).await,
    }
}

/// Studio's routes over the memory, and the remote ports a kit gear calls
/// them with.
#[cfg(feature = "remote-tests")]
mod remote {
    use studio_kit_ports::remote::{
        GearTokenSource, RemoteAccess, RemoteConfig, RemoteObjects, StudioApi, refused,
    };
    use studio_kit_ports::runtime_api::Served;
    use studio_kit_ports::runtime_api::testing::{Authenticate, GearTokens, serve};

    use super::*;

    const GEAR_TOKEN: &str = "the-project-lifecycle-gear";
    const STRANGER: Uuid = Uuid::from_u128(0x57);

    pub(super) async fn ports(memory: Arc<Memory>, access: Arc<dyn ProjectAccess>) -> Ports {
        let authenticate: Authenticate = Arc::new(|token: &str| {
            [ADMIN, STRANGER]
                .into_iter()
                .find(|s| token == format!("token-of-{s}"))
                .map(caller)
        });
        let url = serve(
            Served {
                objects: Arc::clone(&memory) as Arc<dyn KitObjects>,
                access,
                gears: Arc::new(GearTokens(vec![(GEAR_TOKEN.to_owned(), SLUG.to_owned())])),
                refused,
            },
            authenticate,
        )
        .await
        .unwrap();
        // The gear's projected token, as its deployment mounts it.
        let token = std::env::temp_dir().join(format!("project-lifecycle-gear-{}", Uuid::new_v4()));
        std::fs::write(&token, GEAR_TOKEN).unwrap();
        let api = StudioApi::new(&RemoteConfig::new(url, GearTokenSource::File(token))).unwrap();
        Ports {
            lifecycle: ProjectLifecycle::new(Arc::new(RemoteObjects::new(api.clone(), voucher()))),
            memory,
            access: Arc::new(RemoteAccess::new(api, voucher())),
        }
    }

    #[tokio::test]
    async fn a_caller_who_does_not_reach_the_project_has_no_phase_there() {
        let ports = over(
            Over::Rest,
            Memory {
                installed: true,
                ..Memory::default()
            },
        )
        .await;
        let stranger = caller(STRANGER);
        let refusal = ports
            .lifecycle
            .project_phase(&stranger, PROJECT)
            .await
            .unwrap_err();
        assert_eq!(refused(refusal).status_code(), 404);
        let error = ports.access.reach(&stranger, ORG).await.unwrap_err();
        assert_eq!(error.status_code(), 404);
        assert!(ports.memory.project.lock().unwrap().is_none());
    }
}

/// Each scenario as a test over each implementation.
macro_rules! over_both {
    ($($scenario:ident),* $(,)?) => {
        mod in_process {
            $(
                #[tokio::test]
                async fn $scenario() {
                    super::$scenario(super::Over::InProcess).await
                }
            )*
        }
        #[cfg(feature = "remote-tests")]
        mod over_rest {
            $(
                #[tokio::test]
                async fn $scenario() {
                    super::$scenario(super::Over::Rest).await
                }
            )*
        }
    };
}

over_both!(
    a_project_s_phase_moves_along_the_lifecycle_only,
    where_the_kit_does_not_apply_no_phase_is_read_or_written,
    a_refused_write_is_the_port_s_403,
);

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

async fn a_project_s_phase_moves_along_the_lifecycle_only(kind: Over) {
    let ports = over(
        kind,
        Memory {
            installed: true,
            ..Memory::default()
        },
    )
    .await;
    let (memory, lifecycle) = (&ports.memory, &ports.lifecycle);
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
    let (applies, rows) = lifecycle
        .project_phases(&ports.in_org(&admin).await)
        .await
        .unwrap();
    assert!(applies);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, PROJECT.to_string());
    assert_eq!(rows[0].1, "discovery");
    let by_project = lifecycle
        .phases_in(&ports.in_org(&admin).await)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        by_project.get(&PROJECT).map(String::as_str),
        Some("discovery")
    );
}

async fn where_the_kit_does_not_apply_no_phase_is_read_or_written(kind: Over) {
    let ports = over(kind, Memory::default()).await;
    let lifecycle = &ports.lifecycle;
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
    let org = ports.in_org(&admin).await;
    let (applies, rows) = lifecycle.project_phases(&org).await.unwrap();
    assert!(!applies && rows.is_empty());
    assert_eq!(lifecycle.phases_in(&org).await.unwrap(), None);
}

async fn a_refused_write_is_the_port_s_403(kind: Over) {
    let ports = over(
        kind,
        Memory {
            installed: true,
            refuse_writes: true,
            ..Memory::default()
        },
    )
    .await;
    assert!(matches!(
        ports
            .lifecycle
            .set_project_phase(&caller(ADMIN), PROJECT, "idea", None)
            .await,
        Err(Refusal::Forbidden(DOMAIN_EDIT_REQUIRED))
    ));
}

fn lifecycle_states() -> Vec<String> {
    lifecycle().states
}

/// The kit's `kit.json` as read.
fn kit_json() -> Value {
    serde_json::from_str(KIT_JSON).expect("the kit.json reads")
}

/// What the function writes on the project's object is the fields the
/// kit's overlay adds to Project, so the organization's model, which
/// carries the overlay, takes it.
#[tokio::test]
async fn the_phase_writes_only_the_fields_the_overlay_adds_to_project() {
    let ports = over(
        Over::InProcess,
        Memory {
            installed: true,
            ..Memory::default()
        },
    )
    .await;
    ports
        .lifecycle
        .set_project_phase(&caller(ADMIN), PROJECT, "idea", None)
        .await
        .unwrap();
    let kit = kit_json();
    let fields: Vec<&str> = kit["model"]["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["on"] == "project")
        .filter_map(|f| f["name"].as_str())
        .collect();
    assert!(fields.contains(&FIELD), "{fields:?}");
    let object = ports
        .memory
        .project
        .lock()
        .unwrap()
        .clone()
        .expect("written");
    for key in object
        .as_object()
        .expect("an object")
        .keys()
        .filter(|k| k.as_str() != "tenant_id")
    {
        assert!(
            fields.contains(&key.as_str()),
            "`{key}` is no field the overlay adds to Project: {fields:?}"
        );
    }
}

/// The kit's crate registers its function.
#[test]
fn the_crate_registers_its_function() {
    assert!(
        studio_kit_ports::runtime::functions()
            .iter()
            .any(|f| f.kit == SLUG)
    );
}

fn unanswered(r: Refusal) -> CanonicalError {
    unreachable!("no route is called here: {r:?}")
}

/// Every route the kit's function serves is one its `kit.json` claims, as
/// the claimed-route gate studio-kits mounts it through asks: a read
/// `permissions.reads` names, or a write the kit's claim on studio-kits
/// lists.
#[test]
fn every_route_the_function_serves_is_claimed_in_the_kit_json() {
    use studio_kit_ports::runtime::{GEAR, KitRoutes};

    let routes = crate::routes(
        Arc::new(ProjectLifecycle::new(
            Arc::new(Memory::default()) as Arc<dyn KitObjects>
        )),
        Arc::new(Members),
        unanswered,
    );
    let openapi = toolkit::api::OpenApiRegistryImpl::new();
    let _router = routes.register_rest(axum::Router::new(), &openapi);

    let kit = kit_json();
    let listed = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str().map(str::to_owned))
            .collect()
    };
    let reads = listed(&kit["permissions"]["reads"]);
    let writes: Vec<String> = kit["gears"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["gear"] == GEAR)
        .flat_map(|c| listed(&c["routes"]))
        .collect();
    let served: Vec<String> = openapi
        .operation_specs
        .iter()
        .map(|e| format!("{} {}", e.value().method.as_str(), e.value().path))
        .collect();
    assert!(!served.is_empty(), "the function serves routes");
    let unclaimed: Vec<&String> = served
        .iter()
        .filter(|r| {
            if r.starts_with("GET ") {
                !reads.contains(r)
            } else {
                !writes.contains(r)
            }
        })
        .collect();
    assert!(
        unclaimed.is_empty(),
        "routes the kit.json does not claim: {unclaimed:?}"
    );
}
