//! REST surface of studio-spec-mapping, under `/studio-spec-mapping/v1`.
//!
//! The gear reads what it matches through ports, and owns none of the data:
//! the documents' index (`documents::port::SpecNeeds`), the catalogue's
//! components and the project's code (`components_catalog::port::ComponentCatalog`),
//! and the decisions in the artifact graph
//! (`artifact_ingest::port::MappingDecisionStore`). Each is resolved per request,
//! so this gear does not care which initialised first, and a deployment without
//! one answers 503 for the routes that need it and serves the rest.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::Query;
use axum::{Extension, Router};
use serde_json::Value;
use toolkit::api::canonical_prelude::*;
use toolkit::api::operation_builder::{CORE_GLOBAL_BASE_LICENSE_FEATURE, LicenseFeature};
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit_canonical_errors::resource_error;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::local;
use super::plan::{self, PastDecision, Vocabulary};
use super::product;
use crate::org_scope::OrgCtx;
use studio_kit_ports::catalogue::{CodeUnreadable, ComponentCatalog};
use studio_kit_ports::spec_needs::{
    CapabilitySource, CapabilityWords as Capability, DeclaredCapability, MappingDecision,
    MappingDecisionStore, SpecNeeds,
};

/// The Spec mapping kit (ADR-0074), whose plan this gear keeps: the routes
/// that run only part of a call ask for it themselves.
const SPEC_MAPPING_KIT: &str = "spec-mapping";

#[resource_error(gts_id!("cf.studio._.spec_mapping.v1~"))]
pub struct SpecMappingError;

struct License;
impl AsRef<str> for License {
    fn as_ref(&self) -> &'static str {
        CORE_GLOBAL_BASE_LICENSE_FEATURE
    }
}
impl LicenseFeature for License {}

/// The ports this gear reads through, resolved per request.
#[derive(Clone)]
pub struct Ports {
    hub: Arc<ClientHub>,
}

impl Ports {
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self { hub }
    }

    fn unavailable(what: &str) -> CanonicalError {
        CanonicalError::service_unavailable()
            .with_detail(format!("{what} is not part of this deployment"))
            .create()
    }

    fn catalog(&self) -> ApiResult<Arc<dyn ComponentCatalog>> {
        self.hub
            .get::<dyn ComponentCatalog>()
            .map_err(|_| Self::unavailable("the components catalogue"))
    }

    fn documents(&self) -> ApiResult<Arc<dyn SpecNeeds>> {
        self.hub
            .get::<dyn SpecNeeds>()
            .map_err(|_| Self::unavailable("the documents gear"))
    }

    fn decisions(&self) -> ApiResult<Arc<dyn MappingDecisionStore>> {
        self.hub
            .get::<dyn MappingDecisionStore>()
            .map_err(|_| Self::unavailable("the artifact graph"))
    }
}

/// The plan is the Spec mapping kit's (ADR-0074): where that kit does not
/// apply to the project, its plan, findings and decisions answer
/// `KIT_NOT_INSTALLED` naming it, and the screens that draw the plan hide it.
/// Asked once the caller is shown to reach the project. The capabilities,
/// requirements and conformance stay open: other kits read them as what the
/// specifications say (Tests, the project domain model).
async fn require_spec_mapping(
    ports: &Ports,
    ctx: &SecurityContext,
    project_id: Uuid,
) -> ApiResult<()> {
    // Without the kits' gate (an assembly without studio-kits) only whether
    // the deployment runs the kit holds anything back.
    match ports.hub.get::<dyn studio_kit_ports::claims::KitGate>() {
        Ok(gate) => gate
            .require(ctx, project_id, SPEC_MAPPING_KIT)
            .await
            .map_err(|r| r.problem),
        Err(_) if studio_kit_ports::composition::kit_on(SPEC_MAPPING_KIT) => Ok(()),
        Err(_) => Err(SpecMappingError::failed_precondition()
            .with_precondition_violation(
                SPEC_MAPPING_KIT,
                format!("the kit `{SPEC_MAPPING_KIT}` does not run in this deployment"),
                studio_kit_ports::claims::KIT_NOT_INSTALLED,
            )
            .create()),
    }
}

/// Now, as RFC 3339: when a derived answer was computed.
fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

fn internal(e: anyhow::Error) -> CanonicalError {
    CanonicalError::internal(format!("{e:#}")).create()
}

/// Reading the project's code failed: a gear repository that cannot be read
/// is the caller's to fix (400 `CODE_UNREADABLE`, naming the repository and
/// why), anything else the server's.
fn code_error(e: anyhow::Error) -> CanonicalError {
    match e.downcast_ref::<CodeUnreadable>() {
        Some(u) => SpecMappingError::failed_precondition()
            .with_precondition_violation(
                format!("repository:{}", u.repo),
                u.to_string(),
                "CODE_UNREADABLE",
            )
            .create(),
        None => internal(e),
    }
}

fn invalid(field: &str, why: String) -> CanonicalError {
    SpecMappingError::invalid_argument()
        .with_field_violation(field, why, "INVALID")
        .create()
}

// ── The plan ──────────────────────────────────────────────────────────────

/// One capability, and what could fill it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct PlanRowDto {
    pub capability: String,
    pub candidates: Vec<CandidateDto>,
    /// No candidate at all — nothing here to build this from.
    pub gap: bool,
    /// Candidates exist and none of them is built. Not a gap, and not an
    /// answer either.
    pub unbuilt: bool,
    /// Answered by the deployment profile, not by gears: no candidates, and
    /// not a gap.
    pub nonfunctional: bool,
    /// The documents that need it, when the plan was read from a project
    /// (`GET /plan?project_id=`). Empty for a plan asked by value.
    pub sources: Vec<CapabilitySourceDto>,
    /// The capability's name in the vocabulary, when the plan was read from a
    /// project. Null for a plan asked by value.
    pub label: Option<String>,
    /// The words a gear is looked for with. Empty means the key itself.
    pub terms: Vec<String>,
    /// The contracts that satisfy it, as the vocabulary names them.
    pub contracts: Vec<String>,
    /// Every component that fills it, past the shortlist in `candidates`:
    /// what a product's picks are checked against. Rejected gears are left out.
    pub providers: Vec<CapabilityProviderDto>,
}

/// A component that fills a capability.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CapabilityProviderDto {
    pub name: String,
    /// It provides one of the capability's contracts, declares the capability,
    /// or a member confirmed it. `false`: only its words were found, which
    /// says it talks about the subject, not that it does the job.
    pub strong: bool,
    /// Its maturity as its gear.gdl declares it. Null when unknown.
    pub maturity: Option<String>,
}

