//! What a workspace or a project CONTAINS, counted once, on the server.
//!
//! The portfolio and the projects table name their rows and then have to say
//! something about them: which of these has anything in it, and which needs
//! attention. Answering that in the row is what stops somebody opening three
//! projects to find out which one to open.
//!
//! IT USED TO BE ANSWERED IN THE BROWSER, and that is why this exists. The
//! prototype composed every row itself — `tenantChildren` for a workspace, then
//! `docBindings` + `listArtifactNodes` + `workspaceSettings` for each project.
//! Three requests per row, from a client, over a link it does not control; and
//! one of the three was the artifact listing, which cannot narrow by payload and
//! so walks the tenant's whole typed node set on every call (28,717 nodes and a
//! p95 of 8.06 s, measured on studio-dev). A ten-project table asked for that
//! ten times.
//!
//! Worse than slow, it was unshareable: the next portal would have to write the
//! same composition again, and the three rules below with it.
//!
//! ── The three rules, which are the whole point ──────────────────────────────
//!
//! **A count that is not known is `None`, never 0.** A zero that really means
//! "the gear did not answer" is the most expensive kind of wrong here: it tells
//! somebody deciding where to look that a project is empty.
//!
//! **One failure costs one number.** Every count is settled independently, so a
//! self-managed tenant answering 404 from outside its subtree — which is tenant
//! isolation working correctly — leaves the other columns alone.
//!
//! **Counts come from the store's total, never from `len()`.** Each source is
//! asked for a single row and reports how many there are. Fetching the rows to
//! count them reads a project's whole document set to render one cell.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use account_management_sdk::AccountManagementClient;
use toolkit_odata::ODataQuery;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::access_config::AccessConfig;
use crate::flight_cache::FlightCache;
use crate::kit_registry::port::ProjectPhases;
use crate::user_profile::{OrganizationRoster, RosterMember};
use studio_kit_ports::rollups::{
    ArtifactCounter, DocumentCounter, ProjectDocumentCounts, RowPart, RowSignalSource, RowSignals,
    SpecSummary,
};

/// Tenant type of a workspace, as account-management records it.
pub const WORKSPACE_TENANT_TYPE: &str =
    "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.workspace.v1~";
/// Tenant type of an organization, which holds workspaces.
pub const ORGANIZATION_TENANT_TYPE: &str = super::service::ORGANIZATION_TENANT_TYPE;
/// Tenant type of a project.
pub const PROJECT_TENANT_TYPE: &str = "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.project.v1~";
/// What a project is: its kind and its brief.
const PROJECT_CONFIG_TYPE: &str = "gts.cf.core.am.tenant_metadata.v1~cf.studio.project.config.v1~";
/// A workspace's settings, where its chosen icon is kept.
const WORKSPACE_SETTINGS_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.workspace.settings.v1~";
/// The node type a detector writes its verdicts as.
const FINDING_TYPE_LEAF: &str = "spec_finding";
/// The window a projects-table row draws its pull requests over: the rollup
/// counts port's (`studio_kit_ports::rollups`).
pub use studio_kit_ports::rollups::ACTIVITY_DAYS;

/// Which kind of row this is. A workspace is counted by what it holds; a
/// project by what is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollupKind {
    Workspace,
    Project,
}

impl RollupKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RollupKind::Workspace => "workspace",
            RollupKind::Project => "project",
        }
    }
}

/// One row's counts. Every number is optional, and the option carries the
/// difference between "none" and "nobody could tell me".
#[derive(Debug, Clone)]
pub struct Rollup {
    pub id: Uuid,
    pub name: String,
    pub kind: RollupKind,
    /// The workspace a project belongs to. `None` on a workspace row.
    ///
    /// Carried because the portfolio draws a tree: without it a client that
    /// received a flat list would have to ask again for the parentage this
    /// call already walked.
    pub parent_id: Option<Uuid>,
    /// Workspaces only: child tenants of type project.
    pub projects: Option<u32>,
    /// Projects only: files bound to a document type, or still undecided.
    pub documents: Option<u32>,
    /// Projects only: detector verdicts across those documents.
    pub findings: Option<u32>,
    /// Projects only: repositories attached in the project's settings.
    pub repos: Option<u32>,
    /// Projects only: the project's kind (`new_gears`, `product`,
    /// `existing`) and its brief, from its own configuration.
    pub project_kind: Option<String>,
    pub brief: Option<String>,
    /// Projects only: the short top-level values of its configuration, by
    /// name -- see [`attributes_in`]. What they mean is the portal's (and its
    /// kits') to say; this only carries them, so a list can be filtered by a
    /// field nobody taught the backend.
    pub attributes: Option<serde_json::Map<String, serde_json::Value>>,
    /// Projects only: how its specs stand.
    pub specs: Option<SpecSummary>,
    /// Projects only: open findings and comments, pull requests over the last
    /// [`ACTIVITY_DAYS`] days, and the last thing that happened.
    pub signals: Option<RowSignals>,
    /// Projects only: the people who may work in it — see [`team_of`] for
    /// what that means under each access model.
    pub team: Option<u32>,
    /// The icon somebody chose for it, `(glyph, colour)`, from its own
    /// configuration (a project) or settings (a workspace). `None` when none
    /// was chosen: a portal draws the one its kind implies.
    pub icon: Option<(String, String)>,
    /// Projects only: the phase Project lifecycle has it in (`project.phase`
    /// in the organization's model). `None` when it has none, the kit does
    /// not apply, or the phases could not be read.
    pub phase: Option<String>,
    /// Projects only: archived, read only until restored (`archive`). A row
    /// that could not be read counts as not archived.
    pub archived: Option<bool>,
}

