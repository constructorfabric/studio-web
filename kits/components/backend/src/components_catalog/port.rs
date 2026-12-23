//! What the catalogue offers another gear about the roadmap: the Reports
//! kit's crate (`org-reports-kit`) reads the board through the roadmap port
//! (`studio_kit_ports::roadmap`), which this module answers and re-exports.
//!
//! The catalogue owns reading a board, because a board is a source of
//! component facts -- a gear's stage, ETA and who waits for it show on its
//! card whether or not anyone draws a report. What a report is, where its
//! plan lives and how it is laid out belong to the reports gear. Between the
//! two there are three questions, and [`RoadmapCatalog`] is exactly those.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Map, Value};
use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::roadmap::RoadmapSource as BoardSource;
use super::service::{CatalogService, SyncSources};

/// One catalogued component's reconciled values and the three questions
/// (the roadmap port's; its board, `BoardSource`, and the boards a sync could
/// not read, `unread_boards`, are there too).
pub use studio_kit_ports::roadmap::{ComponentValues, RoadmapCatalog};

/// The catalogue's answer to [`RoadmapCatalog`].
pub struct CatalogRoadmaps {
    service: Arc<CatalogService>,
    hub: Arc<ClientHub>,
}

impl CatalogRoadmaps {
    pub fn new(service: Arc<CatalogService>, hub: Arc<ClientHub>) -> Self {
        Self { service, hub }
    }
}

/// The run a board sync is: one board, nothing else read.
pub fn board_sync_payload(board: BoardSource) -> anyhow::Result<Value> {
    Ok(serde_json::to_value(SyncSources {
        crates_io: None,
        repos: Vec::new(),
        roadmaps: vec![board],
        registry: false,
        platform: false,
        project: None,
    })?)
}