/// One component offered for one capability.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CandidateDto {
    pub name: String,
    pub kind: String,
    /// Which step proposed it: `contract` (the engine reports the gear provides
    /// one of the capability's contracts) or `evidence` (its words were found in
    /// what the gear says about itself). Every `contract` ranks first.
    pub step: String,
    /// The provided contracts that satisfy the capability. Empty for `evidence`.
    pub contracts: Vec<String>,
    /// For `evidence`, the text around the first term found. Null otherwise.
    pub passage: Option<String>,
    /// The document the passage is quoted from, when the match came from the
    /// gear's own documentation. Such a match ranks after every evidence match
    /// from the catalogue's text. Null otherwise.
    pub cites: Option<String>,
    /// The version the catalogue knows the component at. Send it back with a
    /// decision, so a later version reopens it.
    pub version: Option<String>,
    /// A member's earlier decision on this gear for this capability. Null when
    /// nobody has decided.
    pub decision: Option<DecisionMarkDto>,
    /// The gear declares this capability itself, rather than being found by
    /// the words in its name and description.
    pub declared: bool,
    /// How many of the capability's terms it mentions.
    pub score: u32,
    /// Which terms they were, so a suggestion can be argued with rather than
    /// only accepted.
    pub why: Vec<String>,
    /// `built`, `docs-only`, or `unknown` — and `unknown` is not a maybe: it
    /// means the question does not apply or was never asked.
    pub built: String,
    /// What the Gearbox engine said: `runs`, `blocked`, or `undescribed`.
    /// A different question from `built` — that one says somebody wrote code,
    /// this one says the engine can put it into a product.
    pub composable: String,
    /// The engine's reason, when `blocked`. Null otherwise.
    pub composable_why: Option<String>,
    /// `catalogue`, `project` for a gear the project's own repository
    /// declares -- whether or not the catalogue lists it too -- or
    /// `organization` for a gear the organization's registry holds from
    /// another project or its gear repository.
    pub origin: String,
    /// For a `project` gear, where it lives in the repository; for an
    /// `organization` one, which project (or the organization's gear
    /// repository) and where: `Insight: src/backend/services/analytics`.
    /// Null otherwise.
    pub path: Option<String>,
    /// For a gear the organization's registry backs, its lifecycle state
    /// there (`declared`, `registered`, `published`, `deprecated`, …). Null
    /// for every other candidate. A `deprecated` one is still offered.
    pub registry_state: Option<String>,
    /// For a `deprecated` registry gear, the entry to use instead, when the
    /// decision named one.
    pub replaced_by: Option<String>,
    /// Whose component it is (ADR-0042): `project` (declared in this
    /// project's own repositories), `organization` (the organization's
    /// catalogue or registry) or `platform` (the shared set). On otherwise
    /// equal ranking, the project's and the organization's come first.
    pub tier: String,
    /// Its maturity as its gear.gdl declares it (gears-rust #5275):
    /// `design`, `experimental`, `preview`, `stable` or `deprecated`. Null
    /// when the catalogue does not know it.
    pub maturity: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct MappingPlanDto {
    pub items: Vec<PlanRowDto>,
    pub total: u32,
    /// The deployment profile the project's non-functional statements point
    /// to. Null when none of them names where the product runs.
    pub profile: Option<ProfileAdviceDto>,
}

/// Which profile of `product.gdl` to make the default, and why.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProfileAdviceDto {
    /// `dev`, `local` or `prod`, as Studio's `product.gdl` names them.
    pub profile: String,
    /// The engine's kind of that profile: `embedded`, `self_hosted` or
    /// `kubernetes`.
    pub kind: String,
    /// The statements that point to it.
    pub because: Vec<String>,
}

/// A member's earlier decision on a mapping, as the composer is given it.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct PastDecisionDto {
    pub capability: String,
    pub gear: String,
    /// `confirmed` or `rejected`.
    pub decision: String,
    /// The gear's version when it was decided.
    #[serde(default)]
    pub gear_version: Option<String>,
    /// The declaring document's revision is no longer the one decided
    /// against. The caller compares, because it holds the current revision.
    #[serde(default)]
    pub document_changed: bool,
}

/// What an earlier decision says about a candidate now.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DecisionMarkDto {
    /// `confirmed` or `rejected`.
    pub decision: String,
    /// The document or the gear changed since: decide again. It ranks as if
    /// nobody had decided.
    pub needs_review: bool,
}

fn past_decision(d: PastDecisionDto) -> PastDecision {
    PastDecision {
        capability: d.capability,
        gear: d.gear,
        decision: d.decision,
        gear_version: d.gear_version,
        document_changed: d.document_changed,
    }
}

/// What a product needs, and the vocabulary to look for it with.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct PlanRequest {
    /// The capabilities to fill, in the order they should be answered.
    pub capabilities: Vec<String>,
    /// The workspace's effective capability vocabulary: capability key to the
    /// terms to search for. A capability absent from it is matched against its
    /// own name, which is what it meant before vocabularies existed
    /// (ADR-0014 §5).
    #[serde(default)]
    pub terms: std::collections::BTreeMap<String, Vec<String>>,
    /// Capability key to the contracts that satisfy it, from the same
    /// vocabulary. Matched before `terms`; a capability absent from it is
    /// found by its terms alone.
    #[serde(default)]
    pub contracts: std::collections::BTreeMap<String, Vec<String>>,
    /// What members already decided in this scope, newest first, as
    /// `GET /studio-spec-mapping/v1/decisions` lists them. A
    /// confirmed gear ranks first within its step and a rejected one last.
    #[serde(default)]
    pub decisions: Vec<PastDecisionDto>,
    /// Capabilities answered by the deployment profile rather than by gears
    /// (the vocabulary's `nonfunctional` entries). They are offered no gear.
    #[serde(default)]
    pub nonfunctional: Vec<String>,
    /// The project's non-functional statements, as `GET /requirements` returns them. They choose the deployment profile (`profile`).
    #[serde(default)]
    pub requirements: Vec<String>,
}

// ── Spec against code ─────────────────────────────────────────────────────

/// Compare what a project's specs ask for with what its code is made of.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct ConformanceRequest {
    /// The project whose gear repository is read.
    pub project_id: String,
    /// The capabilities the project's documents declare
    /// (`GET /studio-spec-mapping/v1/capabilities`).
    pub capabilities: Vec<String>,
    /// The workspace's capability vocabulary, as for `/plan`.
    #[serde(default)]
    pub terms: std::collections::BTreeMap<String, Vec<String>>,
    /// The contracts of the same vocabulary, as for `/plan`.
    #[serde(default)]
    pub contracts: std::collections::BTreeMap<String, Vec<String>>,
    /// Earlier mapping decisions, as for `/plan`.
    #[serde(default)]
    pub decisions: Vec<PastDecisionDto>,
    /// Capabilities answered by the deployment profile, as for `/plan`.
    #[serde(default)]
    pub nonfunctional: Vec<String>,
    /// Compare again even when the same question was answered at the same
    /// commits of the server's clones (the screen's ↻).
    #[serde(default)]
    pub refresh: bool,
}

/// A component the code depends on.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct ImplementerDto {
    pub name: String,
    /// It declares the capability itself, rather than matching by words.
    pub declared: bool,
}

/// One capability the specs declare, and whether the code has it.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct ConformanceRowDto {
    pub capability: String,
    /// `implemented` -- the code depends on a component that fills it --
    /// or `missing`, or `nonfunctional` -- answered by the deployment profile,
    /// so no component is expected to fill it.
    pub status: String,
    /// The components in the code that fill it.
    pub implemented_by: Vec<ImplementerDto>,
    /// When missing: the best catalogue candidates, as `/compose` ranks them.
    pub candidates: Vec<String>,
}

/// A component the code uses that no declared capability accounts for.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct UnexplainedDto {
    pub name: String,
    /// The capabilities it declares itself, if any: what the specs may be
    /// missing.
    pub declares: Vec<String>,
}