impl Rollup {
    /// The kits' columns of a project's row, as they filled them: what a
    /// kit's words of the project's status read beside its own facts.
    pub fn part(&self) -> RowPart {
        RowPart {
            documents: self.documents,
            specs: self.specs,
            findings: self.findings,
            signals: self.signals.clone(),
            phase: self.phase.clone(),
        }
    }

    fn workspace(id: Uuid, name: String, projects: u32, icon: Option<(String, String)>) -> Self {
        Self {
            id,
            name,
            kind: RollupKind::Workspace,
            parent_id: None,
            projects: Some(projects),
            documents: None,
            findings: None,
            repos: None,
            project_kind: None,
            brief: None,
            attributes: None,
            specs: None,
            signals: None,
            team: None,
            icon,
            phase: None,
            archived: None,
        }
    }
}

/// The sources a rollup reads.
///
/// Each counter is optional because each gear stands down independently — no
/// database, no connector driver — and a rollup missing one number is worth
/// more than no rollup at all.
pub struct Sources {
    pub am: Arc<dyn AccountManagementClient>,
    pub documents: Option<Arc<dyn DocumentCounter>>,
    pub artifacts: Option<Arc<dyn ArtifactCounter>>,
    pub signals: Option<Arc<dyn RowSignalSource>>,
    /// studio-user's memberships: who belongs to the organization, which is
    /// what a project's team is counted from (ADR-0011 §2).
    pub roster: Option<Arc<dyn OrganizationRoster>>,
    /// studio-kits' Project lifecycle: every project's phase, read once per
    /// workspace's organization.
    pub phases: Option<Arc<dyn ProjectPhases>>,
    /// `GET /rollups` answers, one read per key at a time and kept for
    /// [`ROLLUPS_KEPT_FOR`] ([`Sources::answer`]).
    pub kept: FlightCache<RollupKey, Vec<Rollup>>,
}

/// What `GET /rollups` was asked for: one project, one workspace and its
/// projects, or the caller's whole portfolio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RollupScope {
    Project(Uuid),
    Workspace(Uuid),
    Portfolio,
}

/// A kept rollup answer's key: the scope, the caller and the tenant they act
/// in. The tree is read as the caller and the portfolio starts at their
/// tenant, so one caller's answer is never another's, nor the same caller's
/// in another organization.
pub type RollupKey = (RollupScope, Uuid, Uuid);

/// How long one caller's rollups are reused. A screen opening asks for them
/// from several places at once, and every answer walks the tree and asks
/// each counter; what it counts moves by the minute, not the second.
pub const ROLLUPS_KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(30);

/// Project configurations of one workspace read at once.
const PARALLEL_CONFIGS: usize = 4;

/// A parent tenant's team basis and its workspaces, `(id, name)`.
type ParentWorkspaces = (Option<TeamBasis>, Vec<(Uuid, String)>);

/// Workspaces of one organization read at once for its overview.
const PARALLEL_WORKSPACES: usize = 4;

/// What every project of one workspace counts its team from: the
/// organization's active members and its access config.
///
/// Read once per workspace, not per project: every project of a workspace
/// shares the organization, and a table that asked for the same roster ten
/// times would be the slowness this endpoint exists to remove.
struct TeamBasis {
    members: Vec<RosterMember>,
    access: AccessConfig,
}

impl Sources {
    /// The rollups of `scope` for this caller: the answer kept from the last
    /// [`ROLLUPS_KEPT_FOR`] when there is one, or the read another request
    /// of the same caller already has in flight, which this one waits for.
    pub async fn answer(&self, ctx: &SecurityContext, scope: RollupScope) -> Arc<Vec<Rollup>> {
        let key = (scope, ctx.subject_id(), ctx.subject_tenant_id());
        self.kept
            .get_or_read(key, move || async move {
                Ok::<_, std::convert::Infallible>(match scope {
                    RollupScope::Project(id) => self
                        .one_project(ctx, id)
                        .await
                        .into_iter()
                        .collect::<Vec<Rollup>>(),
                    RollupScope::Workspace(id) => self.one_workspace(ctx, id).await,
                    RollupScope::Portfolio => self.portfolio(ctx).await,
                })
            })
            .await
            .unwrap_or_else(|never| match never {})
    }

