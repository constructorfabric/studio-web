//! studio-documents service: the three-level type catalogue (built-in,
//! organization, workspace), create from template, effective (inherited)
//! document lists, structural validation, and CRUD. Bridges the domain model
//! to the sea-orm rows the repo persists.

use std::collections::BTreeMap;
use std::sync::Arc;

use account_management_sdk::{AccountManagementClient, Tenant};
use anyhow::{Context, Result, bail};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::classify::{classify_in, is_history_path, is_prose_path};
use super::cypilot::Registry;
use super::entity::{analysis, capability, doc_type, document, document_binding, stage};
use super::intake::{self, Answer};
use super::model::{
    Analysis, AnalysisState, BindingState, Capability, CatalogEntry, DetectionSource, DocStatus,
    Document, DocumentBinding, DocumentType, Owner, Requirement, Stage, StageStatus, TYPE_GTS_ID,
    TemplateSpec, TypeCandidate, builtin_capabilities, builtin_stages, builtin_types,
};
use super::port::{ClassifiedCounts, DocumentClassifier, IngestedDocument};
use super::quality;

use super::reading;
use super::repo::{
    DocScope, DocumentsRepo, analysis_row_id, binding_row_id, capability_row_id, stage_row_id,
    type_row_id,
};
use super::validate::{ValidationReport, validate};
use studio_kit_ports::pagination::PageQuery;
// What a project's documents need, as the document-capability port has it
// (`studio_kit_ports::spec_needs`): the Spec mapping kit reads it.
use studio_kit_ports::spec_needs::{CapabilitySource, DeclaredCapability, DeclaredRequirement};

pub struct DocumentsService {
    repo: Arc<DocumentsRepo>,
    /// Where the process catalogue's own entries live: domain objects or the
    /// gear's tables, as configured (ADR-0066).
    process: Arc<super::process_store::ProcessStore>,
    /// Where review requests, verdicts and decisions live (ADR-0066).
    reviews: Arc<super::review_store::ReviewStore>,
    /// Where documents, bindings, verdicts, the project domain model, parts and
    /// delivery scopes live (ADR-0066 §8a).
    data: Arc<super::data::DocumentsData>,
    account_management: Arc<dyn AccountManagementClient>,
    sync_analysis: Option<SyncAnalysis>,
    /// The last requirement trace of each project, for a while
    /// (see [`Self::requirement_trace`]).
    trace_cache: super::spec_model::trace::TraceCache,
    /// One read of a project's sources shared by the concurrent requests of
    /// one caller, and kept a few seconds (see [`Self::read_spec_model_sources`]).
    sources_flight: super::sources_flight::FlightCache<SourcesKey, ReadSources>,
    /// The project domain model's state (its sources, the facts of their
    /// current revisions, where each document stands), computed once for the
    /// concurrent requests of one caller and kept a few seconds (see
    /// [`Self::spec_model_state`]).
    state_flight: super::sources_flight::FlightCache<SourcesKey, SpecModelState>,
    /// Where uploaded sources keep their bytes: the file-storage gear, when
    /// this deployment configured it (`crate::object_store`).
    objects: Option<Arc<dyn crate::object_store::ObjectStore>>,
    /// Where the ports this service reads when it is used are found: a
    /// project's sources with their connections (`studio_kit_ports::sources::
    /// SourceConnections`). `None` in a test that gives none: no sources.
    hub: Option<Arc<toolkit::client_hub::ClientHub>>,
}

/// Spec Quality analysis a source sync starts for the documents it changed.
///
/// A sync already reads every file and records each binding's `content_sha`,
/// so it is the one place that knows, for free, which documents are new or
/// different since they were last looked at. Analysing those then and there
/// is what makes a document's findings exist without anybody pressing a
/// button — and analysing ONLY those is what makes a re-sync of an unchanged
/// repository cost nothing.
pub struct SyncAnalysis {
    /// Where the task queue is found, lazily, as the REST routes find it.
    pub hub: Arc<toolkit::client_hub::ClientHub>,
    /// The most documents one sync will have analysed. A first sync of a large
    /// repository sees every document as new; past this many it analyses the
    /// first ones and says so, rather than queueing hours of upstream work.
    pub max_documents: usize,
}

impl DocumentsService {
    pub fn new(
        repo: Arc<DocumentsRepo>,
        account_management: Arc<dyn AccountManagementClient>,
    ) -> Self {
        Self {
            process: Arc::new(super::process_store::ProcessStore::new(
                repo.clone(),
                super::process_store::ProcessStorage::Tables,
                None,
            )),
            reviews: Arc::new(super::review_store::ReviewStore::new(
                repo.clone(),
                super::review_store::ReviewStorage::Tables,
                None,
            )),
            data: Arc::new(super::data::DocumentsData::new(
                repo.clone(),
                super::model_table::TableStorage::Tables,
                None,
            )),
            repo,
            account_management,
            sync_analysis: None,
            trace_cache: super::spec_model::trace::TraceCache::default(),
            sources_flight: super::sources_flight::FlightCache::new(
                super::sources_flight::SOURCES_KEPT_FOR,
            ),
            state_flight: super::sources_flight::FlightCache::new(
                super::sources_flight::SOURCES_KEPT_FOR,
            ),
            objects: crate::object_store::from_env(),
            hub: None,
        }
    }

    /// Read the ports this service needs when it is used from `hub`.
    #[must_use]
    pub fn with_hub(mut self, hub: Arc<toolkit::client_hub::ClientHub>) -> Self {
        self.hub = Some(hub);
        self
    }

    /// A tenant's sources (a project's, or a workspace's), each with its
    /// connection's credstore reference, read as `ctx` through the sources
    /// port (`studio_kit_ports::sources::SourceConnections`, the core's on
    /// the ClientHub). `None` when they cannot be read, or nothing here
    /// resolves them: a tenant without sources has no checkout to read.
    async fn resolve_sources(
        &self,
        ctx: &SecurityContext,
        tenant: Uuid,
    ) -> Option<Vec<studio_kit_ports::sources::Resolved>> {
        let port = self
            .hub
            .as_ref()?
            .get::<dyn studio_kit_ports::sources::SourceConnections>()
            .ok()?;
        port.resolve(ctx, tenant).await
    }

    /// Keep the process catalogue where `storage` says; the domain model's
    /// port is found on `hub` when it is used.
    #[must_use]
    pub fn with_process_storage(
        mut self,
        storage: super::process_store::ProcessStorage,
        hub: Arc<toolkit::client_hub::ClientHub>,
    ) -> Self {
        self.process = Arc::new(super::process_store::ProcessStore::new(
            self.repo.clone(),
            storage,
            Some(hub),
        ));
        self
    }

    /// What moves this gear's records into (or out of) the model at start.
    pub fn movers(&self) -> Vec<Arc<dyn studio_kit_ports::records::TenantMover>> {
        vec![
            self.data.clone(),
            self.reviews.clone(),
            self.process.clone(),
        ]
    }

    /// Keep documents, bindings and the rest of the gear's records where
    /// `storage` says.
    #[must_use]
    pub fn with_documents_storage(
        mut self,
        storage: super::model_table::TableStorage,
        hub: Arc<toolkit::client_hub::ClientHub>,
    ) -> Self {
        self.data = Arc::new(super::data::DocumentsData::new(
            self.repo.clone(),
            storage,
            Some(hub),
        ));
        self
    }

    /// Keep reviews, verdicts and decisions where `storage` says.
    #[must_use]
    pub fn with_review_storage(
        mut self,
        storage: super::review_store::ReviewStorage,
        hub: Arc<toolkit::client_hub::ClientHub>,
    ) -> Self {
        self.reviews = Arc::new(super::review_store::ReviewStore::new(
            self.repo.clone(),
            storage,
            Some(hub),
        ));
        self
    }

    /// Analyse what a sync changed. `None` leaves a sync to classify only.
    #[must_use]
    pub fn with_sync_analysis(mut self, sync_analysis: Option<SyncAnalysis>) -> Self {
        self.sync_analysis = sync_analysis;
        self
    }