/// Spec against code, for one project.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct ConformanceDto {
    /// The repository read (`owner/name`).
    pub repo: String,
    /// Catalogue components the code depends on.
    pub components_in_code: Vec<String>,
    /// One row per declared capability.
    pub items: Vec<ConformanceRowDto>,
    pub total: u32,
    /// Components the code uses that the specs do not account for.
    pub unexplained: Vec<UnexplainedDto>,
    /// What the Gearbox engine says about the code's own set of gears: what
    /// it would have to add for them to resolve, and what cannot run. Empty
    /// when the engine is not configured or has nothing to say.
    pub gearbox: Vec<EngineChangeDto>,
    /// The commit of the server's clone of each repository the code was read
    /// from; empty when it was read through the provider.
    #[serde(default)]
    pub code_commits: Vec<CodeCommitDto>,
    /// When this comparison was made: an answer kept for the same question
    /// at the same commits carries the time it was first made.
    #[serde(default)]
    pub computed_at: Option<String>,
}

/// A repository the code was read from, and the commit of the server's clone.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct CodeCommitDto {
    /// `owner/name`.
    pub repo: String,
    pub commit: String,
}

/// Comparisons kept by (organization, project, commits of the clones, the
/// question): the code at a commit does not change, so the same question is
/// answered again from here. The catalogue and the engine can move, so an
/// answer lives at most this long.
const CONFORMANCE_TTL: std::time::Duration = std::time::Duration::from_secs(15 * 60);

type KeptConformance = (std::time::Instant, ConformanceDto);

fn kept_conformance()
-> &'static std::sync::Mutex<std::collections::HashMap<String, KeptConformance>> {
    static KEPT: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, KeptConformance>>,
    > = std::sync::OnceLock::new();
    KEPT.get_or_init(Default::default)
}

/// The key an answer is kept under; `None` when the code is not read from
/// clones (then nothing says it is unchanged).
fn conformance_key(
    org: &SecurityContext,
    req: &ConformanceRequest,
    commits: &[(String, String)],
) -> Option<String> {
    use std::hash::{Hash, Hasher};
    if commits.is_empty() {
        return None;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}",
        req.capabilities, req.terms, req.contracts, req.decisions, req.nonfunctional
    )
    .hash(&mut h);
    Some(format!(
        "{}|{}|{:?}|{:x}",
        org.subject_tenant_id(),
        req.project_id.trim(),
        commits,
        h.finish()
    ))
}

// ── The documents against the product ─────────────────────────────────────

/// A document a product finding sits on.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProductSideDto {
    /// `file` (a bound repository file) or `document` (held by Studio).
    pub kind: String,
    /// A file's repository path, or a Studio document's title.
    pub path: String,
    /// What in it asks: the first requirement that implies the capability, or
    /// its front matter.
    pub quote: String,
}

/// Something the documents ask for that the code is not made of.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProductFindingDto {
    /// Stable while the capability and the gear are the same.
    pub fingerprint: String,
    /// `product.missing` or `product.decided_not_built`.
    pub rule: String,
    /// `high` or `medium`: medium when every document asking was only read
    /// from its requirements' words.
    pub severity: String,
    pub capability: String,
    /// The confirmed gear the code does not depend on.
    pub gear: Option<String>,
    pub message: String,
    pub sides: Vec<ProductSideDto>,
    /// What the code depends on instead, or what could fill the capability.
    pub candidates: Vec<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct ProductFindingListDto {
    /// The repository whose manifests were read; null when the project has no
    /// code to compare, and then `items` is empty.
    pub repo: Option<String>,
    pub items: Vec<ProductFindingDto>,
    /// Every finding is in `items`: one per capability at most, and one per
    /// confirmed gear.
    pub total: u32,
}

// ── What the specifications need ──────────────────────────────────────────

/// A document that declares a capability.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct CapabilitySourceDto {
    /// `document` (held by Studio) or `file` (a bound repository file).
    pub kind: String,
    pub id: Uuid,
    /// The document's title, or the file's repository path.
    pub label: String,
    /// What the document was when this was read: a Studio document's
    /// `updated_at`, a file's `content_sha`. A mapping decided against one
    /// revision needs review once the document has another.
    pub revision: String,
    /// The artifact-graph node of a bound file. Null for a Studio document.
    pub node_id: Option<String>,
    /// Implied by the document's functional requirements rather than declared
    /// in its front matter.
    pub inferred: bool,
    /// For an inferred capability, the headings of the requirements that imply it.
    pub because: Vec<String>,
    /// For an inferred capability, the capability's words those requirements
    /// use. Empty until a document indexed before this was kept is read again.
    pub terms: Vec<String>,
    /// For an inferred capability, how many requirements mention it; `because`
    /// lists the first few.
    pub requirements: u32,
    /// `false` for a repository file the classifier proposed and nobody has
    /// confirmed yet. It still counts, and the screens say it is unconfirmed.
    pub confirmed: bool,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DeclaredCapabilityDto {
    /// The capability key, as the vocabulary names it (`auth`, `storage`, …).
    pub key: String,
    pub sources: Vec<CapabilitySourceDto>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DeclaredCapabilityListDto {
    pub items: Vec<DeclaredCapabilityDto>,
    /// Every capability is in `items`: the set is small and read whole.
    pub total: u32,
}

/// One non-functional statement, and the document that makes it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DeclaredRequirementDto {
    pub text: String,
    pub source: CapabilitySourceDto,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct DeclaredRequirementListDto {
    pub items: Vec<DeclaredRequirementDto>,
    /// Every statement is in `items`: at most thirty per document.
    pub total: u32,
}

// ── Decisions ─────────────────────────────────────────────────────────────

/// A member's decision on one proposed mapping of a capability to a gear.
#[derive(Debug)]
#[toolkit_macros::api_dto(request)]
pub struct MappingDecisionRequest {
    /// The project the deciding document belongs to. Its workspace is found
    /// on the server.
    pub project_id: String,
    /// The declaring document as `GET /capabilities` names it: a bound
    /// file's binding id or a Studio document's id.
    pub document: String,
    /// The artifact node of a bound file. Linked by a `decision_on` edge.
    #[serde(default)]
    pub document_node: Option<String>,
    /// The document's `revision` when this was decided.
    pub document_revision: String,
    /// Where in the document the capability is declared. Defaults to
    /// `front matter`, where every declared capability comes from today.
    #[serde(default)]
    pub section: Option<String>,
    pub capability: String,
    /// The gear by catalogue name. Empty when deciding a gap.
    #[serde(default)]
    pub gear: String,
    #[serde(default)]
    pub gear_version: Option<String>,
    /// `contract`, `evidence` or `gap`: the step that proposed it.
    pub step: String,
    /// `confirmed` or `rejected`.
    pub decision: String,
}

/// A recorded mapping decision.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct MappingDecisionDto {
    pub id: String,
    pub document: String,
    pub document_revision: String,
    pub section: String,
    pub capability: String,
    pub gear: String,
    pub gear_version: Option<String>,
    pub step: String,
    pub decision: String,
    pub decided_by: String,
    /// RFC 3339 UTC.
    pub decided_at: String,
    pub workspace_id: Option<String>,
    pub project_id: Option<String>,
}

#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct MappingDecisionListDto {
    pub items: Vec<MappingDecisionDto>,
    /// Every decision in the scope is in `items`.
    pub total: u32,
}

#[derive(Debug, serde::Deserialize)]
pub struct ProjectQuery {
    /// The project, as `?project_id=` (`docs/api-conventions.md` C2).
    pub project_id: String,
}