    /// Every workspace under the caller's tenant, and every project under those.
    ///
    /// The caller's tenant comes from the security context and is never a
    /// parameter: a tenant somebody can type is not a scope (convention C1).
    pub async fn portfolio(&self, ctx: &SecurityContext) -> Vec<Rollup> {
        let root = ctx.subject_tenant_id();
        // Workspaces sit under the caller's tenant, or one level down under an
        // organization in it (ADR-0011): a platform tenant holds
        // organizations, and they hold the workspaces. Walking only the
        // direct children answered an empty portfolio for exactly that tree.
        let mut parents = vec![root];
        parents.extend(
            self.children_of(ctx, root, ORGANIZATION_TENANT_TYPE)
                .await
                .into_iter()
                .map(|(id, _)| id),
        );
        use futures_util::StreamExt;
        // Each parent's workspaces, a few parents at once. Every workspace
        // under one parent shares its organization, so the team basis is
        // read once for all of them, beside the listing.
        let groups: Vec<ParentWorkspaces> = futures_util::stream::iter(parents)
            .map(|parent| async move {
                let (workspaces, team) = tokio::join!(
                    self.children_of(ctx, parent, WORKSPACE_TENANT_TYPE),
                    self.team_basis(ctx, Some(parent))
                );
                (team, workspaces)
            })
            .buffered(PARALLEL_WORKSPACES)
            .collect()
            .await;
        // Then the workspaces themselves, a few at once and in the order they
        // were listed, as `organization_with` reads them: one after the other
        // they made a platform administrator's portfolio the sum of every
        // organization's. Bounded, because each fans out further.
        // Built in a loop, not a closure over the groups: a closure taking
        // the team by reference is not general enough for the handler's
        // `Send` future.
        let mut reads = Vec::new();
        for (team, workspaces) in &groups {
            for (id, name) in workspaces {
                reads.push(self.workspace(ctx, *id, name.clone(), team.as_ref()));
            }
        }
        futures_util::stream::iter(reads)
            .buffered(PARALLEL_WORKSPACES)
            .collect::<Vec<Vec<Rollup>>>()
            .await
            .into_iter()
            .flatten()
            .collect()
    }

    /// One workspace and its projects, for the table that shows a workspace.
    ///
    /// Empty when the tenant is not a workspace or cannot be read: the same
    /// answer a portfolio gives for a subtree it may not see.
    pub async fn one_workspace(&self, ctx: &SecurityContext, workspace_id: Uuid) -> Vec<Rollup> {
        match self.am.get_tenant(ctx, workspace_id).await {
            Ok(t) if t.tenant_type.as_deref() == Some(WORKSPACE_TENANT_TYPE) => {
                let team = self.team_basis(ctx, t.parent_id.map(|p| p.0)).await;
                self.workspace(ctx, workspace_id, t.name, team.as_ref())
                    .await
            }
            _ => Vec::new(),
        }
    }

    /// Every workspace of one organization and their projects, for the
    /// organization's overview. The caller has already been shown to reach
    /// `org`, and that it is an organization; the tree is still read as them.
    ///
    /// `members` are the organization's active members, which the overview
    /// has read for itself: they are what the teams are counted from, and
    /// asking the roster again here was the same question twice. `None`
    /// leaves every team unknown, as an unreadable roster does.
    pub async fn organization_with(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        members: Option<Vec<RosterMember>>,
    ) -> Vec<Rollup> {
        let team = async {
            let members = members.filter(|_| self.roster.is_some())?;
            let access = crate::access_config::try_read(self.am.as_ref(), ctx, org).await?;
            Some(TeamBasis { members, access })
        };
        let (workspaces, team) =
            tokio::join!(self.children_of(ctx, org, WORKSPACE_TENANT_TYPE), team);
        // A few workspaces at once, in the order they were listed: each is a
        // listing of its projects and then their rows (themselves read side
        // by side), and an organization with several waited on each in turn.
        // Bounded, because every one of them fans out further.
        //
        // Each workspace's rows are the ones `GET /rollups?workspace_id=`
        // keeps for this caller ([`Self::answer`]): the projects table and
        // the Overview share them for [`ROLLUPS_KEPT_FOR`], where the Overview
        // read every workspace again (studio-web#1077).
        use futures_util::StreamExt;
        let team = team.as_ref();
        futures_util::stream::iter(workspaces)
            .map(|(workspace_id, workspace_name)| {
                self.workspace_kept(ctx, workspace_id, workspace_name, team)
            })
            .buffered(PARALLEL_WORKSPACES)
            .collect::<Vec<Arc<Vec<Rollup>>>>()
            .await
            .iter()
            .flat_map(|rows| rows.iter().cloned())
            .collect()
    }

    /// [`Self::workspace`] as `GET /rollups?workspace_id=` keeps it for this
    /// caller ([`Self::answer`]).
    async fn workspace_kept(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        workspace_name: String,
        team: Option<&TeamBasis>,
    ) -> Arc<Vec<Rollup>> {
        let key = (
            RollupScope::Workspace(workspace_id),
            ctx.subject_id(),
            ctx.subject_tenant_id(),
        );
        self.kept
            .get_or_read(key, move || async move {
                Ok::<_, std::convert::Infallible>(
                    self.workspace(ctx, workspace_id, workspace_name, team)
                        .await,
                )
            })
            .await
            .unwrap_or_else(|never| match never {})
    }

