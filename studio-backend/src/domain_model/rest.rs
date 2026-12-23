//! REST surface for the Studio domain model (Studio's own types and objects;
//! not a project's domain model, which studio-documents serves under
//! `/project-domain-model`).
//!
//! The routes fall into four groups, all under `/studio-domain-model/v1`
//! (`register_routes` below is the full list):
//!   * **Types** (`/types…`) — read the stored ontology, the frontend
//!     regeneration source, and one type with what it inherits; add, change
//!     and drop a type's fields; check stored objects against a type.
//!   * **Objects and relations** (`/objects…`, `/relations`) — create and list
//!     objects of a domain type, relate two of them, read the relation catalog
//!     and the instance graph.
//!   * **Query** (`/query`, experimental) — one request reads a type's objects
//!     filtered, ordered, projected and with relations followed (`query.rs`).
//!   * **The model as a whole** (`/model/…`) — sync it into Graph Storage, read
//!     that graph back, import an uploaded model as the active ontology.
//!   * **History** (`/model/versions`, `/model/revert`) — list the model's
//!     versions and restore an earlier one.

use std::sync::Arc;

use axum::extract::{Path, Query};
use axum::{Extension, Router};
use serde_json::Value;
use studio_kit_ports::model::{DOMAIN_TYPE_DORMANT, DOMAIN_TYPE_NOT_INSTALLED, TypeAbsence};
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;

use super::ontology::{EntitySpec, FieldEdit, FieldSpec};
use super::service::{CONFORMANCE_LIMIT, DomainModelService, WriteOptions};
use super::validate::ValidateMode;
use crate::pagination::{PageQuery, page_of};
use crate::user_profile::OrgAuthority;

/// Errors attributable to a domain-model resource (e.g. an unknown type).
#[resource_error(gts_id!("cf.studio._.domain_model.v1~"))]
pub struct StudioDomainModelError;

/// Service handle carried in the router, with who may change the model.
#[derive(Clone)]
pub struct Handle(
    pub Arc<DomainModelService>,
    pub Option<Arc<dyn OrgAuthority>>,
);

/// The privilege that changes the model (ADR-0035 §1).
///
/// Changing the model is administration: one answer per organization, no rows
/// filtered. So it is answered here, from the access config through
/// studio-user, and never by the PDP, whose clamp would admit every member.
const MODEL_PRIVILEGE: &str = "domain.model";

/// May the caller change this organization's model? An owner or a platform
/// administrator may; on the roles model, so may whoever holds `domain.model`.
/// Without studio-user nobody can be shown to hold it, so nobody does.
async fn may_edit_model(ctx: &SecurityContext, handle: &Handle) -> bool {
    match &handle.1 {
        Some(authority) => {
            authority
                .may_administer(ctx, ctx.subject_tenant_id(), MODEL_PRIVILEGE)
                .await
        }
        None => false,
    }
}

/// What an object route answers when the policy refused, or could not be
/// asked (ADR-0035 §7): 403 and 503, never the 500 or 400 other failures get.
fn access_problem(e: &anyhow::Error) -> Option<CanonicalError> {
    Some(match super::access::access_error(e)? {
        super::access::AccessError::Denied => StudioDomainModelError::permission_denied()
            .with_reason("DOMAIN_OBJECT_ACCESS_DENIED")
            .create(),
        super::access::AccessError::Unavailable(m) => CanonicalError::service_unavailable()
            .with_detail(m.clone())
            .create(),
        super::access::AccessError::Held(_) => StudioDomainModelError::permission_denied()
            .with_reason("DOMAIN_OBJECT_HELD_BY_GEAR")
            .create(),
        super::access::AccessError::Absent(absence) => absence_problem(absence),
    })
}

/// The REST answer to a type not in use here (ADR-0070 §4, Amendment 1), the
/// same from every gear that refuses it (`port::absence_problem`): a failed
/// precondition with `DOMAIN_TYPE_DORMANT` naming the kit for a write to a
/// dormant type, a not-found whose resource is `DOMAIN_TYPE_NOT_INSTALLED:<kit>`
/// for a type the caller's organization does not have installed.
pub fn absence_problem(absence: &TypeAbsence) -> CanonicalError {
    match absence {
        TypeAbsence::Dormant { kit, .. } => StudioDomainModelError::failed_precondition()
            .with_precondition_violation(kit.clone(), absence.to_string(), DOMAIN_TYPE_DORMANT)
            .create(),
        TypeAbsence::NotInstalled { kit, .. } => {
            StudioDomainModelError::not_found(absence.to_string())
                .with_resource(format!("{DOMAIN_TYPE_NOT_INSTALLED}:{kit}"))
                .create()
        }
    }
}

async fn require_model_authority(ctx: &SecurityContext, handle: &Handle) -> ApiResult<()> {
    if may_edit_model(ctx, handle).await {
        Ok(())
    } else {
        Err(StudioDomainModelError::permission_denied()
            .with_reason("DOMAIN_MODEL_ADMIN_REQUIRED")
            .create())
    }
}

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

// ── DTOs ──────────────────────────────────────────────────────────────────

/// The stored ontology — every domain type with its fields and relations.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct TypesResponse {
    /// The domain-entity document, the shape the model UI renders from.
    #[schema(value_type = Object)]
    pub ontology: Value,
    /// Whether the caller may change the model (`domain.model`, ADR-0035), so a
    /// portal can hide the controls it would be refused.
    pub can_edit_model: bool,
    /// The GTS ids the types and relation kinds are registered under:
    /// `{types: {id: {type, stored_as}}, relations: {kind: {type, stored_as}}}`.
    #[schema(value_type = Object)]
    pub gts: Value,
}