fn parse_project(raw: &str) -> ApiResult<Uuid> {
    Uuid::parse_str(raw.trim())
        .map_err(|_| invalid("project_id", format!("`{}` is not a uuid", raw.trim())))
}

fn mapping_decision_dto(id: String, v: &Value) -> MappingDecisionDto {
    let s = |key: &str| {
        v.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let o = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    MappingDecisionDto {
        id,
        document: s("document"),
        document_revision: s("document_revision"),
        section: s("section"),
        capability: s("capability"),
        gear: s("gear"),
        gear_version: o("gear_version"),
        step: s("step"),
        decision: s("decision"),
        decided_by: s("decided_by"),
        decided_at: s("decided_at"),
        workspace_id: o("workspace_id"),
        project_id: o("project_id"),
    }
}

/// A change the Gearbox engine would make to the code's own set of gears.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct EngineChangeDto {
    /// Crate name.
    pub gear: String,
    /// The engine would add it; otherwise it says this one cannot run.
    pub added: bool,
    pub reason: String,
}

fn capability_source_dto(s: CapabilitySource) -> CapabilitySourceDto {
    CapabilitySourceDto {
        kind: s.kind,
        id: s.id,
        label: s.label,
        revision: s.revision,
        node_id: s.node_id,
        inferred: s.inferred,
        because: s.because,
        terms: s.terms,
        requirements: u32::try_from(s.requirements).unwrap_or(u32::MAX),
        confirmed: s.confirmed,
    }
}

fn declared_dto(c: DeclaredCapability) -> DeclaredCapabilityDto {
    DeclaredCapabilityDto {
        key: c.key,
        sources: c.sources.into_iter().map(capability_source_dto).collect(),
    }
}

fn plan_dto(
    rows: Vec<plan::PlanRow>,
    vocabulary: &Vocabulary,
    profile: Option<plan::ProfileAdvice>,
) -> MappingPlanDto {
    let items: Vec<PlanRowDto> = rows
        .into_iter()
        .map(|row| PlanRowDto {
            terms: vocabulary
                .terms
                .get(&row.capability)
                .cloned()
                .unwrap_or_default(),
            contracts: vocabulary
                .contracts
                .get(&row.capability)
                .cloned()
                .unwrap_or_default(),
            capability: row.capability,
            gap: row.gap,
            unbuilt: row.unbuilt,
            nonfunctional: row.nonfunctional,
            sources: Vec::new(),
            label: None,
            providers: row
                .providers
                .into_iter()
                .map(|p| CapabilityProviderDto {
                    name: p.name,
                    strong: p.strong,
                    maturity: p.maturity,
                })
                .collect(),
            candidates: row
                .candidates
                .into_iter()
                .map(|c| CandidateDto {
                    name: c.name,
                    kind: c.kind,
                    step: c.step.as_str().to_owned(),
                    contracts: c.contracts,
                    passage: c.passage,
                    cites: c.cites,
                    version: c.version,
                    decision: c.decision.map(|d| DecisionMarkDto {
                        decision: d.decision,
                        needs_review: d.needs_review,
                    }),
                    declared: c.declared,
                    score: u32::try_from(c.score).unwrap_or(u32::MAX),
                    why: c.why,
                    built: c.built.as_str().to_owned(),
                    composable: c.composable.as_str().to_owned(),
                    composable_why: c.composable_why,
                    origin: "catalogue".to_owned(),
                    path: None,
                    registry_state: None,
                    replaced_by: None,
                    tier: c.tier,
                    maturity: c.maturity,
                })
                .collect(),
        })
        .collect();
    MappingPlanDto {
        total: u32::try_from(items.len()).unwrap_or(u32::MAX),
        items,
        profile: profile.map(|a| ProfileAdviceDto {
            profile: a.profile.to_owned(),
            kind: a.kind.to_owned(),
            because: a.because,
        }),
    }
}

// ── Handlers ──────────────────────────────────────────────────────────────

/// `POST /plan`: the plan for capabilities and a vocabulary sent by value.
async fn create_plan(
    OrgCtx(org): OrgCtx,
    Extension(ports): Extension<Ports>,
    Json(req): Json<PlanRequest>,
) -> ApiResult<JsonBody<MappingPlanDto>> {
    let (components, profiles) = ports.catalog()?.components(&org).await.map_err(internal)?;
    let vocabulary = Vocabulary {
        terms: req.terms,
        contracts: req.contracts,
        decisions: req.decisions.into_iter().map(past_decision).collect(),
        nonfunctional: req.nonfunctional.into_iter().collect(),
    };
    let rows = plan::plan(&req.capabilities, &components, &profiles, &vocabulary);
    Ok(Json(plan_dto(
        rows,
        &vocabulary,
        plan::deployment_profile(&req.requirements),
    )))
}

/// The project's parent workspace, or 404 for a project the caller cannot
/// reach: one answer for "not yours" and "not there".
async fn project_workspace(
    docs: &Arc<dyn SpecNeeds>,
    ctx: &SecurityContext,
    project_id: Uuid,
) -> ApiResult<Uuid> {
    docs.project_workspace(ctx, project_id)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            SpecMappingError::not_found("no such project, or not one the caller reaches")
                .with_resource("project")
                .create()
        })
}

/// The vocabulary in the shape the rules read it.
fn vocabulary_of(caps: &[Capability], decisions: Vec<PastDecision>) -> Vocabulary {
    Vocabulary {
        terms: caps
            .iter()
            .filter(|c| !c.terms.is_empty())
            .map(|c| (c.key.clone(), c.terms.clone()))
            .collect(),
        contracts: caps
            .iter()
            .filter(|c| !c.contracts.is_empty())
            .map(|c| (c.key.clone(), c.contracts.clone()))
            .collect(),
        decisions,
        nonfunctional: caps
            .iter()
            .filter(|c| c.nonfunctional)
            .map(|c| c.key.clone())
            .collect(),
    }
}

/// Recorded decisions as the rules take them: each marked changed when the
/// document it was decided against has another revision now.
fn past_decisions(recorded: &[(String, Value)], needs: &[DeclaredCapability]) -> Vec<PastDecision> {
    let revision_of: BTreeMap<String, &str> = needs
        .iter()
        .flat_map(|c| c.sources.iter())
        .map(|s| (s.id.to_string(), s.revision.as_str()))
        .collect();
    let s = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let mut decisions: Vec<(String, PastDecision)> = recorded
        .iter()
        .map(|(_, v)| {
            let document = s(v, "document");
            let changed = revision_of
                .get(&document)
                .is_some_and(|now| *now != s(v, "document_revision"));
            (
                s(v, "decided_at"),
                PastDecision {
                    capability: s(v, "capability"),
                    gear: s(v, "gear"),
                    decision: s(v, "decision"),
                    gear_version: v
                        .get("gear_version")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    document_changed: changed,
                },
            )
        })
        .collect();
    // Newest first: the rules read the first decision on a (capability, gear).
    decisions.sort_by(|a, b| b.0.cmp(&a.0));
    decisions.into_iter().map(|(_, d)| d).collect()
}

/// What a project's plan is computed from, all read on the server.
struct ProjectReading {
    vocabulary: Vec<Capability>,
    needs: Vec<DeclaredCapability>,
    statements: Vec<String>,
    rules: Vocabulary,
    rows: Vec<plan::PlanRow>,
    in_repo: BTreeMap<String, String>,
    /// The organization's gears from elsewhere, with where each lives.
    in_org: BTreeMap<String, String>,
    registry_states: local::RegistryStates,
}