    /// A workspace's row, then one row per project in it.
    async fn workspace(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        workspace_name: String,
        team: Option<&TeamBasis>,
    ) -> Vec<Rollup> {
        let settings = async {
            self.am
                .get_metadata(
                    ctx,
                    workspace_id,
                    gts::GtsTypeId::new(WORKSPACE_SETTINGS_TYPE),
                )
                .await
                .ok()
                .map(|e| e.value)
        };
        let (projects, settings) = tokio::join!(
            self.children_of(ctx, workspace_id, PROJECT_TENANT_TYPE),
            settings
        );
        // The children were listed in order to walk into them, so this count
        // is what that listing already said — not a second question asked for
        // the number alone.
        let mut out = vec![Rollup::workspace(
            workspace_id,
            workspace_name,
            u32::try_from(projects.len()).unwrap_or(u32::MAX),
            icon_in(settings.as_ref()),
        )];
        // A workspace's projects at once: what they count is asked once for
        // all of them, and each one's configuration beside it.
        out.extend(self.projects(ctx, workspace_id, projects, team).await);
        out
    }

    /// What every project of one workspace counts, asked of each source once
    /// for all of them: a few statements per workspace, whatever its size.
    ///
    /// Asking per project is what made this endpoint slow once the counts
    /// moved into the domain model (studio-web#1077): each project's read
    /// went through every row of its type in the organization, so a
    /// workspace of 19 projects read the organization's documents 19 times
    /// over, several times each.
    async fn counts(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        projects: &[(Uuid, String)],
    ) -> ProjectCounts {
        if projects.is_empty() {
            return ProjectCounts::default();
        }
        // The counts live in the workspace's organization's model, whatever
        // tenant the caller's token names. A platform administrator's home is
        // the root: `/rollups?workspace_id=` read the root's model and the
        // projects list said "0 open findings" beside an Overview with 213
        // (walks of 2026-11-17 and 2026-11-18). The workspace was just listed
        // as the caller, so the caller reaches it.
        // A workspace whose organization cannot be read stays as the caller.
        let org = crate::org_scope::org_of(self.am.as_ref(), ctx, workspace_id).await;
        let in_org = if org != workspace_id && org != ctx.subject_tenant_id() {
            crate::org_scope::acting_in(ctx, org).unwrap_or_else(|_| ctx.clone())
        } else {
            ctx.clone()
        };
        let ctx = &in_org;
        let ids: Vec<Uuid> = projects.iter().map(|(id, _)| *id).collect();
        let scopes: Vec<String> = ids.iter().map(Uuid::to_string).collect();
        let documents = async {
            match &self.documents {
                Some(counter) => counter.project_documents(ctx, workspace_id, &ids).await,
                None => HashMap::new(),
            }
        };
        let findings = async {
            match &self.artifacts {
                Some(counter) => {
                    counter
                        .count_nodes_in_projects(ctx, FINDING_TYPE_LEAF, &scopes)
                        .await
                }
                None => HashMap::new(),
            }
        };
        let signals = async {
            match &self.signals {
                Some(source) => source.row_signals_in(ctx, &scopes, ACTIVITY_DAYS).await,
                None => HashMap::new(),
            }
        };
        // The organization's phases, one read for the workspace: the model
        // answers every project of the organization, and the rows below keep
        // the ones listed here.
        let phases = async {
            let source = self.phases.as_ref()?;
            // The kit's port takes the core's proof that the caller reaches
            // the organization: the workspace was just listed as the caller.
            let reached =
                studio_kit_ports::reach::Reached::vouch(crate::org_scope::voucher(), ctx, org)
                    .ok()?;
            match source.phases_in(&reached).await {
                Ok(phases) => phases,
                Err(e) => {
                    tracing::warn!(organization_id = %org, error = %e, "studio-organizations: the projects' phases could not be read");
                    None
                }
            }
        };
        let (documents, findings, signals, phases) =
            tokio::join!(documents, findings, signals, phases);
        ProjectCounts {
            documents,
            findings,
            signals,
            phases: phases.unwrap_or_default(),
        }
    }

    /// One project, for a screen that shows a project rather than a portfolio.
    pub async fn one_project(&self, ctx: &SecurityContext, project_id: Uuid) -> Option<Rollup> {
        let tenant = self.am.get_tenant(ctx, project_id).await.ok()?;
        // Bindings are stored against the PARENT workspace and scoped to the
        // project. Without the parent this would count nothing, which is better
        // than counting the wrong rows — so it says it does not know.
        let workspace_id = tenant.parent_id?.0;
        let organization = match self.am.get_tenant(ctx, workspace_id).await {
            Ok(workspace) => workspace.parent_id.map(|p| p.0),
            Err(_) => None,
        };
        let team = self.team_basis(ctx, organization).await;
        self.projects(
            ctx,
            workspace_id,
            vec![(project_id, tenant.name)],
            team.as_ref(),
        )
        .await
        .pop()
    }