/// How many objects of each type the organization holds.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct TypeCountsResponse {
    /// Type id → live objects. A type with none is absent.
    #[schema(value_type = Object)]
    pub counts: Value,
    /// False while the read model is still being filled: ask again shortly.
    pub complete: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct CreateObjectRequest {
    /// The type to instantiate: an ontology id (`role-assignment`), a node type
    /// id (`gts.cf.studio.domain.role_assignment.v1~`) or its leaf.
    #[serde(rename = "type")]
    pub type_ref: String,
    /// A caller-chosen stable key; the same `(type, key, project_id)` upserts.
    pub key: String,
    /// The project the object belongs to, as its tenant id (API rule C2). The
    /// same key in two projects is two objects; omitted = organization-wide.
    /// Project-scoped grants reach an object through this (ADR-0035 §3).
    #[serde(default)]
    pub project_id: Option<String>,
    /// Deprecated alias of `project_id`, kept for callers written before it.
    /// A value that is not a tenant id is stored as before and is
    /// organization-wide for authorization.
    #[serde(default)]
    pub scope: Option<String>,
    /// How hard to check the payload against the type: `off`, `warn` (the
    /// default) or `strict`. The report comes back either way; `strict` also
    /// refuses the write. `warn` is the default because the model declares
    /// fields the graph supplies rather than the caller, and 560 required
    /// fields across the model would otherwise refuse nearly every object.
    #[serde(default)]
    pub validate: Option<String>,
    /// Refuse the write if the object already exists, instead of replacing it.
    /// The only conditional write the graph can express: it takes an expected
    /// version on write but reports none on read, so an `if_version` for a
    /// read-then-update has nothing to pass back (`docs/upstream/gears-rust-issues.md`
    /// §5). Default false — the historical upsert.
    #[serde(default)]
    pub if_absent: bool,
    /// The object payload. A `name` field, if present, is used as the node's
    /// display name.
    #[schema(value_type = Object)]
    pub value: Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CreateObjectResponse {
    /// Whether the write was conditional on the object not already existing.
    pub if_absent: bool,
    /// The mode the payload was checked in.
    pub validate: String,
    /// Where the payload disagrees with the type — empty when it fits. Reported
    /// in `warn` too, where the write went ahead anyway.
    pub violations: Vec<ViolationDto>,
    /// Fields the payload carries that the type does not declare. Legal — the
    /// payload is open — and worth seeing: it is the model falling behind what
    /// is actually stored.
    pub undeclared: Vec<String>,
    pub type_id: String,
    pub instance_id: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ViolationDto {
    /// The field, empty when the payload itself is at fault.
    pub field: String,
    /// `missing` | `type` | `enum`.
    pub kind: String,
    pub detail: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct EffectivePropertyDto {
    pub name: String,
    /// The declared type expression, verbatim.
    #[serde(rename = "type")]
    pub type_expr: String,
    pub required: bool,
    pub description: String,
    /// The entity that declares it — the type itself, or the base it comes
    /// from.
    pub declared_by: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct EffectiveTypeResponse {
    pub id: String,
    pub name: String,
    pub description: String,
    pub bucket: String,
    /// The type and every base it extends, nearest first.
    pub ancestors: Vec<String>,
    /// Every field the type has, own and inherited, base-first.
    pub properties: Vec<EffectivePropertyDto>,
    /// Relations declared on the type or on any of its bases.
    pub relations: Vec<DeclaredRelationDto>,
}

#[derive(Debug, serde::Deserialize)]
pub struct ObjectsQuery {
    /// Filter to one type (ontology id, node type id or leaf). Omitted = every
    /// domain type.
    #[serde(default)]
    pub r#type: Option<String>,
    /// Filter to one workspace/project scope. Omitted = every scope.
    #[serde(default)]
    pub scope: Option<String>,
    /// `?offset=&limit=` — see [`crate::pagination`].
    #[serde(flatten)]
    pub page: PageQuery,
}

/// One stored object.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ObjectDto {
    pub type_id: String,
    pub instance_id: String,
    #[schema(value_type = Object)]
    pub value: Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ObjectListResponse {
    pub objects: Vec<ObjectDto>,
    /// Objects matching the type/scope filter across every page, so a caller
    /// can show "N of M" and knows a next page exists exactly when
    /// `offset + objects.len() < total`.
    pub total: u32,
}

/// One relation as registered, with its endpoint typing.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RelationDto {
    /// Relation verb: `member`, `owns`, `references` or `composes`.
    pub relation: String,
    /// GTS edge type id.
    pub type_id: String,
    /// Node type ids allowed as the source (empty = unconstrained).
    pub src_types: Vec<String>,
    /// Node type ids allowed as the target (empty = unconstrained).
    pub dst_types: Vec<String>,
}

/// A relation target that names an entity outside the current ontology.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct UnresolvedTargetDto {
    /// The source entity declaring the relation.
    pub source: String,
    /// The target entity name, not yet resolvable (a cross-bucket type).
    pub target: String,
}

/// One declared relation with its cardinality.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DeclaredRelationDto {
    pub source: String,
    pub name: String,
    pub verb: String,
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_entity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cardinality: Option<String>,
    pub label: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RelationCatalogResponse {
    /// Every relation verb with its endpoint typing (how relations are synced).
    pub relations: Vec<RelationDto>,
    /// Every declared relation as a named row, with its cardinality/label.
    pub declared: Vec<DeclaredRelationDto>,
    /// Cross-bucket targets omitted from `dst_types` until their buckets are
    /// synced — the relations that reach beyond the current slice.
    pub unresolved: Vec<UnresolvedTargetDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct CreateRelationRequest {
    /// Relation kind: `member`, `owns`, `references` or `composes`.
    pub relation: String,
    /// Instance id of the source object.
    pub from: String,
    /// Instance id of the target object.
    pub to: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CreateRelationResponse {
    /// The relation verb the edge type is for.
    pub verb: String,
    /// The declared relation's property name in the model.
    pub name: Option<String>,
    /// Its human label from the model.
    pub label: Option<String>,
    /// The cardinality the model states for it.
    pub cardinality: Option<String>,
    pub type_id: String,
    pub from: String,
    pub to: String,
}

/// What a model-graph sync wrote.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ModelSyncResponse {
    /// The model version now stored.
    pub version: u64,
    /// Type ids that kept the schema they were first registered with because
    /// the model now declares different search paths for them. Their payloads
    /// still store and read normally; only the indexing is pinned, and moving
    /// it is a graph-storage type migration.
    pub pinned_types: Vec<String>,
    /// Object-type nodes upserted (one per entity).
    pub object_types: u64,
    /// `inherits` edges upserted.
    pub inherits: u64,
    /// `declares` edges upserted.
    pub declares: u64,
    /// Endpoints skipped because they named no modeled entity.
    pub skipped_endpoints: u64,
}

/// Upload a Studio domain model to make it the active ontology.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ImportModelRequest {
    /// The domain-entity document (same shape as `GET /types` returns).
    #[schema(value_type = Object)]
    pub ontology: Value,
}

/// What an import loaded.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ImportModelResponse {
    pub entities: u64,
    pub buckets: u64,
    pub node_types: u64,
    pub edge_types: u64,
}

/// One object-type node of the model graph, read back from the store.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ModelGraphNodeDto {
    /// Node key (deterministic id of the object type).
    pub key: String,
    /// Entity display name.
    pub name: String,
    /// The object-type payload (id, bucket, extends, field/relation counts…).
    #[schema(value_type = Object)]
    pub payload: Value,
}

/// One model-graph edge (inherits/declares), endpoints by node key.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ModelGraphEdgeDto {
    pub type_id: String,
    pub from: String,
    pub to: String,
    /// Edge properties (declares: name/verb/cardinality/label; else empty).
    #[schema(value_type = Object)]
    pub payload: Value,
}

/// The model graph read back out of Graph Storage.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ModelGraphResponse {
    pub nodes: Vec<ModelGraphNodeDto>,
    pub edges: Vec<ModelGraphEdgeDto>,
}

/// One created object as a graph node.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ObjectGraphNodeDto {
    pub instance_id: String,
    /// Entity type id (e.g. `team`).
    pub entity: String,
    pub bucket: String,
    pub name: String,
    /// The object's stored payload (its document in Graph Storage).
    #[schema(value_type = Object)]
    pub value: Value,
}

/// The instance graph: created objects and the relations between them.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ObjectsGraphResponse {
    pub nodes: Vec<ObjectGraphNodeDto>,
    pub edges: Vec<ModelGraphEdgeDto>,
    /// Nodes returned (never above `limit`).
    pub total: u32,
    /// True when the bound cut the result: narrow with `type`/`scope`, or raise
    /// `limit`, to see the rest.
    pub truncated: bool,
}