/// What a project's plan is read from, for a project already shown to be
/// the caller's, in `workspace_id`: independent reads, asked together.
async fn read_reachable_project(
    ctx: &SecurityContext,
    org: &SecurityContext,
    ports: &Ports,
    project_id: Uuid,
    workspace_id: Uuid,
) -> ApiResult<ProjectReading> {
    let started = std::time::Instant::now();
    let docs = ports.documents()?;
    let catalog = ports.catalog()?;
    let decisions = ports.decisions().ok();
    let (vocabulary, (needs, requirements), recorded, (mut components, mut profiles), registry) =
        tokio::try_join!(
            docs.vocabulary(ctx, workspace_id),
            docs.needs(ctx, workspace_id, project_id),
            // Past decisions only rank the proposals; without the store the
            // plan still stands.
            async {
                Ok::<_, anyhow::Error>(match &decisions {
                    Some(store) => store
                        .list_decisions(ctx, &project_id.to_string())
                        .await
                        .unwrap_or_else(|e| {
                            tracing::warn!(error = %format!("{e:#}"), "spec-mapping: decisions unreadable");
                            Vec::new()
                        }),
                    None => Vec::new(),
                })
            },
            catalog.components(org),
            // Read once, for the project's gears and the organization's.
            async {
                Ok::<_, anyhow::Error>(
                    local::registry_gears(catalog.as_ref(), org, project_id).await,
                )
            },
        )
        .map_err(internal)?;
    let read_ms = started.elapsed().as_millis();
    let (own, mut registry_states) =
        local::project_gears(catalog.as_ref(), registry.as_ref(), org, project_id).await;
    let in_repo = local::with_project_gears(&mut components, &mut profiles, own);
    // The organization's gears beyond this project's (ADR-0042 §3): a
    // capability one of them fills is not a gap either.
    let (from_org, org_states) = local::organization_gears(registry);
    tracing::info!(
        %project_id,
        read_ms,
        project_gears_ms = started.elapsed().as_millis() - read_ms,
        "spec-mapping: project read"
    );
    for (name, state) in org_states {
        registry_states.entry(name).or_insert(state);
    }
    let in_org = local::with_organization_gears(&mut components, &mut profiles, from_org, &in_repo);
    let keys: Vec<String> = needs.iter().map(|c| c.key.clone()).collect();
    let rules = vocabulary_of(&vocabulary, past_decisions(&recorded, &needs));
    let rows = plan::plan(&keys, &components, &profiles, &rules);
    Ok(ProjectReading {
        vocabulary,
        needs,
        statements: requirements.into_iter().map(|r| r.text).collect(),
        rules,
        rows,
        in_repo,
        in_org,
        registry_states,
    })
}

/// The caller acting in the organization the project belongs to, once the
/// project is shown to be the caller's. The `organization_id` a request
/// names is not trusted for it: on Dev a plan of a Constructor Fabric
/// project asked "in" Acronis was answered from Acronis's catalogue
/// (2026-12-01). The core's proof that the caller reaches the project's
/// organization carries the caller acting there; without the core's check
/// the named one stands.
async fn project_org(
    ports: &Ports,
    ctx: &SecurityContext,
    asked: SecurityContext,
    project_id: Uuid,
) -> SecurityContext {
    match studio_kit_ports::reach::reach_organization_of(&ports.hub, ctx, project_id).await {
        Ok(reached) => reached.acting().clone(),
        Err(_) => asked,
    }
}