    /// The organization's roster and access config, or `None` when either is
    /// unknown — and then every project under it reports its team as unknown.
    ///
    /// `organization` is the workspace's parent. It has to be an organization
    /// tenant: membership is recorded per organization (ADR-0011 §2), so a
    /// workspace hanging anywhere else has nobody who can be said to belong
    /// to it, and counting the members of whatever it hangs under would be a
    /// number about a different place.
    ///
    /// The parent is read as the caller, so the roster is only ever asked
    /// about an organization the caller's tenant scope reaches.
    async fn team_basis(
        &self,
        ctx: &SecurityContext,
        organization: Option<Uuid>,
    ) -> Option<TeamBasis> {
        let roster = self.roster.as_ref()?;
        let org = organization?;
        let tenant = self.am.get_tenant(ctx, org).await.ok()?;
        if tenant.tenant_type.as_deref() != Some(ORGANIZATION_TENANT_TYPE) {
            return None;
        }
        let (members, access) = tokio::join!(
            roster.active_members(org),
            crate::access_config::try_read(self.am.as_ref(), ctx, org),
        );
        Some(TeamBasis {
            members: members.ok()?,
            access: access?,
        })
    }

    /// Children of `parent` of one tenant type, as `(id, name)`.
    ///
    /// An unreadable parent yields no children rather than an error: a
    /// self-managed subtree refusing an ancestor is tenant isolation working as
    /// designed, and the rest of the portfolio still renders.
    async fn children_of(
        &self,
        ctx: &SecurityContext,
        parent: Uuid,
        tenant_type: &str,
    ) -> Vec<(Uuid, String)> {
        children_of(self.am.as_ref(), ctx, parent, tenant_type)
            .await
            .unwrap_or_default()
    }

    /// Every project's configuration and what its workspace counted, read
    /// side by side, then one row per project.
    async fn projects(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        projects: Vec<(Uuid, String)>,
        team: Option<&TeamBasis>,
    ) -> Vec<Rollup> {
        // A few configurations at once, in the order of `projects`: a
        // workspace of twenty projects asked account-management twenty times
        // at the same moment, beside every other workspace's.
        use futures_util::StreamExt;
        let ids: Vec<Uuid> = projects.iter().map(|(id, _)| *id).collect();
        let configs = futures_util::stream::iter(ids)
            .map(|id| async move { tokio::join!(self.config(ctx, id), self.archived(ctx, id)) })
            .buffered(PARALLEL_CONFIGS)
            .collect::<Vec<(Option<serde_json::Value>, bool)>>();
        let (counts, configs) = tokio::join!(self.counts(ctx, workspace_id, &projects), configs);
        projects
            .into_iter()
            .zip(configs)
            .map(|((project_id, name), (config, archived))| {
                let mut row = project(workspace_id, project_id, name, team, &counts, config);
                row.archived = Some(archived);
                row
            })
            .collect()
    }

    /// Whether the project is archived, read as the caller; not archived when
    /// its row cannot be read, so a list never hides a project by mistake.
    async fn archived(&self, ctx: &SecurityContext, project_id: Uuid) -> bool {
        super::archive::read_as(self.am.as_ref(), ctx, project_id)
            .await
            .map(|row| row.archived)
            .unwrap_or(false)
    }

    /// The project's own configuration, or `None` when it has none or it
    /// could not be read -- its kind and brief are then simply not shown.
    async fn config(&self, ctx: &SecurityContext, project_id: Uuid) -> Option<serde_json::Value> {
        self.am
            .get_metadata(ctx, project_id, gts::GtsTypeId::new(PROJECT_CONFIG_TYPE))
            .await
            .ok()
            .map(|e| e.value)
    }
}

/// What a workspace's projects count, keyed by project: see
/// [`Sources::counts`]. A project missing from a map is unknown there.
#[derive(Default)]
struct ProjectCounts {
    documents: HashMap<Uuid, ProjectDocumentCounts>,
    findings: HashMap<String, u32>,
    signals: HashMap<String, RowSignals>,
    phases: HashMap<Uuid, String>,
}