#[async_trait]
impl RoadmapCatalog for CatalogRoadmaps {
    async fn planned(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<Value>> {
        self.service.list_planned(ctx).await
    }

    async fn components(&self, ctx: &SecurityContext) -> anyhow::Result<Vec<ComponentValues>> {
        let (resolved, _) = self.service.resolved_components(ctx).await?;
        Ok(resolved
            .into_iter()
            .filter(|c| !c.planned)
            .map(|c| ComponentValues {
                name: c.name,
                category: c.category,
                values: c.values,
            })
            .collect())
    }

    async fn sync_board(
        &self,
        within: &studio_kit_ports::reach::Reached,
        board: BoardSource,
    ) -> anyhow::Result<Uuid> {
        // Resolved per call, like the REST route does: this gear must not care
        // whether studio-tasks initialized first.
        let queue = self
            .hub
            .get_scoped::<dyn studio_kit_ports::tasks::TaskQueue>(&ClientScope::gts_id(
                studio_kit_ports::tasks::TASK_QUEUE_INSTANCE_ID,
            ))
            .map_err(|_| anyhow::anyhow!("catalog syncs are not available in this deployment (studio-tasks has no database configured)"))?;
        let tenant = board.tenant;
        // Queued in the board's tenant, on the core's proof of it that the
        // caller hands on (ADR-0079 Amendment 3).
        if tenant != within.tenant() {
            anyhow::bail!(
                "the board's tenant {tenant} is not the one this sync is asked in ({})",
                within.tenant()
            );
        }
        queue
            .enqueue(
                within,
                studio_kit_ports::tasks::NewRun {
                    tenant,
                    task_type: super::sync_task::TASK_TYPE,
                    payload: board_sync_payload(board)?,
                    // The same partition as a sync from the Components page:
                    // two writers of one catalogue queue behind each other.
                    partition_key: Some("catalog"),
                    idempotency_key: None,
                    coalesce_queued: true,
                    notify_workspace_id: None,
                },
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::super::roadmap::RoadmapFields;
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn a_board_sync_reads_the_board_and_nothing_else() {
        let board = BoardSource {
            tenant: Uuid::from_u128(1),
            connection_id: Some(Uuid::from_u128(2)),
            owner: "constructorfabric".into(),
            number: 48,
            consumers: BTreeMap::from([("A".to_string(), "Acronis".to_string())]),
            fields: RoadmapFields::default(),
            roots: vec!["constructorfabric/gears-rust#3342".into()],
        };
        let payload = board_sync_payload(board).expect("payload");
        let back: SyncSources = serde_json::from_value(payload).expect("a catalog sync");
        assert!(back.crates_io.is_none());
        assert!(back.repos.is_empty());
        assert_eq!(back.roadmaps.len(), 1);
        assert_eq!(back.roadmaps[0].number, 48);
        assert_eq!(
            back.roadmaps[0].roots,
            vec!["constructorfabric/gears-rust#3342"]
        );
    }
}

// ── What the spec-mapping gear reads ─────────────────────────────────────────

/// The organization's tier (ADR-0042), which an organization gear carries as
/// `tier`; every tier is the catalogue port's (`studio_kit_ports::catalogue`).
use super::tiers::ORGANIZATION as TIER_ORGANIZATION;

/// What the catalogue offers the Spec mapping kit's gear: the catalogue port
/// (`studio_kit_ports::catalogue`), answered here by [`CatalogComponents`].
pub use studio_kit_ports::catalogue::{CodeUnreadable, ComponentCatalog, EngineChange};

/// What [`ComponentCatalog::components`] answers, kept between requests.
type ComponentSet = Arc<(Vec<Value>, Map<String, Value>)>;

/// The catalogue's answer to [`ComponentCatalog`].
pub struct CatalogComponents {
    service: Arc<CatalogService>,
    gearbox: Option<Arc<dyn studio_kit_ports::gears::GearEngine>>,
    /// The components and profiles per tenant. The plan, the findings and
    /// the conformance check each read them, and each read is four graph
    /// walks; a mapping screen asks for all three at once.
    components: super::memo::Memo<Uuid, ComponentSet>,
}

/// How long a tenant's component set is reused. Short, because the
/// generation only moves for writes through this replica's catalogue: a
/// node another gear wrote, of a type marked as a component, shows up within
/// this.
const COMPONENTS_TTL: std::time::Duration = std::time::Duration::from_secs(30);

impl CatalogComponents {
    pub fn new(
        service: Arc<CatalogService>,
        gearbox: Option<Arc<dyn studio_kit_ports::gears::GearEngine>>,
    ) -> Self {
        Self {
            service,
            gearbox,
            components: super::memo::Memo::new(COMPONENTS_TTL, 256),
        }
    }
}

/// Gear profiles keyed by the gear they describe.
///
/// A profile names its gear `gear_name` (`gts::gear_profile_node`); keying by
/// `name` -- which no profile has -- left the map empty, so the composer never
/// saw a gear's build state or what the Gearbox engine knows about it, and
/// every suggestion read `undescribed`.
pub fn profiles_by_gear(values: impl IntoIterator<Item = Value>) -> Map<String, Value> {
    let mut profiles = Map::new();
    for value in values {
        if let Some(name) = value.get("gear_name").and_then(Value::as_str) {
            profiles.insert(name.to_owned(), value);
        }
    }
    profiles
}

#[async_trait]
impl ComponentCatalog for CatalogComponents {
    async fn components(
        &self,
        ctx: &SecurityContext,
    ) -> anyhow::Result<(Vec<Value>, Map<String, Value>)> {
        // Keyed by the tenant the caller was scoped to, so one organization
        // is never answered with another's set; the generation is read before
        // the walks, so a write during them leaves the result already old.
        let tenant = ctx.subject_tenant_id();
        let generation = self.service.generation();
        if let Some(kept) = self.components.get(&tenant, generation) {
            return Ok(kept.as_ref().clone());
        }
        let ((nodes, _truncated), profiles) = tokio::try_join!(
            self.service.list_component_nodes(ctx),
            self.service.list_profiles(ctx),
        )?;
        let set = (
            nodes.into_iter().map(|n| n.value).collect::<Vec<Value>>(),
            profiles_by_gear(profiles.into_iter().map(|n| n.value)),
        );
        self.components
            .put(tenant, generation, Arc::new(set.clone()));
        Ok(set)
    }

    async fn project_dependencies(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<(String, std::collections::BTreeSet<String>)>> {
        self.service.project_dependencies(ctx, project_id).await
    }

    async fn project_gears(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<(Vec<Value>, Map<String, Value>)> {
        let gears = self.service.project_gears(ctx, project_id).await?;
        Ok(super::project_gears::catalogue_shape(&gears))
    }

    async fn project_code_commits(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> Vec<(String, String)> {
        self.service.clone_commits(ctx, project_id).await
    }

    async fn engine_completion(
        &self,
        gears: &[String],
    ) -> Option<anyhow::Result<Vec<EngineChange>>> {
        let gearbox = self.gearbox.as_ref()?;
        Some(gearbox.complete(gears).await)
    }

    async fn registry_gears(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Option<studio_kit_ports::catalogue::RegistryGears>> {
        let all = self.service.registry_entries(ctx).await?;
        Ok(Some(registry_gears_of(&all, project_id)))
    }
}

/// What the organization's registry says of each of its entries, by
/// case-folded name: the state, and for a deprecated one its replacement.
pub fn registry_states(entries: &[RegistryEntry]) -> studio_kit_ports::catalogue::RegistryStates {
    entries
        .iter()
        .map(|e| {
            let replaced_by = (e.entry.state == STATE_DEPRECATED)
                .then(|| e.entry.replaced_by.clone())
                .flatten();
            (
                e.entry.name.to_ascii_lowercase(),
                (e.entry.state.clone(), replaced_by),
            )
        })
        .collect()
}

/// The registry as a project's plan reads it, from the organization's
/// entries already read: the gears it has found in the project, the
/// organization's beyond them, and every entry's state.
pub fn registry_gears_of(
    all: &[RegistryEntry],
    project_id: Uuid,
) -> studio_kit_ports::catalogue::RegistryGears {
    let here = project_entries_of(all.to_vec(), project_id);
    studio_kit_ports::catalogue::RegistryGears {
        project: project_gears_of(&here, project_id),
        project_states: registry_states(&here),
        organization: organization_gears_of(all, project_id),
        states: registry_states(all),
    }
}

#[cfg(test)]
mod profiles_by_gear_tests {
    use super::profiles_by_gear;
    use serde_json::json;

    /// The shape the sync writes, read back the way the composer needs it.
    #[test]
    fn a_profile_is_found_by_the_gear_it_describes() {
        let map = profiles_by_gear([
            json!({ "gear_name": "cf-gears-api-gateway", "auto": { "gdl_runs": { "s": "good" } } }),
            json!({ "auto": {} }),
        ]);
        assert_eq!(map.len(), 1);
        assert_eq!(map["cf-gears-api-gateway"]["auto"]["gdl_runs"]["s"], "good");
    }
}

// ── The organization's registry (ADR-0041) ───────────────────────────────────

pub use super::registry::{RegistryEntry, STATE_DEPRECATED};

/// Whether the registry still offers an entry to build with: the catalogue
/// port's rule, which the Spec mapping kit applies too.
pub use studio_kit_ports::catalogue::offered;

/// What the catalogue offers another gear about the organization's registry:
/// its components, wherever they are declared, and where each was found.
/// Read by spec-mapping for a project's own gears, and asked by studio-git to
/// look again after a push.
#[async_trait]
pub trait Registry: Send + Sync {
    /// Every entry of the organization `org`, with its occurrences. The
    /// caller has already shown that `ctx` reaches `org` (`OrgCtx` does).
    async fn entries(&self, ctx: &SecurityContext, org: Uuid)
    -> anyhow::Result<Vec<RegistryEntry>>;

    /// The state of every entry of `org`: [`Self::entries`] without the
    /// occurrences, which a count by state does not need (studio-web#1077).
    async fn entry_states(&self, ctx: &SecurityContext, org: Uuid) -> anyhow::Result<Vec<String>> {
        Ok(self
            .entries(ctx, org)
            .await?
            .into_iter()
            .map(|e| e.entry.state)
            .collect())
    }

    /// Queue a walk of the named projects of `org` (all of them when none is
    /// named). Answers the run's id.
    async fn queue_refresh(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        project_ids: &[Uuid],
    ) -> anyhow::Result<Uuid>;
}

/// The catalogue's answer to [`Registry`].
pub struct CatalogRegistry {
    service: Arc<CatalogService>,
    hub: Arc<ClientHub>,
}

impl CatalogRegistry {
    pub fn new(service: Arc<CatalogService>, hub: Arc<ClientHub>) -> Self {
        Self { service, hub }
    }
}

#[async_trait]
impl Registry for CatalogRegistry {
    async fn entries(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> anyhow::Result<Vec<RegistryEntry>> {
        if org == ctx.subject_tenant_id() {
            return self.service.registry_entries(ctx).await;
        }
        // Another organization, on the core's proof that the caller reaches
        // it (ADR-0079 Amendment 3).
        let reached = studio_kit_ports::reach::reach(&self.hub, ctx, org)
            .await
            .map_err(|e| anyhow::anyhow!("acting in organization {org}: {e}"))?;
        self.service.registry_entries(reached.acting()).await
    }

    async fn entry_states(&self, ctx: &SecurityContext, org: Uuid) -> anyhow::Result<Vec<String>> {
        if org == ctx.subject_tenant_id() {
            return self.service.registry_states(ctx).await;
        }
        let reached = studio_kit_ports::reach::reach(&self.hub, ctx, org)
            .await
            .map_err(|e| anyhow::anyhow!("acting in organization {org}: {e}"))?;
        self.service.registry_states(reached.acting()).await
    }

    async fn queue_refresh(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        project_ids: &[Uuid],
    ) -> anyhow::Result<Uuid> {
        let queue = super::registry_task::queue(&self.hub)?;
        // The walk is queued in the organization on the core's proof of it
        // (ADR-0079 Amendment 3): through the project named, whose members
        // reach its organization's records, else the organization itself.
        let organization = match project_ids.first() {
            Some(project) => {
                studio_kit_ports::reach::reach_organization_of(&self.hub, ctx, *project).await
            }
            None => studio_kit_ports::reach::reach(&self.hub, ctx, org).await,
        }
        .map_err(|e| anyhow::anyhow!("acting in organization {org}: {e}"))?;
        super::registry_task::enqueue(
            queue.as_ref(),
            &organization,
            org,
            &super::registry_task::RegistryPayload {
                organization_id: None,
                project_ids: project_ids.to_vec(),
            },
        )
        .await
    }
}

/// The catalogue's answer to the contract between kits
/// ([`studio_kit_ports::gears::OrganizationGearRepository`]): the
/// organization's gear repository, read as the core's proof acts there.
#[async_trait]
impl studio_kit_ports::gears::OrganizationGearRepository for CatalogRegistry {
    async fn gear_repository(
        &self,
        organization: &studio_kit_ports::reach::Reached,
    ) -> anyhow::Result<Option<studio_kit_ports::gears::OrganizationGearRepo>> {
        Ok(self
            .service
            .gear_repository(organization.acting())
            .await?
            .map(|r| studio_kit_ports::gears::OrganizationGearRepo {
                tenant: r.tenant,
                connection_id: r.connection_id,
                repo: r.repo,
                branch: r.branch,
            }))
    }
}

/// The organization's gears a project can draw on beyond its own (ADR-0042
/// §3, tier `organization`): every entry the organization has accepted --
/// `registered` or `published` -- that this project does not declare
/// itself, at the place that declares it (the organization's gear
/// repository first, then by project). In the catalogue's shape, marked
/// `origin: organization` and `tier: organization`, and with where each one
/// lives, by name: `Insight: src/backend/services/analytics`. A `declared`
/// entry is not offered: it is a project's until a person registers it.
pub fn organization_gears_of(
    entries: &[RegistryEntry],
    project_id: Uuid,
) -> (
    Vec<Value>,
    Map<String, Value>,
    std::collections::BTreeMap<String, String>,
) {
    use super::registry::{STATE_EXTRACTED, STATE_PUBLISHED, STATE_REGISTERED};
    let mut nodes = Vec::new();
    let mut profiles = Map::new();
    let mut places = std::collections::BTreeMap::new();
    for entry in entries {
        let state = entry.entry.state.as_str();
        if state != STATE_REGISTERED && state != STATE_EXTRACTED && state != STATE_PUBLISHED {
            continue;
        }
        // A product is composed of gears: a registered FrontX package or kit
        // is the organization's, and not a product candidate.
        if matches!(entry.entry.kind.as_str(), "package" | "frontx" | "kit") {
            continue;
        }
        let declared_here = entry
            .occurrences
            .iter()
            .any(|o| o.project_id == Some(project_id) && !o.detected());
        if declared_here || places.contains_key(&entry.entry.name) {
            continue;
        }
        let Some(occ) = entry
            .occurrences
            .iter()
            .filter(|o| !o.detected() && !matches!(o.declared_in.as_str(), "package" | "kit"))
            .min_by(|a, b| {
                b.in_organization()
                    .cmp(&a.in_organization())
                    .then_with(|| a.project_name.cmp(&b.project_name))
                    .then_with(|| a.path.cmp(&b.path))
            })
        else {
            continue;
        };
        let gear = occ.local_gear();
        let mut node = gear.component();
        let mut profile = gear.profile();
        for v in [&mut node, &mut profile] {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("origin".into(), Value::String(TIER_ORGANIZATION.into()));
                obj.insert("tier".into(), Value::String(TIER_ORGANIZATION.into()));
            }
        }
        let owner = if occ.in_organization() {
            "the organization's gear repository".to_owned()
        } else {
            occ.project_name.clone().unwrap_or_else(|| occ.repo.clone())
        };
        places.insert(entry.entry.name.clone(), format!("{owner}: {}", occ.path));
        profiles.insert(entry.entry.name.clone(), profile);
        nodes.push(node);
    }
    (nodes, profiles, places)
}

/// The entries found in one project, out of the organization's entries
/// already read: a caller that needs both reads the registry once.
pub fn project_entries_of(entries: Vec<RegistryEntry>, project_id: Uuid) -> Vec<RegistryEntry> {
    super::registry::filter_entries(entries, None, Some(project_id), None)
}

/// A project's own gears as the registry knows them, in the shape
/// [`ComponentCatalog::project_gears`] answers: one per entry found in the
/// project (where it is declared there, else where it was detected: a
/// candidate), entries not [`offered`] left out. Empty
/// when the registry has found nothing in the project yet -- the caller
/// then reads the repositories itself.
pub fn project_gears_of(
    entries: &[RegistryEntry],
    project_id: Uuid,
) -> (Vec<Value>, Map<String, Value>) {
    let mut gears: Vec<super::project_gears::LocalGear> = Vec::new();
    for entry in entries.iter().filter(|e| offered(&e.entry.state)) {
        // Where the project declares it, else where a detector found it: a
        // candidate is offered too, as "could become a gear" (its
        // `registry_state` says which).
        let here = || {
            entry
                .occurrences
                .iter()
                .filter(|o| o.project_id == Some(project_id))
        };
        let Some(found) = here().find(|o| !o.detected()).or_else(|| here().next()) else {
            continue;
        };
        if !gears
            .iter()
            .any(|g| g.name.eq_ignore_ascii_case(&entry.entry.name))
        {
            gears.push(found.local_gear());
        }
    }
    super::project_gears::catalogue_shape(&gears)
}