/// `GET /plan?project_id=`: everything read on the server.
async fn get_project_plan(
    Extension(ctx): Extension<SecurityContext>,
    OrgCtx(org): OrgCtx,
    Extension(ports): Extension<Ports>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<MappingPlanDto>> {
    let project_id = parse_project(&q.project_id)?;
    // The project is shown to be the caller's, then the kit is asked, before
    // anything is read for it.
    let workspace_id = project_workspace(&ports.documents()?, &ctx, project_id).await?;
    let org = project_org(&ports, &ctx, org, project_id).await;
    require_spec_mapping(&ports, &ctx, project_id).await?;
    let ProjectReading {
        vocabulary,
        needs,
        statements,
        rules,
        rows,
        in_repo,
        in_org,
        registry_states,
    } = read_reachable_project(&ctx, &org, &ports, project_id, workspace_id).await?;
    let mut dto = plan_dto(rows, &rules, plan::deployment_profile(&statements));
    local::mark_in_repo(
        dto.items.iter_mut().flat_map(|r| r.candidates.iter_mut()),
        &in_repo,
    );
    local::mark_registry_state(
        dto.items.iter_mut().flat_map(|r| r.candidates.iter_mut()),
        &in_repo,
        &registry_states,
    );
    local::mark_organization(
        dto.items.iter_mut().flat_map(|r| r.candidates.iter_mut()),
        &in_org,
        &registry_states,
    );
    let mut sources: BTreeMap<String, Vec<CapabilitySource>> =
        needs.into_iter().map(|c| (c.key, c.sources)).collect();
    for row in &mut dto.items {
        row.label = vocabulary
            .iter()
            .find(|c| c.key == row.capability)
            .map(|c| c.label.clone());
        row.sources = sources
            .remove(&row.capability)
            .unwrap_or_default()
            .into_iter()
            .map(capability_source_dto)
            .collect();
    }
    Ok(Json(dto))
}

/// `GET /findings?project_id=`: the documents against the code.
async fn list_product_findings(
    Extension(ctx): Extension<SecurityContext>,
    OrgCtx(org): OrgCtx,
    Extension(ports): Extension<Ports>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<ProductFindingListDto>> {
    let project_id = parse_project(&q.project_id)?;
    let started = std::time::Instant::now();
    let catalog = ports.catalog()?;
    // A project the caller cannot reach is a 404 before its code is read:
    // the code is read with the organization's token, and that read is not
    // spent, nor cached, on a caller's behalf who may not see it. Past that,
    // the code is read beside the documents: the two are the slow halves of
    // this answer and neither needs the other.
    let workspace_id = project_workspace(&ports.documents()?, &ctx, project_id).await?;
    let org = project_org(&ports, &ctx, org, project_id).await;
    require_spec_mapping(&ports, &ctx, project_id).await?;
    let project = project_id.to_string();
    let (reading, code) = tokio::join!(
        read_reachable_project(&ctx, &org, &ports, project_id, workspace_id),
        catalog.project_dependencies(&org, &project),
    );
    let reading = reading?;
    let code = code.map_err(code_error)?;
    tracing::info!(
        %project_id,
        elapsed_ms = started.elapsed().as_millis(),
        "spec-mapping: findings read"
    );
    // No code to read is not a finding about every capability: it says so
    // once and lists none.
    let Some((repo, deps)) = code else {
        return Ok(Json(ProductFindingListDto {
            repo: None,
            items: Vec::new(),
            total: 0,
        }));
    };
    // The project's own gears are in its code by definition.
    let in_code: std::collections::BTreeSet<String> = deps
        .into_iter()
        .chain(reading.in_repo.into_keys())
        .collect();
    let items: Vec<ProductFindingDto> = product::findings(
        &reading.needs,
        &reading.rows,
        &in_code,
        &reading.rules.decisions,
    )
    .into_iter()
    .map(|f| ProductFindingDto {
        fingerprint: f.fingerprint,
        rule: f.rule,
        severity: f.severity,
        capability: f.capability,
        gear: f.gear,
        message: f.message,
        sides: f
            .sides
            .into_iter()
            .map(|s| ProductSideDto {
                kind: s.kind,
                path: s.path,
                quote: s.quote,
            })
            .collect(),
        candidates: f.candidates,
    })
    .collect();
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(Json(ProductFindingListDto {
        repo: Some(repo),
        items,
        total,
    }))
}

/// `GET /capabilities?project_id=`.
async fn list_project_capabilities(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ports): Extension<Ports>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<DeclaredCapabilityListDto>> {
    let project_id = parse_project(&q.project_id)?;
    let docs = ports.documents()?;
    let workspace_id = project_workspace(&docs, &ctx, project_id).await?;
    let (needs, _) = docs
        .needs(&ctx, workspace_id, project_id)
        .await
        .map_err(internal)?;
    let items: Vec<DeclaredCapabilityDto> = needs.into_iter().map(declared_dto).collect();
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(Json(DeclaredCapabilityListDto { items, total }))
}

/// `GET /requirements?project_id=`.
async fn list_project_requirements(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ports): Extension<Ports>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<DeclaredRequirementListDto>> {
    let project_id = parse_project(&q.project_id)?;
    let docs = ports.documents()?;
    let workspace_id = project_workspace(&docs, &ctx, project_id).await?;
    let (_, requirements) = docs
        .needs(&ctx, workspace_id, project_id)
        .await
        .map_err(internal)?;
    let items: Vec<DeclaredRequirementDto> = requirements
        .into_iter()
        .map(|r| DeclaredRequirementDto {
            text: r.text,
            source: capability_source_dto(r.source),
        })
        .collect();
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(Json(DeclaredRequirementListDto { items, total }))
}

/// `POST /conformance`: what the specs ask for, against what the code is made of.
///
/// The code is read from the server's clones of the project's repositories
/// when there are any (never the provider), and the answer is kept by the
/// commits it was read at ([`conformance_key`]): asked again at the same
/// commits it is answered at once, with the time it was made.
async fn create_conformance_report(
    OrgCtx(org): OrgCtx,
    Extension(ports): Extension<Ports>,
    Json(req): Json<ConformanceRequest>,
) -> ApiResult<JsonBody<ConformanceDto>> {
    let project_id = req.project_id.trim().to_owned();
    if Uuid::parse_str(&project_id).is_err() {
        return Err(invalid(
            "project_id",
            format!("`{project_id}` is not a uuid"),
        ));
    }
    let catalog = ports.catalog()?;
    let commits = catalog.project_code_commits(&org, &project_id).await;
    let key = conformance_key(&org, &req, &commits);
    if let (Some(key), false) = (&key, req.refresh)
        && let Ok(kept) = kept_conformance().lock()
        && let Some((at, dto)) = kept.get(key)
        && at.elapsed() < CONFORMANCE_TTL
    {
        return Ok(Json(dto.clone()));
    }
    let mut dto = conformance_report(&org, &ports, req).await?;
    dto.code_commits = commits
        .into_iter()
        .map(|(repo, commit)| CodeCommitDto { repo, commit })
        .collect();
    dto.computed_at = Some(now_rfc3339());
    if let Some(key) = key
        && let Ok(mut kept) = kept_conformance().lock()
    {
        kept.retain(|_, (at, _)| at.elapsed() < CONFORMANCE_TTL);
        if kept.len() < 512 {
            kept.insert(key, (std::time::Instant::now(), dto.clone()));
        }
    }
    Ok(Json(dto))
}

/// The comparison itself, read now.
async fn conformance_report(
    org: &SecurityContext,
    ports: &Ports,
    req: ConformanceRequest,
) -> ApiResult<ConformanceDto> {
    let org = org.clone();
    let project_id = req.project_id.trim();
    let catalog = ports.catalog()?;
    let project_uuid = Uuid::parse_str(project_id).ok();
    // The code, the catalogue and the registry are independent reads, asked
    // together; their answers are judged in the order they were asked before.
    let started = std::time::Instant::now();
    let (code, components, registry) = tokio::join!(
        catalog.project_dependencies(&org, project_id),
        catalog.components(&org),
        async {
            match project_uuid {
                Some(id) => local::registry_gears(catalog.as_ref(), &org, id).await,
                None => None,
            }
        },
    );
    tracing::info!(
        project_id,
        elapsed_ms = started.elapsed().as_millis(),
        "spec-mapping: conformance read"
    );
    let Some((repo, deps)) = code.map_err(code_error)? else {
        return Err(SpecMappingError::invalid_argument()
            .with_constraint(
                "the project has no gear repository and no GitHub source whose Cargo manifests \
                 could be read, so there is no code to compare",
            )
            .create());
    };
    let (mut components, mut profiles) = components.map_err(internal)?;

    // The catalogue components the code is made of: gears and plugins its
    // manifests depend on. SDK crates and libraries are how a gear is used,
    // not what the product is made of.
    let mut in_code: Vec<String> = components
        .iter()
        .filter(|c| {
            matches!(
                c.get("kind").and_then(Value::as_str),
                Some("gear" | "plugin")
            )
        })
        .filter_map(|c| c.get("name").and_then(Value::as_str))
        .filter(|name| deps.contains(*name))
        .map(str::to_owned)
        .collect();
    // What the engine is asked about below: the catalogue's gears, by the
    // names it knows them by.
    let from_manifests = in_code.clone();

    // The project's own gears are its code by definition -- found in its
    // repository (a gear.gdl, or the toolkit's attribute) and built there --
    // and never one of its Cargo dependencies, so the manifests alone left
    // every one of them out: Studio's own Components tab said none of its
    // forty gears was in its code. Offered to the plan as candidates too, the
    // way the plan route offers them.
    if let Some(project_uuid) = project_uuid {
        let (own, _) =
            local::project_gears(catalog.as_ref(), registry.as_ref(), &org, project_uuid).await;
        let built: Vec<String> = own
            .0
            .iter()
            .filter_map(|g| g.get("name").and_then(Value::as_str))
            .filter(|name| {
                own.1
                    .get(*name)
                    .and_then(|p| p.pointer("/auto/gear_status"))
                    .and_then(Value::as_str)
                    == Some("built")
            })
            .map(str::to_owned)
            .collect();
        local::with_project_gears(&mut components, &mut profiles, own);
        in_code.extend(built);
    }
    in_code.sort();
    in_code.dedup();

    let all = plan::plan_all(
        &req.capabilities,
        &components,
        &profiles,
        &Vocabulary {
            terms: req.terms,
            contracts: req.contracts,
            decisions: req.decisions.into_iter().map(past_decision).collect(),
            nonfunctional: req.nonfunctional.into_iter().collect(),
        },
    );
    let mut explained: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let items: Vec<ConformanceRowDto> = all
        .into_iter()
        .map(|row| {
            let implemented_by: Vec<ImplementerDto> = row
                .candidates
                .iter()
                .filter(|c| in_code.contains(&c.name))
                .map(|c| ImplementerDto {
                    name: c.name.clone(),
                    declared: c.declared,
                })
                .collect();
            explained.extend(implemented_by.iter().map(|i| i.name.clone()));
            let missing = implemented_by.is_empty();
            ConformanceRowDto {
                capability: row.capability,
                status: if row.nonfunctional {
                    "nonfunctional"
                } else if missing {
                    "missing"
                } else {
                    "implemented"
                }
                .to_string(),
                candidates: if missing {
                    row.candidates
                        .iter()
                        .take(3)
                        .map(|c| c.name.clone())
                        .collect()
                } else {
                    Vec::new()
                },
                implemented_by,
            }
        })
        .collect();

    let unexplained: Vec<UnexplainedDto> = in_code
        .iter()
        .filter(|name| !explained.contains(*name))
        .map(|name| UnexplainedDto {
            name: name.clone(),
            declares: components
                .iter()
                .find(|c| c.get("name").and_then(Value::as_str) == Some(name.as_str()))
                .map(|c| plan::declared_capabilities(c, profiles.get(name.as_str())))
                .unwrap_or_default(),
        })
        .collect();

    // The engine's view of the code's own set: what it would add, and what it
    // says cannot run. Best-effort -- the comparison stands without it.
    let gearbox: Vec<EngineChangeDto> = match catalog.engine_completion(&from_manifests).await {
        Some(Ok(changes)) => changes
            .into_iter()
            .map(|c| EngineChangeDto {
                gear: c.gear,
                added: c.added,
                reason: c.reason,
            })
            .collect(),
        Some(Err(e)) => {
            tracing::warn!(error = %format!("{e:#}"), "conformance: the Gearbox engine did not answer");
            Vec::new()
        }
        None => Vec::new(),
    };

    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(ConformanceDto {
        repo,
        components_in_code: in_code,
        items,
        total,
        unexplained,
        gearbox,
        code_commits: Vec::new(),
        computed_at: None,
    })
}

/// `POST /decisions`: record a member's decision on one mapping.
async fn create_decision(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ports): Extension<Ports>,
    Json(req): Json<MappingDecisionRequest>,
) -> ApiResult<(StatusCode, JsonBody<MappingDecisionDto>)> {
    let trimmed = |s: &str| s.trim().to_owned();
    let project_id = parse_project(&req.project_id)?;
    let document = trimmed(&req.document);
    let capability = trimmed(&req.capability);
    if document.is_empty() {
        return Err(invalid(
            "document",
            "must name the declaring document".into(),
        ));
    }
    if capability.is_empty() {
        return Err(invalid("capability", "must name a capability".into()));
    }
    let step = trimmed(&req.step);
    if !matches!(step.as_str(), "contract" | "evidence" | "gap") {
        return Err(invalid(
            "step",
            format!("must be contract, evidence or gap, got `{step}`"),
        ));
    }
    let decision = trimmed(&req.decision);
    if !matches!(decision.as_str(), "confirmed" | "rejected") {
        return Err(invalid(
            "decision",
            format!("must be confirmed or rejected, got `{decision}`"),
        ));
    }
    let gear = trimmed(&req.gear);
    if gear.is_empty() && step != "gap" {
        return Err(invalid(
            "gear",
            "a contract or evidence mapping names its gear".into(),
        ));
    }
    let docs = ports.documents()?;
    let workspace_id = project_workspace(&docs, &ctx, project_id).await?;
    let non_empty = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let input = MappingDecision {
        workspace_id: workspace_id.to_string(),
        project_id: Some(project_id.to_string()),
        document,
        document_node: non_empty(req.document_node),
        document_revision: trimmed(&req.document_revision),
        section: non_empty(req.section).unwrap_or_else(|| "front matter".to_owned()),
        capability,
        gear,
        gear_version: non_empty(req.gear_version),
        step,
        decision,
    };
    let (id, value) = ports
        .decisions()?
        .record_decision(&ctx, &input)
        .await
        .map_err(internal)?;
    Ok((StatusCode::CREATED, Json(mapping_decision_dto(id, &value))))
}

/// `GET /decisions?project_id=`: the decisions recorded in a project.
async fn list_decisions(
    Extension(ctx): Extension<SecurityContext>,
    Extension(ports): Extension<Ports>,
    Query(q): Query<ProjectQuery>,
) -> ApiResult<JsonBody<MappingDecisionListDto>> {
    let project_id = parse_project(&q.project_id)?;
    let docs = ports.documents()?;
    project_workspace(&docs, &ctx, project_id).await?;
    require_spec_mapping(&ports, &ctx, project_id).await?;
    let mut items: Vec<MappingDecisionDto> = ports
        .decisions()?
        .list_decisions(&ctx, &project_id.to_string())
        .await
        .map_err(internal)?
        .into_iter()
        .map(|(id, value)| mapping_decision_dto(id, &value))
        .collect();
    // Newest first, and the id breaks a tie, so the order is the same on
    // every read.
    items.sort_by(|a, b| b.decided_at.cmp(&a.decided_at).then(a.id.cmp(&b.id)));
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    Ok(Json(MappingDecisionListDto { items, total }))
}

// ── Routes ────────────────────────────────────────────────────────────────

pub fn register_routes(router: Router, openapi: &dyn OpenApiRegistry, ports: Ports) -> Router {
    let router = OperationBuilder::get("/studio-spec-mapping/v1/plan")
        .operation_id("studio_spec_mapping.get_project_plan")
        .summary("What a project's specifications need, and the gears that cover it")
        .description(
            "Everything read on the server: the capabilities the project's documents need, \
             read as written (front matter when it says, the functional requirements \
             otherwise); the workspace's vocabulary; the decisions members recorded; and the \
             catalogue of the organization on screen. Each row is one capability with the \
             documents behind it (`sources`) and its candidates, CONTRACT MATCHES FIRST: a gear \
             the Gearbox engine reports as providing one of the capability's contracts, then \
             gears whose words mention its terms, each citing its passage. A confirmed gear \
             ranks first within its step and a rejected one last. `profile` is the deployment \
             profile the documents' non-functional statements point to. The Spec mapping \
             kit's: `KIT_NOT_INSTALLED` where it does not apply to the project.",
        )
        .tag("StudioSpecMapping")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(get_project_plan)
        .json_response_with_schema::<MappingPlanDto>(openapi, StatusCode::OK, "The plan")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-mapping/v1/findings")
        .operation_id("studio_spec_mapping.list_product_findings")
        .summary("What a project's documents ask for that its code is not made of")
        .description(
            "The project's plan against the crates its code depends on and the gears its \
             repositories declare. `product.missing`: a capability the documents need that no \
             component in the code fills, with what could fill it. \
             `product.decided_not_built`: a gear a member confirmed for a capability that the \
             code does not depend on, with what it depends on instead. A FINDING SITS ON THE \
             DOCUMENTS THAT ASK, each with the requirement or front matter that asks. \
             Non-functional capabilities are answered by the deployment profile and raise none; \
             a decision whose document changed since raises none until it is decided again. \
             `repo` is null and `items` empty when the project has no code to compare. The Spec \
             mapping kit's: `KIT_NOT_INSTALLED` where it does not apply to the project.",
        )
        .tag("StudioSpecMapping")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(list_product_findings)
        .json_response_with_schema::<ProductFindingListDto>(openapi, StatusCode::OK, "The findings")
        .error_400(openapi)
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-mapping/v1/plan")
        .operation_id("studio_spec_mapping.create_plan")
        .summary("Match capabilities sent by value against the components that exist")
        .description(
            "The same rules as a project's plan, for capabilities and a vocabulary the caller \
             sends: the App Spec's Compose button asks about one document before it is saved. \
             A POST because the vocabulary travels with the question, and a map does not \
             belong in a query string. CANDIDATES COME BACK BUILT FIRST within each step, and \
             the shortlist is cut after that sort; components never built are LABELLED rather \
             than dropped. `unbuilt` says candidates exist and none is built.",
        )
        .tag("StudioSpecMapping")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<PlanRequest>(openapi, "The capabilities to fill")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(create_plan)
        .json_response_with_schema::<MappingPlanDto>(openapi, StatusCode::OK, "The plan")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-mapping/v1/capabilities")
        .operation_id("studio_spec_mapping.list_project_capabilities")
        .summary("The capabilities a project's documents need")
        .description(
            "Every capability the project's documents need -- the ones Studio holds and the \
             repository files bound to a type -- with the documents saying so. A capability \
             comes from a document's front matter when it declares one, and otherwise from \
             what its functional requirements imply (`inferred`, with the requirements \
             `because`); the documents are read as written. A repository file still awaiting \
             review counts, marked `confirmed: false`.",
        )
        .tag("StudioSpecMapping")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(list_project_capabilities)
        .json_response_with_schema::<DeclaredCapabilityListDto>(
            openapi,
            StatusCode::OK,
            "The capabilities",
        )
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-mapping/v1/requirements")
        .operation_id("studio_spec_mapping.list_project_requirements")
        .summary("The non-functional statements a project's documents make")
        .description(
            "Every line of the non-functional, operational and deployment sections of the \
             project's documents, with the document making each. They choose the product's \
             deployment profile and never its gears.",
        )
        .tag("StudioSpecMapping")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(list_project_requirements)
        .json_response_with_schema::<DeclaredRequirementListDto>(
            openapi,
            StatusCode::OK,
            "The statements",
        )
        .error_401(openapi)
        .error_404(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-mapping/v1/conformance")
        .operation_id("studio_spec_mapping.create_conformance_report")
        .summary("Compare what a project's specs ask for with what its code is made of")
        .description(
            "For each capability the project's documents need: whether the code depends on a \
             catalogue component that fills it, and which. Then the components the code uses \
             that no capability accounts for -- what the specs may be missing -- and what the \
             Gearbox engine says about the code's own set of gears. The code is the project's \
             gear repository, read as the run-time dependencies of every Cargo.toml in it. \
             400 `CODE_UNREADABLE` when that repository cannot be read -- its connection's \
             token is not readable from the organization, or the repository is gone.",
        )
        .tag("StudioSpecMapping")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<ConformanceRequest>(openapi, "The project and its capabilities")
        .query_param(crate::org_scope::PARAM, false, crate::org_scope::PARAM_DOC)
        .handler(create_conformance_report)
        .json_response_with_schema::<ConformanceDto>(openapi, StatusCode::OK, "The comparison")
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::post("/studio-spec-mapping/v1/decisions")
        .operation_id("studio_spec_mapping.create_decision")
        .summary("Record a member's decision on a capability-to-gear mapping")
        .description(
            "Confirms or rejects one proposed mapping of a capability a document needs to a \
             gear, or to nothing (a gap). The decision is a mapping_decision node in the \
             artifact graph, linked to a bound file by a decision_on edge, and it records who \
             decided, when, which step proposed it, the gear version and the document revision \
             decided against. Deciding the same document, section, capability and gear again \
             replaces the decision.",
        )
        .tag("StudioSpecMapping")
        .authenticated()
        .require_license_features::<License>([])
        .json_request::<MappingDecisionRequest>(openapi, "The decision")
        .handler(create_decision)
        .json_response_with_schema::<MappingDecisionDto>(
            openapi,
            StatusCode::CREATED,
            "The decision as recorded",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    let router = OperationBuilder::get("/studio-spec-mapping/v1/decisions")
        .operation_id("studio_spec_mapping.list_decisions")
        .summary("List the mapping decisions recorded in a project")
        .description(
            "Every mapping decision recorded in the project, newest first. A project's plan reads them \
             itself; a plan asked by value takes them in its request. The Spec mapping kit's: \
             `KIT_NOT_INSTALLED` where it does not apply to the project.",
        )
        .tag("StudioSpecMapping")
        .authenticated()
        .require_license_features::<License>([])
        .query_param("project_id", true, "The project")
        .handler(list_decisions)
        .json_response_with_schema::<MappingDecisionListDto>(
            openapi,
            StatusCode::OK,
            "The decisions",
        )
        .error_400(openapi)
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi);

    router.layer(Extension(ports))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;
    use serde_json::json;

    #[test]
    fn an_unreadable_gear_repository_is_the_callers_to_fix_not_a_server_error() {
        let unreadable = anyhow::Error::new(CodeUnreadable {
            repo: "o/gears".into(),
            reason: "the token for connection 'mine' is not readable".into(),
        })
        .context("reading the project's code");
        assert_eq!(
            code_error(unreadable).into_response().status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            code_error(anyhow::anyhow!("the database went away"))
                .into_response()
                .status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    fn source(id: Uuid, revision: &str) -> CapabilitySource {
        CapabilitySource {
            kind: "file".into(),
            id,
            label: "docs/PRD.md".into(),
            revision: revision.into(),
            node_id: None,
            inferred: true,
            because: vec!["5.1 Login".into()],
            terms: vec!["login".into()],
            requirements: 1,
            confirmed: false,
        }
    }

    fn recorded(document: Uuid, revision: &str, gear: &str, at: &str) -> (String, Value) {
        (
            format!("d-{gear}"),
            json!({
                "document": document.to_string(),
                "document_revision": revision,
                "capability": "auth",
                "gear": gear,
                "decision": "confirmed",
                "gear_version": "1.0.0",
                "decided_at": at,
            }),
        )
    }

    /// A decision taken against a document that has another revision now
    /// needs review; one about a document the project no longer has does not
    /// claim to know, and keeps standing.
    #[test]
    fn a_decision_is_changed_when_its_document_has_another_revision() {
        let (same, moved, gone) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let needs = vec![DeclaredCapability {
            key: "auth".into(),
            sources: vec![source(same, "sha1"), source(moved, "sha2")],
        }];
        let decisions = past_decisions(
            &[
                recorded(same, "sha1", "a", "2026-10-07T10:00:00Z"),
                recorded(moved, "sha1", "b", "2026-10-07T11:00:00Z"),
                recorded(gone, "sha1", "c", "2026-10-07T09:00:00Z"),
            ],
            &needs,
        );
        // Newest first, which is the order the rules read them in.
        let order: Vec<(&str, bool)> = decisions
            .iter()
            .map(|d| (d.gear.as_str(), d.document_changed))
            .collect();
        assert_eq!(order, [("b", true), ("a", false), ("c", false)]);
        assert_eq!(decisions[0].gear_version.as_deref(), Some("1.0.0"));
    }

    #[test]
    fn the_vocabulary_is_read_into_the_rules_shape() {
        let caps = crate::test_vocabulary::vocabulary();
        let v = vocabulary_of(&caps, Vec::new());
        assert!(v.nonfunctional.contains("deploy"));
        assert!(v.contracts["auth"].contains(&"cf.core.authn_resolver.plugin.v1~".to_owned()));
        assert!(!v.terms["auth"].is_empty());
        assert!(
            !v.contracts.contains_key("storage"),
            "a key with no contract is left out"
        );
    }
}
