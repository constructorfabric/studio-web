//! The kit-runtime port's routes over a test's own ports: Studio's side in
//! memory, served on a port of this machine. The remote implementations'
//! tests (`remote_tests.rs`) call the same server.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::OperationSpec;
use toolkit::api::{OpenApiRegistry, OpenApiRegistryImpl};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::testing::{Authenticate, GearTokens, serve};
use super::*;
use crate::reach::Reached;
use crate::reach::tests::voucher;
use crate::runtime::{
    DOMAIN_EDIT_REQUIRED, KitObject, KitObjects, KitScope, ProjectAccess, Refusal,
};

pub(crate) const ORG: Uuid = Uuid::from_u128(0x0e9);
pub(crate) const PROJECT: Uuid = Uuid::from_u128(0x9e0);
pub(crate) const MEMBER: Uuid = Uuid::from_u128(0xad);
pub(crate) const STRANGER: Uuid = Uuid::from_u128(0x57);
pub(crate) const KIT: &str = "lifecycle";
pub(crate) const GEAR_TOKEN: &str = "the-lifecycle-gear";

#[resource_error(gts_id!("cf.studio.kits.registry.v1~"))]
struct FakeError;

/// Studio's side: whether the kit applies, the project's object, the kit's
/// objects, and whether a write is refused.
#[derive(Default)]
pub(crate) struct Fake {
    pub applies: AtomicBool,
    pub refuse_writes: bool,
    pub project: Mutex<Option<Value>>,
    /// `(type, key, payload)`; a row's instance id is `type/key`.
    pub objects: Mutex<Vec<(String, String, Value)>>,
}

impl Fake {
    pub(crate) fn applying() -> Self {
        Self {
            applies: AtomicBool::new(true),
            ..Self::default()
        }
    }
}