#[derive(Debug, serde::Deserialize)]
pub struct ObjectsGraphQuery {
    /// Filter to one type (ontology id, node type id or leaf). Omitted = every
    /// domain type.
    #[serde(default)]
    pub r#type: Option<String>,
    /// Filter to one workspace/project scope. Omitted = every scope.
    #[serde(default)]
    pub scope: Option<String>,
    /// Node ceiling. Default 500, capped at 5000; a rendered graph stops being
    /// readable long before either.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Default and ceiling for the instance graph's node bound.
const OBJECTS_GRAPH_LIMIT: usize = 500;
const OBJECTS_GRAPH_MAX_LIMIT: usize = 5000;

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AddTabRequest {
    /// The tab's name: the relation's, lowercase (`risks`).
    pub name: String,
    /// What the tab says (`Risks`); the name when empty.
    pub label: Option<String>,
    /// The type whose objects it lists.
    pub target: String,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct AddFieldRequest {
    /// Field name.
    pub name: String,
    /// Field type (a domain-model type expression, e.g. `string`, `EntityId`).
    #[serde(rename = "type")]
    pub type_name: String,
    /// Optional human description.
    #[serde(default)]
    pub description: Option<String>,
    /// Whether the field is required.
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct EditFieldRequest {
    /// Rename the field. The stored objects are moved onto the new key unless
    /// `migrate` says otherwise.
    #[serde(default)]
    pub rename_to: Option<String>,
    /// Change the declared type expression.
    #[serde(default, rename = "type")]
    pub type_name: Option<String>,
    /// Make the field required, or stop requiring it.
    #[serde(default)]
    pub required: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    /// Move the stored objects onto the new key when renaming. Default true —
    /// a rename without it leaves every stored object holding a key the model
    /// no longer knows.
    #[serde(default = "migrate_default")]
    pub migrate: bool,
}

fn migrate_default() -> bool {
    true
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct EditFieldResponse {
    /// The updated type definition.
    #[schema(value_type = Object)]
    pub entity: Value,
    /// The model version this edit produced.
    pub version: u64,
    /// Stored objects rewritten to follow a rename. Absent when the edit was
    /// not a rename, or when migration was declined.
    pub migrated: Option<u64>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ConformanceCountDto {
    pub field: String,
    /// `missing` | `type` | `enum`. Absent for an undeclared field, which is
    /// not a violation.
    pub kind: Option<String>,
    pub count: u64,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ConformanceSampleDto {
    pub instance_id: String,
    pub violations: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ConformanceResponse {
    #[serde(rename = "type")]
    pub type_id: String,
    /// Objects read. Bounded — see `truncated`.
    pub checked: u64,
    /// Of those, how many satisfy the type as it is now.
    pub conforming: u64,
    /// There were more objects than were read; the counts cover `checked`.
    pub truncated: bool,
    /// Violations by field, most frequent first.
    pub violations: Vec<ConformanceCountDto>,
    /// Fields the objects carry that the type does not declare, most frequent
    /// first. Legal, and usually what a rename or a removal leaves behind.
    pub undeclared: Vec<ConformanceCountDto>,
    /// A few offending objects, so the counts can be traced to something.
    pub sample: Vec<ConformanceSampleDto>,
}

/// One object stored with a free-form scope.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct LegacyScopedDto {
    pub instance_id: String,
    /// The object's entity (`project`, `team`, …).
    pub entity: String,
    pub name: Option<String>,
    /// The scope it was written with, which names no tenant.
    pub scope: String,
}

/// Objects whose scope is not a project, so no project grant reaches them.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct LegacyScopesResponse {
    pub items: Vec<LegacyScopedDto>,
    /// Matches across every page.
    pub total: u32,
    /// False when the organization holds more objects than one report reads
    /// (5 000), so `total` covers the first 5 000 only.
    pub complete: bool,
    /// How many objects the report read to find these.
    pub scanned: u64,
}

#[derive(Debug, serde::Deserialize)]
pub struct LegacyScopesQuery {
    #[serde(flatten)]
    pub page: PageQuery,
}

#[derive(Debug, serde::Deserialize)]
pub struct TypesQuery {
    /// `dormant` adds the types and fields kits left behind; only an
    /// administrator of the model is answered with them.
    pub include: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
pub struct ConformanceQuery {
    /// Narrow to one workspace/project scope.
    pub scope: Option<String>,
    /// Cap how many objects are read.
    pub limit: Option<usize>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct AddFieldResponse {
    /// The updated entity definition.
    #[schema(value_type = Object)]
    pub entity: Value,
    /// The model version this edit produced.
    pub version: u64,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RevisionDto {
    /// The version number. Also its position in the history.
    pub version: u64,
    /// RFC-3339, when the change was made.
    pub at: String,
    /// The subject that made it.
    pub by: String,
    /// `seed` | `add_field` | `import` | `revert`.
    pub op: String,
    /// The entity it touched; empty for a whole-model change.
    pub target: String,
    /// One line describing the change.
    pub summary: String,
    /// The RFC-6902 patch that made it, over the ontology document.
    #[schema(value_type = Object)]
    pub patch: Value,
    /// Its inverse. Empty when the change cannot be undone (an import
    /// replaces the whole document), which also blocks reverting past it.
    #[schema(value_type = Object)]
    pub undo: Value,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RevisionsResponse {
    /// The history, newest first.
    pub revisions: Vec<RevisionDto>,
    /// The current version.
    pub head: u64,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct RevertRequest {
    /// The version to restore the model to.
    pub to: u64,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct RevertResponse {
    /// The new head. A revert is recorded as a version of its own, so history
    /// is appended to rather than rewritten.
    pub version: u64,
    /// The versions it undid, newest first.
    pub undone: Vec<u64>,
}

// ── Handlers ──────────────────────────────────────────────────────────────

async fn list_types(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Query(q): Query<TypesQuery>,
) -> ApiResult<JsonBody<TypesResponse>> {
    let ontology = handle
        .0
        .ontology_document(&ctx)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let can_edit_model = may_edit_model(&ctx, &handle).await;
    // What kits left dormant shows only in Admin › Domain model, which asks
    // for it (ADR-0070 §4); every other screen reads the installed model.
    let with_dormant = can_edit_model
        && q.include
            .as_deref()
            .is_some_and(|i| i.split(',').any(|p| p.trim() == "dormant"));
    let ontology = if with_dormant {
        ontology
    } else {
        super::ontology::Ontology::without_dormant(&ontology)
    };
    let ontology = super::ontology::Ontology::from_value(ontology)
        .map_err(|error| CanonicalError::internal(error.to_string()).create())?;
    let gts = super::gts::catalog_of(&ontology);
    Ok(Json(TypesResponse {
        ontology: with_writers_off(
            with_origins(ontology.into_document()),
            &crate::composition::gears_off(),
        ),
        can_edit_model,
        gts,
    }))
}

/// Mark `meta.writer_off = true` on every type a gear this deployment does
/// not run holds (`meta.held_by`, `STUDIO_KITS_ENABLED`): nobody writes it
/// here, so a portal draws no tab for it. A minimal Studio drew empty tabs
/// like `repository_file` from an organization's model (2026-12-01).
fn with_writers_off(mut ontology: Value, gears_off: &[&str]) -> Value {
    if gears_off.is_empty() {
        return ontology;
    }
    if let Some(entities) = ontology.get_mut("entities").and_then(Value::as_array_mut) {
        for e in entities {
            let held_by = e.pointer("/meta/held_by").and_then(Value::as_str);
            if held_by.is_some_and(|gear| gears_off.contains(&gear)) {
                e["meta"]["writer_off"] = Value::Bool(true);
            }
        }
    }
    ontology
}

#[cfg(test)]
mod writers_off_tests {
    use crate::kit_registry::testing::{BOARD_GEAR, NOTES_GEAR};
    use serde_json::json;

    #[test]
    fn a_type_a_stopped_gear_holds_is_marked_and_no_other() {
        let doc = json!({"entities": [
            {"id": "fx-note", "meta": {"held_by": NOTES_GEAR}},
            {"id": "fx-board-card", "meta": {"held_by": BOARD_GEAR}},
            {"id": "person"},
        ]});
        let out = super::with_writers_off(doc.clone(), &[NOTES_GEAR]);
        assert_eq!(out["entities"][0]["meta"]["writer_off"], json!(true));
        assert!(out["entities"][1]["meta"].get("writer_off").is_none());
        assert!(out["entities"][2].get("meta").is_none());
        // Every kit running: the document is left as it is.
        assert_eq!(super::with_writers_off(doc.clone(), &[]), doc);
    }
}

/// Mark Studio's own types `meta.origin = "studio"` in the document a
/// screen reads, so it can tell them from what an upload, a gear or an
/// administrator added (whose `meta.origin` / `meta.held_by` are stored).
fn with_origins(mut ontology: Value) -> Value {
    let studio = super::ontology::Ontology::studio_type_ids();
    if let Some(entities) = ontology.get_mut("entities").and_then(Value::as_array_mut) {
        for e in entities {
            let id = e.get("id").and_then(Value::as_str).unwrap_or_default();
            if !studio.iter().any(|s| s == id) {
                continue;
            }
            if !e.get("meta").is_some_and(Value::is_object) {
                e["meta"] = serde_json::json!({});
            }
            e["meta"]["origin"] = serde_json::json!("studio");
        }
    }
    ontology
}

async fn type_counts(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
) -> ApiResult<JsonBody<TypeCountsResponse>> {
    let counts = handle
        .0
        .type_counts(&ctx)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok(Json(TypeCountsResponse {
        complete: counts.is_some(),
        counts: serde_json::to_value(counts.unwrap_or_default()).unwrap_or(Value::Null),
    }))
}

async fn get_type(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Path(id): Path<String>,
) -> ApiResult<JsonBody<EffectiveTypeResponse>> {
    let t = handle
        .0
        .effective_type(&ctx, id.trim())
        .await
        .map_err(|e| {
            StudioDomainModelError::invalid_argument()
                .with_constraint(format!("{e:#}"))
                .create()
        })?;
    Ok(Json(EffectiveTypeResponse {
        id: t.entity_id,
        name: t.name,
        description: t.description,
        bucket: t.bucket,
        ancestors: t.ancestors,
        properties: t
            .properties
            .into_iter()
            .map(|p| EffectivePropertyDto {
                name: p.name,
                type_expr: p.type_expr,
                required: p.required,
                description: p.description,
                declared_by: p.declared_by,
            })
            .collect(),
        relations: t
            .relations
            .into_iter()
            .map(|d| DeclaredRelationDto {
                source: d.source,
                name: d.name,
                verb: d.verb,
                target: d.target,
                target_entity: d.target_entity,
                cardinality: d.cardinality,
                label: d.label,
            })
            .collect(),
    }))
}

async fn create_object(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Json(req): Json<CreateObjectRequest>,
) -> ApiResult<(StatusCode, JsonBody<CreateObjectResponse>)> {
    let validate = ValidateMode::parse(req.validate.as_deref().unwrap_or("")).map_err(|e| {
        StudioDomainModelError::invalid_argument()
            .with_constraint(e)
            .create()
    })?;
    // `project_id` must name a tenant: it is what a project-scoped grant is
    // matched against. The deprecated `scope` keeps taking anything, as it did.
    let project = match (req.project_id, req.scope) {
        (Some(p), _) => {
            let p = p.trim().to_string();
            if uuid::Uuid::parse_str(&p).is_err() {
                return Err(StudioDomainModelError::invalid_argument()
                    .with_constraint(format!("`project_id` is a project's tenant id, not `{p}`"))
                    .create());
            }
            Some(p)
        }
        (None, scope) => scope,
    };
    let created = handle
        .0
        .create_object(
            &ctx,
            req.type_ref.trim(),
            req.key.trim(),
            WriteOptions {
                scope: project.as_deref(),
                if_absent: req.if_absent,
                validate,
            },
            req.value,
        )
        .await
        .map_err(|e| {
            access_problem(&e).unwrap_or_else(|| {
                StudioDomainModelError::invalid_argument()
                    .with_constraint(format!("{e:#}"))
                    .create()
            })
        })?;
    let created = CreateObjectResponse {
        type_id: created.type_id,
        instance_id: created.instance_id,
        if_absent: req.if_absent,
        validate: validate.as_str().to_string(),
        violations: created
            .report
            .violations
            .into_iter()
            .map(|v| ViolationDto {
                field: v.field,
                kind: v.kind.to_string(),
                detail: v.detail,
            })
            .collect(),
        undeclared: created.report.undeclared,
    };
    Ok((StatusCode::CREATED, Json(created)))
}

async fn list_objects(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Query(q): Query<ObjectsQuery>,
) -> ApiResult<JsonBody<ObjectListResponse>> {
    let filter = q.r#type.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let scope = q.scope.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let objects = handle
        .0
        .list_objects(&ctx, filter, scope)
        .await
        .map_err(|e| {
            access_problem(&e)
                .unwrap_or_else(|| CanonicalError::internal(format!("{e:#}")).create())
        })?;
    let mut objects: Vec<ObjectDto> = objects
        .into_iter()
        .map(|n| ObjectDto {
            type_id: n.type_id,
            instance_id: n.instance_id,
            value: n.value,
        })
        .collect();
    // Page over a stable order: the graph adapters return storage pages in no
    // particular order, and an unordered sequence would let one page repeat a
    // row the previous page already carried.
    objects.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
    let (objects, total) = page_of(objects, q.page);
    Ok(Json(ObjectListResponse { objects, total }))
}

async fn relation_catalog(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
) -> ApiResult<JsonBody<RelationCatalogResponse>> {
    let catalog = handle
        .0
        .relation_catalog(&ctx)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok(Json(RelationCatalogResponse {
        relations: catalog
            .relations
            .into_iter()
            .map(|r| RelationDto {
                relation: r.relation_kind,
                type_id: r.type_id,
                src_types: r.src_type_ids,
                dst_types: r.dst_type_ids,
            })
            .collect(),
        declared: catalog
            .declared
            .into_iter()
            .map(|d| DeclaredRelationDto {
                source: d.source,
                name: d.name,
                verb: d.verb,
                target: d.target,
                target_entity: d.target_entity,
                cardinality: d.cardinality,
                label: d.label,
            })
            .collect(),
        unresolved: catalog
            .unresolved
            .into_iter()
            .map(|(source, target)| UnresolvedTargetDto { source, target })
            .collect(),
    }))
}

async fn create_relation(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Json(req): Json<CreateRelationRequest>,
) -> ApiResult<(StatusCode, JsonBody<CreateRelationResponse>)> {
    let created = handle
        .0
        .create_relation(&ctx, req.relation.trim(), req.from.trim(), req.to.trim())
        .await
        .map_err(|e| {
            access_problem(&e).unwrap_or_else(|| {
                StudioDomainModelError::invalid_argument()
                    .with_constraint(format!("{e:#}"))
                    .create()
            })
        })?;
    Ok((
        StatusCode::CREATED,
        Json(CreateRelationResponse {
            type_id: created.type_id,
            verb: created.verb,
            name: created.name,
            label: created.label,
            cardinality: created.cardinality,
            from: req.from,
            to: req.to,
        }),
    ))
}

async fn sync_model(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
) -> ApiResult<JsonBody<ModelSyncResponse>> {
    require_model_authority(&ctx, &handle).await?;
    let r = handle
        .0
        .sync_model(&ctx)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok(Json(ModelSyncResponse {
        version: r.version,
        pinned_types: r.pinned_types,
        object_types: r.object_types,
        inherits: r.inherits,
        declares: r.declares,
        skipped_endpoints: r.skipped_endpoints,
    }))
}

async fn import_model(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Json(req): Json<ImportModelRequest>,
) -> ApiResult<JsonBody<ImportModelResponse>> {
    require_model_authority(&ctx, &handle).await?;
    let s = handle
        .0
        .import_model(&ctx, req.ontology)
        .await
        .map_err(|e| {
            StudioDomainModelError::invalid_argument()
                .with_constraint(format!("{e:#}"))
                .create()
        })?;
    Ok(Json(ImportModelResponse {
        entities: s.entities,
        buckets: s.buckets,
        node_types: s.node_types,
        edge_types: s.edge_types,
    }))
}

async fn model_graph(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
) -> ApiResult<JsonBody<ModelGraphResponse>> {
    let (nodes, edges) = handle
        .0
        .model_graph_view(&ctx)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    Ok(Json(ModelGraphResponse {
        nodes: nodes
            .into_iter()
            .map(|n| ModelGraphNodeDto {
                key: n.instance_id,
                name: n
                    .value
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                payload: n.value,
            })
            .collect(),
        edges: edges
            .into_iter()
            .map(|e| ModelGraphEdgeDto {
                type_id: e.type_id,
                from: e.from,
                to: e.to,
                payload: e.payload,
            })
            .collect(),
    }))
}

async fn objects_graph(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Query(q): Query<ObjectsGraphQuery>,
) -> ApiResult<JsonBody<ObjectsGraphResponse>> {
    let limit = q
        .limit
        .unwrap_or(OBJECTS_GRAPH_LIMIT)
        .clamp(1, OBJECTS_GRAPH_MAX_LIMIT);
    let type_ref = q.r#type.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let scope = q.scope.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (nodes, edges, truncated) = handle
        .0
        .objects_graph(&ctx, limit, type_ref, scope)
        .await
        .map_err(|e| {
            access_problem(&e)
                .unwrap_or_else(|| CanonicalError::internal(format!("{e:#}")).create())
        })?;
    let total = nodes.len() as u32;
    Ok(Json(ObjectsGraphResponse {
        total,
        truncated,
        nodes: nodes
            .into_iter()
            .map(|n| ObjectGraphNodeDto {
                instance_id: n.instance_id,
                entity: n.entity,
                bucket: n.bucket,
                name: n.name,
                value: n.value,
            })
            .collect(),
        edges: edges
            .into_iter()
            .map(|e| ModelGraphEdgeDto {
                type_id: e.type_id,
                from: e.from,
                to: e.to,
                payload: serde_json::json!({}),
            })
            .collect(),
    }))
}

/// A new type for the model.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct CreateTypeRequest {
    /// The type id: lower-case words joined by hyphens (`workspace`, `budget-line`).
    pub id: String,
    /// What people call it; the id when absent.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// The bucket it is drawn in; its base's when absent.
    #[serde(default)]
    pub bucket: Option<String>,
    /// The type it extends (`managed-object`), whose fields and relations it inherits.
    #[serde(default)]
    pub extends: Option<String>,
}

async fn create_type(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Json(req): Json<CreateTypeRequest>,
) -> ApiResult<(StatusCode, JsonBody<AddFieldResponse>)> {
    require_model_authority(&ctx, &handle).await?;
    let (entity, version) = handle
        .0
        .add_type(
            &ctx,
            EntitySpec {
                id: req.id,
                name: req.name.unwrap_or_default(),
                description: req.description,
                bucket: req.bucket,
                extends: req.extends,
                origin: Some("organization".to_string()),
            },
        )
        .await
        .map_err(|e| {
            StudioDomainModelError::invalid_argument()
                .with_constraint(format!("{e:#}"))
                .create()
        })?;
    Ok((
        StatusCode::CREATED,
        Json(AddFieldResponse { entity, version }),
    ))
}

async fn add_tab(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Path(id): Path<String>,
    Json(req): Json<AddTabRequest>,
) -> ApiResult<JsonBody<AddFieldResponse>> {
    require_model_authority(&ctx, &handle).await?;
    let (entity, version) = handle
        .0
        .add_tab(
            &ctx,
            &id,
            &req.name,
            req.label.as_deref().unwrap_or_default(),
            &req.target,
        )
        .await
        .map_err(|e| {
            let why = format!("{e:#}");
            if why.ends_with(&format!("unknown domain entity: {}", id.trim())) {
                StudioDomainModelError::not_found(why)
                    .with_resource(id.trim().to_string())
                    .create()
            } else {
                StudioDomainModelError::invalid_argument()
                    .with_constraint(why)
                    .create()
            }
        })?;
    Ok(Json(AddFieldResponse { entity, version }))
}

async fn add_field(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Path(id): Path<String>,
    Json(req): Json<AddFieldRequest>,
) -> ApiResult<JsonBody<AddFieldResponse>> {
    require_model_authority(&ctx, &handle).await?;
    let entity = handle
        .0
        .add_field(
            &ctx,
            id.trim(),
            FieldSpec {
                name: req.name.trim().to_string(),
                type_name: req.type_name.trim().to_string(),
                description: req.description,
                required: req.required,
            },
        )
        .await
        .map_err(|e| {
            access_problem(&e).unwrap_or_else(|| {
                StudioDomainModelError::invalid_argument()
                    .with_constraint(format!("{e:#}"))
                    .create()
            })
        })?;
    let (entity, version) = entity;
    Ok(Json(AddFieldResponse { entity, version }))
}

async fn edit_field(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Path((id, name)): Path<(String, String)>,
    Json(req): Json<EditFieldRequest>,
) -> ApiResult<JsonBody<EditFieldResponse>> {
    require_model_authority(&ctx, &handle).await?;
    let edited = handle
        .0
        .edit_field(
            &ctx,
            id.trim(),
            name.trim(),
            FieldEdit {
                rename_to: req.rename_to.map(|s| s.trim().to_string()),
                type_name: req.type_name.map(|s| s.trim().to_string()),
                required: req.required,
                description: req.description,
            },
            req.migrate,
        )
        .await
        .map_err(|e| {
            access_problem(&e).unwrap_or_else(|| {
                StudioDomainModelError::invalid_argument()
                    .with_constraint(format!("{e:#}"))
                    .create()
            })
        })?;
    Ok(Json(EditFieldResponse {
        entity: edited.entity,
        version: edited.version,
        migrated: edited.migrated,
    }))
}

async fn remove_field(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Path((id, name)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    require_model_authority(&ctx, &handle).await?;
    // The edited type is not echoed: `GET /types/{id}` reads it back, the
    // `head` of `GET /model/versions` is the version it produced, and a DELETE
    // answers 204 (docs/api-conventions.md).
    handle
        .0
        .remove_field(&ctx, id.trim(), name.trim())
        .await
        .map_err(|e| {
            StudioDomainModelError::invalid_argument()
                .with_constraint(format!("{e:#}"))
                .create()
        })?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_legacy_scopes(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Query(q): Query<LegacyScopesQuery>,
) -> ApiResult<JsonBody<LegacyScopesResponse>> {
    let r = handle
        .0
        .legacy_scopes(&ctx, CONFORMANCE_LIMIT)
        .await
        .map_err(|e| {
            access_problem(&e)
                .unwrap_or_else(|| CanonicalError::internal(format!("{e:#}")).create())
        })?;
    let complete = r.complete;
    let scanned = r.scanned as u64;
    let rows: Vec<LegacyScopedDto> = r
        .items
        .into_iter()
        .map(|i| LegacyScopedDto {
            instance_id: i.instance_id,
            entity: i.entity,
            name: i.name,
            scope: i.scope,
        })
        .collect();
    let (items, total) = page_of(rows, q.page);
    Ok(Json(LegacyScopesResponse {
        items,
        total,
        complete,
        scanned,
    }))
}

async fn conformance(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Path(id): Path<String>,
    Query(q): Query<ConformanceQuery>,
) -> ApiResult<JsonBody<ConformanceResponse>> {
    let limit = q.limit.unwrap_or(CONFORMANCE_LIMIT).clamp(1, 50_000);
    let scope = q.scope.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let r = handle
        .0
        .conformance(&ctx, id.trim(), scope, limit)
        .await
        .map_err(|e| {
            access_problem(&e).unwrap_or_else(|| {
                StudioDomainModelError::invalid_argument()
                    .with_constraint(format!("{e:#}"))
                    .create()
            })
        })?;
    Ok(Json(ConformanceResponse {
        type_id: r.entity_id,
        checked: r.checked,
        conforming: r.conforming,
        truncated: r.truncated,
        violations: r
            .violations
            .into_iter()
            .map(|(field, kind, count)| ConformanceCountDto {
                field,
                kind: Some(kind),
                count,
            })
            .collect(),
        undeclared: r
            .undeclared
            .into_iter()
            .map(|(field, count)| ConformanceCountDto {
                field,
                kind: None,
                count,
            })
            .collect(),
        sample: r
            .sample
            .into_iter()
            .map(|(instance_id, violations)| ConformanceSampleDto {
                instance_id,
                violations,
            })
            .collect(),
    }))
}

async fn list_revisions(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
) -> ApiResult<JsonBody<RevisionsResponse>> {
    let revisions = handle
        .0
        .revisions(&ctx)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?;
    let head = revisions.first().map(|r| r.version).unwrap_or(0);
    Ok(Json(RevisionsResponse {
        head,
        revisions: revisions
            .into_iter()
            .map(|r| RevisionDto {
                version: r.version,
                at: r.at,
                by: r.by,
                op: r.op,
                target: r.target,
                summary: r.summary,
                patch: r.patch,
                undo: r.undo,
            })
            .collect(),
    }))
}

async fn revert_model(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Json(req): Json<RevertRequest>,
) -> ApiResult<JsonBody<RevertResponse>> {
    require_model_authority(&ctx, &handle).await?;
    let r = handle.0.revert(&ctx, req.to).await.map_err(|e| {
        StudioDomainModelError::invalid_argument()
            .with_constraint(format!("{e:#}"))
            .create()
    })?;
    Ok(Json(RevertResponse {
        version: r.version,
        undone: r.undone,
    }))
}

/// One query over a type's objects. Experimental: the shape may still change.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct QueryObjectsRequest {
    /// The type to read: an ontology id (`project`), a node type id or its leaf.
    /// The answer holds objects of every type that extends it too, each row
    /// naming its own type as `entity`; `_type` in `where` narrows by it.
    #[serde(rename = "type")]
    pub type_ref: String,
    /// The project the objects belong to (its tenant id), as `POST /objects`
    /// took it. Applies to the queried type; included relations are narrowed by
    /// what the caller may read, not by this.
    #[serde(default)]
    pub project_id: Option<String>,
    /// Several projects at once (their tenant ids, at most 200): objects of
    /// any of them, in one read. Not with `project_id`. Each must be one the
    /// caller may read, or the whole request is refused with a 403 naming it.
    #[serde(default)]
    pub project_ids: Option<Vec<String>>,
    /// A boolean expression over the type's fields:
    /// `{"status": {"_eq": "active"}}`, combined with `_and`, `_or`, `_not`.
    /// Operators: `_eq _neq _gt _gte _lt _lte _in _nin _contains _ilike
    /// _nilike _is_null`. `_ilike` is SQL's case-insensitive `LIKE` over the
    /// whole value (`%` any run, `_` one character, a backslash escapes
    /// either), on a string or a number's text.
    /// `id` is the object's own id. A field the type does not declare is a 400.
    /// `{"_type": {"_in": ["deals-project"]}}` (also `_eq`, `_neq`, `_nin`)
    /// tests the object's concrete type, the `entity` its row names: the
    /// queried type or one extending it.
    /// A declared relation's name in place of a field filters by the objects one
    /// hop away: `{"delivers": {"status": {"_eq": "active"}}}` keeps the rows
    /// that deliver an active project (`~delivers` reads the relation backwards);
    /// root `where` only, one hop.
    #[serde(default, rename = "where")]
    #[schema(value_type = Option<Object>)]
    pub filter: Option<Value>,
    /// Sort keys, first one first; rows without the field come last. Ties
    /// are broken by id, so pages are stable.
    #[serde(default)]
    pub order_by: Vec<QueryOrderByDto>,
    /// The payload fields to return; omitted returns the whole payload.
    #[serde(default)]
    pub fields: Option<Vec<String>>,
    /// Relations to follow, by declared name (`has_members` or
    /// `team.has_members`), or backwards from their target with a leading `~`
    /// (`~has_members`), each with its own `where`, `order_by`, `fields`,
    /// `limit` (per parent) and `include`, at most three levels deep.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub include: Option<Value>,
    /// Zero-based index of the first row. Kept while screens move to
    /// `cursor`; the platform pages by cursor only.
    #[serde(default)]
    pub offset: Option<usize>,
    /// The previous answer's `next_cursor`: the rows after it, under the same
    /// `type`, `project_id`, `where` and `order_by`. Not with `offset`.
    #[serde(default)]
    pub cursor: Option<String>,
    /// Rows to return, 1..=200, default 50.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Counts of the matching objects grouped by up to three fields (a timestamp
    /// by day, week or month), with sums, averages, minimums and maximums per
    /// group, answered beside the page as `groups`.
    #[serde(default)]
    pub aggregate: Option<QueryAggregateDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct QueryAggregateDto {
    /// The fields to group by, at most three; none counts every match as one
    /// group.
    #[serde(default)]
    pub group_by: Vec<String>,
    /// Grouped timestamp fields cut to a bucket, `{"created_at": "day" |
    /// "week" | "month"}`: the group's key is then the bucket's first day,
    /// `YYYY-MM-DD` (UTC; weeks start on Monday), and `null` where the value
    /// is not a timestamp. Each names a field of `group_by`.
    #[serde(default)]
    pub bucket: Option<std::collections::BTreeMap<String, String>>,
    /// Numeric fields to add up per group, answered as `sum`.
    #[serde(default)]
    pub sum: Vec<String>,
    /// Numeric fields to average per group, answered as `avg`.
    #[serde(default)]
    pub avg: Vec<String>,
    /// Numeric or timestamp fields whose least value per group is answered as
    /// `min`.
    #[serde(default)]
    pub min: Vec<String>,
    /// Numeric or timestamp fields whose greatest value per group is answered
    /// as `max`.
    #[serde(default)]
    pub max: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct QueryGroupDto {
    /// The grouped fields' values, in `group_by` order; `null` where absent.
    #[schema(value_type = Vec<Object>)]
    pub key: Vec<Value>,
    pub count: u64,
    /// Per field of `aggregate.sum`, the group's sum; `null` where no row
    /// holds a number there. Present when a sum was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub sum: Option<Value>,
    /// Per field of `aggregate.avg`, the group's average.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub avg: Option<Value>,
    /// Per field of `aggregate.min`, the least value: by value for a number,
    /// by code point for a timestamp (as `order_by` sorts it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub min: Option<Value>,
    /// Per field of `aggregate.max`, the greatest value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub max: Option<Value>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct QueryOrderByDto {
    pub field: String,
    /// `asc` (the default) or `desc`.
    #[serde(default)]
    pub direction: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct QueryObjectsResponse {
    /// `{id, entity, value, relations}` per object; `relations` maps each
    /// included name to `{items, total, complete}` of the same shape.
    #[schema(value_type = Vec<Object>)]
    pub items: Vec<Value>,
    /// Rows matching `where` across every page.
    pub total: u32,
    /// False when the graph answered and the type had more objects than one
    /// such read takes (5 000), so `total` and the page are over the first
    /// 5 000 only. The read model always sees every object.
    pub complete: bool,
    /// Where the answer may be wrong, said rather than hidden.
    pub warnings: Vec<String>,
    /// The aggregate's groups, largest first, when one was asked for.
    #[serde(default)]
    pub groups: Option<Vec<QueryGroupDto>>,
    /// What answered: `read_model` (Postgres) or `graph` (while the read model
    /// fills, or where there is none).
    pub source: String,
    /// Send as `cursor` for the rows after these; absent on the last page.
    #[serde(default)]
    pub next_cursor: Option<String>,
}

/// A batch of changes to domain objects and their relations, applied in order.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct MutateObjectsRequest {
    /// Each an object with `op`: `upsert` (`type`, `key`, `value`,
    /// `project_id`, `if_absent`, `as`), `patch` (`id`, `set`, `unset`),
    /// `delete` (`id`), `link` / `unlink` (`relation`, `from`, `to`). An id may
    /// be `$name` for an object an earlier upsert named with `as`.
    #[schema(value_type = Vec<Object>)]
    pub operations: Vec<Value>,
    /// How hard payloads are checked: `strict`, `warn` (the default) or `off`.
    #[serde(default)]
    pub validate: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct MutateObjectsResponse {
    /// What each operation did, in order: its `op`, the object's `id`, and for
    /// a write the type's `violations` it was let through with.
    #[schema(value_type = Vec<Object>)]
    pub results: Vec<Value>,
}

async fn mutate_objects(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Json(req): Json<MutateObjectsRequest>,
) -> ApiResult<JsonBody<MutateObjectsResponse>> {
    use super::mutate::{MutateError, Operation};

    let bad = |m: String| {
        StudioDomainModelError::invalid_argument()
            .with_constraint(m)
            .create()
    };
    let validate = ValidateMode::parse(req.validate.as_deref().unwrap_or("")).map_err(bad)?;
    let ops = req
        .operations
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            serde_json::from_value::<Operation>(v).map_err(|e| bad(format!("operation {i}: {e}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let applied = super::mutate::run(&handle.0, &ctx, ops, validate)
        .await
        .map_err(|e| match e {
            MutateError::Invalid(m) => bad(m),
            MutateError::Failed {
                index,
                applied,
                cause,
            } => access_problem(&cause).unwrap_or_else(|| {
                bad(format!(
                    "operation {index} failed, {applied} before it were applied: {cause:#}"
                ))
            }),
        })?;
    Ok(Json(MutateObjectsResponse {
        results: applied.results,
    }))
}

async fn query_objects(
    crate::org_scope::OrgCtx(ctx): crate::org_scope::OrgCtx,
    Extension(handle): Extension<Handle>,
    Json(req): Json<QueryObjectsRequest>,
) -> ApiResult<JsonBody<QueryObjectsResponse>> {
    use super::query::{Aggregate, Bucket, Direction, OrderBy, Query, QueryError, Selection};

    let bad = |m: String| {
        StudioDomainModelError::invalid_argument()
            .with_constraint(m)
            .create()
    };
    let include = match req.include {
        None | Some(Value::Null) => Default::default(),
        Some(v) => serde_json::from_value(v).map_err(|e| bad(format!("`include`: {e}")))?,
    };
    let order_by = req
        .order_by
        .into_iter()
        .map(|o| {
            let direction = match o.direction.as_deref().map(str::trim) {
                None | Some("") | Some("asc") => Direction::Asc,
                Some("desc") => Direction::Desc,
                Some(other) => {
                    return Err(bad(format!(
                        "`direction` on `{}` is `asc` or `desc`, not `{other}`",
                        o.field
                    )));
                }
            };
            Ok(OrderBy {
                field: o.field,
                direction,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let aggregate = match req.aggregate {
        None => None,
        Some(a) => {
            let mut bucket = std::collections::BTreeMap::new();
            for (field, unit) in a.bucket.unwrap_or_default() {
                let b = serde_json::from_value::<Bucket>(Value::String(unit.clone())).map_err(
                    |_| {
                        bad(format!(
                            "`aggregate.bucket` on `{field}` is `day`, `week` or `month`, \
                             not `{unit}`"
                        ))
                    },
                )?;
                bucket.insert(field, b);
            }
            Some(Aggregate {
                group_by: a.group_by,
                bucket,
                sum: a.sum,
                avg: a.avg,
                min: a.min,
                max: a.max,
            })
        }
    };
    let query = Query {
        type_ref: req.type_ref,
        scope: req.project_id,
        scopes: req.project_ids,
        offset: req.offset,
        cursor: req.cursor,
        selection: Selection {
            filter: req.filter,
            order_by,
            fields: req.fields,
            include,
            limit: req.limit,
        },
        aggregate,
    };
    // A type whose kit is not installed here is absent for everybody: say
    // which kit brings it rather than "unknown type" (ADR-0070 §6).
    if let Some(kit) = handle
        .0
        .absent_kit(&ctx, &query.type_ref)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?
    {
        return Err(absence_problem(&TypeAbsence::NotInstalled {
            entity: query.type_ref.clone(),
            kit,
        }));
    }
    // A type a kit left dormant is not installed for a member; an
    // administrator still reads its objects (ADR-0070 §4).
    if let Some(kit) = handle
        .0
        .dormant_kit(&ctx, &query.type_ref)
        .await
        .map_err(|e| CanonicalError::internal(format!("{e:#}")).create())?
        && !may_edit_model(&ctx, &handle).await
    {
        return Err(absence_problem(&TypeAbsence::NotInstalled {
            entity: query.type_ref.clone(),
            kit,
        }));
    }
    let outcome = handle.0.query(&ctx, &query).await.map_err(|e| match e {
        QueryError::Invalid(m) => bad(m),
        QueryError::Failed(e) => match e.downcast_ref::<super::query::ProjectNotReadable>() {
            Some(p) => StudioDomainModelError::permission_denied()
                .with_reason(format!("DOMAIN_PROJECT_NOT_READABLE:{}", p.0))
                .create(),
            None => access_problem(&e)
                .unwrap_or_else(|| CanonicalError::internal(format!("{e:#}")).create()),
        },
    })?;
    Ok(Json(QueryObjectsResponse {
        items: outcome.rows.items.iter().map(|r| r.to_json()).collect(),
        total: u32::try_from(outcome.rows.total).unwrap_or(u32::MAX),
        complete: outcome.rows.complete,
        warnings: outcome.warnings,
        groups: outcome.groups.map(|gs| {
            gs.into_iter()
                .map(|mut g| QueryGroupDto {
                    sum: g.folds.remove("sum"),
                    avg: g.folds.remove("avg"),
                    min: g.folds.remove("min"),
                    max: g.folds.remove("max"),
                    key: g.key,
                    count: g.count,
                })
                .collect()
        }),
        source: outcome.source.to_string(),
        next_cursor: outcome.next_cursor,
    }))
}

// ── Route registration ────────────────────────────────────────────────────

pub fn register_routes(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    service: Arc<DomainModelService>,
    authority: Option<Arc<dyn OrgAuthority>>,
    access: Option<crate::org_scope::OrgAccess>,
) -> Router {
    let router = OperationBuilder::get("/studio-domain-model/v1/types")
        .operation_id("studio_domain_model.list_types")
        .summary("The stored Studio domain model ontology")
        .description(
            "Returns every domain type with its fields and relations — the \
             domain-entity document the model UI renders from, so the frontend \
             can be regenerated from the stored model.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .query_param_typed(
            "include",
            false,
            "`dormant`: also the types and fields kits left behind, marked `meta.left_by` / `left_by` (administrators of the model only)",
            "string",
        )
        .handler(list_types)
        .json_response_with_schema::<TypesResponse>(openapi, StatusCode::OK, "The ontology")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);
    let router = OperationBuilder::get("/studio-domain-model/v1/type-counts")
        .operation_id("studio_domain_model.get_type_counts")
        .summary("How many objects of each type the organization holds")
        .description(
            "Counted in the read model, by type. The first ask of a tenant whose \
             read model is not filled yet starts the fill and answers \
             `complete: false`.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .handler(type_counts)
        .json_response_with_schema::<TypeCountsResponse>(openapi, StatusCode::OK, "Objects by type")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-domain-model/v1/types/{id}")
        .operation_id("studio_domain_model.get_type")
        .summary("One domain type, with everything it inherits")
        .description(
            "The type as it actually is: every field it has — its own and the \
             ones its bases declare, each marked with where it comes from — and \
             every relation it or its bases take part in. `GET /types` returns \
             the model verbatim, where most of a type's fields live on its \
             bases and the consumer has to walk `extends` itself.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .path_param("id", "Domain type id (ontology id or node type id)")
        .handler(get_type)
        .json_response_with_schema::<EffectiveTypeResponse>(
            openapi,
            StatusCode::OK,
            "The effective type",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/objects")
        .operation_id("studio_domain_model.create_object")
        .summary("Create an object of a domain type")
        .description(
            "Upserts one object of a domain type into the graph, keyed on a \
             caller-chosen stable key. The registered graph type is open, so the \
             payload may carry fields the ontology has not (yet) declared. Answers 201; \
             `GET /objects` reads it back. The key makes a repeat converge on the same \
             object, so a retried request answers 201 again rather than duplicating it. A type whose kit left it dormant is read-only: 400 `failed_precondition`, violation \
             `DOMAIN_TYPE_DORMANT` naming the kit; a type that comes with a kit not installed \
             here is 404 `DOMAIN_TYPE_NOT_INSTALLED:<kit>` (ADR-0070 §4).",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .json_request::<CreateObjectRequest>(openapi, "Type, key and payload")
        .handler(create_object)
        .json_response_with_schema::<CreateObjectResponse>(
            openapi,
            StatusCode::CREATED,
            "Created object ids",
        )
        .error_400(openapi)
        .error_404(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-domain-model/v1/objects")
        .operation_id("studio_domain_model.list_objects")
        .summary("List stored domain objects")
        .description(
            "Deprecated: use `POST /studio-domain-model/v1/query`, which reads one type \
             with a filter, an order, fields and relations. This operation is removed \
             after 2026-12-01; no portal calls it. Reads back the objects created via \
             POST /objects, optionally of one type. Paged: `total` counts every match, \
             a next page exists when `offset + objects.len() < total`.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first object",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(list_objects)
        .json_response_with_schema::<ObjectListResponse>(openapi, StatusCode::OK, "Stored objects")
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/query")
        .operation_id("studio_domain_model.query_objects")
        .summary("Query domain objects (experimental)")
        .description(
            "One request reads a type's objects filtered (`where`, Hasura-style \
             operators), ordered, projected to `fields`, with declared relations \
             followed through `include` (backwards with a leading `~`), nested up to \
             three levels, and optionally counted by group (`aggregate`: `group_by` \
             fields or timestamp buckets, with `sum`, `avg`, `min`, `max` per group). \
             A `where` may filter by a related object's fields one relation away. \
             A type reads the types that extend it too; `_type` in `where` narrows \
             by the concrete type. `project_ids` reads several projects at once, \
             each one the caller may read. Each type an `include` or a related \
             filter reaches is read under the caller's own grant for that type: \
             objects of a type they may not read are left out, with a warning. \
             Pages go by \
             cursor: an answer with more rows carries `next_cursor`, sent back as \
             `cursor` for the next page (`offset` still works meanwhile). Every field \
             and relation named is checked against the model and a wrong one is a 400 \
             that lists what the type has. Answered in Postgres from the read model once \
             the tenant's is filled (`source: read_model`), with no bound on the type's \
             size; until then from the graph, over at most 5 000 objects of the type, \
             with `complete` saying whether that saw them all. A read: answers 200.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .json_request::<QueryObjectsRequest>(openapi, "Type, filter, order, fields and relations")
        .handler(query_objects)
        .json_response_with_schema::<QueryObjectsResponse>(
            openapi,
            StatusCode::OK,
            "Matching objects with their relations",
        )
        .error_400(openapi)
        .error_404(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/mutate")
        .operation_id("studio_domain_model.run_mutations")
        .summary("Change domain objects and their relations in one batch")
        .description(
            "The write beside `POST /query`: up to 500 operations applied in order — \
             `upsert`, `patch`, `delete`, `link`, `unlink` — each checked against the \
             model and the caller's rights exactly as `POST /objects` and `POST \
             /relations` check them. An upsert may name its object with `as`, and a \
             later operation refer to it as `$name`. The batch is checked before \
             anything is written; the graph has no transactions, so a failure part-way \
             is a 400 naming the operation, with the ones before it applied. A delete \
             marks the object, which leaves every read, and writing it again brings it \
             back. Answers 200 with what each operation did. A type whose kit left it dormant is read-only: 400 `failed_precondition`, violation \
             `DOMAIN_TYPE_DORMANT` naming the kit; a type that comes with a kit not installed \
             here is 404 `DOMAIN_TYPE_NOT_INSTALLED:<kit>` (ADR-0070 §4).",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .json_request::<MutateObjectsRequest>(openapi, "The operations, in order")
        .handler(mutate_objects)
        .json_response_with_schema::<MutateObjectsResponse>(
            openapi,
            StatusCode::OK,
            "What each operation did",
        )
        .error_400(openapi)
        .error_404(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-domain-model/v1/relations")
        .operation_id("studio_domain_model.relation_catalog")
        .summary("The relation catalog with endpoint typing")
        .description(
            "Every domain relation as registered in the graph and the \
             type-registry — its verb, edge type id and the node types allowed \
             at each end — plus the cross-bucket targets still pending a wider \
             sync.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .handler(relation_catalog)
        .json_response_with_schema::<RelationCatalogResponse>(
            openapi,
            StatusCode::OK,
            "Relation catalog",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/relations")
        .operation_id("studio_domain_model.create_relation")
        .summary("Relate two domain objects")
        .description(
            "Upserts a relation (member/owns/references/composes) between two \
             existing objects, addressed by their instance ids. Answers 201; the edge \
             reads back through `GET /objects/graph`.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .json_request::<CreateRelationRequest>(openapi, "Relation kind and endpoints")
        .handler(create_relation)
        .json_response_with_schema::<CreateRelationResponse>(
            openapi,
            StatusCode::CREATED,
            "Created relation",
        )
        .error_400(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/model/sync")
        .operation_id("studio_domain_model.sync_model")
        .summary("Sync the Studio domain model into the graph as a graph")
        .description(
            "Materializes the model itself: one object-type node per entity, \
             joined by `inherits` (extends) and `declares` (relation) edges, so \
             the Studio domain model with its relations is queryable in the graph. \
             Idempotent — deterministic keys, so a re-sync converges.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .handler(sync_model)
        .json_response_with_schema::<ModelSyncResponse>(
            openapi,
            StatusCode::OK,
            "Model sync counts",
        )
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/model/import")
        .operation_id("studio_domain_model.import_model")
        .summary("Upload a Studio domain model to make it the active ontology")
        .description(
            "Replaces the active ontology with an uploaded domain-entity \
             document (the shape GET /types returns) and registers its types, \
             so the model can be loaded through the UI rather than only from the \
             embedded default. Follow with POST /model/sync to materialize it.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .json_request::<ImportModelRequest>(openapi, "The Studio domain model to load")
        .handler(import_model)
        .json_response_with_schema::<ImportModelResponse>(
            openapi,
            StatusCode::OK,
            "What was loaded",
        )
        .error_400(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-domain-model/v1/model/graph")
        .operation_id("studio_domain_model.model_graph")
        .summary("Read the model graph back out of Graph Storage")
        .description(
            "Returns the object-type nodes and their inherits/declares edges as \
             materialized by POST /model/sync — read from the graph store, not \
             the embedded ontology. The read side of the sync, and the data a \
             model visualization renders.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .handler(model_graph)
        .json_response_with_schema::<ModelGraphResponse>(openapi, StatusCode::OK, "The model graph")
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-domain-model/v1/objects/graph")
        .operation_id("studio_domain_model.objects_graph")
        .summary("The instance graph: created objects and their relations")
        .description(
            "Returns the objects created via POST /objects and the relations \
             between them (member/owns/references/composes/derives) — the \
             instance layer, distinct from the type/model graph. Bounded by \n             `limit` (default 500, max 5000) and narrowable by \n             `type`/`scope`; only edges with both endpoints on the page \n             are returned, and `truncated` says whether the bound cut \n             the result.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .handler(objects_graph)
        .json_response_with_schema::<ObjectsGraphResponse>(
            openapi,
            StatusCode::OK,
            "The instance graph",
        )
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/types")
        .operation_id("studio_domain_model.create_type")
        .summary("Add a type to the Studio domain model")
        .description(
 "Adds an entity type: an id (lower-case words joined by hyphens), a name, a bucket, and the type it extends, whose fields and relations it inherits. It starts with no fields of its own; `POST /types/{id}/fields` adds them. A versioned model edit like a field edit, so `POST /model/revert` undoes it. Needs the authority to change the model (ADR-0035). Answers 201.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .json_request::<CreateTypeRequest>(openapi, "The new type")
        .handler(create_type)
        .json_response_with_schema::<AddFieldResponse>(
            openapi,
            StatusCode::CREATED,
            "The new type and the model version",
        )
        .error_400(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/types/{id}/fields")
        .operation_id("studio_domain_model.add_field")
        .summary("Extend a domain type with a new field")
        .description(
            "Appends a field to a domain type's definition. Because the graph \
             type is open, this is a pure ontology edit — no migration and no \
             re-registration — and the new field is immediately available to \
             new objects and to the regenerated frontend. A type whose kit left it dormant is read-only: 400 `failed_precondition`, violation \
             `DOMAIN_TYPE_DORMANT` naming the kit; a type that comes with a kit not installed \
             here is 404 `DOMAIN_TYPE_NOT_INSTALLED:<kit>` (ADR-0070 §4).",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .path_param("id", "Domain type id (ontology id or node type id)")
        .json_request::<AddFieldRequest>(openapi, "Field to add")
        .handler(add_field)
        .json_response_with_schema::<AddFieldResponse>(
            openapi,
            StatusCode::OK,
            "The updated type definition",
        )
        .error_400(openapi)
        .error_404(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/types/{id}/tabs")
        .operation_id("studio_domain_model.create_tab")
        .summary("Give a level a tab")
        .description(
            "Adds a relation of kind `shows` from a level's type (organization, \
             workspace, project) to another type: the portal draws it as a tab \
             of that level listing the target's objects. Removed like any field \
             (`DELETE /types/{id}/fields/{name}`). Hiding a tab is not the model's: \
             it is `hidden_tabs` in the level's own settings document.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .path_param("id", "The level's type id")
        .json_request::<AddTabRequest>(openapi, "The tab to add")
        .handler(add_tab)
        .json_response_with_schema::<AddFieldResponse>(
            openapi,
            StatusCode::OK,
            "The level's type with the tab",
        )
        .error_400(openapi)
        .error_404(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::patch("/studio-domain-model/v1/types/{id}/fields/{name}")
        .operation_id("studio_domain_model.edit_field")
        .summary("Change a field a type declares")
        .description(
            "Renames a field, changes its declared type, or makes it required. \
             Recorded as a model version with the patch that made it and its \
             inverse, so it can be reverted. A rename also moves the stored \
             objects onto the new key, because the model changing does not move \
             them — pass `migrate: false` to take that on yourself. Only a \
             type's own fields can be edited: an inherited one belongs to the \
             base that declares it, and a relation is an edge rather than a \
             payload field. A type whose kit left it dormant is read-only: 400 `failed_precondition`, violation \
             `DOMAIN_TYPE_DORMANT` naming the kit; a type that comes with a kit not installed \
             here is 404 `DOMAIN_TYPE_NOT_INSTALLED:<kit>` (ADR-0070 §4).",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .path_param("id", "Domain type id (ontology id or node type id)")
        .path_param("name", "The field to change")
        .json_request::<EditFieldRequest>(openapi, "What to change")
        .handler(edit_field)
        .json_response_with_schema::<EditFieldResponse>(
            openapi,
            StatusCode::OK,
            "The updated type, the version, and how many objects moved",
        )
        .error_400(openapi)
        .error_404(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::delete("/studio-domain-model/v1/types/{id}/fields/{name}")
        .operation_id("studio_domain_model.remove_field")
        .summary("Drop a field from a type")
        .description(
            "Removes the field from the type definition. The stored objects \
             keep whatever they hold under that key — a model edit is not \
             permission to delete data — so it starts being reported as \
             undeclared by `GET /types/{id}/conformance` instead. Answers 204 with \
             no body; `GET /types/{id}` reads the updated type, and the \
             version the edit produced is the `head` of \
             `GET /model/versions`.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .path_param("id", "Domain type id (ontology id or node type id)")
        .path_param("name", "The field to remove")
        .handler(remove_field)
        .no_content_response(StatusCode::NO_CONTENT, "Field removed")
        .error_400(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-domain-model/v1/objects/legacy-scopes")
        .operation_id("studio_domain_model.list_legacy_scopes")
        .summary("Objects stored with a scope that is not a project")
        .description(
            "Objects written before `project_id` with a free-form `scope`. Authorization \
             treats them as organization-wide, so no project grant reaches them (ADR-0035). \
             Lists what the caller may read, from one bounded read of at most 5 000 objects \
             across every type; `complete` says whether it saw them all. Paged: `total` \
             counts every match.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .query_param_typed(
            "offset",
            false,
            "Zero-based index of the first object",
            "integer",
        )
        .query_param_typed("limit", false, "Page size, 1..=200 (default 50)", "integer")
        .handler(list_legacy_scopes)
        .json_response_with_schema::<LegacyScopesResponse>(
            openapi,
            StatusCode::OK,
            "The objects and how many there are",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-domain-model/v1/types/{id}/conformance")
        .operation_id("studio_domain_model.conformance")
        .summary("How the stored objects measure up against the type")
        .description(
            "Checks the objects already in the graph against the type as it is \
             now, and answers with counts: how many conform, which fields are \
             missing or wrongly shaped, and which fields the objects carry that \
             the type no longer declares. Validation otherwise runs only on the \
             way in, so without this the effect of a model edit on what is \
             already stored is invisible.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .path_param("id", "Domain type id (ontology id or node type id)")
        .handler(conformance)
        .json_response_with_schema::<ConformanceResponse>(
            openapi,
            StatusCode::OK,
            "The conformance counts",
        )
        .error_400(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-domain-model/v1/model/versions")
        .operation_id("studio_domain_model.list_revisions")
        .summary("The model's change history")
        .description(
            "Every recorded change to the model, newest first: who made it, \
             when, a one-line summary, and the RFC-6902 patch that made it \
             together with its inverse. The history is what makes a model edit \
             auditable and reversible.",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .handler(list_revisions)
        .json_response_with_schema::<RevisionsResponse>(
            openapi,
            StatusCode::OK,
            "The change history",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-domain-model/v1/model/revert")
        .operation_id("studio_domain_model.revert_model")
        .summary("Restore the model to an earlier version")
        .description(
            "Undoes every change back to the requested version by applying \
             their inverse patches, and records the result as a new version — \
             history is appended to, never rewritten. Refused when a change in \
             the range records no inverse (an import replaces the whole \
             document, so nothing can undo it).",
        )
        .tag("StudioDomainModel")
        .authenticated()
        .query_param_typed(
            crate::org_scope::PARAM,
            false,
            crate::org_scope::PARAM_DOC,
            "string",
        )
        .require_license_features::<License>([])
        .json_request::<RevertRequest>(openapi, "The version to restore")
        .handler(revert_model)
        .json_response_with_schema::<RevertResponse>(
            openapi,
            StatusCode::OK,
            "The new head and what it undid",
        )
        .error_400(openapi)
        .error_403(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    // `?organization_id=`: the model of the organization on screen — a
    // platform administrator's home tenant is the root, and the records gears
    // keep live in each organization's model.
    let router = router.layer(Extension(Handle(service, authority)));
    match access {
        Some(access) => router.layer(Extension(access)),
        None => router,
    }
}

#[cfg(test)]
#[path = "kit_lifecycle_tests.rs"]
mod kit_lifecycle_tests;