/// One project's row, every part settled on its own: its counts out of what
/// its workspace counted, its configuration as read.
fn project(
    workspace_id: Uuid,
    project_id: Uuid,
    name: String,
    team: Option<&TeamBasis>,
    counts: &ProjectCounts,
    config: Option<serde_json::Value>,
) -> Rollup {
    let scope = project_id.to_string();
    let docs = counts.documents.get(&project_id);
    let documents = docs.and_then(|d| d.bindings);
    let specs = docs.and_then(|d| d.specs);
    let findings = counts.findings.get(&scope).copied();
    let signals = counts.signals.get(&scope).cloned();
    let team = team.map(|basis| team_of(basis, &scope));
    let repos = repos_in(config.as_ref());
    let text = |key: &str| {
        config
            .as_ref()
            .and_then(|c| c.get(key))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Rollup {
        id: project_id,
        name,
        kind: RollupKind::Project,
        parent_id: Some(workspace_id),
        projects: None,
        documents,
        findings,
        repos,
        project_kind: text("kind"),
        brief: text("brief"),
        attributes: attributes_in(config.as_ref()),
        specs,
        signals,
        team,
        icon: icon_in(config.as_ref()),
        phase: counts.phases.get(&project_id).cloned(),
        archived: None,
    }
}

/// How many people are on a project's team.
///
/// ── What "team" means, decided here ────────────────────────────────────────
///
/// **The people who may work in the project, counted from Studio's own
/// records: active organization memberships, narrowed by the organization's
/// access config.** Never from the IdP. Keycloak's users-per-tenant is a
/// projection of group membership, not the authority for who belongs
/// (ADR-0011 §1–2), and on a stand whose project tenants have no IdP group
/// it answers 503 for every row — which the first version of this column
/// rendered as a table of `—`.
///
/// A project has no membership of its own: projects are tenants of the
/// organization, and reaching one is membership rather than a privilege
/// (ADR-0019 §2). So the answer depends on the organization's access model,
/// exactly as the prototype's project Team screen does (`people.tsx`):
///
/// - **`tenant` model** (every organization today, and the default when the
///   organization has no access config): everyone in the organization can
///   work in every project, so the team is **every active member**.
/// - **`roles` model**: a role decides who may work where, so the team is
///   **the active members holding a member grant on this project** —
///   scoped to it, or organization-wide. A grant naming somebody who is not
///   an active member counts for nothing, because a role only ever narrows
///   membership and never widens it (ADR-0019 §1).
///
/// Each person is counted once however many logins or grants they have: a
/// grant names a token subject, so it matches a member through any of their
/// sign-in subjects, and a person is also matched when a grant names them
/// directly.
///
/// Suspended members are not in `members` at all (`OrganizationRoster`
/// hands out active ones only), so a suspended person is never on a team.
fn team_of(basis: &TeamBasis, project_id: &str) -> u32 {
    let mut people: HashSet<&str> = HashSet::new();
    if basis.access.is_roles_model() {
        let granted: HashSet<&str> = basis
            .access
            .subjects_granted_on_project(project_id)
            .collect();
        for member in &basis.members {
            let on_project = granted.contains(member.person.as_str())
                || member.subjects.iter().any(|s| granted.contains(s.as_str()));
            if on_project {
                people.insert(member.person.as_str());
            }
        }
    } else {
        people.extend(basis.members.iter().map(|m| m.person.as_str()));
    }
    u32::try_from(people.len()).unwrap_or(u32::MAX)
}

/// How many repositories a project has, by its config (`project_sources`).
///
/// `None` in means the config could not be read, and `None` out says so. A
/// config that simply lists no `sources` is `Some(0)` — the project really has
/// none, which is a different sentence and renders differently.
///
/// Pulled out of the read so the distinction can be tested without standing up
/// an account-management client: this is the rule, the read is plumbing.
fn repos_in(config: Option<&serde_json::Value>) -> Option<u32> {
    let repos = crate::project_sources::parse(config?).len();
    Some(u32::try_from(repos).unwrap_or(u32::MAX))
}

/// The icon a configuration records (`{"icon": {"glyph", "color"}}`), or
/// `None` when it records none or not both halves of one. Which glyphs and
/// colours exist is the portal's to say; this only carries them.
fn icon_in(config: Option<&serde_json::Value>) -> Option<(String, String)> {
    let icon = config?.get("icon")?;
    let part = |key: &str| {
        icon.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 32)
            .map(str::to_owned)
    };
    Some((part("glyph")?, part("color")?))
}

/// The longest text value [`attributes_in`] carries.
const MAX_ATTRIBUTE_CHARS: usize = 120;