    /// Queue Spec Quality over the documents a sync changed, recording each
    /// result as it finishes. Returns how many runs were queued.
    ///
    /// `purpose` and `leak` run on the changed documents; `bloat` runs over
    /// every typed document the sync read, because a changed document can now
    /// repeat an unchanged one. Never fails the sync: the repository is
    /// classified either way, and a document whose analysis could not be
    /// queued is analysed on its next change or by hand.
    async fn analyze_synced(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        changed: Vec<(
            quality::SpecDoc,
            studio_kit_ports::spec_quality::RecordSubject,
        )>,
        typed: Vec<(
            quality::SpecDoc,
            studio_kit_ports::spec_quality::RecordSubject,
        )>,
    ) -> usize {
        let Some(sync) = &self.sync_analysis else {
            return 0;
        };
        if changed.is_empty() || !studio_kit_ports::spec_quality::is_configured() {
            return 0;
        }
        let Ok(queue) = sync
            .hub
            .get_scoped::<dyn studio_kit_ports::tasks::TaskQueue>(
                &toolkit::client_hub::ClientScope::gts_id(
                    studio_kit_ports::tasks::TASK_QUEUE_INSTANCE_ID,
                ),
            )
        else {
            tracing::warn!(
                "studio-documents: no task queue — documents a sync changed are not analysed"
            );
            return 0;
        };
        // Filed in the tenant the sync acts in, on the core's proof that it
        // reaches it: the queue files a run only on one.
        let home = match studio_kit_ports::reach::reach(&sync.hub, ctx, ctx.subject_tenant_id())
            .await
        {
            Ok(home) => home,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "studio-documents: the sync's tenant is not reached — documents it changed are not analysed"
                );
                return 0;
            }
        };
        if changed.len() > sync.max_documents {
            tracing::warn!(
                changed = changed.len(),
                analysed = sync.max_documents,
                "studio-documents: a sync changed more documents than one sync analyses; the rest wait for their next change or a manual run"
            );
        }
        let set_id = project_id.unwrap_or(workspace_id).to_string();
        let spec = |docs: &[(
            quality::SpecDoc,
            studio_kit_ports::spec_quality::RecordSubject,
        )]| {
            studio_kit_ports::spec_quality::RecordSpec {
                workspace_id,
                project_id,
                subjects: docs
                    .iter()
                    .map(|(d, s)| (d.path.clone(), s.clone()))
                    .collect(),
            }
        };
        let changed: Vec<_> = changed.into_iter().take(sync.max_documents).collect();
        let mut typed: Vec<_> = typed.into_iter().take(sync.max_documents).collect();
        typed.sort_by(|a, b| a.0.path.cmp(&b.0.path));

        let mut runs: Vec<(quality::Detector, Vec<(quality::SpecDoc, _)>)> = vec![
            (quality::Detector::Purpose, changed.clone()),
            (quality::Detector::Leak, changed),
        ];
        // Duplication needs something to be duplicated against, and a
        // reference somewhere to point: both judge the typed documents as a
        // set, so every detector Spec Quality has runs on a sync.
        if typed.len() >= 2 {
            runs.push((quality::Detector::Bloat, typed.clone()));
            runs.push((quality::Detector::Traceability, typed));
        }

        let mut queued = 0usize;
        for (detector, docs) in runs {
            let texts: Vec<quality::SpecDoc> = docs.iter().map(|(d, _)| d.clone()).collect();
            let payload = quality::batch_payload(detector, &texts, &set_id, Some(&spec(&docs)));
            match queue
                .enqueue(
                    &home,
                    studio_kit_ports::tasks::NewRun {
                        tenant: home.tenant(),
                        task_type: studio_kit_ports::spec_quality::BATCH_TASK_TYPE,
                        payload,
                        partition_key: None,
                        idempotency_key: None,
                        coalesce_queued: false,
                        notify_workspace_id: None,
                    },
                )
                .await
            {
                Ok(_) => queued += 1,
                Err(e) => tracing::warn!(
                    detector = detector.as_str(),
                    error = %e,
                    "studio-documents: could not queue the analysis of synced documents"
                ),
            }
        }
        queued
    }

    /// Authorize the caller against a tenant from the request path. Resolving
    /// the tenant under the caller's `SecurityContext` both proves it exists and
    /// delegates hierarchy authorization to account-management — the same guard
    /// `studio-kits` puts in front of its project routes. Callers must run this
    /// before touching a workspace or project's documents.
    pub async fn authorize(&self, ctx: &SecurityContext, tenant_id: Uuid) -> Result<()> {
        self.resolve_tenant(ctx, tenant_id).await.map(|_| ())
    }

    /// The same guard as [`Self::authorize`], keeping what it read.
    async fn resolve_tenant(&self, ctx: &SecurityContext, tenant_id: Uuid) -> Result<Tenant> {
        self.account_management
            .get_tenant(ctx, tenant_id)
            .await
            .map_err(|e| anyhow::anyhow!("tenant {tenant_id} not accessible: {e}"))
    }

    /// The tenants whose rows make up a workspace's catalogue, in overlay
    /// order: the organization first, the workspace last, so the workspace wins.
    ///
    /// The organization is read from the WORKSPACE's own `parent_id` and never
    /// with a second `get_tenant(organization)`. AM answers `NotFound` for a
    /// tenant outside the caller's PDP-compiled subtree, and an ordinary
    /// workspace member has no scope on the organization -- inheriting a
    /// catalogue must not require permission to read the level that published
    /// it. A workspace directly under the platform root simply has a shorter
    /// chain.
    /// The tenant a project hangs from.
    ///
    /// `None` when it hangs from nothing, which for a project means the caller
    /// is holding something that is not one. Its documents and bindings are
    /// stored against this parent and scoped to the project, so a reader that
    /// cannot find it must say so rather than read the wrong rows.
    pub async fn parent_of(&self, ctx: &SecurityContext, tenant_id: Uuid) -> Result<Option<Uuid>> {
        Ok(self
            .resolve_tenant(ctx, tenant_id)
            .await?
            .parent_id
            .map(|p| p.0))
    }

    async fn owner_chain(&self, ctx: &SecurityContext, workspace_id: Uuid) -> Result<Vec<Uuid>> {
        let workspace = self.resolve_tenant(ctx, workspace_id).await?;
        Ok(match workspace.parent_id {
            Some(parent) => vec![parent.0, workspace_id],
            None => vec![workspace_id],
        })
    }

    // ── types ────────────────────────────────────────────────────────────────

    /// Effective types for a workspace: the platform catalogue, overlaid by the
    /// organization's entries, overlaid by the workspace's, with tombstones
    /// removed last (ADR-0014 section 4).
    ///
    /// The overlay is applied in chain order rather than in row order. One
    /// query returns both levels and says nothing about which is which, so
    /// sorting by owner here is what makes "the workspace wins" true instead of
    /// incidental.
    ///
    /// Tombstones are dropped at the end, not skipped while overlaying: a
    /// hidden entry still has to overwrite the one it hides, or the level below
    /// would survive it.
    pub async fn list_types(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Result<Vec<DocumentType>> {
        let chain = self.owner_chain(ctx, workspace_id).await?;
        self.resolve_types(ctx, &chain, Some(workspace_id)).await
    }

    /// What an organization itself publishes: the platform catalogue overlaid
    /// by its own entries, with no workspace level below it.
    ///
    /// This is the editing view, so it is deliberately NOT what any workspace
    /// sees -- a workspace may hide or replace any of it.
    pub async fn list_organization_types(
        &self,
        ctx: &SecurityContext,
        organization_id: Uuid,
    ) -> Result<Vec<DocumentType>> {
        self.authorize(ctx, organization_id).await?;
        self.resolve_types(ctx, &[organization_id], None).await
    }

    /// Overlay the platform catalogue with each level in `chain`, in order.
    ///
    /// `workspace_id` is the level that counts as "workspace" when labelling a
    /// row's owner; `None` means every row belongs to an organization, which is
    /// the organization's own editing view.
    async fn resolve_types(
        &self,
        ctx: &SecurityContext,
        chain: &[Uuid],
        workspace_id: Option<Uuid>,
    ) -> Result<Vec<DocumentType>> {
        let rows = self.data.list_types(ctx, chain).await?;
        let entries = rows
            .into_iter()
            .map(|row| {
                let tenant = row.tenant_id;
                type_from_row(row, workspace_id).map(|t| (tenant, t))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(overlay(builtin_types(), chain, entries))
    }

    pub async fn get_type(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        key: &str,
    ) -> Result<Option<DocumentType>> {
        Ok(self
            .list_types(ctx, workspace_id)
            .await?
            .into_iter()
            .find(|t| t.key == key))
    }

    /// Define or replace a type owned by one tenant.
    ///
    /// `owner` decides which level the row lands on, and the route decides
    /// `owner`: publishing at organization level is authorized against the
    /// organization tenant, which is the whole access rule -- whoever may read
    /// the organization may change what every workspace under it inherits.
    pub async fn upsert_type(
        &self,
        ctx: &SecurityContext,
        owner: Owner,
        mut ty: DocumentType,
    ) -> Result<DocumentType> {
        let owner_tenant_id = owner_tenant(owner.clone())?;
        ty.key = normalize_key(&ty.key)?;
        ty.owner = owner;
        ty.gts_type_id = TYPE_GTS_ID.to_string();
        ty.template.review = self
            .settle_review(ctx, owner_tenant_id, &ty.key, ty.template.review.take())
            .await?;
        let now = OffsetDateTime::now_utc();
        let model = doc_type::Model {
            id: type_row_id(owner_tenant_id, &ty.key),
            tenant_id: owner_tenant_id,
            key: ty.key.clone(),
            name: ty.name.clone(),
            description: ty.description.clone(),
            gts_type_id: ty.gts_type_id.clone(),
            template: serde_json::to_string(&ty.template)?,
            hidden: ty.hidden,
            created_at: now,
            updated_at: now,
        };
        self.data.upsert_type(ctx, model).await?;
        Ok(ty)
    }

    /// What an upsert leaves as the entry's own review guide. An upsert that
    /// says nothing about review keeps the one the entry has -- an editor that
    /// only knows the template must not wipe it -- and one that sends both
    /// parts empty clears it, so the key's built-in guide applies again.
    async fn settle_review(
        &self,
        ctx: &SecurityContext,
        owner_tenant_id: Uuid,
        key: &str,
        sent: Option<super::review_guide::ReviewGuide>,
    ) -> Result<Option<super::review_guide::ReviewGuide>> {
        Ok(match sent {
            Some(g) if g.checklist.trim().is_empty() && g.rules.trim().is_empty() => None,
            Some(g) => Some(g),
            None => {
                let rows = self.data.list_types(ctx, &[owner_tenant_id]).await?;
                match rows.into_iter().find(|r| r.key == key) {
                    Some(row) => {
                        serde_json::from_str::<TemplateSpec>(&row.template)
                            .context("document type template is malformed")?
                            .review
                    }
                    None => None,
                }
            }
        })
    }

    /// Drop this level's own entry for `key`, reverting to whatever the level
    /// below publishes.
    ///
    /// The counterpart to a tombstone, and not the same thing: hiding ADDS an
    /// entry that suppresses what it overrides, while this REMOVES one so the
    /// level below shows through. Without it an override is a one-way door --
    /// a workspace that once replaced `prd` could never go back to the
    /// organization's, which would make the whole overlay a trap rather than a
    /// setting (ADR-0014 section 4).
    pub async fn delete_type(
        &self,
        ctx: &SecurityContext,
        owner: Owner,
        key: &str,
    ) -> Result<bool> {
        self.data.delete_type(ctx, owner_tenant(owner)?, key).await
    }

    // -- journey stages ------------------------------------------------------

    /// The stages a workspace's projects may pass through, in catalogue order.
    ///
    /// This is what `GET /studio-project/v1/stages` used to answer before that
    /// gear was retired and the catalogue became a constant in two frontends
    /// (ADR-0010, ADR-0014 section 7).
    pub async fn list_stages(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Result<Vec<Stage>> {
        let chain = self.owner_chain(ctx, workspace_id).await?;
        self.resolve_stages(ctx, &chain, Some(workspace_id)).await
    }

    /// What an organization itself publishes, with no workspace level below it.
    pub async fn list_organization_stages(
        &self,
        ctx: &SecurityContext,
        organization_id: Uuid,
    ) -> Result<Vec<Stage>> {
        self.authorize(ctx, organization_id).await?;
        self.resolve_stages(ctx, &[organization_id], None).await
    }

    async fn resolve_stages(
        &self,
        ctx: &SecurityContext,
        chain: &[Uuid],
        workspace_id: Option<Uuid>,
    ) -> Result<Vec<Stage>> {
        let rows = self.process.list_stages(ctx, chain).await?;
        let entries = rows
            .into_iter()
            .map(|row| {
                let tenant = row.tenant_id;
                stage_from_row(row, workspace_id).map(|st| (tenant, st))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut stages = overlay(builtin_stages(), chain, entries);
        // `overlay` returns key order, which is right for a catalogue nobody
        // walks in sequence and wrong for this one: stages ARE a sequence. Sort
        // by the declared position, and fall back to the key so a listing is
        // never arbitrary when two entries claim the same slot.
        stages.sort_by(|a, b| (a.position, &a.key).cmp(&(b.position, &b.key)));
        Ok(stages)
    }

    /// Define, replace or hide a stage at one level.
    pub async fn upsert_stage(
        &self,
        ctx: &SecurityContext,
        owner: Owner,
        mut st: Stage,
    ) -> Result<Stage> {
        let owner_tenant_id = owner_tenant(owner.clone())?;
        st.key = normalize_key(&st.key)?;
        st.owner = owner;
        let now = OffsetDateTime::now_utc();
        let model = stage::Model {
            id: stage_row_id(owner_tenant_id, &st.key),
            tenant_id: owner_tenant_id,
            key: st.key.clone(),
            label: st.label.clone(),
            required: st.required,
            ordinal: st.position,
            requires: serde_json::to_string(&st.requires)?,
            gates: serde_json::to_string(&st.gates)?,
            checks: serde_json::to_string(&st.checks)?,
            hidden: st.hidden,
            created_at: now,
            updated_at: now,
        };
        self.process.upsert_stage(ctx, model).await?;
        Ok(st)
    }

    /// Drop this level's own stage entry for `key`. Same reasoning as
    /// [`Self::delete_type`].
    pub async fn delete_stage(
        &self,
        ctx: &SecurityContext,
        owner: Owner,
        key: &str,
    ) -> Result<bool> {
        self.process
            .delete_stage(ctx, owner_tenant(owner)?, key)
            .await
    }

    // -- capabilities --------------------------------------------------------

    /// The capability vocabulary a workspace's questionnaires may seed and its
    /// composer resolves against.
    pub async fn list_capabilities(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Result<Vec<Capability>> {
        let chain = self.owner_chain(ctx, workspace_id).await?;
        self.resolve_capabilities(ctx, &chain, Some(workspace_id))
            .await
    }

    pub async fn list_organization_capabilities(
        &self,
        ctx: &SecurityContext,
        organization_id: Uuid,
    ) -> Result<Vec<Capability>> {
        self.authorize(ctx, organization_id).await?;
        self.resolve_capabilities(ctx, &[organization_id], None)
            .await
    }

    async fn resolve_capabilities(
        &self,
        ctx: &SecurityContext,
        chain: &[Uuid],
        workspace_id: Option<Uuid>,
    ) -> Result<Vec<Capability>> {
        let rows = self.process.list_capabilities(ctx, chain).await?;
        let entries = rows
            .into_iter()
            .map(|row| {
                let tenant = row.tenant_id;
                capability_from_row(row, workspace_id).map(|c| (tenant, c))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(overlay(builtin_capabilities(), chain, entries))
    }

    /// Define, replace or hide a capability at one level.
    pub async fn upsert_capability(
        &self,
        ctx: &SecurityContext,
        owner: Owner,
        mut cap: Capability,
    ) -> Result<Capability> {
        let owner_tenant_id = owner_tenant(owner.clone())?;
        cap.key = normalize_key(&cap.key)?;
        cap.owner = owner;
        let now = OffsetDateTime::now_utc();
        let model = capability::Model {
            id: capability_row_id(owner_tenant_id, &cap.key),
            tenant_id: owner_tenant_id,
            key: cap.key.clone(),
            label: cap.label.clone(),
            terms: serde_json::to_string(&cap.terms)?,
            contracts: serde_json::to_string(&cap.contracts)?,
            nonfunctional: cap.nonfunctional,
            hidden: cap.hidden,
            created_at: now,
            updated_at: now,
        };
        self.process.upsert_capability(ctx, model).await?;
        Ok(cap)
    }

    /// Drop this level's own capability entry for `key`.
    pub async fn delete_capability(
        &self,
        ctx: &SecurityContext,
        owner: Owner,
        key: &str,
    ) -> Result<bool> {
        self.process
            .delete_capability(ctx, owner_tenant(owner)?, key)
            .await
    }

    // -- analyses and the stage gate ------------------------------------------

    /// Record one detector's verdict on a document.
    ///
    /// The gear does not run the analysis. `studio-spec-quality` is a
    /// passthrough whose task lifecycle the caller drives; this is where the
    /// answer lands afterwards, so that a stage can depend on it.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_analysis(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        document_id: Uuid,
        detector: &str,
        state: AnalysisState,
        task_id: Option<String>,
        summary: String,
    ) -> Result<Analysis> {
        let detector = normalize_key(detector)?;
        // Refuse a verdict about a document this workspace does not have: the
        // row would be unreachable through every read path and would still
        // count against a stage gate.
        self.data
            .get_doc(ctx, workspace_id, document_id)
            .await?
            .context("no such document")?;

        let now = OffsetDateTime::now_utc();
        let model = analysis::Model {
            id: analysis_row_id(document_id, &detector),
            tenant_id: workspace_id,
            document_id: Some(document_id),
            binding_id: None,
            detector: detector.clone(),
            state: state.as_str().to_string(),
            task_id: task_id.clone(),
            summary: summary.clone(),
            created_at: now,
            updated_at: now,
        };
        self.data.upsert_analysis(ctx, model).await?;
        Ok(Analysis {
            document_id: Some(document_id),
            binding_id: None,
            detector,
            state,
            task_id,
            summary,
            updated_at: now.format(&Rfc3339)?,
        })
    }

    /// Every verdict recorded for a project's effective documents.
    pub async fn list_analyses(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<Vec<Analysis>> {
        // A project's effective documents are both kinds now, so a listing that
        // read only one of them would answer half the question it is asked.
        let docs = self.all_documents(ctx, workspace_id, project_id).await?;
        let doc_ids: Vec<Uuid> = docs.iter().map(|d| d.id).collect();
        let (binding_rows, _) = self
            .data
            .list_bindings(ctx, workspace_id, binding_scope(project_id), 0, None)
            .await?;
        let binding_ids: Vec<Uuid> = binding_rows.iter().map(|b| b.id).collect();

        let mut rows = self.data.list_analyses(ctx, workspace_id, &doc_ids).await?;
        rows.extend(
            self.data
                .list_binding_analyses(ctx, workspace_id, &binding_ids)
                .await?,
        );
        rows.into_iter().map(analysis_from_row).collect()
    }

    /// Record a detector's verdict about a bound repository file.
    ///
    /// The full finding lives in the artifact graph, joined to the file node;
    /// this row is the INDEX a stage gate reads, the same way a document's
    /// `capabilities` column indexes its own front matter. The gate needs one
    /// question answered cheaply — did this detector pass for this document —
    /// and walking the graph to answer it, per stage, per requirement, is not
    /// the shape of that question.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_binding_analysis(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        binding_id: Uuid,
        detector: &str,
        state: AnalysisState,
        task_id: Option<String>,
        summary: String,
    ) -> Result<Analysis> {
        let detector = normalize_key(detector)?;
        // Refuse a verdict about a binding this workspace does not have, for
        // the same reason the document path does: the row would be unreachable
        // through every read and would still count against a stage gate.
        self.data
            .get_binding(ctx, workspace_id, binding_id)
            .await?
            .context("no such document binding")?;

        let now = OffsetDateTime::now_utc();
        let model = analysis::Model {
            id: analysis_row_id(binding_id, &detector),
            tenant_id: workspace_id,
            document_id: None,
            binding_id: Some(binding_id),
            detector: detector.clone(),
            state: state.as_str().to_string(),
            task_id: task_id.clone(),
            summary: summary.clone(),
            created_at: now,
            updated_at: now,
        };
        self.data.upsert_analysis(ctx, model).await?;
        Ok(Analysis {
            document_id: None,
            binding_id: Some(binding_id),
            detector,
            state,
            task_id,
            summary,
            updated_at: now.format(&Rfc3339)?,
        })
    }

    /// Where a project stands against the stages of its workspace.
    ///
    /// This is the gate the catalogue was for: a stage names the document types
    /// it cannot do without and the detectors those documents must pass, and
    /// this answers whether they do. It computes rather than stores -- a stored
    /// "complete" flag goes stale the moment a document is edited.
    pub async fn stage_status(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        evidence: &super::model::StageEvidence,
    ) -> Result<Vec<StageStatus>> {
        let stages = self.list_stages(ctx, workspace_id).await?;
        let docs = self
            .all_documents(ctx, workspace_id, Some(project_id))
            .await?;
        let ids: Vec<Uuid> = docs.iter().map(|d| d.id).collect();
        let analyses = self.data.list_analyses(ctx, workspace_id, &ids).await?;
        // Every binding in scope, not a page: a stage asks whether the project
        // has a document of some type at all, and a page would answer about
        // whichever ones happened to sort first.
        let (binding_rows, _) = self
            .data
            .list_bindings(ctx, workspace_id, binding_scope(Some(project_id)), 0, None)
            .await?;
        let binding_ids: Vec<Uuid> = binding_rows.iter().map(|b| b.id).collect();
        let bindings = binding_rows
            .into_iter()
            .map(binding_from_row)
            .collect::<Result<Vec<_>>>()?;
        let binding_analyses = self
            .data
            .list_binding_analyses(ctx, workspace_id, &binding_ids)
            .await?;

        let reviews = self
            .reviews_with_verdicts(ctx, workspace_id, project_id, None)
            .await?;

        Ok(stages
            .into_iter()
            .map(|stage| {
                let checks = stage.checks.clone();
                let status = evaluate_stage(stage, &docs, &bindings, &analyses, &binding_analyses);
                let status = gate_on_approvals(status, &docs, &bindings, &reviews);
                gate_on_checks(status, &checks, evidence)
            })
            .collect())
    }

    // ── review requests and approvals ─────────────────────────────────────────

    /// A project's review requests with the verdicts given on each, newest
    /// request first; one document's when `subject_id` is given.
    pub async fn reviews_with_verdicts(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        subject_id: Option<Uuid>,
    ) -> Result<Vec<Review>> {
        let requests = self
            .reviews
            .list_review_requests(ctx, workspace_id, Some(project_id), subject_id)
            .await?;
        self.attach_verdicts(ctx, workspace_id, requests).await
    }

    /// Every review request of a workspace, any project, with its verdicts.
    pub async fn workspace_reviews(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Result<Vec<Review>> {
        let requests = self
            .reviews
            .list_review_requests(ctx, workspace_id, None, None)
            .await?;
        self.attach_verdicts(ctx, workspace_id, requests).await
    }

    async fn attach_verdicts(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        requests: Vec<super::entity::review_request::Model>,
    ) -> Result<Vec<Review>> {
        let ids: Vec<Uuid> = requests.iter().map(|r| r.id).collect();
        let approvals = self.reviews.list_approvals(ctx, workspace_id, &ids).await?;
        Ok(requests
            .into_iter()
            .map(|request| {
                let verdicts = approvals
                    .iter()
                    .filter(|a| a.request_id == request.id)
                    .cloned()
                    .collect();
                Review { request, verdicts }
            })
            .collect())
    }

    /// Ask for a review of one version of a document. An earlier open request
    /// on the same document is superseded. `types` are the types as the
    /// workspace sees them now: the review keeps its type's rules from them.
    #[allow(clippy::too_many_arguments)]
    pub async fn request_review(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        ask: ReviewAsk,
        requester: (String, Option<String>),
        reviewed_text: Option<String>,
        types: &[DocumentType],
    ) -> Result<Review> {
        if !matches!(ask.subject_kind.as_str(), "document" | "binding") {
            bail!("subject_kind must be `document` or `binding`");
        }
        if ask.reviewers.is_empty() {
            bail!("name at least one reviewer");
        }
        if ask.version.trim().is_empty() {
            bail!("name the version being reviewed");
        }
        // The subject is read, not taken on the caller's word: it must be this
        // project's (or the workspace's, which every project inherits), and
        // its type is the one stored. Otherwise a request could name another
        // project's document and supersede that project's current request.
        let (subject_project, type_key) = match ask.subject_kind.as_str() {
            "document" => {
                let doc = self
                    .data
                    .get_doc(ctx, workspace_id, ask.subject_id)
                    .await?
                    .context("no such document in this workspace")?;
                (doc.project_id, Some(doc.type_key))
            }
            _ => {
                let binding = self
                    .data
                    .get_binding(ctx, workspace_id, ask.subject_id)
                    .await?
                    .context("no such document in this workspace")?;
                (binding.project_id, binding.type_key)
            }
        };
        if !subject_in_project(subject_project, project_id) {
            bail!("the document is not this project's");
        }
        let mut seen = std::collections::BTreeSet::new();
        let reviewers: Vec<super::approvals::Reviewer> = ask
            .reviewers
            .into_iter()
            .filter(|r| !r.person.trim().is_empty() && seen.insert(r.person.clone()))
            .map(|mut r| {
                r.stakeholder = r
                    .stakeholder
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                r
            })
            .collect();
        let mut named = std::collections::BTreeSet::new();
        let stakeholders: Vec<String> = ask
            .stakeholders
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && named.insert(s.to_lowercase()))
            .collect();
        let rules = type_key
            .as_deref()
            .and_then(|k| types.iter().find(|t| t.key == k))
            .map(super::review_guide::rules_snapshot);
        let model = super::entity::review_request::Model {
            id: Uuid::new_v4(),
            tenant_id: workspace_id,
            project_id,
            subject_kind: ask.subject_kind,
            subject_id: ask.subject_id,
            type_key,
            title: ask.title,
            version: ask.version.trim().to_string(),
            requested_by: requester.0,
            requested_by_name: requester.1,
            reviewers: serde_json::to_value(&reviewers)?,
            due_at: ask.due_at,
            state: "open".to_string(),
            created_at: OffsetDateTime::now_utc(),
            reviewed_text: reviewed_text.map(|t| clip_text(&t, REVIEWED_TEXT_MAX)),
            stakeholders: serde_json::to_value(&stakeholders)?,
            rules_snapshot: rules.map(serde_json::to_value).transpose()?,
        };
        self.reviews.put_review_request(ctx, model.clone()).await?;
        Ok(Review {
            request: model,
            verdicts: Vec::new(),
        })
    }

    /// Record one reviewer's verdict. The caller must be one of the request's
    /// reviewers, and the request still open. Every required approval in
    /// closes the request as `approved`, unless somebody's latest verdict is a
    /// security concern. `security` marks the changes asked for as one; an
    /// approval is never one. `None` when the request is not `project_id`'s: a
    /// project's caller never decides another's.
    #[allow(clippy::too_many_arguments)]
    pub async fn give_verdict(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        request_id: Uuid,
        approver: (String, Option<String>),
        verdict: &str,
        security: bool,
        note: Option<String>,
    ) -> Result<Option<(Review, super::entity::approval::Model)>> {
        let Some(request) = self
            .reviews
            .get_review_request(ctx, workspace_id, request_id)
            .await?
            .filter(|r| r.project_id == project_id)
        else {
            return Ok(None);
        };
        if !super::approvals::VERDICTS.contains(&verdict) {
            bail!("verdict must be `approved` or `changes_requested`");
        }
        if request.state != "open" {
            bail!(
                "this review request is {}: ask for a new one",
                request.state
            );
        }
        let reviewers = reviewers_of(&request);
        if !reviewers.iter().any(|r| r.person == approver.0) {
            bail!("only a reviewer named on the request can give a verdict");
        }
        let checks = self.passed_checks(ctx, workspace_id, &request).await?;
        let model = super::entity::approval::Model {
            id: Uuid::new_v4(),
            tenant_id: workspace_id,
            project_id: request.project_id,
            request_id,
            subject_id: request.subject_id,
            version: request.version.clone(),
            approver: approver.0,
            approver_name: approver.1,
            verdict: verdict.to_string(),
            security: security && verdict == "changes_requested",
            note: note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
            checks: serde_json::to_value(&checks)?,
            decided_at: OffsetDateTime::now_utc(),
        };
        self.reviews.insert_approval(ctx, model.clone()).await?;
        let mut review = self
            .attach_verdicts(ctx, workspace_id, vec![request])
            .await?
            .pop()
            .context("the request was just read")?;
        if super::approvals::approved(&reviewers, &review.verdict_facts(), &review.stakeholders()) {
            self.reviews
                .set_review_request_state(ctx, workspace_id, request_id, "approved")
                .await?;
            review.request.state = "approved".to_string();
        }
        Ok(Some((review, model)))
    }

    /// The version a document is at now and its text: a binding's content
    /// digest and its file from the checkout, or a Studio document's content
    /// and the digest of it. `(None, None)` for a subject not found.
    pub async fn subject_state(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        subject_kind: &str,
        subject_id: Uuid,
        reader: Option<&dyn studio_kit_ports::artifacts::RepoFileReader>,
    ) -> Result<(Option<String>, Option<String>)> {
        if subject_kind == "document" {
            return Ok(
                match self.data.get_doc(ctx, workspace_id, subject_id).await? {
                    Some(doc) => (Some(content_digest(&doc.content)), Some(doc.content)),
                    None => (None, None),
                },
            );
        }
        let Some(row) = self.data.get_binding(ctx, workspace_id, subject_id).await? else {
            return Ok((None, None));
        };
        let text = match reader {
            Some(r) => self
                .project_binding_text(ctx, workspace_id, project_id, subject_id, r)
                .await
                .unwrap_or(None),
            None => None,
        };
        Ok((Some(row.content_sha), text))
    }

    /// The current version of each of `subjects` (documents and bindings in
    /// the project's scope) and the detectors that pass on it, by subject
    /// id: what a review list compares its requests against. Only those
    /// subjects are read: the list used to read every document, binding and
    /// analysis of each project to answer for the few it shows
    /// (studio-web#1077).
    pub async fn subject_versions(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        subjects: &[Uuid],
    ) -> Result<std::collections::HashMap<Uuid, (String, Vec<String>)>> {
        let mut out = std::collections::HashMap::new();
        let docs = self
            .data
            .list_docs_with_ids(ctx, workspace_id, DocScope::Effective(project_id), subjects)
            .await?
            .into_iter()
            .map(doc_from_row)
            .collect::<Result<Vec<Document>>>()?;
        let doc_ids: Vec<Uuid> = docs.iter().map(|d| d.id).collect();
        let analyses = self.data.list_analyses(ctx, workspace_id, &doc_ids).await?;
        for d in &docs {
            let passed = analyses
                .iter()
                .filter(|a| {
                    a.document_id == Some(d.id) && a.state == AnalysisState::Passed.as_str()
                })
                .map(|a| a.detector.clone())
                .collect();
            out.insert(d.id, (content_digest(&d.content), passed));
        }
        let rows = self
            .data
            .list_bindings_with_ids(ctx, workspace_id, binding_scope(Some(project_id)), subjects)
            .await?
            .into_iter()
            .map(binding_from_row)
            .collect::<Result<Vec<DocumentBinding>>>()?;
        let ids: Vec<Uuid> = rows.iter().map(|b| b.id).collect();
        let banalyses = self
            .data
            .list_binding_analyses(ctx, workspace_id, &ids)
            .await?;
        for b in rows {
            let passed = banalyses
                .iter()
                .filter(|a| a.binding_id == Some(b.id) && a.state == AnalysisState::Passed.as_str())
                .map(|a| a.detector.clone())
                .collect();
            out.insert(b.id, (b.content_sha, passed));
        }
        Ok(out)
    }

    /// Withdraw an open request. Only the person who asked for it can.
    /// `None` when the request is not `project_id`'s.
    pub async fn withdraw_review(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        request_id: Uuid,
        caller: &str,
    ) -> Result<Option<Review>> {
        let Some(mut request) = self
            .reviews
            .get_review_request(ctx, workspace_id, request_id)
            .await?
            .filter(|r| r.project_id == project_id)
        else {
            return Ok(None);
        };
        if request.requested_by != caller {
            bail!("only the person who asked for the review can withdraw it");
        }
        if request.state == "open" {
            self.reviews
                .set_review_request_state(ctx, workspace_id, request_id, "withdrawn")
                .await?;
            request.state = "withdrawn".to_string();
        }
        Ok(self
            .attach_verdicts(ctx, workspace_id, vec![request])
            .await?
            .pop())
    }

    /// Whom to ask about a document: who was asked about it, and about
    /// documents of its type, in this project before.
    pub async fn suggest_reviewers(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        subject_id: Uuid,
        type_key: Option<&str>,
        caller: &str,
    ) -> Result<Vec<super::approvals::Reviewer>> {
        let requests = self
            .reviews
            .list_review_requests(ctx, workspace_id, Some(project_id), None)
            .await?;
        let reviewers: Vec<(String, Option<String>, Vec<super::approvals::Reviewer>)> = requests
            .iter()
            .map(|r| {
                (
                    r.subject_id.to_string(),
                    r.type_key.clone(),
                    reviewers_of(r),
                )
            })
            .collect();
        let earlier: Vec<super::approvals::Earlier<'_>> = reviewers
            .iter()
            .map(|(subject, ty, rs)| super::approvals::Earlier {
                subject_id: subject,
                type_key: ty.as_deref(),
                reviewers: rs,
            })
            .collect();
        Ok(super::approvals::suggest(
            &earlier,
            &subject_id.to_string(),
            type_key,
            caller,
            SUGGESTED_REVIEWERS,
        ))
    }

    /// The detectors that had passed on the request's document: what a
    /// verdict records it was given against.
    async fn passed_checks(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        request: &super::entity::review_request::Model,
    ) -> Result<Vec<String>> {
        let analyses = if request.subject_kind == "document" {
            self.data
                .list_analyses(ctx, workspace_id, &[request.subject_id])
                .await?
        } else {
            self.data
                .list_binding_analyses(ctx, workspace_id, &[request.subject_id])
                .await?
        };
        let mut passed: Vec<String> = analyses
            .into_iter()
            .filter(|a| a.state == AnalysisState::Passed.as_str())
            .map(|a| a.detector)
            .collect();
        passed.sort();
        passed.dedup();
        Ok(passed)
    }

    // ── documents ─────────────────────────────────────────────────────────────

    /// Create a document from a type. `project_id = None` makes it a
    /// workspace-level document inherited by every project.
    // Eight arguments, one over the lint: the security context joined the list
    // when the type catalogue became tenant-resolved, and the other seven are
    // the document's own fields. Bundling them into a struct would move the
    // same list one indirection away without making a call site clearer.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_document(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        type_key: &str,
        title: &str,
        content: Option<String>,
        answers: Option<Vec<Answer>>,
        created_by: String,
    ) -> Result<Document> {
        let ty = self
            .get_type(ctx, workspace_id, type_key)
            .await?
            .context("unknown document type")?;
        // Three ways to get a body, in the order they take precedence:
        // answers (composed here), explicit content, or the bare template.
        // Sending both answers and content is a caller confusion, not a
        // precedence question -- one of them would be silently discarded.
        if answers.is_some() && content.is_some() {
            bail!("send either `answers` or `content`, not both");
        }
        if let Some(answers) = answers.as_ref() {
            if ty.template.questionnaire.is_empty() {
                bail!("document type `{}` has no questionnaire to answer", ty.key);
            }
            let unknown: Vec<&str> = answers
                .iter()
                .map(|a| a.question_id.as_str())
                .filter(|id| !ty.template.questionnaire.iter().any(|q| q.id == *id))
                .collect();
            if !unknown.is_empty() {
                bail!("no such question in `{}`: {}", ty.key, unknown.join(", "));
            }
        }
        let body = match answers {
            Some(answers) => intake::generate(&ty, title, &answers),
            None => content.unwrap_or_else(|| ty.template.body.clone()),
        };
        let report = validate(&body, &ty.template);
        let capabilities = serde_json::to_string(&intake::declared_capabilities(&body))?;
        let requirements = serde_json::to_string(&reading::declared_requirements(&body))?;
        let vocabulary = self.list_capabilities(ctx, workspace_id).await?;
        let inferred_capabilities = serde_json::to_string(&inferred_for(&body, &vocabulary))?;
        let now = OffsetDateTime::now_utc();
        let model = document::Model {
            id: Uuid::new_v4(),
            tenant_id: workspace_id,
            project_id,
            type_key: ty.key.clone(),
            title: title.trim().to_string(),
            content: body,
            status: DocStatus::Draft.rank() as i16,
            conforms: report.conforms,
            validation: serde_json::to_string(&report)?,
            capabilities: capabilities.clone(),
            requirements,
            inferred_capabilities,
            created_by,
            created_at: now,
            updated_at: now,
        };
        self.data.upsert_doc(ctx, model.clone()).await?;
        self.sources_changed(workspace_id);
        doc_from_row(model)
    }

    /// One page of the effective documents, plus how many the scope holds.
    ///
    /// Effective documents: for a project, its own plus the workspace-level
    /// ones it inherits; for a workspace (`project_id = None`), the
    /// workspace-level ones only.
    pub async fn list_documents(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        page: PageQuery,
    ) -> Result<(Vec<Document>, u32)> {
        let (documents, total) = self
            .read_documents(
                ctx,
                workspace_id,
                project_id,
                page.offset() as u64,
                Some(page.limit() as u64),
            )
            .await?;
        Ok((documents, u32::try_from(total).unwrap_or(u32::MAX)))
    }

    /// Every capability the project's documents need, with what says so.
    ///
    /// The documents are read as they are written; nothing has to be added to
    /// them. Two kinds of document speak here: the ones Studio holds, and the
    /// repository files bound to a type. A capability comes from a document's
    /// front matter when it declares one (`capabilities:`), and otherwise from
    /// what its functional requirements imply ([`reading::inferred_capabilities`]),
    /// which the source marks `inferred` with the requirements behind it.
    ///
    /// A repository file the classifier proposed and nobody has confirmed yet
    /// speaks too, marked `confirmed: false`: on a real repository nobody has
    /// confirmed anything yet, and a project whose specs are all proposals
    /// would otherwise need nothing (constructorfabric/insight on Dev,
    /// 2026-10-07). A file ruled not a document, or of no known type, does not.
    /// In the order first met, Studio's documents before the repository's.
    ///
    /// The same documents' non-functional statements come back beside them,
    /// each with the document that makes it: what the composer reads for the
    /// deployment profile (`cpt-studio-fr-nfr-to-profile`).
    pub async fn declared_capabilities(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<(Vec<DeclaredCapability>, Vec<DeclaredRequirement>)> {
        let mut out: Vec<DeclaredCapability> = Vec::new();
        let mut requirements: Vec<DeclaredRequirement> = Vec::new();
        let mut add =
            |key: &str, source: CapabilitySource| match out.iter_mut().find(|c| c.key == key) {
                Some(c) => c.sources.push(source),
                None => out.push(DeclaredCapability {
                    key: key.to_string(),
                    sources: vec![source],
                }),
            };
        let mut add_all = |source: &CapabilitySource,
                           declared: &[String],
                           inferred: &[reading::InferredCapability]| {
            for key in declared {
                add(key, source.clone());
            }
            for i in inferred {
                add(
                    &i.key,
                    CapabilitySource {
                        inferred: true,
                        because: i.because.clone(),
                        terms: i.terms.clone(),
                        requirements: i.count,
                        ..source.clone()
                    },
                );
            }
        };
        for doc in self
            .all_documents(ctx, workspace_id, Some(project_id))
            .await?
        {
            let source = CapabilitySource {
                kind: "document".to_string(),
                id: doc.id,
                label: doc.title.clone(),
                revision: doc.updated_at.clone(),
                node_id: None,
                inferred: false,
                because: Vec::new(),
                terms: Vec::new(),
                requirements: 0,
                confirmed: true,
            };
            add_all(&source, &doc.capabilities, &doc.inferred_capabilities);
            requirements.extend(doc.requirements.iter().map(|text| DeclaredRequirement {
                text: text.clone(),
                source: source.clone(),
            }));
        }
        let (rows, _) = self
            .data
            .list_bindings(ctx, workspace_id, binding_scope(Some(project_id)), 0, None)
            .await?;
        for binding in rows.into_iter().map(binding_from_row) {
            let binding = binding?;
            // A template or an example declares what a filled-in document
            // would need, not what this product needs: a kit's example PRD
            // asked for `storage` and `connectors` on every project that
            // vendors the kit.
            if super::spec_model::is_template_path(&binding.path) {
                continue;
            }
            // History declares what a change asked for then, not what the
            // product needs now.
            if binding.history {
                continue;
            }
            let confirmed = match binding.state {
                BindingState::Confirmed | BindingState::Manual => true,
                BindingState::Detected if binding.type_key.is_some() => false,
                _ => continue,
            };
            let source = CapabilitySource {
                kind: "file".to_string(),
                id: binding.id,
                label: binding.path.clone(),
                revision: binding.content_sha.clone(),
                node_id: Some(binding.node_id.clone()),
                inferred: false,
                because: Vec::new(),
                terms: Vec::new(),
                requirements: 0,
                confirmed,
            };
            add_all(
                &source,
                &binding.capabilities,
                &binding.inferred_capabilities,
            );
            requirements.extend(binding.requirements.iter().map(|text| DeclaredRequirement {
                text: text.clone(),
                source: source.clone(),
            }));
        }
        Ok((out, requirements))
    }

    /// Every effective document in scope.
    ///
    /// For the readiness computations that judge the set as a whole — a page
    /// of it would silently answer a different question. Nothing here reaches
    /// a response body, so the bound is the workspace rather than a page.
    /// Every effective binding in scope, unpaged.
    ///
    /// For the reads that judge the whole set -- the Specs rows, the specs per
    /// repository. A `PageQuery` cannot stand in for this: its `limit()` clamps
    /// any ask to `MAX_LIMIT` (200), so a project with more files than that saw
    /// the first 200 bindings and called every other file "not scanned".
    pub async fn all_bindings(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<Vec<DocumentBinding>> {
        let (rows, _) = self
            .data
            .list_bindings(ctx, workspace_id, binding_scope(project_id), 0, None)
            .await?;
        rows.into_iter().map(binding_from_row).collect()
    }

    /// The project's spec pipeline settings (`project.config`
    /// `spec_pipeline`), read as `ctx`. The defaults when the project has no
    /// config, or it cannot be read: a pipeline that cannot read its switch
    /// must not stop the sync that asked.
    pub async fn pipeline_settings(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> super::pipeline::PipelineSettings {
        match studio_kit_ports::sources::read_config(
            self.account_management.as_ref(),
            ctx,
            project_id,
        )
        .await
        {
            Some(config) => super::pipeline::PipelineSettings::from_config(&config),
            None => super::pipeline::PipelineSettings::default(),
        }
    }

    /// Change the project's spec pipeline settings, as `ctx` (who must be
    /// allowed to write the project's config), and answer them as they now are.
    pub async fn put_pipeline_settings(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
        enabled: Option<bool>,
        threshold: Option<f32>,
    ) -> Result<super::pipeline::PipelineSettings> {
        studio_kit_ports::sources::update_config(
            self.account_management.as_ref(),
            ctx,
            project_id,
            |config| super::pipeline::PipelineSettings::write(config, enabled, threshold),
        )
        .await?;
        Ok(self.pipeline_settings(ctx, project_id).await)
    }

    /// Confirm every proposal of the project's own bindings that scores at or
    /// over the threshold of `settings`, marking each as the pipeline's. For
    /// the proposals a sync made before the setting was on, or before the
    /// threshold was lowered; a sync confirms its own as it classifies.
    /// Answers how many it confirmed outside history: an OpenSpec archive
    /// file is confirmed the same way, but it is no spec, so the Specs step
    /// (`SpecCounts`) never counts it among the confirmed.
    pub async fn auto_confirm_proposals(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        settings: &super::pipeline::PipelineSettings,
    ) -> Result<usize> {
        let (rows, _) = self
            .data
            .list_bindings(ctx, workspace_id, binding_scope(project_id), 0, None)
            .await?;
        let now = OffsetDateTime::now_utc();
        let confirmed: Vec<document_binding::Model> = rows
            .into_iter()
            // Its own rows only: a workspace binding a project inherits is
            // not the project's to confirm.
            .filter(|row| row.project_id == project_id && row.type_key.is_some())
            .filter_map(|mut row| {
                let state = BindingState::parse(&row.state)?;
                let (state, by) =
                    super::pipeline::auto_settle(state, row.confidence, Some(settings));
                if state != BindingState::Confirmed || by.is_none() {
                    return None;
                }
                row.state = state.as_str().to_string();
                row.confirmed_by = by;
                row.updated_at = now;
                Some(row)
            })
            .collect();
        if confirmed.is_empty() {
            return Ok(0);
        }
        self.data.upsert_bindings(ctx, &confirmed).await?;
        self.sources_changed(workspace_id);
        Ok(confirmed
            .iter()
            .filter(|row| !is_history_path(&row.path))
            .count())
    }

    /// `(node_id, path, state)` of the bindings a scope counts, with how many
    /// carry each: a project's own and what it inherits from `workspace_id`
    /// ([`Self::all_bindings`]'s set), or with no project everything under
    /// the workspace, its own and all of its projects'. For a count, which
    /// needs no row whole.
    pub async fn binding_keys(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<Vec<super::data::BindingKey>> {
        let scope = match project_id {
            Some(pid) => DocScope::Effective(pid),
            None => DocScope::Everything,
        };
        self.data.binding_keys(ctx, workspace_id, scope).await
    }

    pub async fn all_documents(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<Vec<Document>> {
        Ok(self
            .read_documents(ctx, workspace_id, project_id, 0, None)
            .await?
            .0)
    }

    async fn read_documents(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        offset: u64,
        limit: Option<u64>,
    ) -> Result<(Vec<Document>, u64)> {
        let scope = match project_id {
            Some(pid) => DocScope::Effective(pid),
            None => DocScope::WorkspaceLevel,
        };
        let (rows, total) = self
            .data
            .list_docs(ctx, workspace_id, scope, offset, limit)
            .await?;
        let documents = rows
            .into_iter()
            .map(doc_from_row)
            .collect::<Result<Vec<Document>>>()?;
        Ok((documents, total))
    }

    pub async fn get_document(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        id: Uuid,
    ) -> Result<Option<Document>> {
        match self.data.get_doc(ctx, workspace_id, id).await? {
            Some(row) => Ok(Some(doc_from_row(row)?)),
            None => Ok(None),
        }
    }

    pub async fn update_document(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        id: Uuid,
        title: Option<String>,
        content: Option<String>,
        status: Option<DocStatus>,
    ) -> Result<Document> {
        let mut row = self
            .data
            .get_doc(ctx, workspace_id, id)
            .await?
            .context("no such document")?;
        if let Some(t) = title {
            row.title = t.trim().to_string();
        }
        if let Some(c) = content {
            row.content = c;
        }
        if let Some(next) = status {
            let current = status_from_i16(row.status);
            if !current.can_move_to(next) {
                bail!("status can only move forward");
            }
            row.status = next.rank() as i16;
        }
        // Re-validate against the (possibly workspace-overridden) type.
        let report = match self.get_type(ctx, workspace_id, &row.type_key).await? {
            Some(ty) => validate(&row.content, &ty.template),
            None => ValidationReport {
                conforms: false,
                sections: Vec::new(),
                issues: vec!["unknown document type".to_string()],
                maturity: None,
                open: Vec::new(),
            },
        };
        row.conforms = report.conforms;
        row.validation = serde_json::to_string(&report)?;
        // Re-index rather than preserve: the front matter is the document's own
        // statement of what it declares, and an edit is allowed to change it.
        row.capabilities = serde_json::to_string(&intake::declared_capabilities(&row.content))?;
        row.requirements = serde_json::to_string(&reading::declared_requirements(&row.content))?;
        let vocabulary = self.list_capabilities(ctx, workspace_id).await?;
        row.inferred_capabilities =
            serde_json::to_string(&inferred_for(&row.content, &vocabulary))?;
        row.updated_at = OffsetDateTime::now_utc();
        self.data.upsert_doc(ctx, row.clone()).await?;
        self.sources_changed(workspace_id);
        doc_from_row(row)
    }

    pub async fn validate_document(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        id: Uuid,
    ) -> Result<ValidationReport> {
        let row = self
            .data
            .get_doc(ctx, workspace_id, id)
            .await?
            .context("no such document")?;
        let ty = self
            .get_type(ctx, workspace_id, &row.type_key)
            .await?
            .context("unknown document type")?;
        Ok(validate(&row.content, &ty.template))
    }

    pub async fn delete_document(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        id: Uuid,
    ) -> Result<bool> {
        let deleted = self.data.delete_doc(ctx, workspace_id, id).await;
        self.sources_changed(workspace_id);
        deleted
    }
}

// ── domain ↔ row mapping ────────────────────────────────────────────────────

/// Overlay tenant entries onto the platform catalogue, level by level.
///
/// This is the whole of ADR-0014 section 4, and none of it needs a database or
/// an account-management round trip: given the chain and the rows, the
/// effective catalogue is a pure function. It is generic because document types
/// and stages resolve by identical rules -- one resolver, several catalogues --
/// and a second copy of this would be a second place for the ordering rule to
/// drift.
///
/// `rows` is `(owning tenant, entry)`; the caller has already turned storage
/// rows into entries, which is the only part that differs per catalogue.
///
/// Two details carry weight:
///
/// * levels are applied in CHAIN order, not row order. One `IN` query returns
///   every level at once and says nothing about which is which, so sorting here
///   is what makes "the lower level wins" true rather than incidental.
/// * tombstones are dropped at the END, not skipped while overlaying: a hidden
///   entry still has to overwrite the one it hides, or the level below would
///   survive it.
fn overlay<T: CatalogEntry>(builtins: Vec<T>, chain: &[Uuid], rows: Vec<(Uuid, T)>) -> Vec<T> {
    let mut by_key: BTreeMap<String, T> = builtins
        .into_iter()
        .map(|t| (t.key().to_string(), t))
        .collect();
    for owner in chain {
        for (_, entry) in rows.iter().filter(|(tenant, _)| tenant == owner) {
            by_key.insert(entry.key().to_string(), entry.clone());
        }
    }
    by_key.into_values().filter(|t| !t.is_hidden()).collect()
}

fn stage_from_row(row: stage::Model, workspace_id: Option<Uuid>) -> Result<Stage> {
    let requires: Vec<String> =
        serde_json::from_str(&row.requires).context("stage `requires` is malformed")?;
    Ok(Stage {
        key: row.key,
        label: row.label,
        required: row.required,
        position: row.ordinal,
        requires,
        gates: serde_json::from_str(&row.gates).context("stage `gates` is malformed")?,
        // A row from before checks, or one written by hand, reads as none.
        checks: serde_json::from_str(&row.checks).unwrap_or_default(),
        owner: owner_of(row.tenant_id, workspace_id),
        hidden: row.hidden,
    })
}

/// Whether one stage's conditions are met, given a project's documents and the
/// verdicts recorded for them.
///
/// Pure, and split out for that reason: this is the rule the whole catalogue
/// exists to serve, and it should be statable as examples rather than reachable
/// only through a database and two tenants.
///
/// Two judgements are deliberate:
///
/// * A gate is read from whichever subject answers for the document: a
///   Studio document's own verdicts, or the ones recorded against the binding
///   of a repository file. Neither opens a gate the detector has not passed.
/// * A gate on a document that does NOT exist reports nothing outstanding.
///   `present: false` already says what is wrong, and repeating it as four
///   failing detectors would bury the one fact that matters.
/// * Only `passed` opens a gate. Missing, pending, failed and anything this
///   build does not recognise all keep it shut -- a gate that opens on a value
///   we cannot interpret is worse than one that stays closed.
/// * A requirement is met by a document created in Studio **or** by a
///   repository file someone bound to that type. A project whose PRD has always
///   lived in its repository has a PRD, and a journey that called it missing
///   was reporting on where the file is kept rather than on the project.
/// * Only a binding a PERSON settled counts. `detected` is the classifier's
///   opinion, and a stage is a claim about the project -- opening one on an
///   unreviewed guess would make the journey say what nobody agreed to.
fn evaluate_stage(
    stage: Stage,
    docs: &[Document],
    bindings: &[DocumentBinding],
    analyses: &[analysis::Model],
    binding_analyses: &[analysis::Model],
) -> StageStatus {
    let requirements: Vec<Requirement> = stage
        .requires
        .iter()
        .map(|type_key| {
            let doc = docs.iter().find(|d| &d.type_key == type_key);
            // History (an OpenSpec archive) is not the project's current
            // document of that type: an archived proposal is not its PRD.
            let bound = bindings.iter().find(|b| {
                b.type_key.as_deref() == Some(type_key.as_str())
                    && matches!(b.state, BindingState::Confirmed | BindingState::Manual)
                    && !b.history
            });
            let analyses_outstanding = match doc {
                Some(doc) => stage
                    .gates
                    .iter()
                    .filter(|detector| {
                        !analyses.iter().any(|a| {
                            a.document_id == Some(doc.id)
                                && &a.detector == *detector
                                && a.state == AnalysisState::Passed.as_str()
                        })
                    })
                    .cloned()
                    .collect(),
                // A repository file answers for itself the same way, through
                // the verdicts recorded against its binding. Its gates open on
                // evidence or stay shut without it -- what they never do is
                // open because nobody could produce any.
                None => match bound {
                    Some(b) => stage
                        .gates
                        .iter()
                        .filter(|detector| {
                            !binding_analyses.iter().any(|a| {
                                a.binding_id == Some(b.id)
                                    && &a.detector == *detector
                                    && a.state == AnalysisState::Passed.as_str()
                            })
                        })
                        .cloned()
                        .collect(),
                    None => Vec::new(),
                },
            };
            Requirement {
                type_key: type_key.clone(),
                present: doc.is_some() || bound.is_some(),
                conforms: doc.is_some_and(|d| d.conforms)
                    || bound.is_some_and(|b| b.conforms == Some(true)),
                analyses_outstanding,
                approvals_outstanding: Vec::new(),
            }
        })
        .collect();

    StageStatus {
        complete: requirements
            .iter()
            .all(|r| r.present && r.conforms && r.analyses_outstanding.is_empty()),
        key: stage.key,
        label: stage.label,
        required: stage.required,
        requirements,
        checks: Vec::new(),
    }
}

fn analysis_from_row(row: analysis::Model) -> Result<Analysis> {
    Ok(Analysis {
        document_id: row.document_id,
        binding_id: row.binding_id,
        detector: row.detector,
        // An unrecognised state means the row was written by something newer
        // than this build. Reading it as pending is the safe choice: a gate
        // stays shut rather than opening on a value we cannot interpret.
        state: AnalysisState::parse(&row.state).unwrap_or(AnalysisState::Pending),
        task_id: row.task_id,
        summary: row.summary,
        updated_at: row.updated_at.format(&Rfc3339)?,
    })
}

fn capability_from_row(row: capability::Model, workspace_id: Option<Uuid>) -> Result<Capability> {
    let terms: Vec<String> =
        serde_json::from_str(&row.terms).context("capability `terms` is malformed")?;
    let contracts: Vec<String> =
        serde_json::from_str(&row.contracts).context("capability `contracts` is malformed")?;
    Ok(Capability {
        key: row.key,
        label: row.label,
        terms,
        contracts,
        nonfunctional: row.nonfunctional,
        owner: owner_of(row.tenant_id, workspace_id),
        hidden: row.hidden,
    })
}

/// The tenant a write lands on. `Builtin` has no row to write, which is what
/// makes the platform catalogue read-only rather than merely conventional.
fn owner_tenant(owner: Owner) -> Result<Uuid> {
    match owner {
        Owner::Organization { tenant_id } | Owner::Workspace { tenant_id } => Ok(tenant_id),
        Owner::Builtin => bail!("the platform catalogue is not writable"),
    }
}

/// Which level a row belongs to. `workspace_id` is what tells the two apart:
/// the query that produced the row asked for the organization and the workspace
/// at once, and the row itself only carries which tenant owns it. `None` is the
/// organization's own editing view, where nothing is a workspace.
fn owner_of(tenant_id: Uuid, workspace_id: Option<Uuid>) -> Owner {
    if workspace_id == Some(tenant_id) {
        Owner::Workspace { tenant_id }
    } else {
        Owner::Organization { tenant_id }
    }
}

/// `workspace_id` is what tells the two levels apart: the query that produced
/// this row asked for the organization and the workspace at once, and the row
/// itself only carries which tenant owns it.
fn type_from_row(row: doc_type::Model, workspace_id: Option<Uuid>) -> Result<DocumentType> {
    let template: TemplateSpec =
        serde_json::from_str(&row.template).context("document type template is malformed")?;
    let owner = owner_of(row.tenant_id, workspace_id);
    Ok(DocumentType {
        key: row.key,
        name: row.name,
        description: row.description,
        hidden: row.hidden,
        // Not `row.gts_type_id`: rows written before ADR-0014 carry a per-key
        // id (`gts.cf.studio.doc.{key}.v1~`) that was never registered
        // anywhere. Normalising on read makes the effective catalogue uniform
        // without a data migration, and the column stays for forensics.
        gts_type_id: TYPE_GTS_ID.to_string(),
        owner,
        template,
    })
}

/// What a document's functional requirements imply, unless its front matter
/// already says what it needs: the author's statement stands, and the
/// inference is only for the documents that make none. The documents are
/// read as written; nothing has to be added to them for this.
fn inferred_for(content: &str, vocabulary: &[Capability]) -> Vec<reading::InferredCapability> {
    if intake::declared_capabilities(content).is_empty() {
        reading::inferred_capabilities(content, vocabulary)
    } else {
        Vec::new()
    }
}

fn doc_from_row(row: document::Model) -> Result<Document> {
    // A row written before m0005 carries the column default; parsing it as an
    // empty list is right, and the next write re-indexes it from the content.
    let capabilities: Vec<String> = serde_json::from_str(&row.capabilities).unwrap_or_default();
    Ok(Document {
        capabilities,
        requirements: serde_json::from_str(&row.requirements).unwrap_or_default(),
        inferred_capabilities: serde_json::from_str(&row.inferred_capabilities).unwrap_or_default(),
        id: row.id,
        tenant_id: row.tenant_id,
        project_id: row.project_id,
        type_key: row.type_key,
        title: row.title,
        content: row.content,
        status: status_from_i16(row.status),
        conforms: row.conforms,
        created_by: row.created_by,
        created_at: rfc3339(row.created_at),
        updated_at: rfc3339(row.updated_at),
    })
}

fn status_from_i16(value: i16) -> DocStatus {
    match value {
        1 => DocStatus::Review,
        2 => DocStatus::Approved,
        _ => DocStatus::Draft,
    }
}

// ── ingested documents ──────────────────────────────────────────────────────
// A document written in Studio knows its type — someone picked it. A document
// that was already in the repository does not, and its content stays where
// ingest put it: the artifact graph. A **binding** is the thin record that
// joins the two, so both kinds end up judged by the same templates.

/// UUIDv5 namespace for the content digest a binding records. A digest, not a
/// copy: it exists only to tell a current verdict from one computed against
/// content that has since been re-synced.
const CONTENT_NS: Uuid = Uuid::from_u128(0x9f38_71ea_4c02_4d6b_b5a1_0e77_cc92_38d5);

/// One file offered for classification: where it lives in the graph, what it is
/// called, and its current text. The text is read, never stored.
pub struct IngestedFile {
    pub node_id: String,
    pub path: String,
    pub content: String,
}

/// What a classification run did.
pub struct ClassifyOutcome {
    pub bindings: Vec<DocumentBinding>,
    /// Files recorded as not documents, by their path (source, images,
    /// lockfiles). They get a binding saying so: a file with none reads as
    /// "not scanned yet" on the Specs screen, which is a queue that then never
    /// empties.
    pub not_documents: usize,
    /// Files left exactly as they were, because a person had ruled on them or
    /// Spec Quality had paid for the answer.
    pub kept: usize,
    /// Typed documents whose text is new or different since the last sync.
    pub changed_documents: usize,
    /// Spec Quality runs queued for them (see [`SyncAnalysis`]).
    pub analyses_queued: usize,
}

/// How many binding names one feed will resolve. Far above any real
/// project, and present only so a runaway cannot pull an unbounded set.
const BINDING_NAME_CAP: usize = 20_000;

#[async_trait::async_trait]
impl crate::documents::port::BindingNames for DocumentsService {
    async fn names_for(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<std::collections::HashMap<String, String>> {
        // Bindings hang off the parent workspace and are scoped to the
        // project. Without the parent there is nothing to read, and reading
        // the wrong rows would be worse than reading none.
        let workspace_id = self
            .resolve_tenant(ctx, project_id)
            .await?
            .parent_id
            .map(|p| p.0)
            .ok_or_else(|| anyhow::anyhow!("project {project_id} has no parent workspace"))?;
        // Every binding, because the caller is naming a feed rather than
        // paging one: a name missing from the map costs a row its title, and
        // the map is one string per file.
        let (rows, _total) = self
            .list_bindings(
                ctx,
                workspace_id,
                Some(project_id),
                PageQuery {
                    offset: Some(0),
                    limit: Some(BINDING_NAME_CAP),
                },
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|b| {
                // The path's last segment — the same rule the Specs list uses,
                // so one file does not read as two different things on two
                // screens.
                let name = b
                    .path
                    .rsplit(['/', '\\'])
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&b.path)
                    .to_owned();
                (b.node_id, name)
            })
            .collect())
    }
}

#[async_trait::async_trait]
impl crate::documents::port::DocumentCounter for DocumentsService {
    async fn count_bindings(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> anyhow::Result<u32> {
        // One row asked for, the count taken from `total`. The page size is
        // not a guess at how many there are — the store reports that — and
        // fetching the rows to call `.len()` on them would read a project's
        // whole document set to render one cell.
        let (_rows, total) = self
            .list_bindings(
                ctx,
                workspace_id,
                Some(project_id),
                PageQuery {
                    offset: Some(0),
                    limit: Some(1),
                },
            )
            .await?;
        Ok(total)
    }

    async fn spec_summary(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> anyhow::Result<crate::documents::port::SpecSummary> {
        // The whole set, as the Specs rows read it: a page would summarise
        // the first 200 and call that the project.
        // Two independent reads, asked together.
        let (bindings, documents) = tokio::try_join!(
            self.all_bindings(ctx, workspace_id, Some(project_id)),
            self.all_documents(ctx, workspace_id, Some(project_id)),
        )?;
        Ok(super::spec_rows::summary(
            bindings.into_iter().map(|b| {
                (
                    super::spec_rows::BindingState::parse(b.state.as_str())
                        .unwrap_or(super::spec_rows::BindingState::Unknown),
                    b.conforms,
                    b.history,
                )
            }),
            documents.into_iter().map(|d| d.conforms),
        ))
    }

    async fn project_documents(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        projects: &[Uuid],
    ) -> std::collections::HashMap<Uuid, crate::documents::port::ProjectDocumentCounts> {
        use crate::documents::port::{DocumentCounter, ProjectDocumentCounts};
        match self.data.project_groups(ctx, workspace_id, projects).await {
            Ok(Some(groups)) => projects
                .iter()
                .map(|p| (*p, project_documents_of(&groups, *p)))
                .collect(),
            // The tables answer per project, as they always have.
            Ok(None) => {
                let mut out = std::collections::HashMap::new();
                for p in projects {
                    let (bindings, specs) = tokio::join!(
                        DocumentCounter::count_bindings(self, ctx, workspace_id, *p),
                        DocumentCounter::spec_summary(self, ctx, workspace_id, *p),
                    );
                    out.insert(
                        *p,
                        ProjectDocumentCounts {
                            bindings: bindings.ok(),
                            specs: specs.ok(),
                        },
                    );
                }
                out
            }
            Err(e) => {
                tracing::warn!(workspace = %workspace_id, error = %format!("{e:#}"), "studio-documents: the projects' documents could not be counted");
                projects
                    .iter()
                    .map(|p| (*p, ProjectDocumentCounts::default()))
                    .collect()
            }
        }
    }
}

/// One project's numbers out of the workspace's groups: the groups whose
/// project is this one or none (the workspace's own rows, which every
/// project sees), folded by the rules [`DocumentCounter::count_bindings`]
/// and [`DocumentCounter::spec_summary`] read the rows by.
///
/// [`DocumentCounter::count_bindings`]: crate::documents::port::DocumentCounter::count_bindings
/// [`DocumentCounter::spec_summary`]: crate::documents::port::DocumentCounter::spec_summary
pub(super) fn project_documents_of(
    groups: &super::data::ProjectGroups,
    project: Uuid,
) -> crate::documents::port::ProjectDocumentCounts {
    let project = project.to_string();
    let sees = |key: &[serde_json::Value]| match key.first() {
        Some(serde_json::Value::String(p)) => *p == project,
        Some(serde_json::Value::Null) | None => true,
        Some(_) => false,
    };
    let bindings: Vec<(&[serde_json::Value], u64)> = groups
        .bindings
        .iter()
        .filter(|(k, _)| sees(k.as_slice()))
        .map(|(k, n)| (k.as_slice(), *n))
        .collect();
    let count: u64 = bindings.iter().map(|(_, n)| *n).sum();
    let state_of = |k: &[serde_json::Value]| {
        k.get(1)
            .and_then(serde_json::Value::as_str)
            .and_then(super::spec_rows::BindingState::parse)
    };
    // A state nobody knows fails the whole read, as reading the rows does.
    let known = bindings.iter().all(|(k, _)| state_of(k).is_some());
    // The specs are read off the decided groups, keyed `[project_id,
    // conforms, path]`: the path tells history apart
    // (`classify::is_history_path`), and every row there is decided
    // (`confirmed` or `manual`, which count the same).
    type Decided = (super::spec_rows::BindingState, Option<bool>, bool, u64);
    let states: Option<Vec<Decided>> = known.then(|| {
        groups
            .decided
            .iter()
            .filter(|(k, _)| sees(k.as_slice()))
            .map(|(k, n)| {
                let history = k
                    .get(2)
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(is_history_path);
                (
                    super::spec_rows::BindingState::Confirmed,
                    k.get(1).and_then(serde_json::Value::as_bool),
                    history,
                    *n,
                )
            })
            .collect()
    });
    let authored = groups
        .documents
        .iter()
        .filter(|(k, _)| sees(k.as_slice()))
        .filter_map(|(k, n)| Some((k.get(1)?.as_bool()?, *n)));
    let repeat = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
    let specs = states.map(|states| {
        super::spec_rows::summary(
            states
                .into_iter()
                .flat_map(|(s, c, h, n)| std::iter::repeat_n((s, c, h), repeat(n))),
            authored.flat_map(|(c, n)| std::iter::repeat_n(c, repeat(n))),
        )
    });
    crate::documents::port::ProjectDocumentCounts {
        bindings: Some(u32::try_from(count).unwrap_or(u32::MAX)),
        specs,
    }
}

#[async_trait::async_trait]
impl DocumentClassifier for DocumentsService {
    async fn classify_ingested(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        files: Vec<IngestedDocument>,
    ) -> Result<ClassifiedCounts> {
        let outcome = DocumentsService::classify_ingested(
            self,
            ctx,
            workspace_id,
            project_id,
            files
                .into_iter()
                .map(|f| IngestedFile {
                    node_id: f.node_id,
                    path: f.path,
                    content: f.content,
                })
                .collect(),
        )
        .await?;
        Ok(ClassifiedCounts {
            // Every file now gets a binding, so "classified" is the ones that
            // came back as documents rather than the size of the whole pass.
            classified: outcome.bindings.len().saturating_sub(outcome.not_documents),
            not_documents: outcome.not_documents,
            kept: outcome.kept,
            changed_documents: outcome.changed_documents,
            analyses_queued: outcome.analyses_queued,
        })
    }

    async fn forget_ingested(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        node_ids: Vec<String>,
    ) -> Result<usize> {
        DocumentsService::forget_ingested(self, ctx, workspace_id, project_id, &node_ids).await
    }

    async fn adopt_ingested(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        alive: std::collections::HashSet<String>,
        by_path: std::collections::HashMap<String, String>,
    ) -> Result<usize> {
        DocumentsService::adopt_ingested(self, ctx, workspace_id, project_id, &alive, &by_path)
            .await
    }

    async fn existing_documents(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        ids: Vec<Uuid>,
    ) -> Result<std::collections::HashSet<Uuid>> {
        self.data.existing_doc_ids(ctx, workspace_id, &ids).await
    }
}

/// Which decision is being made, rather than a soup of optional flags the
/// caller has to combine correctly.
pub enum BindingAction {
    /// Accept the proposed type as a person's decision.
    Confirm,
    /// Bind this type — a person's choice, or an external detector's verdict.
    Set { type_key: String },
    /// This file is not a document; stop proposing types for it.
    Reject,
    /// Back to undecided, so the classifier may propose again.
    Reset,
}

pub struct BindingDecision {
    pub action: BindingAction,
    /// Who decided. Defaults to a person ([`DetectionSource::Manual`]).
    pub source: Option<DetectionSource>,
    /// Confidence, for a detector's verdict.
    pub confidence: Option<f32>,
    /// The file's current text, to re-check conformance in the same call.
    pub content: Option<String>,
}

/// Why a bulk confirmation left a binding as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmSkip {
    /// No binding with that id in the workspace.
    NotFound,
    /// The binding belongs to another project of the workspace.
    OtherProject,
    /// Nothing waits to be confirmed: the type is settled already, or there
    /// is no proposed type at all.
    NotProposed,
}

impl ConfirmSkip {
    pub fn as_str(self) -> &'static str {
        match self {
            ConfirmSkip::NotFound => "not_found",
            ConfirmSkip::OtherProject => "other_project",
            ConfirmSkip::NotProposed => "not_proposed",
        }
    }
}

/// What [`DocumentsService::confirm_proposed_types`] did with each id.
#[derive(Debug, Default)]
pub struct ConfirmedTypes {
    /// The bindings now `confirmed`, in the order they were named.
    pub confirmed: Vec<DocumentBinding>,
    /// The ones left as they were, and why.
    pub skipped: Vec<(Uuid, ConfirmSkip)>,
}

/// Whether a project may confirm this binding's proposal: it is the
/// project's own or the workspace's, and a classifier's proposal still waits
/// for a person (`detected` with a type).
fn confirm_skip(row: &document_binding::Model, project_id: Uuid) -> Option<ConfirmSkip> {
    if row.project_id.is_some_and(|owner| owner != project_id) {
        return Some(ConfirmSkip::OtherProject);
    }
    if row.type_key.is_none() || row.state != BindingState::Detected.as_str() {
        return Some(ConfirmSkip::NotProposed);
    }
    None
}

impl DocumentsService {
    /// The text of the bindings a caller named, read from the checkouts a sync
    /// left on disk.
    ///
    /// This is the join nothing but the browser could make: this gear knows
    /// which files are specs and what type each is, and the text lives with
    /// whoever holds the checkout. Neither half is stored here — a binding
    /// keeps a path and a verdict, and the graph keeps an excerpt — so the
    /// reader is asked every time rather than a copy being kept.
    pub async fn quality_docs(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        binding_ids: &[Uuid],
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Result<Vec<quality::SpecDoc>> {
        let (rows, _) = self
            .data
            .list_bindings(ctx, workspace_id, binding_scope(project_id), 0, None)
            .await?;
        let rows: Vec<_> = rows
            .into_iter()
            .filter(|row| binding_ids.contains(&row.id))
            .collect();
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let tenants = checkout_tenants(rows.iter().map(|r| r.project_id), project_id, workspace_id);
        let wanted: Vec<(String, Option<String>)> = rows
            .into_iter()
            .map(|row| (row.path, row.type_key))
            .collect();

        let by_path = self.checkout_files(ctx, &tenants, reader).await;
        Ok(quality::docs_for(&wanted, &by_path))
    }

    /// The project's documents as the project domain model reads them, and every path
    /// of its checkouts to resolve references against.
    ///
    /// The documents are the project's documentation: the bindings whose type
    /// a person settled in the Specs tab (its Bound queue), read as written
    /// (`docs/project-domain-model.md`). A file a detector only guessed at --
    /// an agent's prompt, a tool's reference page -- is not read until
    /// somebody types it there.
    pub async fn spec_model_sources(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Result<super::spec_model::Sources> {
        Ok(self
            .read_spec_model_sources(ctx, workspace_id, project_id, reader)
            .await?
            .sources
            .clone())
    }

    /// Where each of the project's requirements is cited -- documents, code,
    /// tests -- and how many code and test files that read.
    ///
    /// The code is read in a second pass over the checkout, and only the
    /// files a trace uses ([`super::spec_model::trace::is_traced_path`]):
    /// reading every text file of a large repository, bundles and all, is
    /// what held this read for most of a minute.
    ///
    /// The answer is kept for a while per project
    /// ([`super::spec_model::trace::TraceCache`]), under a fingerprint of the
    /// documents and of the checkout's listing: the documents and the tree
    /// are read on every call anyway, and the code is the expensive part. A
    /// code edit that adds or removes no file shows once the entry expires.
    pub async fn requirement_trace(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Result<Arc<super::spec_model::trace::Traced>> {
        use super::spec_model::trace;
        let started = std::time::Instant::now();
        let read = self
            .read_spec_model_sources(ctx, workspace_id, project_id, reader)
            .await?;
        let mut sources = read.sources.clone();
        let scope = (workspace_id, project_id);
        let fingerprint = trace::fingerprint(&sources.documents, &sources.tree);
        if let Some(traced) = self.trace_cache.get(scope, fingerprint) {
            tracing::info!(
                %project_id,
                elapsed_ms = millis(started.elapsed()),
                "project domain model trace: answered from the cache"
            );
            return Ok(traced);
        }
        let documents_ms = millis(started.elapsed());

        let code: std::collections::BTreeSet<String> = sources
            .tree
            .iter()
            .filter(|path| trace::is_traced_path(path) && !read.documents.contains(*path))
            .cloned()
            .collect();
        if !code.is_empty() {
            sources.files = self
                .checkout_listing(ctx, &read.tenants, reader, Some(&code))
                .await
                .into_iter()
                .filter_map(|(path, text)| text.map(|t| (path, t)))
                .collect();
        }
        let files_read = sources.files.len();
        let bytes_read: usize = sources.files.iter().map(|(_, text)| text.len()).sum();
        let read_ms = millis(started.elapsed());

        // Scanning the code is CPU work, not waiting: off the async workers,
        // so a large project does not stall every other request and the
        // health check with them.
        let tracing_started = std::time::Instant::now();
        let traced = tokio::task::spawn_blocking(move || {
            let files = sources
                .files
                .iter()
                .filter(|(path, text)| trace::is_traced(path, text))
                .count();
            trace::Traced {
                traces: sources.trace(),
                files,
            }
        })
        .await
        .map_err(|e| anyhow::anyhow!("tracing requirements: {e}"))?;
        let traced = Arc::new(traced);
        self.trace_cache
            .put(scope, fingerprint, Arc::clone(&traced));
        tracing::info!(
            %project_id,
            documents_ms,
            read_ms,
            files_read,
            bytes_read,
            trace_ms = millis(tracing_started.elapsed()),
            total_ms = millis(started.elapsed()),
            "project domain model trace: computed"
        );
        Ok(traced)
    }

    /// The project's sources, read once for every request of the same caller
    /// that wants them at the same time, and kept for
    /// [`super::sources_flight::SOURCES_KEPT_FOR`] after (#1041): the Project
    /// domain model screen asks for them from some eight requests at once.
    ///
    /// Keyed by the caller as well as the project, because the reads go
    /// through the caller's context: one caller's reading is never another's
    /// answer. A write this process does to bindings, Studio documents or
    /// uploads forgets the workspace's entries ([`Self::sources_changed`]);
    /// anything else (a checkout refreshed by another replica, a domain-model
    /// edit merged upstream) shows once the entry expires.
    async fn read_spec_model_sources(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Result<Arc<ReadSources>> {
        let key = (workspace_id, project_id, ctx.subject_id());
        self.sources_flight
            .get_or_read(key, || {
                self.read_spec_model_sources_now(ctx, workspace_id, project_id, reader)
            })
            .await
    }

    /// Forget the kept sources of every project under `workspace_id`, after a
    /// write that changes what they are read from.
    fn sources_changed(&self, workspace_id: Uuid) {
        self.sources_flight
            .forget(|(workspace, _, _)| *workspace == workspace_id);
        self.state_flight
            .forget(|(workspace, _, _)| *workspace == workspace_id);
    }

    /// The project's sources, the facts of their current revisions, and where
    /// each document stands: what every `GET /project-domain-model` read
    /// starts from (the model, its work, requirements, glossary, coverage…).
    ///
    /// The Application model screen asks for it from several requests at
    /// once, and each of them matched the stored extractions against the
    /// documents for itself. Computed once for the concurrent requests of one
    /// caller and kept for [`super::sources_flight::SOURCES_KEPT_FOR`], keyed
    /// like [`Self::read_spec_model_sources`] and for the same reason: the
    /// reads go through the caller's context. Forgotten with the sources
    /// ([`Self::sources_changed`]) and when an extraction of the project is
    /// kept ([`Self::put_spec_extraction`]). An error is never kept.
    pub async fn spec_model_state(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Result<Arc<SpecModelState>> {
        let key = (workspace_id, project_id, ctx.subject_id());
        self.state_flight
            .get_or_read(key, || {
                self.spec_model_state_now(ctx, workspace_id, project_id, reader)
            })
            .await
    }

    async fn spec_model_state_now(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Result<SpecModelState> {
        // The checkout and the stored extractions are independent reads.
        let (read, rows) = tokio::try_join!(
            self.read_spec_model_sources(ctx, workspace_id, project_id, reader),
            self.spec_extractions(ctx, workspace_id, project_id),
        )?;
        let sources = read.sources.clone();
        let kept: Vec<super::spec_model::Kept<'_>> = rows
            .iter()
            .map(|r| super::spec_model::Kept {
                path: &r.path,
                revision: &r.revision,
                extractor_version: &r.extractor_version,
                facts: &r.facts,
                dropped: r.dropped,
                error: r.error.as_deref(),
                created_at: r.created_at.unix_timestamp(),
                source_commit: r.source_commit.as_deref(),
                source_ref: r.source_ref.as_deref(),
            })
            .collect();
        let (mut facts, mut coverage) = super::spec_model::current(&sources.documents, &kept);
        // A clone that is gone or could not be written does not empty the model.
        let (last, kept_coverage) = super::spec_model::last_read(&sources.unread, &kept);
        facts.extend(last);
        coverage.extend(kept_coverage);
        Ok(SpecModelState {
            sources,
            facts,
            coverage,
        })
    }

    async fn read_spec_model_sources_now(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Result<ReadSources> {
        use super::spec_model::domain_doc::{DOMAIN_DOC_PATH, DOMAIN_DOC_TYPE, read_as};
        let all = self
            .all_bindings(ctx, workspace_id, Some(project_id))
            .await?;
        let domain_doc_bound = all.iter().any(|row| row.path == DOMAIN_DOC_PATH);
        // The documentation: every typed binding, and Studio's own domain
        // model document whatever its binding says.
        let rows: Vec<DocumentBinding> = all
            .into_iter()
            // A template is a blank to fill, not documentation: its
            // placeholders and its links to sibling documents read as dangling
            // references in every project that keeps one in its code.
            .filter(|row| !super::spec_model::is_template_path(&row.path))
            // History (an OpenSpec archive) records changes already applied;
            // what they changed is in the living specs, and reading both
            // would state every applied requirement twice.
            .filter(|row| !row.history)
            .filter_map(|mut row| {
                let doc_type = read_as(&row.path, row.state.is_typed(), row.type_key.as_deref())?;
                row.type_key = doc_type;
                Some(row)
            })
            .collect();
        if rows.is_empty() {
            // No typed repository document yet; uploaded sources are read
            // all the same, so a project can start from them.
            let (documents, unread) = self.upload_sources(ctx, workspace_id, project_id).await?;
            return Ok(ReadSources {
                sources: super::spec_model::Sources {
                    documents,
                    unread,
                    ..super::spec_model::Sources::default()
                },
                ..ReadSources::default()
            });
        }
        let tenants = checkout_tenants(
            rows.iter().map(|r| r.project_id),
            Some(project_id),
            workspace_id,
        );
        // The whole listing, not the text files alone: a link that leads to a
        // template or an image resolves as surely as one to a document. The
        // text, though, of the documents alone.
        let wanted: std::collections::BTreeSet<String> = rows
            .iter()
            .map(|r| r.path.clone())
            .chain([DOMAIN_DOC_PATH.to_owned()])
            .collect();
        // The commit and branch each document is read at.
        let mut at = std::collections::BTreeMap::new();
        // Under the gateway's deadline: resolving the project's sources asks
        // account-management, and after a start that can take longer than the
        // whole request may. Past it every document is unread, and the model
        // answers what was last read of them (`spec_model::last_read`) rather
        // than the gateway answering 504.
        let listing = tokio::time::timeout(
            CHECKOUT_DEADLINE,
            self.checkout_listing_at(ctx, &tenants, reader, Some(&wanted), Some(&mut at)),
        )
        .await;
        let (mut by_path, late) = match listing {
            Ok(by_path) => (by_path, false),
            Err(_) => {
                tracing::warn!(
                    %project_id,
                    deadline_ms = millis(CHECKOUT_DEADLINE),
                    "project domain model: the checkout was not listed in time; answering the last read"
                );
                at.clear();
                (std::collections::BTreeMap::new(), true)
            }
        };
        let tree = by_path.keys().cloned().collect();
        // Written by Studio but not synced yet: no binding, so no graph node
        // to record a verdict on, but read all the same.
        let unbound_domain_doc = (!domain_doc_bound)
            .then(|| by_path.remove(DOMAIN_DOC_PATH).flatten())
            .flatten()
            .map(|text| super::spec_model::SourceText {
                path: DOMAIN_DOC_PATH.to_owned(),
                text,
                doc_type: Some(DOMAIN_DOC_TYPE.to_owned()),
                node: String::new(),
                binding: None,
                at: at.get(DOMAIN_DOC_PATH).cloned(),
            });
        let mut unread = Vec::new();
        let rows = once_per_path(rows, |r| r.path.as_str());
        let documents: Vec<super::spec_model::SourceText> = rows
            .into_iter()
            .filter_map(|row| match by_path.remove(&row.path).flatten() {
                Some(text) => Some(super::spec_model::SourceText {
                    binding: Some(row.id),
                    at: at.get(&row.path).cloned(),
                    path: row.path,
                    text,
                    doc_type: row.type_key,
                    node: row.node_id,
                }),
                None => {
                    unread.push(row.path);
                    None
                }
            })
            .collect();
        let unread_because = if unread.is_empty() {
            None
        } else if late {
            Some(CHECKOUT_LATE.to_owned())
        } else {
            // Bounded the same way: it resolves the sources again.
            tokio::time::timeout(CHECKOUT_DEADLINE, self.clone_failure(ctx, &tenants, reader))
                .await
                .ok()
                .flatten()
        };
        let documents = documents.into_iter().chain(unbound_domain_doc);
        let mut documents: Vec<super::spec_model::SourceText> = documents.collect();
        documents.extend(self.studio_sources(ctx, workspace_id, project_id).await?);
        let (uploaded, uploads_unread) = self.upload_sources(ctx, workspace_id, project_id).await?;
        documents.extend(uploaded);
        unread.extend(uploads_unread);
        Ok(ReadSources {
            sources: super::spec_model::Sources {
                documents,
                tree,
                files: Vec::new(),
                unread,
                unread_because,
            },
            tenants,
            documents: wanted,
        })
    }

    /// The documents the project keeps in Studio rather than in its
    /// repository — pasted materials, a PRD written here — as the model reads
    /// them: under `studio:` and their id, so a passage opens the document
    /// and is never mistaken for a repository file.
    async fn studio_sources(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::spec_model::SourceText>> {
        let (docs, _) = self
            .read_documents(
                ctx,
                workspace_id,
                Some(project_id),
                0,
                Some(STUDIO_SOURCES_MAX),
            )
            .await?;
        Ok(docs
            .into_iter()
            .filter(|d| d.project_id == Some(project_id) && !d.content.trim().is_empty())
            .map(|d| super::spec_model::SourceText {
                path: studio_source_path(d.id),
                text: d.content,
                doc_type: Some(d.type_key),
                node: String::new(),
                binding: None,
                at: None,
            })
            .collect())
    }

    // ── application parts (#786) ─────────────────────────────────────────────

    pub async fn part_records(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::entity::application_part::Model>> {
        self.data.list_parts(ctx, workspace_id, project_id).await
    }

    /// Record (or replace) what is known about one part.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_part(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        repo: &str,
        kind: &str,
        reference: &str,
        about: PartRecord,
        by: &str,
    ) -> Result<super::entity::application_part::Model> {
        if !super::parts::KINDS.contains(&kind) {
            bail!("kind is configuration, storage or deployment");
        }
        if repo.trim().is_empty() || reference.len() > 500 {
            bail!("name the repository, and a reference of at most 500 characters");
        }
        let clean = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let mut related: Vec<String> = about
            .related
            .into_iter()
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .collect();
        related.sort();
        related.dedup();
        let model = super::entity::application_part::Model {
            id: super::repo::part_id(project_id, repo, kind, reference),
            tenant_id: workspace_id,
            project_id,
            repo: repo.to_string(),
            kind: kind.to_string(),
            reference: reference.to_string(),
            owner: clean(about.owner),
            owner_name: clean(about.owner_name),
            description_path: clean(about.description_path),
            boundary: clean(about.boundary),
            related: serde_json::to_value(&related)?,
            updated_by: by.to_string(),
            updated_at: OffsetDateTime::now_utc(),
        };
        self.data.put_part(ctx, model.clone()).await?;
        Ok(model)
    }

    // ── delivery scopes (#784) ───────────────────────────────────────────────

    /// The project's scopes with their limits and whether each is blocked.
    pub async fn delivery_scopes(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<ScopeView>> {
        let scopes = self.data.list_scopes(ctx, workspace_id, project_id).await?;
        let limits = self.data.list_limits(ctx, workspace_id, project_id).await?;
        let state_of: std::collections::BTreeMap<String, String> = scopes
            .iter()
            .map(|s| (s.id.to_string(), s.state.clone()))
            .collect();
        Ok(scopes
            .into_iter()
            .map(|scope| {
                let mine: Vec<super::entity::delivery_limit::Model> = limits
                    .iter()
                    .filter(|l| l.scope_id == scope.id)
                    .cloned()
                    .collect();
                let states: Vec<super::delivery::LimitState<'_>> = mine
                    .iter()
                    .map(|l| super::delivery::LimitState {
                        blocking: l.blocking,
                        resolution: l.resolution.as_deref(),
                        depends_on_state: l
                            .depends_on
                            .as_deref()
                            .and_then(|d| state_of.get(d))
                            .map(String::as_str),
                    })
                    .collect();
                let blocked = super::delivery::blocked(&states);
                ScopeView {
                    scope,
                    limits: mine,
                    blocked,
                }
            })
            .collect())
    }

    async fn scope_of(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        id: Uuid,
    ) -> Result<Option<super::entity::delivery_scope::Model>> {
        Ok(self
            .data
            .list_scopes(ctx, workspace_id, project_id)
            .await?
            .into_iter()
            .find(|s| s.id == id))
    }

    pub async fn create_scope(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        fields: super::delivery::ScopeFields,
        by: &str,
    ) -> Result<super::entity::delivery_scope::Model> {
        let f = super::delivery::check_scope(fields).map_err(|e| anyhow::anyhow!(e))?;
        let now = OffsetDateTime::now_utc();
        let model = super::entity::delivery_scope::Model {
            id: Uuid::new_v4(),
            tenant_id: workspace_id,
            project_id,
            title: f.title,
            outcome: f.outcome,
            owner: f.owner,
            owner_name: f.owner_name,
            target_date: f.target_date,
            requirements: serde_json::to_value(&f.requirements)?,
            gears: serde_json::to_value(&f.gears)?,
            acceptance: f.acceptance,
            state: f.state,
            created_by: by.to_string(),
            created_at: now,
            updated_by: by.to_string(),
            updated_at: now,
        };
        self.data.put_scope(ctx, model.clone()).await?;
        Ok(model)
    }

    /// Change a scope; the version it replaces is kept in its history.
    pub async fn update_scope(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        id: Uuid,
        patch: ScopePatch,
        by: &str,
    ) -> Result<Option<super::entity::delivery_scope::Model>> {
        let Some(old) = self.scope_of(ctx, workspace_id, project_id, id).await? else {
            return Ok(None);
        };
        let list = |v: &serde_json::Value| -> Vec<String> {
            serde_json::from_value(v.clone()).unwrap_or_default()
        };
        let f = super::delivery::check_scope(super::delivery::ScopeFields {
            title: patch.title.unwrap_or_else(|| old.title.clone()),
            outcome: patch.outcome.unwrap_or_else(|| old.outcome.clone()),
            owner: patch.owner.unwrap_or_else(|| old.owner.clone()),
            owner_name: patch.owner_name.unwrap_or_else(|| old.owner_name.clone()),
            target_date: patch.target_date.unwrap_or_else(|| old.target_date.clone()),
            requirements: patch
                .requirements
                .unwrap_or_else(|| list(&old.requirements)),
            gears: patch.gears.unwrap_or_else(|| list(&old.gears)),
            acceptance: patch.acceptance.unwrap_or_else(|| old.acceptance.clone()),
            state: patch.state.unwrap_or_else(|| old.state.clone()),
        })
        .map_err(|e| anyhow::anyhow!(e))?;
        let now = OffsetDateTime::now_utc();
        self.data
            .insert_scope_history(
                ctx,
                super::entity::delivery_history::Model {
                    id: Uuid::new_v4(),
                    tenant_id: workspace_id,
                    scope_id: id,
                    snapshot: scope_snapshot(&old),
                    changed_by: by.to_string(),
                    changed_at: now,
                },
            )
            .await?;
        let model = super::entity::delivery_scope::Model {
            title: f.title,
            outcome: f.outcome,
            owner: f.owner,
            owner_name: f.owner_name,
            target_date: f.target_date,
            requirements: serde_json::to_value(&f.requirements)?,
            gears: serde_json::to_value(&f.gears)?,
            acceptance: f.acceptance,
            state: f.state,
            updated_by: by.to_string(),
            updated_at: now,
            ..old
        };
        self.data.put_scope(ctx, model.clone()).await?;
        Ok(Some(model))
    }

    pub async fn delete_scope(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        id: Uuid,
    ) -> Result<bool> {
        if self
            .scope_of(ctx, workspace_id, project_id, id)
            .await?
            .is_none()
        {
            return Ok(false);
        }
        self.data.delete_scope(ctx, workspace_id, id).await?;
        Ok(true)
    }

    pub async fn scope_history(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        id: Uuid,
    ) -> Result<Option<Vec<super::entity::delivery_history::Model>>> {
        if self
            .scope_of(ctx, workspace_id, project_id, id)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        Ok(Some(
            self.data.list_scope_history(ctx, workspace_id, id).await?,
        ))
    }

    pub async fn add_limit(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        scope_id: Uuid,
        fields: super::delivery::LimitFields,
        by: &str,
    ) -> Result<Option<super::entity::delivery_limit::Model>> {
        if self
            .scope_of(ctx, workspace_id, project_id, scope_id)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let f = super::delivery::check_limit(fields).map_err(|e| anyhow::anyhow!(e))?;
        let model = super::entity::delivery_limit::Model {
            id: Uuid::new_v4(),
            tenant_id: workspace_id,
            project_id,
            scope_id,
            kind: f.kind,
            text: f.text,
            blocking: f.blocking,
            depends_on: f.depends_on,
            resolution: None,
            resolved_by: None,
            resolved_at: None,
            created_by: by.to_string(),
            created_at: OffsetDateTime::now_utc(),
        };
        self.data.put_limit(ctx, model.clone()).await?;
        Ok(Some(model))
    }

    /// Resolve a limit (or reopen it with an empty resolution), or change
    /// whether it blocks.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_limit(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        scope_id: Uuid,
        limit_id: Uuid,
        resolution: Option<String>,
        blocking: Option<bool>,
        by: &str,
    ) -> Result<Option<super::entity::delivery_limit::Model>> {
        let Some(mut limit) = self
            .data
            .list_limits(ctx, workspace_id, project_id)
            .await?
            .into_iter()
            .find(|l| l.id == limit_id && l.scope_id == scope_id)
        else {
            return Ok(None);
        };
        if let Some(r) = resolution {
            let r = r.trim().to_string();
            if r.is_empty() {
                limit.resolution = None;
                limit.resolved_by = None;
                limit.resolved_at = None;
            } else {
                limit.resolution = Some(r);
                limit.resolved_by = Some(by.to_string());
                limit.resolved_at = Some(OffsetDateTime::now_utc());
            }
        }
        if let Some(b) = blocking {
            limit.blocking = b;
        }
        self.data.put_limit(ctx, limit.clone()).await?;
        Ok(Some(limit))
    }

    /// Record a decision on the project's requirements.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_decision(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        statement: &str,
        requirements: Vec<String>,
        source_url: Option<String>,
        source_kind: &str,
        path: Option<String>,
        decided_by: (String, Option<String>),
    ) -> Result<super::entity::decision::Model> {
        let statement = statement.trim();
        if statement.is_empty() || statement.chars().count() > 4_000 {
            bail!("a decision is 1 to 4000 characters");
        }
        if !matches!(source_kind, "review_thread" | "meeting" | "chat" | "other") {
            bail!("source_kind is review_thread, meeting, chat or other");
        }
        let mut requirements: Vec<String> = requirements
            .into_iter()
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .collect();
        requirements.sort();
        requirements.dedup();
        let model = super::entity::decision::Model {
            id: Uuid::new_v4(),
            tenant_id: workspace_id,
            project_id,
            statement: statement.to_string(),
            requirements: serde_json::to_value(&requirements)?,
            source_url: safe_source_url(source_url),
            source_kind: source_kind.to_string(),
            path: path.filter(|p| !p.trim().is_empty()),
            decided_by: decided_by.0,
            decided_by_name: decided_by.1,
            decided_at: OffsetDateTime::now_utc(),
        };
        self.reviews.insert_decision(ctx, model.clone()).await?;
        Ok(model)
    }

    /// A project's decisions, newest first.
    pub async fn decisions(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::entity::decision::Model>> {
        self.reviews
            .list_decisions(ctx, workspace_id, project_id)
            .await
    }

    /// The project's settled documents, path → type: what a check judges.
    pub async fn project_bindings(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        Ok(self
            .all_bindings(ctx, workspace_id, Some(project_id))
            .await?
            .into_iter()
            .filter(|b| matches!(b.state, BindingState::Confirmed | BindingState::Manual))
            // History is a record, not a document a check holds to account.
            .filter(|b| !b.history)
            .filter_map(|b| b.type_key.map(|t| (b.path, t)))
            .collect())
    }

    /// The repositories the project records as its sources.
    pub async fn project_repositories(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Vec<studio_kit_ports::sources::ProjectSource> {
        studio_kit_ports::sources::read(self.account_management.as_ref(), ctx, project_id)
            .await
            .unwrap_or_default()
    }

    /// Every extraction kept for the project, of any revision.
    pub async fn spec_extractions(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::entity::spec_extraction::Model>> {
        self.data
            .list_extractions(ctx, workspace_id, project_id)
            .await
    }

    /// Keep what reading one document revision gave, with the repository
    /// commit and branch its text was read at.
    pub async fn put_spec_extraction(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        doc: &super::spec_model::SourceText,
        read: &super::spec_model::build::Read,
    ) -> Result<()> {
        let version = super::spec_model::extract::EXTRACTOR_VERSION;
        let path = doc.path.as_str();
        let revision = super::spec_model::extract::revision(&doc.text);
        let revision = revision.as_str();
        let put = self
            .data
            .put_extraction(
                ctx,
                super::entity::spec_extraction::Model {
                    id: super::repo::extraction_id(project_id, path, revision, version),
                    tenant_id: workspace_id,
                    project_id,
                    path: path.to_string(),
                    revision: revision.to_string(),
                    extractor_version: version.to_string(),
                    facts: serde_json::to_string(&read.extraction.facts)?,
                    dropped: i32::try_from(read.extraction.dropped).unwrap_or(i32::MAX),
                    error: read.error.clone(),
                    provider: read.provider.clone(),
                    model: read.model.clone(),
                    created_at: OffsetDateTime::now_utc(),
                    source_commit: doc.at.as_ref().map(|a| a.commit.clone()),
                    source_ref: doc.at.as_ref().and_then(|a| a.git_ref.clone()),
                },
            )
            .await;
        // The project's kept state matched the extractions as they were.
        self.state_flight
            .forget(|(workspace, project, _)| *workspace == workspace_id && *project == project_id);
        put
    }

    /// Every judgement kept for the project.
    pub async fn spec_judgements(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::entity::spec_judgement::Model>> {
        self.data
            .list_judgements(ctx, workspace_id, project_id)
            .await
    }

    /// Keep what the judge said about one candidate at its sides' revisions.
    pub async fn put_spec_judgement(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        fingerprint: &str,
        revisions: &str,
        finding: Option<&super::spec_model::finding::Finding>,
    ) -> Result<()> {
        let version = super::spec_model::judge::JUDGE_VERSION;
        self.data
            .put_judgement(
                ctx,
                super::entity::spec_judgement::Model {
                    id: super::repo::judgement_id(project_id, fingerprint, revisions, version),
                    tenant_id: workspace_id,
                    project_id,
                    fingerprint: fingerprint.to_string(),
                    revisions: revisions.to_string(),
                    judge_version: version.to_string(),
                    conflict: finding.is_some(),
                    finding: finding.map(serde_json::to_string).transpose()?,
                    created_at: OffsetDateTime::now_utc(),
                },
            )
            .await
    }

    /// Every member decision on the project's glossary.
    pub async fn spec_terms(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::entity::spec_term::Model>> {
        self.data
            .list_spec_terms(ctx, workspace_id, project_id)
            .await
    }

    /// The project's glossary decisions, as the glossary reads them.
    pub async fn glossary_choices(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::spec_model::glossary::Choice>> {
        Ok(self
            .spec_terms(ctx, workspace_id, project_id)
            .await?
            .into_iter()
            .map(|t| super::spec_model::glossary::Choice {
                key: t.term_key,
                name: t.name,
                alias_of: t.alias_of,
            })
            .collect())
    }

    /// Record a member's decision on one glossary entry: the name it goes by
    /// and the entry it is another name of, either or neither.
    pub async fn put_spec_term(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        term_key: &str,
        name: Option<String>,
        alias_of: Option<String>,
    ) -> Result<super::entity::spec_term::Model> {
        let model = super::entity::spec_term::Model {
            id: super::repo::spec_term_id(project_id, term_key),
            tenant_id: workspace_id,
            project_id,
            term_key: term_key.to_string(),
            name,
            alias_of,
            distinct_from: "[]".to_owned(),
            decided_by: ctx.subject_id(),
            decided_at: OffsetDateTime::now_utc(),
        };
        self.data.put_spec_term(ctx, model.clone()).await?;
        Ok(model)
    }

    /// Every accept or reject members gave on the facts the model read.
    pub async fn spec_reviews(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::entity::spec_review::Model>> {
        self.data
            .list_spec_reviews(ctx, workspace_id, project_id)
            .await
    }

    /// Record a member's review of each fact: `accepted`, `rejected`,
    /// `corrected` with the value to show instead, or `proposed` to withdraw
    /// an earlier one. One call for a whole selection.
    pub async fn put_spec_reviews(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        items: Vec<SpecReviewItem>,
    ) -> Result<Vec<super::entity::spec_review::Model>> {
        let mut saved = Vec::new();
        for SpecReviewItem {
            fact_key,
            state,
            path,
            revision,
            note,
            value,
        } in items
        {
            if state == "proposed" {
                self.data
                    .delete_spec_review(ctx, workspace_id, project_id, &fact_key)
                    .await?;
                continue;
            }
            let model = super::entity::spec_review::Model {
                id: super::repo::spec_review_id(project_id, &fact_key),
                tenant_id: workspace_id,
                project_id,
                fact_key,
                state,
                path,
                revision,
                note,
                value,
                decided_by: ctx.subject_id(),
                decided_at: OffsetDateTime::now_utc(),
            };
            self.data.put_spec_review(ctx, model.clone()).await?;
            saved.push(model);
        }
        Ok(saved)
    }

    /// Every source uploaded to the project's model, by name.
    pub async fn spec_uploads(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::entity::spec_upload::Model>> {
        let mut rows = self
            .data
            .list_spec_uploads(ctx, workspace_id, project_id)
            .await?;
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(rows)
    }

    /// Keep an uploaded source for the project's model to read: its bytes in
    /// the file-storage gear when this deployment has one, in the row
    /// otherwise. One of the same name is replaced (its earlier file
    /// removed). `Err` from [`super::uploads::accept`] is the caller's
    /// mistake; the message says which.
    pub async fn put_spec_upload(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        name: &str,
        content: &str,
    ) -> Result<std::result::Result<super::entity::spec_upload::Model, String>> {
        let accepted = match super::uploads::accept(name, content) {
            Ok(a) => a,
            Err(why) => return Ok(Err(why)),
        };
        let existing = self.spec_uploads(ctx, workspace_id, project_id).await?;
        let earlier = existing.iter().find(|u| u.name == accepted.name);
        if earlier.is_none() && existing.len() >= super::uploads::MAX_PER_PROJECT {
            return Ok(Err(format!(
                "a project keeps at most {} uploaded sources: remove one first",
                super::uploads::MAX_PER_PROJECT
            )));
        }
        let revision = super::spec_model::extract::revision(&accepted.content);
        let (storage, file_id, kept) = match &self.objects {
            Some(store) => {
                let stored = store
                    .put(
                        &accepted.name,
                        super::uploads::mime(accepted.kind),
                        accepted.content.clone().into_bytes(),
                    )
                    .await?;
                ("file-storage", Some(stored.file_id), None)
            }
            None => ("studio-documents", None, Some(accepted.content.clone())),
        };
        let model = super::entity::spec_upload::Model {
            id: super::repo::spec_upload_id(project_id, &accepted.name),
            tenant_id: workspace_id,
            project_id,
            name: accepted.name.clone(),
            kind: accepted.kind.to_owned(),
            revision,
            size: i64::try_from(accepted.content.len()).unwrap_or(i64::MAX),
            storage: storage.to_owned(),
            file_id,
            content: kept,
            created_by: ctx.subject_id(),
            created_at: OffsetDateTime::now_utc(),
        };
        self.data.put_spec_upload(ctx, model.clone()).await?;
        self.sources_changed(workspace_id);
        if let (Some(store), Some(old)) = (&self.objects, earlier.and_then(|e| e.file_id.as_ref()))
            && let Err(error) = store.delete(old).await
        {
            tracing::warn!(%error, "studio-documents: a replaced upload's file could not be removed");
        }
        Ok(Ok(model))
    }

    /// Forget an uploaded source and remove its file. `false` when the
    /// project has no such upload.
    pub async fn delete_spec_upload(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        upload_id: Uuid,
    ) -> Result<bool> {
        let existing = self.spec_uploads(ctx, workspace_id, project_id).await?;
        let Some(found) = existing.into_iter().find(|u| u.id == upload_id) else {
            return Ok(false);
        };
        self.data
            .delete_spec_upload(ctx, workspace_id, project_id, &found.name)
            .await?;
        self.sources_changed(workspace_id);
        if let (Some(store), Some(file_id)) = (&self.objects, found.file_id.as_ref())
            && let Err(error) = store.delete(file_id).await
        {
            tracing::warn!(%error, "studio-documents: a removed upload's file could not be removed");
        }
        Ok(true)
    }

    /// The uploaded sources as the model reads them, under `upload:<name>`;
    /// and the ones whose bytes could not be read back, by path.
    async fn upload_sources(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<(Vec<super::spec_model::SourceText>, Vec<String>)> {
        let mut documents = Vec::new();
        let mut unread = Vec::new();
        for u in self.spec_uploads(ctx, workspace_id, project_id).await? {
            let path = super::uploads::path_of(&u.name);
            let text = match (&u.content, &u.file_id, &self.objects) {
                (Some(text), _, _) => Some(text.clone()),
                (None, Some(file_id), Some(store)) => match store.get(file_id).await {
                    Ok(bytes) => String::from_utf8(bytes).ok(),
                    Err(error) => {
                        tracing::warn!(%error, %path, "studio-documents: an uploaded source could not be read back");
                        None
                    }
                },
                _ => None,
            };
            match text {
                Some(text) => documents.push(super::spec_model::SourceText {
                    path,
                    text,
                    doc_type: Some(format!("uploaded {}", u.kind)),
                    node: String::new(),
                    binding: None,
                    at: None,
                }),
                None => unread.push(path),
            }
        }
        Ok((documents, unread))
    }

    /// Record that two glossary entries are different things, on both: the
    /// pair is not offered as one thing again. Each entry's name and alias
    /// decision stay as they were.
    pub async fn put_spec_terms_distinct(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        a: &str,
        b: &str,
    ) -> Result<()> {
        let terms = self.spec_terms(ctx, workspace_id, project_id).await?;
        for (key, other) in [(a, b), (b, a)] {
            let mut apart = terms
                .iter()
                .find(|t| t.term_key == key)
                .map(|t| distinct_keys(&t.distinct_from))
                .unwrap_or_default();
            if !apart.iter().any(|k| k == other) {
                apart.push(other.to_owned());
            }
            let model = super::entity::spec_term::Model {
                id: super::repo::spec_term_id(project_id, key),
                tenant_id: workspace_id,
                project_id,
                term_key: key.to_owned(),
                name: None,
                alias_of: None,
                distinct_from: serde_json::to_string(&apart)?,
                decided_by: ctx.subject_id(),
                decided_at: OffsetDateTime::now_utc(),
            };
            self.data.put_spec_term_distinct(ctx, model).await?;
        }
        Ok(())
    }

    /// Every member decision on the project domain model's findings.
    pub async fn spec_decisions(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<super::entity::spec_decision::Model>> {
        self.data
            .list_spec_decisions(ctx, workspace_id, project_id)
            .await
    }

    /// Record a member's ✓ (`confirmed`) or ✗ (`dismissed`) on a finding.
    #[allow(clippy::too_many_arguments)]
    pub async fn put_spec_decision(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        fingerprint: &str,
        decision: &str,
        note: Option<String>,
        snapshot: Option<serde_json::Value>,
    ) -> Result<super::entity::spec_decision::Model> {
        let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        if note.as_ref().is_some_and(|n| n.chars().count() > 2_000) {
            bail!("a note is at most 2000 characters");
        }
        let model = super::entity::spec_decision::Model {
            id: super::repo::spec_decision_id(project_id, fingerprint),
            tenant_id: workspace_id,
            project_id,
            fingerprint: fingerprint.to_string(),
            decision: decision.to_string(),
            decided_by: ctx.subject_id(),
            decided_at: OffsetDateTime::now_utc(),
            note,
            snapshot,
        };
        self.data.put_spec_decision(ctx, model.clone()).await?;
        Ok(model)
    }

    /// Take a member's decision back: the finding is undecided again.
    pub async fn delete_spec_decision(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        fingerprint: &str,
    ) -> Result<()> {
        self.data
            .delete_spec_decision(ctx, workspace_id, project_id, fingerprint)
            .await
    }

    /// What each analysed document's result is recorded against, by the path
    /// the run names it with.
    ///
    /// A binding is recorded against its graph file node (what the Specs tab
    /// keys findings on) and its own id (what a stage gate reads). A Studio
    /// document has no graph node, so it is `studio-doc:<id>` — the same key
    /// both clients used — and its id. An inline text at one of those paths
    /// is the same document, so it needs no subject of its own; one at
    /// `studio-doc/<id>.md` is that Studio document even when the request did
    /// not name it.
    pub async fn record_subjects(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        binding_ids: &[Uuid],
        document_ids: &[Uuid],
        paths: &[String],
    ) -> Result<studio_kit_ports::spec_quality::RecordSpec> {
        use studio_kit_ports::spec_quality::{RecordSpec, RecordSubject};
        let mut subjects = std::collections::BTreeMap::new();
        // A repository path sent inline is that file's binding: the IDE sends
        // the document on screen as text alone, without naming its binding.
        let repository_path = |p: &String| !p.starts_with("studio-doc/");
        if !binding_ids.is_empty() || paths.iter().any(repository_path) {
            let (rows, _) = self
                .data
                .list_bindings(ctx, workspace_id, binding_scope(project_id), 0, None)
                .await?;
            for row in rows
                .into_iter()
                .filter(|r| binding_ids.contains(&r.id) || paths.contains(&r.path))
            {
                subjects.insert(
                    row.path,
                    RecordSubject {
                        node: row.node_id,
                        binding_id: Some(row.id),
                        document_id: None,
                    },
                );
            }
        }
        let studio_doc = |id: Uuid| RecordSubject {
            node: format!("studio-doc:{id}"),
            binding_id: None,
            document_id: Some(id),
        };
        for id in document_ids {
            subjects.insert(quality::studio_doc_path(*id), studio_doc(*id));
        }
        for path in paths {
            if subjects.contains_key(path) {
                continue;
            }
            if let Some(id) = path
                .strip_prefix("studio-doc/")
                .and_then(|rest| rest.strip_suffix(".md"))
                .and_then(|id| Uuid::parse_str(id).ok())
            {
                subjects.insert(path.clone(), studio_doc(id));
            }
        }
        Ok(RecordSpec {
            workspace_id,
            project_id,
            subjects,
        })
    }

    /// Documents written in Studio, as a detector run takes them: their own
    /// text, their type, and `studio-doc/<id>.md` for the path the verdict
    /// comes back under -- they have no path in any repository. Only the
    /// project's effective documents count, and an empty one is left out, as
    /// a file with no text is.
    pub async fn quality_documents(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        ids: &[Uuid],
    ) -> Result<Vec<quality::SpecDoc>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        Ok(self
            .all_documents(ctx, workspace_id, Some(project_id))
            .await?
            .into_iter()
            .filter(|d| ids.contains(&d.id) && !d.content.trim().is_empty())
            .map(|d| quality::SpecDoc {
                path: quality::studio_doc_path(d.id),
                text: d.content,
                doc_type: Some(d.type_key),
            })
            .collect())
    }

    /// The current text of one binding's file, or `None` when no checkout has
    /// it. For re-checking conformance when a decision names a type and the
    /// caller sent no text -- which is now every caller.
    pub async fn binding_text(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        id: Uuid,
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Result<Option<String>> {
        let Some(row) = self.data.get_binding(ctx, workspace_id, id).await? else {
            return Ok(None);
        };
        let tenants = checkout_tenants(std::iter::once(row.project_id), None, workspace_id);
        Ok(self.checkout_file(ctx, &tenants, &row.path, reader).await)
    }

    /// [`Self::binding_text`] for a reader of one project's Specs: `None` too
    /// when the binding belongs to another project of the workspace.
    pub async fn project_binding_text(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        id: Uuid,
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Result<Option<String>> {
        let Some(row) = self.data.get_binding(ctx, workspace_id, id).await? else {
            return Ok(None);
        };
        if row.project_id.is_some_and(|owner| owner != project_id) {
            return Ok(None);
        }
        let tenants = checkout_tenants(
            std::iter::once(row.project_id),
            Some(project_id),
            workspace_id,
        );
        Ok(self.checkout_file(ctx, &tenants, &row.path, reader).await)
    }

    /// One file of the named tenants' checkouts, tried the way
    /// [`Self::checkout_files`] tries them: tenant by tenant, and in each
    /// source the session checkout before the sync's clone. Opens that one
    /// file rather than reading every checkout to keep one entry.
    async fn checkout_file(
        &self,
        ctx: &SecurityContext,
        tenants: &[Uuid],
        path: &str,
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Option<String> {
        for tenant in tenants {
            let Some(sources) = self.resolve_sources(ctx, *tenant).await else {
                continue;
            };
            for resolved in sources {
                let dir = resolved.source.dir.as_str();
                match reader.read_repo_file(&tenant.to_string(), dir, path).await {
                    Ok(Some(text)) => return Some(text),
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(%error, dir, "studio-documents: a checkout could not be read");
                    }
                }
                let Some(secret_ref) = resolved.secret_ref.as_ref() else {
                    continue;
                };
                match reader
                    .read_synced_clone_file(secret_ref, &resolved.source.full_path, path)
                    .await
                {
                    Ok(Some(text)) => return Some(text),
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(%error, dir, "studio-documents: the synced clone could not be read");
                    }
                }
            }
        }
        None
    }

    /// Every file the named tenants' checkouts hold, keyed by repo-relative
    /// path.
    ///
    /// Several tenants, tried in order — the bindings' projects, the project
    /// asked about, then the workspace — because a binding may be recorded
    /// under any of them, and the repositories are the project's
    /// (`project_sources`). Guessing wrong reads an empty checkout and reports
    /// that nothing can be analysed. The first tenant that has sources wins;
    /// the rest are not read.
    async fn checkout_files(
        &self,
        ctx: &SecurityContext,
        tenants: &[Uuid],
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> std::collections::BTreeMap<String, String> {
        self.checkout_listing(ctx, tenants, reader, None)
            .await
            .into_iter()
            .filter_map(|(path, text)| text.map(|t| (path, t)))
            .collect()
    }

    /// Every file of those checkouts, text or not, with the text of the ones
    /// [`Self::checkout_files`] gives — tried tenant by tenant the same way.
    /// Why the sync's clone of one of the tenants' repositories is missing,
    /// as the reader last saw it fail: the first such reason, or `None`.
    async fn clone_failure(
        &self,
        ctx: &SecurityContext,
        tenants: &[Uuid],
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
    ) -> Option<String> {
        for tenant in tenants {
            let Some(sources) = self.resolve_sources(ctx, *tenant).await else {
                continue;
            };
            for resolved in sources {
                if let Some(secret_ref) = resolved.secret_ref.as_ref()
                    && let Some(why) = reader
                        .clone_failure(secret_ref, &resolved.source.full_path)
                        .await
                {
                    return Some(why);
                }
            }
        }
        None
    }

    async fn checkout_listing(
        &self,
        ctx: &SecurityContext,
        tenants: &[Uuid],
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
        wanted: Option<&std::collections::BTreeSet<String>>,
    ) -> std::collections::BTreeMap<String, Option<String>> {
        self.checkout_listing_at(ctx, tenants, reader, wanted, None)
            .await
    }

    /// [`Self::checkout_listing`], and, into `revisions`, the commit and
    /// branch each listed path was read at: the checkout's `HEAD`, its branch
    /// or else the branch the project's source names. A path of a checkout
    /// that is not a git one gets none.
    async fn checkout_listing_at(
        &self,
        ctx: &SecurityContext,
        tenants: &[Uuid],
        reader: &dyn studio_kit_ports::artifacts::RepoFileReader,
        wanted: Option<&std::collections::BTreeSet<String>>,
        mut revisions: Option<
            &mut std::collections::BTreeMap<String, studio_kit_ports::artifacts::GitRevision>,
        >,
    ) -> std::collections::BTreeMap<String, Option<String>> {
        let mut by_path: std::collections::BTreeMap<String, Option<String>> =
            std::collections::BTreeMap::new();
        for tenant in tenants {
            // A tenant that has recorded no sources has no checkout to read,
            // which is an answer rather than a failure.
            let Some(sources) = self.resolve_sources(ctx, *tenant).await else {
                continue;
            };
            for resolved in sources {
                // One repository that was never cloned must not cost the others.
                let dir = resolved.source.dir.as_str();
                let clone = resolved
                    .secret_ref
                    .as_ref()
                    .map(|secret_ref| (secret_ref, &resolved.source.full_path));
                let listed = match wanted {
                    Some(w) => {
                        reader
                            .read_repo_listing_of(&tenant.to_string(), dir, w)
                            .await
                    }
                    None => reader.read_repo_listing(&tenant.to_string(), dir).await,
                };
                let mut files = match listed {
                    Ok(files) => files,
                    Err(error) => {
                        tracing::warn!(%error, dir, "studio-documents: a checkout could not be read");
                        Vec::new()
                    }
                };
                // No session checkout here — the usual case on a stand whose
                // sessions keep theirs in their own volume. The sync's clone
                // holds the same repository, as last synced.
                let mut from_clone = false;
                if files.is_empty()
                    && let Some((secret_ref, full_path)) = clone
                {
                    from_clone = true;
                    let listed = match wanted {
                        Some(w) => {
                            reader
                                .read_synced_clone_listing_of(secret_ref, full_path, w)
                                .await
                        }
                        None => {
                            reader
                                .read_synced_clone_listing(secret_ref, full_path)
                                .await
                        }
                    };
                    files = listed
                        .unwrap_or_else(|error| {
                            tracing::warn!(%error, dir, "studio-documents: the synced clone could not be read");
                            Vec::new()
                        });
                }
                let revision = if revisions.is_some() && !files.is_empty() {
                    let at = match clone.filter(|_| from_clone) {
                        Some((secret_ref, full_path)) => {
                            reader.synced_clone_revision(secret_ref, full_path).await
                        }
                        None => reader.checkout_revision(&tenant.to_string(), dir).await,
                    };
                    at.map(|mut r| {
                        if r.git_ref.is_none() {
                            r.git_ref.clone_from(&resolved.source.branch);
                        }
                        r
                    })
                } else {
                    None
                };
                for (path, text) in files {
                    if let (Some(revisions), Some(revision)) =
                        (revisions.as_deref_mut(), revision.as_ref())
                        && !by_path.contains_key(&path)
                    {
                        revisions.insert(path.clone(), revision.clone());
                    }
                    by_path.entry(path).or_insert(text);
                }
            }
            if !by_path.is_empty() {
                break;
            }
        }
        by_path
    }
}

/// The project domain model's sources as one read found them, with what a second read
/// of the same checkouts needs: the tenants tried, and the paths whose text
/// the first one already took as documents.
/// One review of a fact (or of a prefixed key) as a member gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpecReviewItem {
    pub fact_key: String,
    pub state: String,
    pub path: String,
    pub revision: String,
    pub note: Option<String>,
    /// For `corrected`: the value to show instead of the one read.
    pub value: Option<String>,
}

/// How long the project domain model waits for its checkouts to be listed.
/// Well under the gateway's 30 s, which also covers the request's other
/// reads (#1041).
const CHECKOUT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(12);

/// Why the documents are unread when their listing missed
/// [`CHECKOUT_DEADLINE`]: said to the person, who sees the last read.
const CHECKOUT_LATE: &str =
    "the repository checkout took too long to list; showing what was last read, try again shortly";

/// Whose sources were read: the workspace, the project, the caller.
type SourcesKey = (Uuid, Uuid, Uuid);

/// What [`DocumentsService::spec_model_state`] answers: the project's
/// sources, the facts of their current revisions, and where each document
/// stands.
pub struct SpecModelState {
    pub sources: super::spec_model::Sources,
    pub facts: Vec<super::spec_model::extract::Fact>,
    pub coverage: Vec<super::spec_model::Coverage>,
}

#[derive(Default)]
struct ReadSources {
    sources: super::spec_model::Sources,
    tenants: Vec<Uuid>,
    documents: std::collections::BTreeSet<String>,
}

/// A duration in whole milliseconds, as a log line reports it.
fn millis(elapsed: std::time::Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

/// Which tenants may hold the checkout, most specific first: the projects the
/// bindings belong to, then the project asked about, then the workspace.
fn checkout_tenants(
    rows: impl Iterator<Item = Option<Uuid>>,
    project_id: Option<Uuid>,
    workspace_id: Uuid,
) -> Vec<Uuid> {
    let mut out: Vec<Uuid> = Vec::new();
    for tenant in rows.flatten().chain(project_id).chain([workspace_id]) {
        if !out.contains(&tenant) {
            out.push(tenant);
        }
    }
    out
}

/// Whether a re-classification must leave this binding's verdict alone, and
/// the state it keeps.
///
/// Two reasons, and they are different reasons:
///
/// - **a person ruled on it.** Re-guessing would overwrite a decision, which is
///   the one thing a background pass must never do.
/// - **Spec Quality answered it.** That verdict cost an LLM round-trip, and
///   offline scoring already had its turn on this file and did not settle it.
///   Discarding the expensive answer to re-run the cheap one that failed is
///   strictly worse than keeping it — the proposal still waits for a person.
///
/// A `not_a_document` the scan wrote itself (source `heuristic`: the path was
/// not prose, or a spec layout called the file a plan or history) is nobody's
/// ruling, so it is read again like any guess — a layout rule or a tooling
/// directory added later reaches the files it names.
///
/// And a Spec Quality guess gives way when a spec layout names the file
/// ([`super::classify::convention_for`]): offline reading does settle it then,
/// on firmer ground than the detector's.
///
/// A layout's own confirmation is read again too: the rule is the evidence,
/// so a file that left the layout's place, or a rule since changed, does not
/// keep a type nobody gave it. So is a type the pipeline confirmed on a file a
/// layout names: the layout's answer is firmer than a score over a
/// threshold, and for the layout's history (`changes/archive/`) it is "not a
/// spec" where the pipeline had confirmed one.
#[cfg(test)]
fn keep_existing_verdict(prior: &document_binding::Model) -> Option<BindingState> {
    keep_existing_verdict_in(prior, &Registry::default())
}

/// [`keep_existing_verdict`], where the repository's CyPilot registry names
/// files as a layout's rule does: a file it names is read again.
fn keep_existing_verdict_in(
    prior: &document_binding::Model,
    registry: &Registry,
) -> Option<BindingState> {
    let named =
        super::classify::convention_for(&prior.path).is_some() || registry.names(&prior.path);
    let state = BindingState::parse(&prior.state)?;
    let source = prior.source.as_deref().and_then(DetectionSource::parse);
    if state == BindingState::NotADocument && source == Some(DetectionSource::Heuristic) {
        return None;
    }
    if convention_confirmed(prior) || (auto_confirmed(prior) && named) {
        return None;
    }
    if state.is_settled() {
        return Some(state);
    }
    let detected_by_llm = matches!(source, Some(DetectionSource::SpecQuality));
    (detected_by_llm && !named).then_some(state)
}

/// Whether a person, rather than the classifier, settled this binding.
///
/// `Confirmed` is written by a person accepting a proposal, and without
/// anybody looking by [`settle`] for a front matter that declares its type
/// and conforms, by a spec layout's rule, and by the project's pipeline. The
/// source tells the front matter apart (`front_matter`), `confirmed_by` the
/// other two (`convention`, `auto`).
fn ruled_by_person(prior: &document_binding::Model) -> bool {
    let source = prior.source.as_deref().and_then(DetectionSource::parse);
    match BindingState::parse(&prior.state) {
        Some(BindingState::Manual) => true,
        Some(BindingState::Confirmed) => {
            prior.confirmed_by.as_deref() == Some(super::pipeline::CONFIRMED_BY_PERSON)
                || (source != Some(DetectionSource::FrontMatter)
                    && !auto_confirmed(prior)
                    && !convention_confirmed(prior))
        }
        Some(BindingState::NotADocument) => source != Some(DetectionSource::Heuristic),
        _ => false,
    }
}

/// Whether the project's spec pipeline, not a person, confirmed this binding.
fn auto_confirmed(prior: &document_binding::Model) -> bool {
    prior.state == BindingState::Confirmed.as_str()
        && prior.confirmed_by.as_deref() == Some(super::pipeline::CONFIRMED_BY_AUTO)
}

/// Whether a spec layout's rule, not a person, confirmed this binding.
fn convention_confirmed(prior: &document_binding::Model) -> bool {
    prior.state == BindingState::Confirmed.as_str()
        && prior.confirmed_by.as_deref() == Some(super::pipeline::CONFIRMED_BY_CONVENTION)
}

/// Stable digest of a document's content.
pub(super) fn content_digest(content: &str) -> String {
    Uuid::new_v5(&CONTENT_NS, content.as_bytes())
        .simple()
        .to_string()
}

fn binding_scope(project_id: Option<Uuid>) -> DocScope {
    match project_id {
        Some(pid) => DocScope::Effective(pid),
        None => DocScope::WorkspaceLevel,
    }
}

/// Validate content against a bound type, or `None` when nothing is bound — an
/// undetermined document has no template to be judged against.
fn report_for(
    types: &[DocumentType],
    type_key: Option<&str>,
    content: &str,
) -> Option<ValidationReport> {
    let key = type_key?;
    let ty = types.iter().find(|t| t.key == key)?;
    Some(validate(content, &ty.template))
}

/// Candidates are advisory; a row written by an older build (or edited by hand)
/// should cost the listing nothing more than an empty list.
fn parse_candidates(raw: &str) -> Vec<TypeCandidate> {
    serde_json::from_str(raw).unwrap_or_default()
}

/// The state a fresh classification ends in: a declared type that the file's
/// content conforms to is the author's ruling, and binds; anything else stays
/// what the classifier made of it.
fn settle(
    state: BindingState,
    source: Option<DetectionSource>,
    conforms: Option<bool>,
) -> BindingState {
    if state == BindingState::Detected
        && source == Some(DetectionSource::FrontMatter)
        && conforms == Some(true)
    {
        BindingState::Confirmed
    } else {
        state
    }
}

/// A stage's checks beyond documents folded into its status: each declared
/// check is answered from the evidence, and the stage is complete only when
/// its documents are and every check passed.
fn gate_on_checks(
    mut status: StageStatus,
    checks: &[String],
    evidence: &super::model::StageEvidence,
) -> StageStatus {
    status.checks = checks.iter().map(|k| evidence.check(k)).collect();
    // A check nobody can read is not passed: the stage is not complete.
    status.complete = status.complete && status.checks.iter().all(|c| c.passed == Some(true));
    status
}

/// What a person records about a part.
#[derive(Clone, Debug, Default)]
pub struct PartRecord {
    pub owner: Option<String>,
    pub owner_name: Option<String>,
    pub description_path: Option<String>,
    pub boundary: Option<String>,
    pub related: Vec<String>,
}

/// A scope with its limits, and whether a blocking one still holds.
#[derive(Clone, Debug)]
pub struct ScopeView {
    pub scope: super::entity::delivery_scope::Model,
    pub limits: Vec<super::entity::delivery_limit::Model>,
    pub blocked: bool,
}

/// What a change to a scope sets; an absent field is left as it is, and
/// `Some(None)` clears an optional one.
#[derive(Clone, Debug, Default)]
pub struct ScopePatch {
    pub title: Option<String>,
    pub outcome: Option<String>,
    pub owner: Option<Option<String>>,
    pub owner_name: Option<Option<String>>,
    pub target_date: Option<Option<String>>,
    pub requirements: Option<Vec<String>>,
    pub gears: Option<Vec<String>>,
    pub acceptance: Option<String>,
    pub state: Option<String>,
}

/// A scope as its history keeps it.
fn scope_snapshot(s: &super::entity::delivery_scope::Model) -> serde_json::Value {
    serde_json::json!({
        "title": s.title,
        "outcome": s.outcome,
        "owner": s.owner,
        "owner_name": s.owner_name,
        "target_date": s.target_date,
        "requirements": s.requirements,
        "gears": s.gears,
        "acceptance": s.acceptance,
        "state": s.state,
        "updated_by": s.updated_by,
        "updated_at": s.updated_at.format(&Rfc3339).unwrap_or_default(),
    })
}

/// The longest reviewed text a request keeps.
const REVIEWED_TEXT_MAX: usize = 256 * 1024;

fn clip_text(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// How many reviewers a suggestion offers.
const SUGGESTED_REVIEWERS: usize = 8;

/// What a review request asks.
#[derive(Clone, Debug)]
pub struct ReviewAsk {
    pub subject_kind: String,
    pub subject_id: Uuid,
    pub title: String,
    pub version: String,
    pub reviewers: Vec<super::approvals::Reviewer>,
    pub due_at: Option<OffsetDateTime>,
    /// The stakeholders that must approve (organizations), beyond the
    /// required reviewers.
    pub stakeholders: Vec<String>,
}

/// A review request with every verdict given on it, oldest first.
#[derive(Clone, Debug)]
pub struct Review {
    pub request: super::entity::review_request::Model,
    pub verdicts: Vec<super::entity::approval::Model>,
}

impl Review {
    pub fn reviewers(&self) -> Vec<super::approvals::Reviewer> {
        reviewers_of(&self.request)
    }

    pub fn verdict_facts(&self) -> Vec<super::approvals::Verdict> {
        self.verdicts
            .iter()
            .map(|v| super::approvals::Verdict {
                approver: v.approver.clone(),
                verdict: v.verdict.clone(),
                security: v.security,
                decided_at: v.decided_at,
            })
            .collect()
    }

    /// The maturity the version asked about declares, read from the text kept
    /// when the review was asked for. `None` for a request with no text,
    /// which is then held to the full gate.
    pub fn maturity(&self) -> Option<String> {
        self.request
            .reviewed_text
            .as_deref()
            .and_then(super::validate::maturity_of)
    }

    /// The stakeholders the request requires. A row this code did not write
    /// reads as none.
    pub fn stakeholders(&self) -> Vec<String> {
        serde_json::from_value(self.request.stakeholders.clone()).unwrap_or_default()
    }

    /// The rules the review is judged by, as they were when it was asked
    /// for. `None` for a request from before they were kept.
    pub fn rules(&self) -> Option<super::review_guide::RulesSnapshot> {
        self.request
            .rules_snapshot
            .clone()
            .and_then(|v| serde_json::from_value(v).ok())
    }
}

/// The longest link a remark keeps to where it came from.
const SOURCE_URL_MAX: usize = 2048;

/// A remark's link to where it came from, as the portal will render it: an
/// `http(s)` URL of a sane length, or nothing. The portal makes it an anchor,
/// and a `javascript:` or `data:` one would run in another member's browser.
fn safe_source_url(url: Option<String>) -> Option<String> {
    let url = url?.trim().to_string();
    let lower = url.to_ascii_lowercase();
    ((lower.starts_with("https://") || lower.starts_with("http://"))
        && url.len() <= SOURCE_URL_MAX
        && !url.chars().any(char::is_control))
    .then_some(url)
}

/// Whether a document whose row says `subject_project` may be reviewed in
/// `project_id`: it is that project's, or the workspace's (`None`), which
/// every project in it inherits.
fn subject_in_project(subject_project: Option<Uuid>, project_id: Uuid) -> bool {
    subject_project.is_none_or(|p| p == project_id)
}

/// The reviewers a request stored. A row this code did not write reads as
/// nobody rather than failing the list.
fn reviewers_of(request: &super::entity::review_request::Model) -> Vec<super::approvals::Reviewer> {
    serde_json::from_value(request.reviewers.clone()).unwrap_or_default()
}

/// A stage's status with its documents' reviews folded in: a document whose
/// current request (the newest that is open or approved) still waits on a
/// required reviewer holds the stage, and so does one whose request is about
/// an earlier version -- a Studio document's `updated_at`, a file's
/// `content_sha` -- than the one there now: every required reviewer is then
/// outstanding. Nothing is outstanding for a document nobody asked to review.
/// Below `stable` the document's maturity makes the review advice: only a
/// security concern holds the stage (`approvals::holding`). The maturity is
/// the one declared when the review was asked for, or a stricter one declared
/// since (`approvals::governing_maturity`). A required stakeholder nobody of
/// theirs approved for holds it like a required reviewer.
fn gate_on_approvals(
    mut status: StageStatus,
    docs: &[Document],
    bindings: &[DocumentBinding],
    reviews: &[Review],
) -> StageStatus {
    for req in &mut status.requirements {
        let doc = docs.iter().find(|d| d.type_key == req.type_key);
        let bound = bindings.iter().find(|b| {
            b.type_key.as_deref() == Some(req.type_key.as_str())
                && matches!(b.state, BindingState::Confirmed | BindingState::Manual)
                && !b.history
        });
        let Some((subject, version, maturity)) = doc
            .map(|d| {
                (
                    d.id,
                    d.updated_at.as_str(),
                    super::validate::maturity_of(&d.content),
                )
            })
            .or(bound.map(|b| {
                (
                    b.id,
                    b.content_sha.as_str(),
                    b.validation.as_ref().and_then(|v| v.maturity.clone()),
                )
            }))
        else {
            continue;
        };
        // Newest first, as the repository lists them.
        let Some(current) = reviews.iter().find(|r| {
            r.request.subject_id == subject
                && matches!(r.request.state.as_str(), "open" | "approved")
        }) else {
            continue;
        };
        let reviewers = current.reviewers();
        let facts = current.verdict_facts();
        let maturity = super::approvals::governing_maturity(
            current.maturity().as_deref(),
            maturity.as_deref(),
        );
        let waiting = super::approvals::holding(
            &reviewers,
            &facts,
            maturity.as_deref(),
            current.request.version == version,
        );
        req.approvals_outstanding = waiting
            .into_iter()
            .map(|r| r.name.clone().unwrap_or_else(|| r.person.clone()))
            .collect();
        if !super::approvals::advisory(maturity.as_deref()) {
            req.approvals_outstanding
                .extend(super::approvals::silent_stakeholders(
                    &current.stakeholders(),
                    &reviewers,
                    &facts,
                ));
        }
    }
    status.complete = status.requirements.iter().all(|r| {
        r.present
            && r.conforms
            && r.analyses_outstanding.is_empty()
            && r.approvals_outstanding.is_empty()
    });
    status
}

/// One repository's numbers on the Sources table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RepositoryCounts {
    /// Decided documents that are the project's specs.
    pub specs: u32,
    /// Decided documents a spec layout keeps as history (an OpenSpec
    /// archive): shown, never counted among `specs`.
    pub history: u32,
    /// Files on a path the classifier reads.
    pub doc_files: u32,
}

/// What `/specs-per-source` counts, read off [`DocumentsService::binding_keys`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SourceCounting {
    /// Files somebody decided ARE documents (`confirmed`, `manual`), with how
    /// many bindings decided so: a file decided in the workspace and again in
    /// a project counts twice, as it always has. History is not among them.
    pub decided: BTreeMap<String, u32>,
    /// Decided documents on a path a spec layout keeps as history
    /// ([`is_history_path`]), counted as `decided` is.
    pub history: BTreeMap<String, u32>,
    /// Files on a path the classifier reads ([`is_prose_path`]), once however
    /// many scopes bound them.
    pub doc_files: std::collections::BTreeSet<String>,
}

impl SourceCounting {
    pub fn of(keys: &[super::data::BindingKey]) -> Self {
        let mut out = Self::default();
        for k in keys {
            if is_prose_path(&k.path) {
                out.doc_files.insert(k.node_id.clone());
            }
            if matches!(k.state.as_str(), "confirmed" | "manual") {
                let n = u32::try_from(k.count).unwrap_or(u32::MAX);
                let into = if is_history_path(&k.path) {
                    &mut out.history
                } else {
                    &mut out.decided
                };
                let slot = into.entry(k.node_id.clone()).or_default();
                *slot = slot.saturating_add(n);
            }
        }
        out
    }

    /// Every file whose repository the count needs, each once.
    pub fn files(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.decided.keys().cloned().collect();
        ids.extend(self.history.keys().cloned());
        ids.extend(self.doc_files.iter().cloned());
        ids.sort();
        ids.dedup();
        ids
    }

    /// Specs, history and doc files per repository, given which repository
    /// each file came from. A file with no repository counts nowhere.
    pub fn per_repository(
        &self,
        repo_of: &std::collections::HashMap<String, String>,
    ) -> BTreeMap<String, RepositoryCounts> {
        let mut counts: BTreeMap<String, RepositoryCounts> = BTreeMap::new();
        for (node_id, n) in &self.decided {
            if let Some(repo) = repo_of.get(node_id) {
                let slot = &mut counts.entry(repo.clone()).or_default().specs;
                *slot = slot.saturating_add(*n);
            }
        }
        for (node_id, n) in &self.history {
            if let Some(repo) = repo_of.get(node_id) {
                let slot = &mut counts.entry(repo.clone()).or_default().history;
                *slot = slot.saturating_add(*n);
            }
        }
        for node_id in &self.doc_files {
            if let Some(repo) = repo_of.get(node_id) {
                counts.entry(repo.clone()).or_default().doc_files += 1;
            }
        }
        counts
    }
}

fn binding_from_row(row: document_binding::Model) -> Result<DocumentBinding> {
    // Read off the path before it moves: history is where a file sits.
    let history = is_history_path(&row.path);
    Ok(DocumentBinding {
        id: row.id,
        tenant_id: row.tenant_id,
        project_id: row.project_id,
        node_id: row.node_id,
        path: row.path,
        type_key: row.type_key,
        state: BindingState::parse(&row.state)
            .with_context(|| format!("unknown binding state: {}", row.state))?,
        confidence: row.confidence,
        source: row.source.as_deref().and_then(DetectionSource::parse),
        candidates: parse_candidates(&row.candidates),
        conforms: row.conforms,
        validation: serde_json::from_str(&row.validation).ok(),
        capabilities: serde_json::from_str(&row.capabilities).unwrap_or_default(),
        requirements: serde_json::from_str(&row.requirements).unwrap_or_default(),
        inferred_capabilities: serde_json::from_str(&row.inferred_capabilities).unwrap_or_default(),
        content_sha: row.content_sha,
        auto_confirmed: row.state == BindingState::Confirmed.as_str()
            && row.confirmed_by.as_deref() == Some(super::pipeline::CONFIRMED_BY_AUTO),
        history,
        created_at: rfc3339(row.created_at),
        updated_at: rfc3339(row.updated_at),
    })
}

impl DocumentsService {
    /// Classify ingested files against the workspace's effective type
    /// catalogue and record the result as bindings.
    ///
    /// A binding a person has already ruled on is never re-guessed: its type
    /// stands, and the run only refreshes conformance against the current
    /// content. Everything else is re-classified, so improving a type's
    /// template improves detection on the next run.
    pub async fn classify_ingested(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        files: Vec<IngestedFile>,
    ) -> Result<ClassifyOutcome> {
        let types = self.list_types(ctx, workspace_id).await?;
        // The vocabulary a file's functional requirements are read against
        // when its front matter declares no capability.
        let vocabulary = self.list_capabilities(ctx, workspace_id).await?;
        // The project's spec pipeline: whether, and from what confidence, a
        // proposed type is confirmed without a person (`super::pipeline`).
        // Only a project has the setting; a workspace-level scan proposes as
        // it always did.
        let settings = match project_id {
            Some(project) => Some(self.pipeline_settings(ctx, project).await),
            None => None,
        };
        // Every binding in scope, not a page of them: the run has to know
        // whether each file was already ruled on, and a page would silently
        // re-guess the rest.
        let (rows, _) = self
            .data
            .list_bindings(ctx, workspace_id, binding_scope(project_id), 0, None)
            .await?;
        let existing: BTreeMap<Uuid, document_binding::Model> =
            rows.into_iter().map(|row| (row.id, row)).collect();
        // The bindings Spec Quality has already given a `purpose` verdict.
        // One that never had one is analysed on the next sync even though its
        // text has not changed: otherwise a repository synced before the sync
        // started analysing would never get findings until somebody edited
        // each document. Only read when there is analysis to start.
        let analysed: std::collections::BTreeSet<Uuid> = if self.sync_analysis.is_some() {
            let ids: Vec<Uuid> = existing.keys().copied().collect();
            self.data
                .list_binding_analyses(ctx, workspace_id, &ids)
                .await?
                .into_iter()
                .filter(|a| a.detector == "purpose")
                .filter_map(|a| a.binding_id)
                .collect()
        } else {
            std::collections::BTreeSet::new()
        };

        // The project's own word on what its documents are: a CyPilot
        // registry among the files (`.cypilot/config/artifacts.toml`).
        let registry = Registry::from_files(
            files
                .iter()
                .filter(|f| super::cypilot::is_manifest(&f.path))
                .map(|f| (f.path.as_str(), f.content.as_str())),
        );

        let now = OffsetDateTime::now_utc();
        let mut written: Vec<document_binding::Model> = Vec::new();
        let mut not_documents = 0usize;
        let mut kept = 0usize;
        // For the analysis a sync starts: the typed documents it read, and the
        // ones among them whose text is new or different. Only typed ones,
        // because the detectors judge a document against its type. Collected
        // only when there is analysis to start, so a deployment without it
        // copies no text.
        let collect = self.sync_analysis.is_some();
        let mut changed: Vec<(
            quality::SpecDoc,
            studio_kit_ports::spec_quality::RecordSubject,
        )> = Vec::new();
        let mut typed: Vec<(
            quality::SpecDoc,
            studio_kit_ports::spec_quality::RecordSubject,
        )> = Vec::new();
        let mut never_analysed: Vec<(
            quality::SpecDoc,
            studio_kit_ports::spec_quality::RecordSubject,
        )> = Vec::new();

        for file in files {
            let id = binding_row_id(workspace_id, project_id, &file.node_id);
            let prior = existing.get(&id);
            let sha = content_digest(&file.content);

            // A binding that already has a better answer than this run can
            // produce keeps it; only its conformance is refreshed against what
            // the file says today.
            //
            // For a path that cannot hold a document only a person's answer is
            // better. The classifier's own (a front matter it took at its word,
            // a detector's guess) was given before the path was ruled out, and
            // keeping it would leave a kit's example ADR bound for good.
            let document_path = is_prose_path(&file.path);
            let keep = prior
                .and_then(|p| keep_existing_verdict_in(p, &registry))
                .filter(|_| document_path || prior.is_some_and(ruled_by_person))
                // A type the pipeline confirmed stands for the text it was
                // confirmed on. Text that changed is classified again, and
                // confirmed again only if it still scores high enough.
                .filter(|_| !prior.is_some_and(|p| auto_confirmed(p) && p.content_sha != sha));
            if keep.is_some() {
                kept += 1;
            }

            // A file whose path is not prose is not a document, and saying so
            // is the whole point of recording it.
            //
            // This used to `continue` instead, which left the file with no
            // binding at all — and the Specs screen calls a file with no
            // binding "not scanned". So the queue it opens on could never
            // empty: a repository of five thousand source files stayed five
            // thousand files "waiting to be scanned" however often it was,
            // and `not_a_document` only ever appeared when a person pressed
            // Reject by hand.
            //
            // A person's verdict still wins: `keep_existing_verdict` covers
            // `Manual`, so a file somebody declared a document stays one
            // whatever its extension.
            if !document_path {
                if let Some(state) = keep {
                    written.push(document_binding::Model {
                        id,
                        tenant_id: workspace_id,
                        project_id,
                        node_id: file.node_id,
                        path: file.path,
                        type_key: prior.and_then(|p| p.type_key.clone()),
                        state: state.as_str().to_string(),
                        confidence: prior.and_then(|p| p.confidence),
                        source: prior.and_then(|p| p.source.clone()),
                        candidates: prior
                            .map(|p| p.candidates.clone())
                            .unwrap_or_else(|| "[]".to_string()),
                        conforms: prior.and_then(|p| p.conforms),
                        validation: prior
                            .map(|p| p.validation.clone())
                            .unwrap_or_else(|| "{}".to_string()),
                        capabilities: prior
                            .map(|p| p.capabilities.clone())
                            .unwrap_or_else(|| "[]".to_string()),
                        requirements: prior
                            .map(|p| p.requirements.clone())
                            .unwrap_or_else(|| "[]".to_string()),
                        inferred_capabilities: prior
                            .map(|p| p.inferred_capabilities.clone())
                            .unwrap_or_else(|| "[]".to_string()),
                        content_sha: prior
                            .map(|p| p.content_sha.clone())
                            .unwrap_or_else(|| sha.clone()),
                        confirmed_by: prior.and_then(|p| p.confirmed_by.clone()),
                        created_at: prior.map(|p| p.created_at).unwrap_or(now),
                        updated_at: now,
                    });
                    continue;
                }
                not_documents += 1;
                written.push(document_binding::Model {
                    id,
                    tenant_id: workspace_id,
                    project_id,
                    node_id: file.node_id,
                    path: file.path,
                    type_key: None,
                    state: BindingState::NotADocument.as_str().to_string(),
                    confidence: None,
                    // Heuristic, not manual: nobody decided this, the path did.
                    // The distinction matters on the row, where a person's
                    // ruling and a scan's guess must not read the same.
                    source: Some(DetectionSource::Heuristic.as_str().to_string()),
                    candidates: "[]".to_string(),
                    conforms: None,
                    validation: "{}".to_string(),
                    capabilities: "[]".to_string(),
                    requirements: "[]".to_string(),
                    inferred_capabilities: "[]".to_string(),
                    content_sha: sha,
                    confirmed_by: None,
                    created_at: prior.map(|p| p.created_at).unwrap_or(now),
                    updated_at: now,
                });
                continue;
            }

            let (type_key, state, confidence, source, candidates, by_convention) = match keep {
                Some(state) => (
                    prior.and_then(|p| p.type_key.clone()),
                    state,
                    prior.and_then(|p| p.confidence),
                    prior.and_then(|p| p.source.as_deref().and_then(DetectionSource::parse)),
                    prior
                        .map(|p| parse_candidates(&p.candidates))
                        .unwrap_or_default(),
                    false,
                ),
                None => {
                    let c = classify_in(&file.path, &file.content, &types, &registry);
                    // A spec layout's plan or history: known, and not a spec.
                    // `heuristic`, like a path that is not prose, so it reads
                    // as the scan's call and the next scan reads it again.
                    let state = if c.not_a_spec {
                        BindingState::NotADocument
                    } else if c.type_key.is_some() {
                        BindingState::Detected
                    } else {
                        BindingState::Unknown
                    };
                    let confidence = c.type_key.as_ref().map(|_| c.confidence);
                    let source = if c.not_a_spec {
                        Some(DetectionSource::Heuristic)
                    } else {
                        c.type_key.as_ref().map(|_| c.source)
                    };
                    (
                        c.type_key,
                        state,
                        confidence,
                        source,
                        c.candidates,
                        c.by_convention,
                    )
                }
            };

            let report = report_for(&types, type_key.as_deref(), &file.content);
            // **A file that says what it is, and is what it says, is bound.**
            // A type declared in the front matter used to land in "Needs
            // review" like any guess, so a repository written to Studio's
            // own conventions still needed a person to confirm every file.
            // The declaration is the author's ruling; the template check is
            // the evidence it holds. Either one missing, it stays a proposal.
            let state = settle(state, source, report.as_ref().map(|r| r.conforms));
            // **A file a spec layout names is bound too.** The layout's
            // authors declared what lives there for every repository that
            // follows it, which is as explicit as a front matter, so it is
            // confirmed here, on every project, pipeline or not. The binding
            // says the layout did it (`convention`), so a person's word still
            // reads as theirs and the next sync reads the rule again.
            //
            // Unlike a front matter it does not wait on the template check: a
            // layout keeps its own headings, not the catalogue's, and the
            // check's result is kept on the binding (`conforms`) all the same.
            //
            // Otherwise a proposal the project trusts enough is confirmed
            // now, and the binding says it was the pipeline, not a person.
            let (state, confirmed_by) = if state == BindingState::Detected && by_convention {
                (
                    BindingState::Confirmed,
                    Some(super::pipeline::CONFIRMED_BY_CONVENTION.to_owned()),
                )
            } else if state == BindingState::Detected {
                super::pipeline::auto_settle(state, confidence, settings.as_ref())
            } else if keep.is_some() {
                (state, prior.and_then(|p| p.confirmed_by.clone()))
            } else {
                (state, None)
            };
            let capabilities = super::intake::declared_capabilities(&file.content);
            let requirements = reading::declared_requirements(&file.content);
            let inferred = inferred_for(&file.content, &vocabulary);
            // History (an OpenSpec archive) is a record of work already
            // done, not a document anybody brings up to today's template:
            // its check is not kept (a proposal archived years ago would
            // read as a failing spec), and a sync does not pay to analyse it.
            // The check above still settled a front matter's type.
            let history = is_history_path(&file.path);
            let report = report.filter(|_| !history);
            if collect
                && type_key.is_some()
                && state != BindingState::NotADocument
                && !history
                && !file.content.trim().is_empty()
            {
                let doc = quality::SpecDoc {
                    path: file.path.clone(),
                    text: file.content.clone(),
                    doc_type: type_key.clone(),
                };
                let subject = studio_kit_ports::spec_quality::RecordSubject {
                    node: file.node_id.clone(),
                    binding_id: Some(id),
                    document_id: None,
                };
                if prior.is_none_or(|p| p.content_sha != sha) {
                    changed.push((doc.clone(), subject.clone()));
                } else if !analysed.contains(&id) {
                    never_analysed.push((doc.clone(), subject.clone()));
                }
                typed.push((doc, subject));
            }
            written.push(document_binding::Model {
                id,
                tenant_id: workspace_id,
                project_id,
                node_id: file.node_id,
                path: file.path,
                type_key,
                state: state.as_str().to_string(),
                confidence,
                source: source.map(|s| s.as_str().to_string()),
                candidates: serde_json::to_string(&candidates)?,
                conforms: report.as_ref().map(|r| r.conforms),
                validation: match &report {
                    Some(r) => serde_json::to_string(r)?,
                    None => "{}".to_string(),
                },
                capabilities: serde_json::to_string(&capabilities)?,
                requirements: serde_json::to_string(&requirements)?,
                inferred_capabilities: serde_json::to_string(&inferred)?,
                content_sha: sha,
                confirmed_by,
                created_at: prior.map(|p| p.created_at).unwrap_or(now),
                updated_at: now,
            });
        }

        self.data.upsert_bindings(ctx, &written).await?;
        self.sources_changed(workspace_id);
        let bindings = written
            .into_iter()
            .map(binding_from_row)
            .collect::<Result<Vec<_>>>()?;
        let changed_documents = changed.len();
        // Changed documents first, then the ones never analysed, both inside
        // the one cap: a repository synced before analysis existed catches up
        // a batch per sync rather than in one sync of hours.
        changed.extend(never_analysed);
        let analyses_queued = self
            .analyze_synced(ctx, workspace_id, project_id, changed, typed)
            .await;
        Ok(ClassifyOutcome {
            bindings,
            not_documents,
            kept,
            changed_documents,
            analyses_queued,
        })
    }

    /// Effective bindings: workspace-level ones, plus the project's own when a
    /// project is named — the same inheritance documents use.
    pub async fn list_bindings(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        page: PageQuery,
    ) -> Result<(Vec<DocumentBinding>, u32)> {
        let (rows, total) = self
            .data
            .list_bindings(
                ctx,
                workspace_id,
                binding_scope(project_id),
                page.offset() as u64,
                Some(page.limit() as u64),
            )
            .await?;
        let bindings = rows
            .into_iter()
            .map(binding_from_row)
            .collect::<Result<Vec<_>>>()?;
        Ok((bindings, u32::try_from(total).unwrap_or(u32::MAX)))
    }

    /// The bindings a project sees at any of `paths` (see
    /// [`DocumentsRepo::list_bindings_at`]).
    pub async fn list_bindings_at(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        paths: &[String],
    ) -> Result<Vec<DocumentBinding>> {
        self.data
            .list_bindings_at(ctx, workspace_id, binding_scope(project_id), paths)
            .await?
            .into_iter()
            .map(binding_from_row)
            .collect()
    }

    /// Rule on a binding: accept the proposal, set a type outright, say the
    /// file is not a document, or put it back in the undecided queue.
    ///
    /// `content` is optional and only affects conformance: pass the file's
    /// current text to have the new type's template applied immediately, omit
    /// it to leave the last verdict (and its `content_sha`) alone.
    pub async fn decide_binding(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        id: Uuid,
        decision: BindingDecision,
    ) -> Result<DocumentBinding> {
        let mut row = self
            .data
            .get_binding(ctx, workspace_id, id)
            .await?
            .context("no such document binding")?;
        let types = self.list_types(ctx, workspace_id).await?;

        // Whatever a person decides, the pipeline's confirmation is over.
        row.confirmed_by = None;
        match decision.action {
            BindingAction::Confirm => {
                if row.type_key.is_none() {
                    bail!("nothing to confirm: this binding has no proposed type");
                }
                row.state = BindingState::Confirmed.as_str().to_string();
                row.confirmed_by = Some(super::pipeline::CONFIRMED_BY_PERSON.to_owned());
            }
            BindingAction::Set { type_key } => {
                if !types.iter().any(|t| t.key == type_key) {
                    bail!("unknown document type: {type_key}");
                }
                // A person's choice is `manual` and final; the Spec Quality
                // detector is one more opinion, so it stays `detected` and
                // still waits for someone to accept it.
                let source = decision.source.unwrap_or(DetectionSource::Manual);
                row.state = match source {
                    DetectionSource::Manual => BindingState::Manual,
                    _ => BindingState::Detected,
                }
                .as_str()
                .to_string();
                row.confidence = match source {
                    DetectionSource::Manual => Some(1.0),
                    _ => decision.confidence,
                };
                row.source = Some(source.as_str().to_string());
                row.type_key = Some(type_key);
            }
            BindingAction::Reject => {
                row.state = BindingState::NotADocument.as_str().to_string();
                row.type_key = None;
                row.confidence = None;
                row.source = Some(DetectionSource::Manual.as_str().to_string());
                row.conforms = None;
                row.validation = "{}".to_string();
            }
            BindingAction::Reset => {
                row.state = BindingState::Unknown.as_str().to_string();
                row.type_key = None;
                row.confidence = None;
                row.source = None;
                row.conforms = None;
                row.validation = "{}".to_string();
            }
        }

        if let Some(content) = decision.content {
            let report = report_for(&types, row.type_key.as_deref(), &content);
            row.conforms = report.as_ref().map(|r| r.conforms);
            row.validation = match &report {
                Some(r) => serde_json::to_string(r)?,
                None => "{}".to_string(),
            };
            row.content_sha = content_digest(&content);
        }
        row.updated_at = OffsetDateTime::now_utc();
        self.data.upsert_binding(ctx, row.clone()).await?;
        self.sources_changed(workspace_id);
        binding_from_row(row)
    }

    /// Accept the proposed type of every binding named, as
    /// [`Self::decide_binding`]'s `confirm` does one at a time — but only a
    /// proposal: a binding whose type is settled, or that has none, is
    /// skipped rather than refused, so one stale row does not cost the rest.
    ///
    /// `project_id` is the project the caller is confirming for: its own
    /// bindings and the workspace's it inherits qualify, another project's do
    /// not. The caller has authorized both tenants. The confirmed rows are
    /// written together, and conformance is left as it was: confirming keeps
    /// the type the last verdict was computed against.
    pub async fn confirm_proposed_types(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        ids: &[Uuid],
    ) -> Result<ConfirmedTypes> {
        let mut outcome = ConfirmedTypes::default();
        let mut rows = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let now = OffsetDateTime::now_utc();
        for &id in ids {
            if !seen.insert(id) {
                continue;
            }
            let Some(mut row) = self.data.get_binding(ctx, workspace_id, id).await? else {
                outcome.skipped.push((id, ConfirmSkip::NotFound));
                continue;
            };
            if let Some(skip) = confirm_skip(&row, project_id) {
                outcome.skipped.push((id, skip));
                continue;
            }
            row.state = BindingState::Confirmed.as_str().to_string();
            row.confirmed_by = Some(super::pipeline::CONFIRMED_BY_PERSON.to_owned());
            row.updated_at = now;
            rows.push(row);
        }
        if rows.is_empty() {
            return Ok(outcome);
        }
        self.data.upsert_bindings(ctx, &rows).await?;
        self.sources_changed(workspace_id);
        outcome.confirmed = rows
            .into_iter()
            .map(binding_from_row)
            .collect::<Result<_>>()?;
        Ok(outcome)
    }

    pub async fn delete_binding(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        id: Uuid,
    ) -> Result<bool> {
        let deleted = self.data.delete_binding(ctx, workspace_id, id).await;
        self.sources_changed(workspace_id);
        deleted
    }

    /// Delete the bindings of files a repository no longer has.
    ///
    /// Every binding goes, including one a person confirmed. That is not the
    /// verdict being overturned — `classify_ingested` still never re-guesses
    /// a ruling on a file that exists — it is the file being gone. A confirmed
    /// type for a path the repository does not have describes nothing, and
    /// keeping it is what left the Specs list showing documents that had been
    /// moved away weeks before. If the file comes back, the sync that finds it
    /// classifies it again from what it says.
    ///
    /// The ids are derived the way `classify_ingested` derives them, so this
    /// touches exactly the rows a sync in this scope wrote and never a
    /// workspace-level binding a project happens to inherit. The verdicts
    /// about each binding go with it (see [`DocumentsRepo::delete_bindings`]).
    pub async fn forget_ingested(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        node_ids: &[String],
    ) -> Result<usize> {
        let ids: Vec<Uuid> = node_ids
            .iter()
            .map(|node| binding_row_id(workspace_id, project_id, node))
            .collect();
        let deleted = self.data.delete_bindings(ctx, workspace_id, &ids).await?;
        self.sources_changed(workspace_id);
        Ok(usize::try_from(deleted).unwrap_or(usize::MAX))
    }

    /// Move this scope's bindings whose file node is gone onto the file that
    /// now has their path (see [`DocumentClassifier::adopt_ingested`]).
    ///
    /// A binding's row id is derived from its node id, so a move is a new row
    /// with every field of the old one (the type, the state a person settled,
    /// the last validation) and the old row deleted. The verdicts about the
    /// old row are copied onto the new one first, because deleting it takes
    /// them with it.
    pub async fn adopt_ingested(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        alive: &std::collections::HashSet<String>,
        by_path: &std::collections::HashMap<String, String>,
    ) -> Result<usize> {
        if by_path.is_empty() {
            return Ok(0);
        }
        let (bindings, _) = self
            .data
            .list_bindings(ctx, workspace_id, binding_scope(project_id), 0, None)
            .await?;
        let own: Vec<document_binding::Model> = bindings
            .into_iter()
            .filter(|b| b.project_id == project_id)
            .collect();
        let moves = plan_adoption(&own, alive, by_path);
        if moves.is_empty() {
            return Ok(0);
        }
        let old_ids: Vec<Uuid> = moves.iter().map(|(b, _)| b.id).collect();
        let mut new_id_of: BTreeMap<Uuid, Uuid> = BTreeMap::new();
        let moved: Vec<document_binding::Model> = moves
            .into_iter()
            .map(|(b, node)| {
                let mut m = b.clone();
                m.id = binding_row_id(workspace_id, project_id, &node);
                m.node_id = node;
                new_id_of.insert(b.id, m.id);
                m
            })
            .collect();
        self.data.upsert_bindings(ctx, &moved).await?;
        let verdicts = self
            .data
            .list_binding_analyses(ctx, workspace_id, &old_ids)
            .await?;
        for mut v in verdicts {
            let Some(new_binding) = v.binding_id.and_then(|old| new_id_of.get(&old).copied())
            else {
                continue;
            };
            v.id = analysis_row_id(new_binding, &v.detector);
            v.binding_id = Some(new_binding);
            self.data.upsert_analysis(ctx, v).await?;
        }
        self.data
            .delete_bindings(ctx, workspace_id, &old_ids)
            .await?;
        self.sources_changed(workspace_id);
        Ok(moved.len())
    }
}

/// Which of `bindings` move, and to which node: a binding whose node is not
/// `alive` (no file of the scope has its id any more) goes to the node that
/// `by_path` gives its path, when that node has no binding of its own yet.
///
/// A node that already has one keeps it: two bindings of one file would be
/// two answers to "what is this file", and the one recorded against the file
/// that exists is the current answer.
fn plan_adoption(
    bindings: &[document_binding::Model],
    alive: &std::collections::HashSet<String>,
    by_path: &std::collections::HashMap<String, String>,
) -> Vec<(document_binding::Model, String)> {
    let mut taken: std::collections::HashSet<&str> =
        bindings.iter().map(|b| b.node_id.as_str()).collect();
    let mut moves = Vec::new();
    for b in bindings {
        if alive.contains(&b.node_id) {
            continue;
        }
        let Some(node) = by_path.get(&b.path) else {
            continue;
        };
        if node == &b.node_id || !taken.insert(node.as_str()) {
            continue;
        }
        moves.push((b.clone(), node.clone()));
    }
    moves
}

/// One row per path, the first. Two sources of one project can hold the same
/// path (a repository and its fork): each has its own binding, while the
/// checkout listing keeps one text per path. That text is read once; the
/// other bindings of the path are neither read again nor unread, or the
/// model would say "the server's copy of the repository is missing" of a
/// document it just read, and show its last reading a second time.
fn once_per_path<T>(rows: Vec<T>, path: impl Fn(&T) -> &str) -> Vec<T> {
    let mut seen = std::collections::HashSet::new();
    rows.into_iter()
        .filter(|row| seen.insert(path(row).to_owned()))
        .collect()
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

fn normalize_key(key: &str) -> Result<String> {
    let key = key.trim().to_ascii_lowercase();
    if key.is_empty()
        || key.len() > 80
        || !key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        bail!("type key must be lowercase letters, digits, underscores or hyphens");
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    //! The catalogue overlay, which is where ADR-0014 section 4 actually lives.
    //!
    //! No database and no account-management: `overlay` takes the chain and the
    //! rows, so every rule about which level wins can be stated as an example.

    use super::*;
    use crate::documents::model::{Rules, TemplateSpec};
    use crate::documents::repo::stage_row_id;

    /// Where the checkout is looked for, and in what order.
    ///
    /// The project first: `repos` is recorded against whichever tenant the
    /// portal was calling a workspace when the source was connected, and for a
    /// project created under a workspace that is the project's own tenant.
    /// Reading the parent instead finds no sources and reports, wrongly, that
    /// nothing can be analysed.
    #[test]
    fn the_checkout_is_looked_for_in_the_project_before_the_workspace() {
        let ws = Uuid::from_u128(0x9999_0000_0000_4000_8000_0000_0000_0001);
        let proj = Uuid::from_u128(0x9999_0000_0000_4000_8000_0000_0000_0002);
        assert_eq!(
            checkout_tenants([Some(proj), None].into_iter(), Some(proj), ws),
            vec![proj, ws],
        );
    }

    #[test]
    fn a_workspace_level_binding_still_reaches_the_workspace() {
        let ws = Uuid::from_u128(0x9999_0000_0000_4000_8000_0000_0000_0001);
        assert_eq!(checkout_tenants([None].into_iter(), None, ws), vec![ws]);
    }

    /// Every tenant once, in the order it was first named: the same clone read
    /// twice is a repository read twice.
    #[test]
    fn a_tenant_named_twice_is_read_once() {
        let ws = Uuid::from_u128(0x9999_0000_0000_4000_8000_0000_0000_0001);
        let proj = Uuid::from_u128(0x9999_0000_0000_4000_8000_0000_0000_0002);
        assert_eq!(
            checkout_tenants(
                [Some(proj), Some(proj), Some(ws)].into_iter(),
                Some(proj),
                ws
            ),
            vec![proj, ws],
        );
    }

    const ORG: Uuid = Uuid::from_u128(0x1111_1111_1111_4111_8111_1111_1111_1111);
    const WS: Uuid = Uuid::from_u128(0x2222_2222_2222_4222_8222_2222_2222_2222);

    fn row(tenant: Uuid, key: &str, name: &str, hidden: bool) -> doc_type::Model {
        let now = OffsetDateTime::now_utc();
        doc_type::Model {
            id: type_row_id(tenant, key),
            tenant_id: tenant,
            key: key.to_string(),
            name: name.to_string(),
            description: String::new(),
            gts_type_id: TYPE_GTS_ID.to_string(),
            template: serde_json::to_string(&TemplateSpec {
                body: String::new(),
                sections: Vec::new(),
                rules: Rules::default(),
                questionnaire: Vec::new(),
                review: None,
            })
            .expect("template serialises"),
            hidden,
            created_at: now,
            updated_at: now,
        }
    }

    fn find<'a>(types: &'a [DocumentType], key: &str) -> Option<&'a DocumentType> {
        types.iter().find(|t| t.key == key)
    }

    /// The conversion `resolve_types` does, minus the database.
    fn resolve(
        chain: &[Uuid],
        rows: &[doc_type::Model],
        workspace_id: Option<Uuid>,
    ) -> Vec<DocumentType> {
        let entries = rows
            .iter()
            .map(|r| {
                (
                    r.tenant_id,
                    type_from_row(r.clone(), workspace_id).expect("row converts"),
                )
            })
            .collect();
        overlay(builtin_types(), chain, entries)
    }

    #[test]
    fn a_builtin_is_visible_with_no_rows_at_all() {
        let types = resolve(&[ORG, WS], &[], Some(WS));
        assert_eq!(
            find(&types, "prd").map(|t| t.owner.clone()),
            Some(Owner::Builtin)
        );
    }

    #[test]
    fn an_organization_entry_replaces_a_builtin_for_every_workspace_under_it() {
        let rows = [row(ORG, "prd", "House PRD", false)];
        let types = resolve(&[ORG, WS], &rows, Some(WS));
        let prd = find(&types, "prd").expect("prd survives");
        assert_eq!(prd.name, "House PRD");
        assert_eq!(prd.owner, Owner::Organization { tenant_id: ORG });
    }

    #[test]
    fn a_workspace_entry_wins_over_the_organization() {
        let rows = [
            row(ORG, "prd", "House PRD", false),
            row(WS, "prd", "This team's PRD", false),
        ];
        let types = resolve(&[ORG, WS], &rows, Some(WS));
        let prd = find(&types, "prd").expect("prd survives");
        assert_eq!(prd.name, "This team's PRD");
        assert_eq!(prd.owner, Owner::Workspace { tenant_id: WS });
    }

    #[test]
    fn the_workspace_still_wins_when_the_query_returns_it_first() {
        // The rows arrive from one `IN` query that says nothing about order.
        // The overlay sorts by the chain, so this is not luck.
        let rows = [
            row(WS, "prd", "This team's PRD", false),
            row(ORG, "prd", "House PRD", false),
        ];
        let types = resolve(&[ORG, WS], &rows, Some(WS));
        assert_eq!(
            find(&types, "prd").map(|t| t.name.as_str()),
            Some("This team's PRD")
        );
    }

    #[test]
    fn an_organization_tombstone_removes_a_builtin() {
        let rows = [row(ORG, "adr", "unused", true)];
        let types = resolve(&[ORG, WS], &rows, Some(WS));
        assert!(find(&types, "adr").is_none());
        // and only that one
        assert!(find(&types, "prd").is_some());
    }

    #[test]
    fn a_workspace_tombstone_removes_what_the_organization_published() {
        let rows = [
            row(ORG, "house_brief", "House brief", false),
            row(WS, "house_brief", "unused", true),
        ];
        let types = resolve(&[ORG, WS], &rows, Some(WS));
        assert!(find(&types, "house_brief").is_none());
    }

    #[test]
    fn a_workspace_can_bring_back_what_the_organization_hid() {
        // Hiding is an override, so it is reversible from below: the workspace
        // overrides the tombstone the way it would override anything else.
        let rows = [
            row(ORG, "adr", "unused", true),
            row(WS, "adr", "We do use ADRs", false),
        ];
        let types = resolve(&[ORG, WS], &rows, Some(WS));
        let adr = find(&types, "adr").expect("adr is back");
        assert_eq!(adr.name, "We do use ADRs");
        assert_eq!(adr.owner, Owner::Workspace { tenant_id: WS });
    }

    #[test]
    fn a_workspace_with_no_organization_sees_only_its_own_level() {
        // A workspace directly under the platform root has a one-link chain.
        let rows = [
            row(ORG, "prd", "House PRD", false),
            row(WS, "prd", "This team's PRD", false),
        ];
        let types = resolve(&[WS], &rows, Some(WS));
        assert_eq!(
            find(&types, "prd").map(|t| t.name.as_str()),
            Some("This team's PRD")
        );
    }

    #[test]
    fn the_organizations_own_view_labels_every_row_as_its_own() {
        // `workspace_id = None` is the editing view: nothing here belongs to a
        // workspace, so a row must not be labelled as one.
        let rows = [row(ORG, "prd", "House PRD", false)];
        let types = resolve(&[ORG], &rows, None);
        assert_eq!(
            find(&types, "prd").map(|t| t.owner.clone()),
            Some(Owner::Organization { tenant_id: ORG })
        );
    }
    // -- stages --------------------------------------------------------------

    fn stage_row(tenant: Uuid, key: &str, label: &str, ordinal: i32, hidden: bool) -> stage::Model {
        let now = OffsetDateTime::now_utc();
        stage::Model {
            id: stage_row_id(tenant, key),
            tenant_id: tenant,
            key: key.to_string(),
            label: label.to_string(),
            required: false,
            ordinal,
            requires: "[]".to_string(),
            gates: "[]".to_string(),
            checks: "[]".to_string(),
            hidden,
            created_at: now,
            updated_at: now,
        }
    }

    /// The conversion and the sort `resolve_stages` does, minus the database.
    fn resolve_stages_of(
        chain: &[Uuid],
        rows: &[stage::Model],
        workspace_id: Option<Uuid>,
    ) -> Vec<Stage> {
        let entries = rows
            .iter()
            .map(|r| {
                (
                    r.tenant_id,
                    stage_from_row(r.clone(), workspace_id).expect("row converts"),
                )
            })
            .collect();
        let mut stages = overlay(builtin_stages(), chain, entries);
        stages.sort_by(|a, b| (a.position, &a.key).cmp(&(b.position, &b.key)));
        stages
    }

    fn keys(stages: &[Stage]) -> Vec<&str> {
        stages.iter().map(|s| s.key.as_str()).collect()
    }

    #[test]
    fn the_platform_journey_comes_back_in_order_not_alphabetically() {
        // `overlay` returns key order; stages are a sequence, so the sort is
        // what makes this list mean anything. Alphabetically `architecture`
        // would come first and `intent` fifth.
        let stages = resolve_stages_of(&[ORG, WS], &[], Some(WS));
        assert_eq!(
            keys(&stages),
            vec![
                "intent",
                "brd",
                "prd",
                "prd_spec",
                "architecture",
                "ui_design",
                "user_stories",
                "code",
                "testing",
                "review"
            ]
        );
    }

    #[test]
    fn intent_is_the_one_required_stage_the_platform_ships() {
        let stages = resolve_stages_of(&[WS], &[], Some(WS));
        let required: Vec<&str> = stages
            .iter()
            .filter(|s| s.required)
            .map(|s| s.key.as_str())
            .collect();
        assert_eq!(required, vec!["intent"]);
    }

    #[test]
    fn an_organization_can_insert_a_stage_between_two_built_ins() {
        // Built-in positions are spaced by ten precisely so this needs no
        // renumbering of anything the organization does not own.
        let rows = [stage_row(ORG, "discovery", "Discovery", 15, false)];
        let stages = resolve_stages_of(&[ORG, WS], &rows, Some(WS));
        let seen = keys(&stages);
        let at = seen
            .iter()
            .position(|k| *k == "discovery")
            .expect("inserted");
        assert_eq!(seen[at - 1], "intent", "after intent (position 10)");
        assert_eq!(seen[at + 1], "brd", "before brd (position 20)");
    }

    #[test]
    fn a_workspace_tombstone_drops_a_stage_the_platform_ships() {
        let rows = [stage_row(WS, "testing", "unused", 0, true)];
        let stages = resolve_stages_of(&[ORG, WS], &rows, Some(WS));
        assert!(!keys(&stages).contains(&"testing"));
        assert!(keys(&stages).contains(&"intent"));
    }

    #[test]
    fn a_workspace_relabelling_a_stage_keeps_its_place() {
        // Overriding replaces the whole entry, so a caller that forgets the
        // position moves the stage. This one keeps it, and the test says so.
        let rows = [stage_row(WS, "prd", "Product Requirements", 30, false)];
        let stages = resolve_stages_of(&[ORG, WS], &rows, Some(WS));
        let prd = stages.iter().find(|s| s.key == "prd").expect("prd");
        assert_eq!(prd.label, "Product Requirements");
        assert_eq!(keys(&stages)[2], "prd", "still third");
        assert_eq!(prd.owner, Owner::Workspace { tenant_id: WS });
    }

    #[test]
    fn a_stage_carries_the_document_types_it_requires() {
        let mut row = stage_row(ORG, "prd", "PRD", 30, false);
        row.requires = "[\"prd\",\"design\"]".to_string();
        let stages = resolve_stages_of(&[ORG, WS], &[row], Some(WS));
        let prd = stages.iter().find(|s| s.key == "prd").expect("prd");
        assert_eq!(prd.requires, vec!["prd", "design"]);
    }
    // -- capabilities --------------------------------------------------------

    fn cap_row(tenant: Uuid, key: &str, label: &str, hidden: bool) -> capability::Model {
        let now = OffsetDateTime::now_utc();
        capability::Model {
            id: capability_row_id(tenant, key),
            tenant_id: tenant,
            key: key.to_string(),
            label: label.to_string(),
            terms: "[\"custom\"]".to_string(),
            contracts: "[]".to_string(),
            nonfunctional: false,
            hidden,
            created_at: now,
            updated_at: now,
        }
    }

    fn resolve_caps(
        chain: &[Uuid],
        rows: &[capability::Model],
        workspace_id: Option<Uuid>,
    ) -> Vec<Capability> {
        let entries = rows
            .iter()
            .map(|r| {
                (
                    r.tenant_id,
                    capability_from_row(r.clone(), workspace_id).expect("row converts"),
                )
            })
            .collect();
        overlay(builtin_capabilities(), chain, entries)
    }

    #[test]
    fn every_capability_a_builtin_questionnaire_seeds_is_in_the_catalogue() {
        // The bug this catches, and it was real: the App Spec's first question
        // seeds `domain`, which the prototype's CAP_KEYWORDS table never had, so
        // every App Spec produced a tag the matcher could only score against its
        // own name. A questionnaire and a vocabulary that disagree are worse
        // than either being empty.
        let known: std::collections::BTreeSet<String> =
            builtin_capabilities().into_iter().map(|c| c.key).collect();
        let mut missing: Vec<String> = Vec::new();
        let mut checked = 0usize;
        for ty in builtin_types() {
            for q in &ty.template.questionnaire {
                if let Some(cap) = &q.capability {
                    checked += 1;
                    if !known.contains(cap) {
                        missing.push(format!("{}:{} seeds `{cap}`", ty.key, q.id));
                    }
                }
            }
        }
        assert!(
            checked > 0,
            "no built-in question seeds a capability -- this test would pass vacuously"
        );
        assert!(
            missing.is_empty(),
            "capabilities with no catalogue entry: {missing:?}"
        );
    }

    #[test]
    fn a_capability_carries_the_terms_that_find_a_component() {
        let caps = resolve_caps(&[WS], &[], Some(WS));
        let auth = caps.iter().find(|c| c.key == "auth").expect("auth");
        assert!(auth.terms.contains(&"keycloak".to_string()));
        assert_eq!(auth.owner, Owner::Builtin);
    }

    #[test]
    fn a_workspace_can_retune_a_capabilitys_terms() {
        let rows = [cap_row(WS, "auth", "Sign-in", false)];
        let caps = resolve_caps(&[ORG, WS], &rows, Some(WS));
        let auth = caps.iter().find(|c| c.key == "auth").expect("auth");
        assert_eq!(auth.label, "Sign-in");
        assert_eq!(auth.terms, vec!["custom"]);
        assert_eq!(auth.owner, Owner::Workspace { tenant_id: WS });
    }

    #[test]
    fn an_organization_tombstone_drops_a_capability_from_the_vocabulary() {
        let rows = [cap_row(ORG, "billing", "unused", true)];
        let caps = resolve_caps(&[ORG, WS], &rows, Some(WS));
        assert!(!caps.iter().any(|c| c.key == "billing"));
        assert!(caps.iter().any(|c| c.key == "auth"));
    }
    // -- the stage gate ------------------------------------------------------

    const DOC: Uuid = Uuid::from_u128(0x3333_3333_3333_4333_8333_3333_3333_3333);
    const BINDING: Uuid = Uuid::from_u128(0x4444_4444_4444_4444_8444_4444_4444_4444);

    fn stage_with(requires: &[&str], gates: &[&str]) -> Stage {
        Stage {
            key: "prd".to_string(),
            label: "PRD".to_string(),
            required: false,
            position: 30,
            requires: requires.iter().map(|k| (*k).to_string()).collect(),
            gates: gates.iter().map(|k| (*k).to_string()).collect(),
            checks: Vec::new(),
            owner: Owner::Builtin,
            hidden: false,
        }
    }

    fn doc(type_key: &str, conforms: bool) -> Document {
        Document {
            id: DOC,
            tenant_id: WS,
            project_id: None,
            type_key: type_key.to_string(),
            title: "A PRD".to_string(),
            content: String::new(),
            status: DocStatus::Draft,
            conforms,
            capabilities: Vec::new(),
            requirements: Vec::new(),
            inferred_capabilities: Vec::new(),
            created_by: "someone".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    /// A verdict recorded against the bound repository file, not against a
    /// document Studio holds.
    fn binding_verdict(detector: &str, state: &str) -> analysis::Model {
        let mut row = verdict(detector, state);
        row.id = analysis_row_id(BINDING, detector);
        row.document_id = None;
        row.binding_id = Some(BINDING);
        row
    }

    fn verdict(detector: &str, state: &str) -> analysis::Model {
        let now = OffsetDateTime::now_utc();
        analysis::Model {
            id: analysis_row_id(DOC, detector),
            tenant_id: WS,
            document_id: Some(DOC),
            binding_id: None,
            detector: detector.to_string(),
            state: state.to_string(),
            task_id: None,
            summary: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn a_stage_that_requires_nothing_is_complete() {
        let status = evaluate_stage(stage_with(&[], &[]), &[], &[], &[], &[]);
        assert!(status.complete);
        assert!(status.requirements.is_empty());
    }

    #[test]
    fn a_missing_document_is_reported_once_not_as_four_failing_detectors() {
        // `present: false` is the fact that matters; listing every gate as
        // outstanding on top of it would bury it.
        let status = evaluate_stage(stage_with(&["prd"], &["bloat", "leak"]), &[], &[], &[], &[]);
        assert!(!status.complete);
        let req = &status.requirements[0];
        assert!(!req.present);
        assert!(req.analyses_outstanding.is_empty());
    }

    #[test]
    fn a_document_that_does_not_conform_does_not_complete_its_stage() {
        let status = evaluate_stage(
            stage_with(&["prd"], &[]),
            &[doc("prd", false)],
            &[],
            &[],
            &[],
        );
        assert!(!status.complete);
        assert!(status.requirements[0].present);
        assert!(!status.requirements[0].conforms);
    }

    #[test]
    fn structure_alone_completes_a_stage_that_gates_nothing() {
        let status = evaluate_stage(
            stage_with(&["prd"], &[]),
            &[doc("prd", true)],
            &[],
            &[],
            &[],
        );
        assert!(status.complete);
    }

    #[test]
    fn a_gate_with_no_verdict_stays_shut() {
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat"]),
            &[doc("prd", true)],
            &[],
            &[],
            &[],
        );
        assert!(!status.complete);
        assert_eq!(status.requirements[0].analyses_outstanding, vec!["bloat"]);
    }

    #[test]
    fn a_failed_or_pending_verdict_keeps_the_gate_shut() {
        for state in ["failed", "pending"] {
            let status = evaluate_stage(
                stage_with(&["prd"], &["bloat"]),
                &[doc("prd", true)],
                &[],
                &[verdict("bloat", state)],
                &[],
            );
            assert!(!status.complete, "{state} should not open the gate");
        }
    }

    #[test]
    fn a_state_this_build_does_not_recognise_keeps_the_gate_shut() {
        // Written by something newer. Opening on a value we cannot interpret
        // would be the one failure mode a gate must not have.
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat"]),
            &[doc("prd", true)],
            &[],
            &[verdict("bloat", "inconclusive")],
            &[],
        );
        assert!(!status.complete);
    }

    #[test]
    fn a_passed_verdict_opens_the_gate() {
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat"]),
            &[doc("prd", true)],
            &[],
            &[verdict("bloat", "passed")],
            &[],
        );
        assert!(status.complete, "{:?}", status.requirements);
    }

    #[test]
    fn a_verdict_for_another_detector_does_not_open_this_gate() {
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat"]),
            &[doc("prd", true)],
            &[],
            &[verdict("leak", "passed")],
            &[],
        );
        assert!(!status.complete);
        assert_eq!(status.requirements[0].analyses_outstanding, vec!["bloat"]);
    }

    #[test]
    fn a_declared_type_that_conforms_binds_and_nothing_else_does() {
        use BindingState::{Confirmed, Detected, Unknown};
        let fm = Some(DetectionSource::FrontMatter);
        let guess = Some(DetectionSource::Heuristic);
        assert_eq!(settle(Detected, fm, Some(true)), Confirmed);
        // Declared, but the content does not hold the template up.
        assert_eq!(settle(Detected, fm, Some(false)), Detected);
        // Conforms, but only because the classifier guessed so.
        assert_eq!(settle(Detected, guess, Some(true)), Detected);
        assert_eq!(settle(Unknown, None, None), Unknown);
    }

    /// The domain model reads the project's documentation: what the Specs
    /// tab lists as Bound, never a detector's guess waiting in Needs review.
    #[test]
    fn the_domain_model_reads_only_documents_whose_type_a_person_settled() {
        use BindingState::*;
        assert!(Confirmed.is_typed());
        assert!(Manual.is_typed());
        for guess in [Detected, Unknown, NotADocument] {
            assert!(!guess.is_typed(), "{guess:?}");
        }
    }

    fn review_of(version: &str, state: &str, approved_by: &[&str]) -> Review {
        let request = crate::documents::entity::review_request::Model {
            id: Uuid::from_u128(0xfeed),
            tenant_id: WS,
            project_id: WS,
            subject_kind: "binding".to_string(),
            subject_id: BINDING,
            type_key: Some("prd".to_string()),
            title: "prd.md".to_string(),
            version: version.to_string(),
            requested_by: "req".to_string(),
            requested_by_name: None,
            reviewers: serde_json::json!([{ "person": "ann", "name": "Ann", "required": true }]),
            due_at: None,
            state: state.to_string(),
            created_at: OffsetDateTime::UNIX_EPOCH,
            reviewed_text: None,
            stakeholders: serde_json::json!([]),
            rules_snapshot: None,
        };
        let verdicts = approved_by
            .iter()
            .map(|who| crate::documents::entity::approval::Model {
                id: Uuid::new_v4(),
                tenant_id: WS,
                project_id: WS,
                request_id: request.id,
                subject_id: BINDING,
                version: version.to_string(),
                approver: (*who).to_string(),
                approver_name: None,
                verdict: "approved".to_string(),
                security: false,
                note: None,
                checks: serde_json::json!([]),
                decided_at: OffsetDateTime::UNIX_EPOCH,
            })
            .collect();
        Review { request, verdicts }
    }

    /// #731: an approval of `sha-1` does not hold once the file is `sha-2`.
    #[test]
    fn an_approval_of_an_earlier_version_does_not_open_the_stage() {
        let mut file = bound("prd", BindingState::Confirmed, Some(true));
        file.content_sha = "sha-1".to_string();
        let stage = |file: &_| {
            evaluate_stage(
                stage_with(&["prd"], &[]),
                &[],
                std::slice::from_ref(file),
                &[],
                &[],
            )
        };
        let approved = [review_of("sha-1", "approved", &["ann"])];
        let now = gate_on_approvals(stage(&file), &[], std::slice::from_ref(&file), &approved);
        assert!(now.complete, "{now:?}");

        file.content_sha = "sha-2".to_string();
        let later = gate_on_approvals(stage(&file), &[], std::slice::from_ref(&file), &approved);
        assert_eq!(later.requirements[0].approvals_outstanding, ["Ann"]);
        assert!(!later.complete);
    }

    /// A level lowered mid-review does not lower the bar, and a required
    /// stakeholder nobody approved for holds the stage like a reviewer.
    #[test]
    fn a_review_keeps_the_maturity_it_started_at_and_waits_on_silent_stakeholders() {
        let mut file = bound("prd", BindingState::Confirmed, Some(true));
        file.content_sha = "sha-1".to_string();
        file.validation = Some(ValidationReport {
            conforms: true,
            sections: Vec::new(),
            issues: Vec::new(),
            maturity: Some("experimental".to_string()),
            open: Vec::new(),
        });
        let stage = |file: &_| {
            evaluate_stage(
                stage_with(&["prd"], &[]),
                &[],
                std::slice::from_ref(file),
                &[],
                &[],
            )
        };
        let mut asked = review_of("sha-1", "open", &[]);
        asked.request.reviewed_text = Some("---\nmaturity: stable\n---\n# PRD\n".to_string());
        let held = gate_on_approvals(
            stage(&file),
            &[],
            std::slice::from_ref(&file),
            std::slice::from_ref(&asked),
        );
        assert_eq!(
            held.requirements[0].approvals_outstanding,
            ["Ann"],
            "{held:?}"
        );

        let mut approved = review_of("sha-1", "approved", &["ann"]);
        approved.request.stakeholders = serde_json::json!(["Virtuozzo"]);
        file.validation = None;
        let waits = gate_on_approvals(stage(&file), &[], std::slice::from_ref(&file), &[approved]);
        assert_eq!(waits.requirements[0].approvals_outstanding, ["Virtuozzo"]);
        assert!(!waits.complete);
    }

    /// gears-rust #5275: below stable a review is advice, and only a security
    /// concern holds the stage.
    #[test]
    fn an_experimental_document_waits_only_on_a_security_concern() {
        let mut file = bound("prd", BindingState::Confirmed, Some(true));
        file.content_sha = "sha-1".to_string();
        file.validation = Some(ValidationReport {
            conforms: true,
            sections: Vec::new(),
            issues: Vec::new(),
            maturity: Some("experimental".to_string()),
            open: Vec::new(),
        });
        let stage = |file: &_| {
            evaluate_stage(
                stage_with(&["prd"], &[]),
                &[],
                std::slice::from_ref(file),
                &[],
                &[],
            )
        };
        // Ann has not answered: a stable PRD would wait on her.
        let asked = [review_of("sha-1", "open", &[])];
        let advice = gate_on_approvals(stage(&file), &[], std::slice::from_ref(&file), &asked);
        assert!(advice.complete, "{advice:?}");

        let mut concern = review_of("sha-1", "open", &["ann"]);
        concern.verdicts[0].verdict = "changes_requested".to_string();
        concern.verdicts[0].security = true;
        let held = gate_on_approvals(
            stage(&file),
            &[],
            std::slice::from_ref(&file),
            std::slice::from_ref(&concern),
        );
        assert_eq!(held.requirements[0].approvals_outstanding, ["Ann"]);
        assert!(!held.complete);

        // Declared stable, the same unanswered request holds it as before.
        file.validation.as_mut().expect("validation").maturity = Some("stable".to_string());
        let gate = gate_on_approvals(stage(&file), &[], std::slice::from_ref(&file), &asked);
        assert_eq!(gate.requirements[0].approvals_outstanding, ["Ann"]);
    }

    #[test]
    fn a_remark_keeps_only_a_web_link_to_where_it_came_from() {
        let keep = |u: &str| safe_source_url(Some(u.to_string()));
        assert_eq!(
            keep(" https://github.com/o/r/pull/1#x "),
            Some("https://github.com/o/r/pull/1#x".to_string())
        );
        assert!(keep("http://example.com/a").is_some());
        for bad in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,x",
            "//evil.example",
            "",
            "https://x/\nset-cookie",
        ] {
            assert_eq!(keep(bad), None, "{bad:?}");
        }
        assert_eq!(
            keep(&format!("https://x/{}", "a".repeat(SOURCE_URL_MAX))),
            None
        );
        assert_eq!(safe_source_url(None), None);
    }

    #[test]
    fn a_review_is_asked_only_about_the_projects_own_document_or_the_workspaces() {
        let project = Uuid::from_u128(0xa);
        assert!(subject_in_project(Some(project), project));
        assert!(subject_in_project(None, project));
        assert!(!subject_in_project(Some(Uuid::from_u128(0xb)), project));
    }

    fn bound(type_key: &str, state: BindingState, conforms: Option<bool>) -> DocumentBinding {
        DocumentBinding {
            id: BINDING,
            tenant_id: WS,
            project_id: None,
            node_id: "node".to_string(),
            path: "docs/prd.md".to_string(),
            type_key: Some(type_key.to_string()),
            state,
            confidence: Some(0.8),
            source: Some(DetectionSource::Heuristic),
            candidates: Vec::new(),
            conforms,
            validation: None,
            capabilities: Vec::new(),
            requirements: Vec::new(),
            inferred_capabilities: Vec::new(),
            content_sha: String::new(),
            auto_confirmed: false,
            history: false,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    /// An archived proposal is history, not the project's PRD.
    #[test]
    fn history_does_not_satisfy_a_required_type() {
        let mut archived = bound("prd", BindingState::Confirmed, Some(true));
        archived.history = true;
        let status = evaluate_stage(stage_with(&["prd"], &[]), &[], &[archived], &[], &[]);
        assert!(!status.requirements[0].present);
        assert!(!status.complete);
    }

    /// A project whose PRD has always lived in its repository has a PRD.
    #[test]
    fn a_confirmed_binding_satisfies_a_required_type() {
        let status = evaluate_stage(
            stage_with(&["prd"], &[]),
            &[],
            &[bound("prd", BindingState::Confirmed, Some(true))],
            &[],
            &[],
        );
        assert!(status.requirements[0].present);
        assert!(status.requirements[0].conforms);
        assert!(status.complete);
    }

    #[test]
    fn a_binding_a_person_chose_counts_the_same_as_one_they_accepted() {
        let status = evaluate_stage(
            stage_with(&["prd"], &[]),
            &[],
            &[bound("prd", BindingState::Manual, Some(true))],
            &[],
            &[],
        );
        assert!(status.complete);
    }

    /// The classifier's own proposal is not a claim the project can make.
    #[test]
    fn an_unreviewed_proposal_does_not_open_a_stage() {
        for state in [
            BindingState::Detected,
            BindingState::Unknown,
            BindingState::NotADocument,
        ] {
            let status = evaluate_stage(
                stage_with(&["prd"], &[]),
                &[],
                &[bound("prd", state, Some(true))],
                &[],
                &[],
            );
            assert!(
                !status.requirements[0].present,
                "{state:?} must not satisfy a requirement"
            );
        }
    }

    #[test]
    fn a_bound_file_that_fails_its_checklist_does_not_complete_the_stage() {
        let status = evaluate_stage(
            stage_with(&["prd"], &[]),
            &[],
            &[bound("prd", BindingState::Confirmed, Some(false))],
            &[],
            &[],
        );
        assert!(status.requirements[0].present);
        assert!(!status.requirements[0].conforms);
        assert!(!status.complete);
    }

    /// A repository file carries no detector verdicts yet, so a gated stage
    /// stays shut on one — but it says which gates, rather than pretending the
    /// document is missing.
    #[test]
    fn a_gated_stage_stays_shut_on_a_document_that_has_no_verdicts_to_show() {
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat", "leak"]),
            &[],
            &[bound("prd", BindingState::Confirmed, Some(true))],
            &[],
            &[],
        );
        assert!(status.requirements[0].present);
        assert_eq!(
            status.requirements[0].analyses_outstanding,
            ["bloat", "leak"]
        );
        assert!(!status.complete);
    }

    /// A document in Studio still answers for itself: a binding of the same
    /// type must not smuggle a gate open on its behalf.
    #[test]
    fn a_studio_document_keeps_its_own_verdicts() {
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat"]),
            &[doc("prd", true)],
            &[bound("prd", BindingState::Confirmed, Some(true))],
            &[verdict("bloat", "passed")],
            &[],
        );
        assert!(status.complete);
    }

    /// The point of the whole exercise: a repository file can now clear a gated
    /// stage, on the same terms a document in Studio does.
    #[test]
    fn a_passing_verdict_on_a_bound_file_opens_the_gate() {
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat"]),
            &[],
            &[bound("prd", BindingState::Confirmed, Some(true))],
            &[],
            &[binding_verdict("bloat", "passed")],
        );
        assert!(status.requirements[0].analyses_outstanding.is_empty());
        assert!(status.complete);
    }

    /// And only `passed` does. Pending and failed keep it shut, as they do for
    /// a document — a gate that opens on a value we cannot interpret is worse
    /// than one that stays closed.
    #[test]
    fn only_a_passing_verdict_on_a_bound_file_opens_the_gate() {
        for state in ["pending", "failed", "something-new"] {
            let status = evaluate_stage(
                stage_with(&["prd"], &["bloat"]),
                &[],
                &[bound("prd", BindingState::Confirmed, Some(true))],
                &[],
                &[binding_verdict("bloat", state)],
            );
            assert_eq!(
                status.requirements[0].analyses_outstanding,
                ["bloat"],
                "{state} must not open the gate"
            );
        }
    }

    /// Verdicts do not cross between the two kinds of subject. A document's
    /// passing verdict says nothing about a repository file of the same type.
    #[test]
    fn a_documents_verdict_does_not_open_a_bound_files_gate() {
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat"]),
            &[],
            &[bound("prd", BindingState::Confirmed, Some(true))],
            &[verdict("bloat", "passed")],
            &[],
        );
        assert_eq!(status.requirements[0].analyses_outstanding, ["bloat"]);
    }

    #[test]
    fn a_bound_files_verdict_does_not_open_a_documents_gate() {
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat"]),
            &[doc("prd", true)],
            &[],
            &[],
            &[binding_verdict("bloat", "passed")],
        );
        assert_eq!(status.requirements[0].analyses_outstanding, ["bloat"]);
    }

    /// A gate the detector has not been run for at all is still outstanding,
    /// and still names itself rather than reading as a missing document.
    #[test]
    fn a_gate_with_no_verdict_at_all_stays_outstanding() {
        let status = evaluate_stage(
            stage_with(&["prd"], &["bloat", "leak"]),
            &[],
            &[bound("prd", BindingState::Confirmed, Some(true))],
            &[],
            &[binding_verdict("bloat", "passed")],
        );
        assert!(status.requirements[0].present);
        assert_eq!(status.requirements[0].analyses_outstanding, ["leak"]);
        assert!(!status.complete);
    }
}

#[cfg(test)]
mod once_per_path_tests {
    use super::once_per_path;

    #[test]
    fn a_path_two_sources_share_is_read_once_and_never_unread() {
        // The repository's binding and its fork's, then a document of one only.
        let rows = vec![
            ("docs/adr/0001-a.md", "upstream"),
            ("docs/adr/0001-a.md", "fork"),
            ("docs/design/x.md", "fork"),
        ];
        assert_eq!(
            once_per_path(rows, |r| r.0),
            vec![
                ("docs/adr/0001-a.md", "upstream"),
                ("docs/design/x.md", "fork")
            ]
        );
    }
}

#[cfg(test)]
mod source_counting_tests {
    //! What the Sources table counts per repository: specs, history and doc
    //! files, read off `(node, path, state)` groups.

    use super::*;
    use crate::documents::data::BindingKey;

    fn key(node: &str, path: &str, state: &str) -> BindingKey {
        BindingKey {
            node_id: node.into(),
            path: path.into(),
            state: state.into(),
            count: 1,
        }
    }

    #[test]
    fn history_is_counted_apart_from_specs() {
        let keys = [
            key("living", "openspec/specs/login/spec.md", "confirmed"),
            key(
                "proposal",
                "openspec/changes/archive/2025-01-01-a/proposal.md",
                "confirmed",
            ),
            key(
                "spec",
                "openspec/changes/archive/2025-01-01-a/specs/login/spec.md",
                "manual",
            ),
            key(
                "tasks",
                "openspec/changes/archive/2025-01-01-a/tasks.md",
                "not_a_document",
            ),
            key(
                "rejected",
                "openspec/changes/archive/2025-01-01-a/design.md",
                "not_a_document",
            ),
        ];
        let counting = SourceCounting::of(&keys);
        assert_eq!(counting.decided.len(), 1);
        assert_eq!(counting.history.len(), 2);
        assert_eq!(counting.files().len(), 5);
        let repo_of = counting
            .files()
            .into_iter()
            .map(|n| (n, "repo".to_owned()))
            .collect();
        assert_eq!(
            counting.per_repository(&repo_of).get("repo"),
            Some(&RepositoryCounts {
                specs: 1,
                history: 2,
                doc_files: 5,
            })
        );
    }
}

#[cfg(test)]
mod reclassification_tests {
    //! Which verdicts a re-classification is allowed to overwrite.
    //!
    //! Pure: the rule is a function of one row, and getting it wrong either
    //! discards a person's decision or throws away an answer we paid an LLM for.
    #![allow(clippy::expect_used)]

    use time::OffsetDateTime;

    use super::*;

    fn row(state: &str, source: Option<&str>) -> document_binding::Model {
        let now = OffsetDateTime::now_utc();
        document_binding::Model {
            id: Uuid::new_v4(),
            tenant_id: Uuid::new_v4(),
            project_id: None,
            node_id: "node".into(),
            path: "docs/thing.md".into(),
            type_key: Some("prd".into()),
            state: state.into(),
            confidence: Some(0.6),
            source: source.map(str::to_string),
            candidates: "[]".into(),
            conforms: Some(false),
            validation: "{}".into(),
            capabilities: "[]".to_string(),
            requirements: "[]".to_string(),
            inferred_capabilities: "[]".to_string(),
            content_sha: "sha".into(),
            confirmed_by: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn a_persons_ruling_is_never_re_guessed() {
        for state in ["confirmed", "manual", "not_a_document"] {
            assert!(
                keep_existing_verdict(&row(state, Some("manual"))).is_some(),
                "{state} must survive a re-scan"
            );
        }
    }

    /// Offline scoring already had its turn on this file and did not settle it.
    /// Re-running it to discard the answer that did would be strictly worse.
    #[test]
    fn a_detectors_verdict_outlives_the_scoring_that_could_not_place_the_file() {
        assert!(keep_existing_verdict(&row("detected", Some("spec_quality"))).is_some());
    }

    /// Our own earlier guess is exactly what a re-scan is for: improving a
    /// type's template has to be able to change it.
    #[test]
    fn our_own_guess_is_replaced() {
        assert!(keep_existing_verdict(&row("detected", Some("heuristic"))).is_none());
        assert!(keep_existing_verdict(&row("detected", Some("front_matter"))).is_none());
        assert!(keep_existing_verdict(&row("unknown", None)).is_none());
    }

    fn at(path: &str, mut row: document_binding::Model) -> document_binding::Model {
        row.path = path.into();
        row
    }

    /// The scan's own "not a document" (a path that was not prose, a layout's
    /// plan or history) is a guess like any other, and a person's is not.
    #[test]
    fn the_scans_own_not_a_document_is_read_again() {
        assert!(keep_existing_verdict(&row("not_a_document", Some("heuristic"))).is_none());
        assert!(keep_existing_verdict(&row("not_a_document", Some("manual"))).is_some());
        assert!(keep_existing_verdict(&row("not_a_document", None)).is_some());
    }

    /// Where a spec layout names the file, a detector's guess gives way to
    /// it; anywhere else the guess still stands.
    #[test]
    fn a_spec_layout_outranks_a_detectors_guess() {
        let guess = row("detected", Some("spec_quality"));
        assert!(
            keep_existing_verdict(&at("openspec/specs/login/spec.md", guess.clone())).is_none()
        );
        assert!(
            keep_existing_verdict(&at("UI/openspec/changes/x/tasks.md", guess.clone())).is_none()
        );
        assert!(keep_existing_verdict(&at("docs/login.md", guess)).is_some());
    }

    /// A person's decision on a file a layout names, or in a tooling
    /// directory, is never re-guessed: a re-scan keeps it, and a path that is
    /// no longer a document path still keeps it.
    #[test]
    fn a_persons_decision_survives_layouts_and_tooling() {
        for path in [
            "openspec/specs/login/spec.md",
            "openspec/changes/archive/a/proposal.md",
            "openspec/changes/x/tasks.md",
            "UI/.cursor/rules/style.md",
            ".cypilot/notes.md",
        ] {
            let manual = at(path, row("manual", Some("manual")));
            assert!(keep_existing_verdict(&manual).is_some(), "{path}");
            assert!(ruled_by_person(&manual), "{path}");

            let rejected = at(path, row("not_a_document", Some("manual")));
            assert!(keep_existing_verdict(&rejected).is_some(), "{path}");
            assert!(ruled_by_person(&rejected), "{path}");

            // A person accepted a proposal: their word, whatever proposed it.
            for source in ["heuristic", "front_matter", "spec_quality"] {
                let mut confirmed = at(path, row("confirmed", Some(source)));
                confirmed.confirmed_by = Some(super::super::pipeline::CONFIRMED_BY_PERSON.into());
                assert!(
                    keep_existing_verdict(&confirmed).is_some(),
                    "{path} {source}"
                );
                assert!(ruled_by_person(&confirmed), "{path} {source}");
            }
        }
    }

    /// What the pipeline or a front matter confirmed is not a person's word:
    /// a tooling path may still take it back.
    #[test]
    fn a_confirmation_nobody_gave_is_not_a_persons_ruling() {
        let mut auto = at(".cursor/rules.md", row("confirmed", Some("heuristic")));
        auto.confirmed_by = Some(super::super::pipeline::CONFIRMED_BY_AUTO.into());
        assert!(!ruled_by_person(&auto));
        let declared = at(".cursor/rules.md", row("confirmed", Some("front_matter")));
        assert!(!ruled_by_person(&declared));
        assert!(!ruled_by_person(&row("not_a_document", Some("heuristic"))));
        let mut layout = at(
            "openspec/specs/login/spec.md",
            row("confirmed", Some("heuristic")),
        );
        layout.confirmed_by = Some(super::super::pipeline::CONFIRMED_BY_CONVENTION.into());
        assert!(!ruled_by_person(&layout));
    }

    /// A layout's confirmation is the rule's, so each sync reads the rule
    /// again; a person's on the same file stands.
    #[test]
    fn a_layouts_confirmation_is_read_again() {
        let mut layout = at(
            "openspec/specs/login/spec.md",
            row("confirmed", Some("heuristic")),
        );
        layout.confirmed_by = Some(super::super::pipeline::CONFIRMED_BY_CONVENTION.into());
        assert!(keep_existing_verdict(&layout).is_none());

        let mut person = layout.clone();
        person.confirmed_by = Some(super::super::pipeline::CONFIRMED_BY_PERSON.into());
        assert!(keep_existing_verdict(&person).is_some());
        // Confirmed before `confirmed_by` existed: a person's, as ever.
        let mut legacy = layout.clone();
        legacy.confirmed_by = None;
        assert!(keep_existing_verdict(&legacy).is_some());
        assert!(ruled_by_person(&legacy));
    }

    /// What the pipeline confirmed on a file a layout names gives way to the
    /// layout: in its archive that is "not a spec". Elsewhere it stands
    /// while the text does.
    #[test]
    fn the_pipelines_confirmation_gives_way_to_a_layout() {
        let auto = |path: &str| {
            let mut r = at(path, row("confirmed", Some("heuristic")));
            r.confirmed_by = Some(super::super::pipeline::CONFIRMED_BY_AUTO.into());
            r
        };
        for path in [
            "openspec/changes/archive/2025-01-01-a/proposal.md",
            "openspec/changes/archive/2025-01-01-a/specs/login/spec.md",
            "openspec/specs/login/spec.md",
        ] {
            assert!(keep_existing_verdict(&auto(path)).is_none(), "{path}");
        }
        assert!(keep_existing_verdict(&auto("docs/login.md")).is_some());
    }

    /// An install from before the archive was read holds the scan's own
    /// `not_a_document` on every archived proposal, design and spec. That
    /// verdict is read again on the next sync, whatever the text, and the
    /// rule as it is now binds the file as history; a person's rejection of
    /// the same file stands.
    #[test]
    fn an_archived_file_the_old_rule_rejected_is_read_again() {
        let types = crate::documents::model::builtin_types();
        for (path, want) in [
            ("openspec/changes/archive/2025-01-01-a/proposal.md", "prd"),
            ("openspec/changes/archive/2025-01-01-a/design.md", "design"),
            (
                "openspec/changes/archive/2025-01-01-a/specs/login/spec.md",
                "feature",
            ),
        ] {
            let mut stale = at(path, row("not_a_document", Some("heuristic")));
            stale.type_key = None;
            assert!(keep_existing_verdict(&stale).is_none(), "{path}");
            assert!(!ruled_by_person(&stale), "{path}");
            let now = classify_in(path, "# Change\n", &types, &Registry::default());
            assert_eq!(now.type_key.as_deref(), Some(want), "{path}");
            assert!(now.by_convention && is_history_path(path), "{path}");

            let rejected = at(path, row("not_a_document", Some("manual")));
            assert!(keep_existing_verdict(&rejected).is_some(), "{path}");
        }
    }

    /// A file the repository's CyPilot registry names is read again like a
    /// layout's: the pipeline's confirmation and a detector's guess give way
    /// to the registry, a person's ruling does not.
    #[test]
    fn a_cypilot_registry_outranks_the_pipeline_and_a_detector() {
        let registry = Registry::from_files([(
            ".cypilot/config/artifacts.toml",
            "[[systems]]\nname = \"Shop\"\n\n[[systems.artifacts]]\n\
             path = \"docs/arch/features/cart.md\"\nkind = \"FEATURE\"\n",
        )]);
        let path = "docs/arch/features/cart.md";
        let mut auto = at(path, row("confirmed", Some("heuristic")));
        auto.confirmed_by = Some(super::super::pipeline::CONFIRMED_BY_AUTO.into());
        assert!(keep_existing_verdict_in(&auto, &registry).is_none());
        assert!(keep_existing_verdict(&auto).is_some());
        let guess = at(path, row("detected", Some("spec_quality")));
        assert!(keep_existing_verdict_in(&guess, &registry).is_none());
        assert!(
            keep_existing_verdict_in(&at(path, row("manual", Some("manual"))), &registry).is_some()
        );
    }
}

/// A gate verdict a Spec Quality run records itself — the same rows the REST
/// `PUT …/analyses/{detector}` routes write.
#[async_trait::async_trait]
impl crate::documents::port::AnalysisRecorder for DocumentsService {
    async fn record_detector_verdict(
        &self,
        ctx: &SecurityContext,
        verdict: crate::documents::port::DetectorVerdict,
    ) -> anyhow::Result<()> {
        let crate::documents::port::DetectorVerdict {
            workspace_id,
            binding_id,
            document_id,
            detector,
            state,
            task_id,
            summary,
        } = verdict;
        let detector = detector.as_str();
        let state = AnalysisState::parse(&state)
            .ok_or_else(|| anyhow::anyhow!("state must be pending, passed or failed"))?;
        match (binding_id, document_id) {
            (Some(binding), None) => {
                self.record_binding_analysis(
                    ctx,
                    workspace_id,
                    binding,
                    detector,
                    state,
                    task_id,
                    summary,
                )
                .await?;
            }
            (None, Some(document)) => {
                self.record_analysis(
                    ctx,
                    workspace_id,
                    document,
                    detector,
                    state,
                    task_id,
                    summary,
                )
                .await?;
            }
            _ => anyhow::bail!("a verdict names exactly one of a binding and a document"),
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl crate::documents::port::CapabilityVocabulary for DocumentsService {
    async fn organization_vocabulary(
        &self,
        organization: &studio_kit_ports::reach::Reached,
    ) -> anyhow::Result<Vec<studio_kit_ports::spec_needs::CapabilityWords>> {
        Ok(self
            .list_organization_capabilities(organization.caller(), organization.tenant())
            .await?
            .iter()
            .map(Capability::words)
            .collect())
    }

    fn builtin_vocabulary(&self) -> Vec<studio_kit_ports::spec_needs::CapabilityWords> {
        super::model::builtin_capabilities()
            .iter()
            .map(Capability::words)
            .collect()
    }
}

#[async_trait::async_trait]
impl crate::documents::port::ProjectDocuments for DocumentsService {
    async fn has_document(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        type_key: &str,
    ) -> anyhow::Result<bool> {
        let page = PageQuery {
            offset: Some(0),
            limit: Some(studio_kit_ports::pagination::MAX_LIMIT),
        };
        let (documents, _) = self
            .list_documents(ctx, workspace_id, Some(project_id), page)
            .await?;
        Ok(documents.iter().any(|d| d.type_key == type_key))
    }

    async fn create_answered(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
        type_key: &str,
        title: &str,
        answers: &[(String, String)],
        created_by: &str,
    ) -> anyhow::Result<Uuid> {
        let answers = answers
            .iter()
            .map(|(question_id, text)| Answer {
                question_id: question_id.clone(),
                text: Some(text.clone()),
                ..Answer::default()
            })
            .collect();
        let made = self
            .create_document(
                ctx,
                workspace_id,
                Some(project_id),
                type_key,
                title,
                None,
                Some(answers),
                created_by.to_string(),
            )
            .await?;
        Ok(made.id)
    }
}

/// Whether a caller reaches a project, for a kit's own crate (the kits' port,
/// `studio_kit_ports::project`): the same answer as [`SpecNeeds`]'s.
///
/// [`SpecNeeds`]: crate::documents::port::SpecNeeds
#[async_trait::async_trait]
impl studio_kit_ports::project::ProjectReach for DocumentsService {
    async fn project_workspace(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Option<Uuid>> {
        crate::documents::port::SpecNeeds::project_workspace(self, ctx, project_id).await
    }
}

#[async_trait::async_trait]
impl crate::documents::port::SpecNeeds for DocumentsService {
    async fn project_workspace(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Option<Uuid>> {
        // One read of the project both authorizes it and names its parent.
        let Ok(project) = self.resolve_tenant(ctx, project_id).await else {
            return Ok(None);
        };
        let Some(parent) = project.parent_id.map(|p| p.0) else {
            return Ok(None);
        };
        Ok(self.authorize(ctx, parent).await.is_ok().then_some(parent))
    }

    async fn vocabulary(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> anyhow::Result<Vec<studio_kit_ports::spec_needs::CapabilityWords>> {
        Ok(self
            .list_capabilities(ctx, workspace_id)
            .await?
            .iter()
            .map(Capability::words)
            .collect())
    }

    async fn needs(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Uuid,
    ) -> anyhow::Result<(Vec<DeclaredCapability>, Vec<DeclaredRequirement>)> {
        self.declared_capabilities(ctx, workspace_id, project_id)
            .await
    }
}

/// The keys stored in a glossary entry's `distinct_from`; nothing for a
/// value that is not a JSON array of strings.
pub fn distinct_keys(json: &str) -> Vec<String> {
    serde_json::from_str(json).unwrap_or_default()
}

/// The most Studio-held documents one model build reads for a project.
const STUDIO_SOURCES_MAX: u64 = 200;

/// Where the model says a Studio-held document's passage is: `studio:` and
/// the document's id, never a repository path.
pub fn studio_source_path(id: Uuid) -> String {
    format!("studio:{id}")
}

#[cfg(test)]
mod adoption_tests {
    //! Which bindings move onto a file's new id after its repository was
    //! attached again (`plan_adoption`).

    use std::collections::{HashMap, HashSet};

    use time::OffsetDateTime;

    use super::*;

    fn binding(node: &str, path: &str, state: &str) -> document_binding::Model {
        let now = OffsetDateTime::now_utc();
        document_binding::Model {
            id: Uuid::new_v4(),
            tenant_id: Uuid::nil(),
            project_id: None,
            node_id: node.into(),
            path: path.into(),
            type_key: Some("prd".into()),
            state: state.into(),
            confidence: None,
            source: Some("manual".into()),
            candidates: "[]".into(),
            conforms: Some(true),
            validation: "{}".into(),
            capabilities: "[]".into(),
            requirements: "[]".into(),
            inferred_capabilities: "[]".into(),
            content_sha: "sha".into(),
            confirmed_by: None,
            created_at: now,
            updated_at: now,
        }
    }

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| (*s).to_string()).collect()
    }

    fn paths(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(p, n)| ((*p).to_string(), (*n).to_string()))
            .collect()
    }

    /// The stand's case: every binding names a node of an attachment that is
    /// gone, and the same paths are now files under new ids.
    #[test]
    fn a_binding_whose_node_is_gone_moves_to_the_file_at_its_path() {
        let old = binding("old-1", "docs/prd.md", "confirmed");
        let moves = plan_adoption(
            std::slice::from_ref(&old),
            &set(&["new-1"]),
            &paths(&[("docs/prd.md", "new-1")]),
        );
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].0.id, old.id);
        assert_eq!(moves[0].1, "new-1");
    }

    #[test]
    fn a_binding_whose_node_is_alive_stays() {
        let moves = plan_adoption(
            &[binding("other-repo", "docs/prd.md", "confirmed")],
            &set(&["other-repo", "new-1"]),
            &paths(&[("docs/prd.md", "new-1")]),
        );
        assert!(moves.is_empty());
    }

    /// The file under its new id was already classified: that binding is
    /// about the file that exists, and a second one would be a second answer.
    #[test]
    fn a_node_that_already_has_a_binding_keeps_it() {
        let moves = plan_adoption(
            &[
                binding("old-1", "docs/prd.md", "confirmed"),
                binding("new-1", "docs/prd.md", "detected"),
            ],
            &set(&["new-1"]),
            &paths(&[("docs/prd.md", "new-1")]),
        );
        assert!(moves.is_empty());
    }

    /// Two dead bindings of one path (two older attachments): only one moves.
    #[test]
    fn one_node_receives_one_binding() {
        let moves = plan_adoption(
            &[
                binding("old-1", "docs/prd.md", "confirmed"),
                binding("old-2", "docs/prd.md", "manual"),
            ],
            &set(&["new-1"]),
            &paths(&[("docs/prd.md", "new-1")]),
        );
        assert_eq!(moves.len(), 1);
    }

    #[test]
    fn a_path_nothing_has_any_more_stays_where_it_is() {
        let moves = plan_adoption(
            &[binding("old-1", "docs/gone.md", "confirmed")],
            &set(&["new-1"]),
            &paths(&[("docs/prd.md", "new-1")]),
        );
        assert!(moves.is_empty());
    }
}