#[async_trait]
impl KitObjects for Fake {
    async fn applies(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        kit: &str,
    ) -> Result<Option<KitScope>, Refusal> {
        Ok(self
            .applies
            .load(Ordering::SeqCst)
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

    async fn list(&self, _: &KitScope, type_name: &str) -> Result<Vec<KitObject>, Refusal> {
        Ok(self
            .objects
            .lock()
            .unwrap()
            .iter()
            .filter(|(t, _, _)| t == type_name)
            .map(|(t, k, p)| KitObject {
                instance_id: format!("{t}/{k}"),
                payload: p.clone(),
            })
            .collect())
    }

    async fn upsert(
        &self,
        _: &KitScope,
        type_name: &str,
        key: &str,
        payload: Value,
    ) -> Result<(), Refusal> {
        if self.refuse_writes {
            return Err(Refusal::Forbidden(DOMAIN_EDIT_REQUIRED));
        }
        let mut objects = self.objects.lock().unwrap();
        objects.retain(|(t, k, _)| !(t == type_name && k == key));
        objects.push((type_name.to_owned(), key.to_owned(), payload));
        Ok(())
    }

    async fn delete(&self, _: &KitScope, instance_id: &str) -> Result<(), Refusal> {
        let mut objects = self.objects.lock().unwrap();
        let before = objects.len();
        objects.retain(|(t, k, _)| format!("{t}/{k}") != instance_id);
        if objects.len() == before {
            return Err(Refusal::NotFound(
                instance_id.to_owned(),
                "no such object".to_owned(),
            ));
        }
        Ok(())
    }

    async fn projects_where(
        &self,
        reached: &Reached,
        _: &str,
        field: &str,
        any_of: &[String],
    ) -> Result<Option<Vec<Value>>, Refusal> {
        assert_eq!(reached.tenant(), ORG, "the organization Studio proved");
        if !self.applies.load(Ordering::SeqCst) {
            return Ok(None);
        }
        Ok(Some(
            self.project
                .lock()
                .unwrap()
                .iter()
                .filter(|p| {
                    p[field]
                        .as_str()
                        .is_some_and(|v| any_of.iter().any(|a| a == v))
                })
                .cloned()
                .collect(),
        ))
    }
}

/// Who reaches what: the member reaches the organization and its project,
/// nobody else reaches anything.
pub(crate) struct Members;

#[async_trait]
impl ProjectAccess for Members {
    async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, CanonicalError> {
        if ctx.subject_id() == MEMBER && (tenant == ORG || tenant == PROJECT) {
            return Ok(Reached::vouch(voucher(), ctx, tenant).unwrap());
        }
        Err(
            FakeError::not_found(format!("there is no {tenant} for this caller"))
                .with_resource(tenant.to_string())
                .create(),
        )
    }
}

/// A refusal as studio-kits answers it, for the codes the tests read.
pub(crate) fn refused(refusal: Refusal) -> CanonicalError {
    match refusal {
        Refusal::Forbidden(reason) => FakeError::permission_denied().with_reason(reason).create(),
        Refusal::KitNotInstalled(kit) => FakeError::failed_precondition()
            .with_precondition_violation(kit, "not installed", crate::claims::KIT_NOT_INSTALLED)
            .create(),
        Refusal::Precondition(subject, detail, kind) => FakeError::failed_precondition()
            .with_precondition_violation(subject, detail, kind)
            .create(),
        Refusal::Invalid(detail) => FakeError::invalid_argument()
            .with_constraint(detail)
            .create(),
        Refusal::NotFound(resource, detail) => FakeError::not_found(detail)
            .with_resource(resource)
            .create(),
        Refusal::Answered(error) => error,
        other => CanonicalError::internal(format!("{other:?}")).create(),
    }
}

/// The caller as a gear has them: their token on the context.
pub(crate) fn caller(subject: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(subject)
        .subject_type("user")
        .subject_tenant_id(ORG)
        .token_scopes(vec!["*".into()])
        .bearer_token(format!("token-of-{subject}"))
        .build()
        .unwrap()
}

/// Studio's routes over `fake`, the member and the stranger known by their
/// tokens, and the lifecycle kit's gear admitted: the API's URL.
pub(crate) async fn studio(fake: Arc<Fake>) -> String {
    let authenticate: Authenticate = Arc::new(|token: &str| {
        [MEMBER, STRANGER]
            .into_iter()
            .find(|s| token == format!("token-of-{s}"))
            .map(caller)
    });
    serve(
        Served {
            objects: fake,
            access: Arc::new(Members),
            gears: Arc::new(GearTokens(vec![(GEAR_TOKEN.to_owned(), KIT.to_owned())])),
            refused,
        },
        authenticate,
    )
    .await
    .unwrap()
}

async fn get(url: &str, subject: Uuid, gear: Option<&str>) -> (u16, Value) {
    let mut req = reqwest::Client::new()
        .get(url)
        .bearer_auth(format!("token-of-{subject}"));
    if let Some(gear) = gear {
        req = req.header(GEAR_TOKEN_HEADER, gear);
    }
    let res = req.send().await.unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_call_without_a_gear_s_token_is_refused() {
    let api = studio(Arc::new(Fake::applying())).await;
    let url = format!("{api}{REACH_PATH}?tenant_id={PROJECT}");
    for gear in [None, Some("somebody-else")] {
        let (status, body) = get(&url, MEMBER, gear).await;
        assert_eq!(status, 403, "{body}");
        assert_eq!(body["context"]["reason"], KIT_GEAR_UNVERIFIED);
    }
}

#[tokio::test]
async fn a_gear_acts_for_its_own_kit_only() {
    let api = studio(Arc::new(Fake::applying())).await;
    let (status, body) = get(
        &format!("{api}{SCOPE_PATH}?kit=another&project_id={PROJECT}"),
        MEMBER,
        Some(GEAR_TOKEN),
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["context"]["reason"], KIT_GEAR_OTHER_KIT);
    let (status, body) = get(
        &format!("{api}{SCOPE_PATH}?kit={KIT}&project_id={PROJECT}"),
        MEMBER,
        Some(GEAR_TOKEN),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["organization_id"], ORG.to_string());
}

#[tokio::test]
async fn reach_says_the_tenant_and_the_subject_or_404() {
    let api = studio(Arc::new(Fake::applying())).await;
    let url = format!("{api}{REACH_PATH}?tenant_id={PROJECT}");
    let (status, body) = get(&url, MEMBER, Some(GEAR_TOKEN)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({ "tenant_id": PROJECT.to_string(), "subject_id": MEMBER.to_string() })
    );
    let (status, _) = get(&url, STRANGER, Some(GEAR_TOKEN)).await;
    assert_eq!(status, 404, "a stranger learns nothing about the project");
}

#[tokio::test]
async fn every_route_checks_the_caller_reaches_the_tenant() {
    let api = studio(Arc::new(Fake::applying())).await;
    for path in [
        format!("{SCOPE_PATH}?kit={KIT}&project_id={PROJECT}"),
        format!("{PROJECT_OBJECT_PATH}?kit={KIT}&project_id={PROJECT}"),
        format!("{OBJECTS_PATH}?kit={KIT}&project_id={PROJECT}&type_name=risk"),
        format!("{PROJECTS_PATH}?kit={KIT}&organization_id={ORG}&field=phase&any_of=idea"),
    ] {
        let (status, body) = get(&format!("{api}{path}"), STRANGER, Some(GEAR_TOKEN)).await;
        assert_eq!(status, 404, "{path}: {body}");
    }
}

#[tokio::test]
async fn where_the_kit_does_not_apply_its_objects_are_kit_not_installed() {
    let api = studio(Arc::new(Fake::default())).await;
    let (status, body) = get(
        &format!("{api}{PROJECT_OBJECT_PATH}?kit={KIT}&project_id={PROJECT}"),
        MEMBER,
        Some(GEAR_TOKEN),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(
        body["context"]["violations"][0]["type"],
        crate::claims::KIT_NOT_INSTALLED
    );
}

/// The registry a test registers the routes through, keeping each one's
/// method and path.
struct Recording {
    inner: OpenApiRegistryImpl,
    seen: Mutex<Vec<(String, String)>>,
}

impl OpenApiRegistry for Recording {
    fn register_operation(&self, spec: &OperationSpec) {
        self.seen
            .lock()
            .unwrap()
            .push((spec.method.as_str().to_owned(), spec.path.clone()));
        self.inner.register_operation(spec);
    }

    fn ensure_schema_raw(
        &self,
        name: &str,
        schemas: Vec<(
            String,
            utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
        )>,
    ) -> String {
        self.inner.ensure_schema_raw(name, schemas)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self.inner.as_any()
    }
}

#[test]
fn the_routes_are_where_the_remote_side_calls_them() {
    let recording = Recording {
        inner: OpenApiRegistryImpl::new(),
        seen: Mutex::default(),
    };
    let _ = register_routes(
        axum::Router::new(),
        &recording,
        Served {
            objects: Arc::new(Fake::default()),
            access: Arc::new(Members),
            gears: Arc::new(GearTokens(Vec::new())),
            refused,
        },
    );
    let mut seen = recording.seen.into_inner().unwrap();
    seen.sort();
    let mut expected: Vec<(String, String)> = [
        ("GET", REACH_PATH),
        ("GET", SCOPE_PATH),
        ("GET", PROJECT_OBJECT_PATH),
        ("PUT", PROJECT_OBJECT_PATH),
        ("GET", OBJECTS_PATH),
        ("PUT", OBJECTS_PATH),
        ("DELETE", OBJECTS_PATH),
        ("GET", PROJECTS_PATH),
    ]
    .into_iter()
    .map(|(m, p)| (m.to_owned(), p.to_owned()))
    .collect();
    expected.sort();
    assert_eq!(seen, expected);
}