/// The configuration's top-level values a list may filter on: every text
/// value up to [`MAX_ATTRIBUTE_CHARS`] characters, every number and every
/// boolean, by name. Objects, lists and long text (the brief, the sources)
/// are left out: a row is not the place for them. `None` when the
/// configuration could not be read, an empty map when it holds none.
fn attributes_in(
    config: Option<&serde_json::Value>,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let config = config?.as_object()?;
    Some(
        config
            .iter()
            .filter(|(_, v)| match v {
                serde_json::Value::String(s) => s.chars().count() <= MAX_ATTRIBUTE_CHARS,
                serde_json::Value::Number(_) | serde_json::Value::Bool(_) => true,
                _ => false,
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

/// The children of `parent` of one tenant type, every page of them.
///
/// The one place the tenant tree is listed: the rollups walk it, and
/// [`super::port::ProjectsOf`] answers another gear from it. A listing that
/// fails is an error here, so a caller that must not mistake "could not tell"
/// for "none" (a registry that would drop every project's components) can
/// tell; the rollups settle it as empty, their rule for a subtree they cannot
/// see.
pub(crate) async fn children_of(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    parent: Uuid,
    tenant_type: &str,
) -> anyhow::Result<Vec<(Uuid, String)>> {
    use toolkit_odata::CursorV1;
    /// A tree deeper than this many pages of children is not walked further.
    const MAX_PAGES: usize = 50;
    let mut out = Vec::new();
    let mut query = ODataQuery::default();
    for _ in 0..MAX_PAGES {
        let page = am
            .list_children(ctx, parent, &query)
            .await
            .map_err(|e| anyhow::anyhow!("listing the children of {parent}: {e}"))?;
        out.extend(
            page.items
                .into_iter()
                .filter(|t| t.tenant_type.as_deref() == Some(tenant_type))
                .map(|t| (t.id.0, t.name)),
        );
        let Some(next) = page.page_info.next_cursor else {
            return Ok(out);
        };
        let cursor = CursorV1::decode(&next).map_err(|e| {
            anyhow::anyhow!("account-management returned an undecodable cursor: {e}")
        })?;
        query = ODataQuery::default().with_cursor(cursor);
    }
    Ok(out)
}

/// One project of an organization, with the workspace it sits in (the
/// organization port's, `studio_kit_ports::org`).
pub use studio_kit_ports::org::OrgProject;

/// Every project tenant under the organization `org`: its workspaces, then
/// each workspace's projects -- the same two levels the portfolio walks.
pub(crate) async fn projects_of(
    am: &dyn AccountManagementClient,
    ctx: &SecurityContext,
    org: Uuid,
) -> anyhow::Result<Vec<OrgProject>> {
    let workspaces = children_of(am, ctx, org, WORKSPACE_TENANT_TYPE).await?;
    let mut tree = Vec::with_capacity(workspaces.len());
    for workspace in workspaces {
        let projects = children_of(am, ctx, workspace.0, PROJECT_TENANT_TYPE).await?;
        tree.push((workspace, projects));
    }
    Ok(flatten_projects(tree))
}

/// A tenant as the walk lists it: its id and name.
type Tenant = (Uuid, String);

/// The walked tree as a list, in the order it was walked.
fn flatten_projects(tree: Vec<(Tenant, Vec<Tenant>)>) -> Vec<OrgProject> {
    tree.into_iter()
        .flat_map(|((workspace_id, workspace_name), projects)| {
            projects.into_iter().map(move |(id, name)| OrgProject {
                id,
                name,
                workspace_id,
                workspace_name: workspace_name.clone(),
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "rollups_tests.rs"]
mod counting_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn projects_are_listed_per_workspace_in_tree_order() {
        let ws = |n: u128| (Uuid::from_u128(n), format!("w{n}"));
        let found = flatten_projects(vec![
            (ws(1), vec![(Uuid::from_u128(11), "b".to_string())]),
            (ws(2), Vec::new()),
            (
                ws(3),
                vec![
                    (Uuid::from_u128(31), "c".to_string()),
                    (Uuid::from_u128(32), "d".to_string()),
                ],
            ),
        ]);
        let ids: Vec<(u128, u128)> = found
            .iter()
            .map(|p| (p.workspace_id.as_u128(), p.id.as_u128()))
            .collect();
        assert_eq!(ids, vec![(1, 11), (3, 31), (3, 32)]);
        assert_eq!(found[0].name, "b");
        assert_eq!(found[0].workspace_name, "w1");
    }

    #[test]
    fn attributes_carry_the_short_top_level_values_only() {
        let long = "x".repeat(MAX_ATTRIBUTE_CHARS + 1);
        let config = json!({
            "status": "testing",
            "type": "product",
            "count": 3,
            "flag": true,
            "brief": long,
            "sources": [{"url": "u"}],
            "icon": {"glyph": "g", "color": "c"},
            "nothing": null,
        });
        let attrs = attributes_in(Some(&config)).unwrap();
        let mut keys: Vec<&str> = attrs.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["count", "flag", "status", "type"]);
        assert_eq!(attrs["status"], "testing");
        assert_eq!(attributes_in(None), None);
        assert_eq!(attributes_in(Some(&json!([]))), None);
    }

    /// The distinction the whole file turns on, at the one place it is decided.
    #[test]
    fn a_config_that_could_not_be_read_is_unknown_not_empty() {
        assert_eq!(repos_in(None), None);
    }

    #[test]
    fn a_config_without_sources_means_the_project_has_none() {
        assert_eq!(repos_in(Some(&json!({}))), Some(0));
        assert_eq!(repos_in(Some(&json!({ "sources": [] }))), Some(0));
    }

    #[test]
    fn repositories_are_counted_as_listed() {
        let config = json!({ "sources": [
            { "full_path": "a/a", "clone_url": "https://h/a/a" },
            { "full_path": "a/b", "clone_url": "https://h/a/b" },
            { "full_path": "a/c", "clone_url": "https://h/a/c" },
        ]});
        assert_eq!(repos_in(Some(&config)), Some(3));
    }

    /// A `sources` of the wrong shape is a malformed document, not a claim
    /// that the project has repositories nobody can name.
    #[test]
    fn a_sources_field_of_the_wrong_shape_counts_as_none_listed() {
        assert_eq!(repos_in(Some(&json!({ "sources": "nope" }))), Some(0));
    }

    #[test]
    fn an_icon_is_carried_only_when_both_halves_are_there() {
        let both = json!({ "icon": { "glyph": "rocket", "color": "teal" } });
        assert_eq!(
            icon_in(Some(&both)),
            Some(("rocket".to_owned(), "teal".to_owned()))
        );
        assert_eq!(
            icon_in(Some(&json!({ "icon": { "glyph": "rocket" } }))),
            None
        );
        assert_eq!(icon_in(Some(&json!({ "icon": "rocket" }))), None);
        assert_eq!(icon_in(Some(&json!({}))), None);
        assert_eq!(icon_in(None), None);
    }

    /* ── team_of ── */

    fn member(person: &str, subjects: &[&str]) -> RosterMember {
        RosterMember {
            person: person.to_owned(),
            subjects: subjects.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn basis(members: Vec<RosterMember>, access: serde_json::Value) -> TeamBasis {
        TeamBasis {
            members,
            access: serde_json::from_value(access).expect("valid access config"),
        }
    }

    fn grant(subject: &str, scope: &str, scope_id: Option<&str>) -> serde_json::Value {
        json!({
            "subjectType": "member", "subjectId": subject, "roleKey": "editor",
            "scopeType": scope, "scopeId": scope_id,
        })
    }

    fn three() -> Vec<RosterMember> {
        vec![
            member("p-ada", &["kc-ada", "gh-ada"]),
            member("p-bob", &["kc-bob"]),
            member("p-cy", &["kc-cy"]),
        ]
    }

    /// The tenant model: everybody in the organization works in every
    /// project, whatever grants the document happens to carry.
    #[test]
    fn under_the_tenant_model_the_team_is_every_active_member() {
        let b = basis(
            three(),
            json!({ "model": "tenant", "grants": [grant("kc-ada", "project", Some("p1"))] }),
        );
        assert_eq!(team_of(&b, "p1"), 3);
        assert_eq!(team_of(&b, "p2"), 3);
    }

    /// No access config at all reads as the default document: the tenant
    /// model, which is what every organization that exists is on.
    #[test]
    fn an_organization_with_no_access_config_counts_every_member() {
        let b = TeamBasis {
            members: three(),
            access: AccessConfig::default(),
        };
        assert_eq!(team_of(&b, "p1"), 3);
    }

    /// An organization with no members has a team of zero — a known zero,
    /// which is the distinction the whole file turns on.
    #[test]
    fn an_empty_organization_has_a_team_of_zero() {
        let b = basis(Vec::new(), json!({}));
        assert_eq!(team_of(&b, "p1"), 0);
    }

    #[test]
    fn under_the_roles_model_the_team_is_who_holds_a_grant_there() {
        let b = basis(
            three(),
            json!({ "model": "roles", "grants": [
                grant("kc-ada", "org", None),
                grant("kc-bob", "project", Some("p1")),
                grant("kc-cy", "project", Some("p2")),
            ] }),
        );
        assert_eq!(team_of(&b, "p1"), 2, "ada org-wide, bob on p1");
        assert_eq!(team_of(&b, "p2"), 2, "ada org-wide, cy on p2");
        assert_eq!(team_of(&b, "p3"), 1, "only the org-wide grant");
    }

    /// One person, two logins, a grant through each: one head.
    #[test]
    fn a_person_is_counted_once_however_many_logins_and_grants() {
        let b = basis(
            three(),
            json!({ "model": "roles", "grants": [
                grant("kc-ada", "project", Some("p1")),
                grant("gh-ada", "project", Some("p1")),
                grant("kc-ada", "org", None),
            ] }),
        );
        assert_eq!(team_of(&b, "p1"), 1);
    }

    /// A grant naming the person id rather than a login still finds them.
    #[test]
    fn a_grant_naming_the_person_matches_them() {
        let b = basis(
            three(),
            json!({ "model": "roles", "grants": [grant("p-bob", "project", Some("p1"))] }),
        );
        assert_eq!(team_of(&b, "p1"), 1);
    }

    /// A role narrows membership and never widens it: a grant for somebody
    /// who is not an active member — never joined, left, or suspended —
    /// puts nobody on the team.
    #[test]
    fn a_grant_for_a_non_member_counts_for_nothing() {
        let b = basis(
            three(),
            json!({ "model": "roles", "grants": [
                grant("kc-stranger", "project", Some("p1")),
                grant("kc-bob", "project", Some("p1")),
            ] }),
        );
        assert_eq!(team_of(&b, "p1"), 1);
    }

    /// Team grants are not people, as the prototype's Team screen treats them.
    #[test]
    fn a_team_grant_puts_no_person_on_the_project() {
        let b = basis(
            three(),
            json!({ "model": "roles", "grants": [{
                "subjectType": "team", "subjectId": "kc-ada", "roleKey": "editor",
                "scopeType": "project", "scopeId": "p1",
            }] }),
        );
        assert_eq!(team_of(&b, "p1"), 0);
    }

    #[test]
    fn a_rollup_names_its_kind_the_way_the_api_spells_it() {
        assert_eq!(RollupKind::Workspace.as_str(), "workspace");
        assert_eq!(RollupKind::Project.as_str(), "project");
    }
}
