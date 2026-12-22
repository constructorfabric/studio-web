//! Publish: a registered component given to the platform (ADR-0042 §4,
//! ADR-0041 P4).
//!
//! `POST /registry/{name}/decisions` with `action: publish`, on a
//! `registered` entry, opens a pull request into the platform's gear
//! repository -- one of the platform's gear repositories (ADR-0046 phase 4):
//! the one the curator names (`target`, a source id), else the one holding
//! most gears of the entry's category; while the platform has none, its
//! catalogue source in mode `gears`, as a platform administrator saved it in
//! the root tenant. It copies the files of
//! the directory the entry is declared in (bounded: [`MAX_FILES`] files and
//! [`MAX_BYTES`] in all, by the tree listing's sizes, refused larger) under
//! the platform's own parent directory for gears -- the one most of its
//! catalogued gears live under, else `gears/` -- on the branch
//! `contribute/<organization>/<name>`. The write goes through studio-product
//! (`studio_kit_ports::gears::GearWrites`) with the platform source's
//! connection, on the core's proof of the root tenant, a platform
//! administrator's (`reach::reach_platform`) -- and only when that source
//! names the root's own connection; into one of the platform's gear
//! repositories, on the core's word that the curator contributes to the
//! platform (`reach::contribute_to_platform`). The gear's files are
//! read through the organization's own connection, never one it inherits
//! from the platform (`PublishError::NotOwnConnection`).
//!
//! `dry_run: true` ([`CatalogService::plan_publish`]) answers the target
//! repository, branch, path and files, refusing what a publish would refuse,
//! and writes and records nothing.
//!
//! The entry stays `registered` and records the `contribution`; the walk
//! makes it `published` once the platform's catalogue has a component by its
//! name (`registry::plan`), and a platform administrator may mark it so by
//! hand (`mark_published`) when the names differ.

use std::collections::BTreeMap;

use async_trait::async_trait;
use toolkit_security::SecurityContext;

use super::candidates::kebab;
use super::gts;
use super::registry::{
    self, Contribution, OccurrenceRecord, RegistryEntry, STATE_EXTRACTED, STATE_REGISTERED,
};
use super::registry_decisions::{
    Action, DecideFailure, Decider, DecisionError, DecisionInput, DecisionRecord, transition,
};
use super::service::{CatalogService, RepoSource};
use studio_kit_ports::gears::GearWrites;
use studio_kit_ports::product::{DeclarationFile, PullRequestText};
use studio_kit_ports::project::RepositoryTarget;

/// The most files a contribution carries.
pub const MAX_FILES: usize = 200;
/// The most bytes a contribution carries, by the tree listing's sizes.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024;

/// Where the platform keeps its gears when its catalogue does not say.
pub const DEFAULT_PARENT: &str = "gears";

/// Directories never copied: build output and vendored trees.
const SKIPPED: [&str; 4] = ["target", "node_modules", ".git", "dist"];

/// Why publishing was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublishError {
    NotFound(String),
    /// Only a `registered` entry is published.
    NotRegistered {
        state: String,
    },
    /// The platform has no catalogue source in mode `gears`.
    NoPlatformRepository,
    /// `target` names none of the platform's gear repositories.
    UnknownTarget(String),
    /// Nothing declares the entry: there is no directory to give.
    NoOccurrence,
    /// The occurrence was recorded before the walk kept its connection.
    NoConnection,
    /// The walk read the gear's repository through a connection the
    /// organization only inherits (the platform's): its files are not the
    /// organization's to read with that token and give.
    NotOwnConnection {
        tenant: uuid::Uuid,
    },
    /// The platform's gear source names a connection outside the root: a
    /// contribution is written only with the platform's own.
    PlatformConnectionNotOwned {
        tenant: uuid::Uuid,
    },
    /// The core does not vouch for the caller contributing to the platform:
    /// a platform administrator, or a gear curator a platform administrator
    /// named, writes into the platform's gear repositories
    /// (`reach::contribute_to_platform`, ADR-0079 Amendment 4).
    NotAContributor,
    /// The platform has no gear repository, and its catalogue source is
    /// written through the root's own connection, on the root's proof: a
    /// platform administrator's (`reach::reach_platform`). A curator who is
    /// not one contributes into a gear repository only.
    SourceIsTheAdministrators,
    /// The directory holds no file to give.
    Empty {
        path: String,
    },
    /// The directory is larger than a contribution carries.
    TooLarge {
        files: usize,
        bytes: u64,
    },
}

impl std::fmt::Display for PublishError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(name) => write!(f, "the registry has no component `{name}`"),
            Self::NotRegistered { state } => write!(
                f,
                "a `{state}` entry cannot be published; register it first"
            ),
            Self::NoPlatformRepository => {
                write!(f, "the platform has no gear repository to contribute to")
            }
            Self::UnknownTarget(id) => write!(
                f,
                "the platform has no gear repository `{id}`; pick one of those Platform › Sources lists"
            ),
            Self::NoOccurrence => write!(
                f,
                "no repository declares this component, so there is nothing to give"
            ),
            Self::NoConnection => write!(
                f,
                "the registry does not know which connection reads this component's repository yet; read the project again"
            ),
            Self::NotOwnConnection { tenant } => write!(
                f,
                "the component's repository is read through a connection of tenant {tenant}, which the organization only inherits; connect the repository on the project's or the organization's Connections page and read the project again"
            ),
            Self::PlatformConnectionNotOwned { tenant } => write!(
                f,
                "the platform's gear repository names a connection of tenant {tenant}, not the platform's own; a platform administrator sets the platform's source again"
            ),
            Self::NotAContributor => write!(
                f,
                "only a platform administrator, or a gear curator a platform administrator named, writes into the platform's gear repositories"
            ),
            Self::SourceIsTheAdministrators => write!(
                f,
                "the platform has no gear repository a curator contributes to: a platform administrator publishes through its catalogue source, or adds a gear repository on Platform › Sources"
            ),
            Self::Empty { path } => write!(f, "`{path}` holds no file to give"),
            Self::TooLarge { files, bytes } => write!(
                f,
                "the component's directory holds {files} files and {bytes} bytes; a contribution carries at most {MAX_FILES} files and {MAX_BYTES} bytes"
            ),
        }
    }
}

/// A refusal by the rules, a decision refused, or a failure.
#[derive(Debug)]
pub enum PublishFailure {
    Refused(PublishError),
    Decision(DecisionError),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for PublishFailure {
    fn from(e: anyhow::Error) -> Self {
        Self::Failed(e)
    }
}

/// The files of the repository an occurrence was found in. The registry's
/// connection-backed reader in production; a table in tests.
#[async_trait]
pub trait OccurrenceFiles: Send + Sync {
    /// Every file at the occurrence's ref, with its size when known.
    async fn listing(
        &self,
        ctx: &SecurityContext,
        occ: &OccurrenceRecord,
    ) -> anyhow::Result<Vec<(String, Option<i64>)>>;

    /// The text of each path; `None` for one that is not text.
    async fn read(
        &self,
        ctx: &SecurityContext,
        occ: &OccurrenceRecord,
        paths: &[String],
    ) -> anyhow::Result<Vec<(String, Option<String>)>>;
}

/// [`OccurrenceFiles`] through the occurrence's own connection, as the walk
/// read it.
pub struct RepositoryFiles<'a>(pub &'a CatalogService);

impl RepositoryFiles<'_> {
    fn reader(&self, occ: &OccurrenceRecord) -> anyhow::Result<super::repo_enrich::RepoEnricher> {
        let repositories = self
            .0
            .repositories()
            .ok_or_else(|| anyhow::anyhow!("no connector service is available to read the gear"))?;
        let tenant = occ
            .tenant
            .ok_or_else(|| anyhow::anyhow!("the occurrence names no tenant"))?;
        super::repo_enrich::RepoEnricher::new(
            repositories,
            tenant,
            occ.connection_id,
            occ.repo.clone(),
            occ.git_ref.clone().unwrap_or_default(),
            super::repo_enrich::RepoMode::parse("gears"),
        )
        .ok_or_else(|| anyhow::anyhow!("the occurrence names no repository"))
    }
}

#[async_trait]
impl OccurrenceFiles for RepositoryFiles<'_> {
    async fn listing(
        &self,
        ctx: &SecurityContext,
        occ: &OccurrenceRecord,
    ) -> anyhow::Result<Vec<(String, Option<i64>)>> {
        let reached = self.0.reach(ctx).await?;
        self.reader(occ)?.file_listing(&reached).await
    }

    async fn read(
        &self,
        ctx: &SecurityContext,
        occ: &OccurrenceRecord,
        paths: &[String],
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        let reached = self.0.reach(ctx).await?;
        self.reader(occ)?.read_texts(&reached, paths).await
    }
}

/// The platform's gear repository: its first catalogue source in mode
/// `gears` (a blank mode is `gears`).
pub fn platform_gear_source(sources: &[RepoSource]) -> Option<&RepoSource> {
    sources.iter().find(|s| {
        let mode = s.mode.trim();
        (mode.is_empty() || mode.eq_ignore_ascii_case("gears")) && !s.repo.trim().is_empty()
    })
}

/// One of the platform's gear repositories a published gear can go into,
/// with how many gears of the entry's category it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishTarget {
    pub source_id: String,
    /// `owner/name`.
    pub repo: String,
    pub gears_in_category: usize,
}

/// The repository a gear goes into: the one `named`, refused when there is
/// none such; else the one holding most gears of its category, the first
/// added on a tie. `None` when there are none to pick from.
pub fn choose_target<'a>(
    targets: &'a [PublishTarget],
    named: Option<&str>,
) -> Result<Option<&'a PublishTarget>, PublishError> {
    if let Some(id) = named {
        return targets
            .iter()
            .find(|t| t.source_id == id)
            .map(Some)
            .ok_or_else(|| PublishError::UnknownTarget(id.to_owned()));
    }
    let mut best: Option<&PublishTarget> = None;
    for t in targets {
        if best.is_none_or(|b| t.gears_in_category > b.gears_in_category) {
            best = Some(t);
        }
    }
    Ok(best)
}

/// How many gears of `category` the engine found in each root, by source id.
/// Engine gears name their category (`gear.gdl`'s `category`); a registry
/// entry with none counts every gear.
pub fn gears_in_category(
    catalogue: &serde_json::Value,
    category: Option<&str>,
) -> BTreeMap<String, usize> {
    let wanted = category.map(str::trim).filter(|c| !c.is_empty());
    let mut counts = BTreeMap::new();
    for g in catalogue
        .get("gears")
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flat_map(|m| m.values())
    {
        let Some(source) = g.get("source").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let theirs = g.get("category").and_then(serde_json::Value::as_str);
        if wanted.is_none_or(|w| theirs.is_some_and(|c| c.eq_ignore_ascii_case(w))) {
            *counts.entry(source.to_owned()).or_insert(0) += 1;
        }
    }
    counts
}

/// The occurrence whose directory is given: one that declares the entry
/// (never a detector's finding), the organization's gear repository first,
/// then by project and path.
pub fn declaring_occurrence(entry: &RegistryEntry) -> Option<&OccurrenceRecord> {
    entry
        .occurrences
        .iter()
        .filter(|o| !o.detected())
        .min_by(|a, b| {
            b.in_organization()
                .cmp(&a.in_organization())
                .then_with(|| a.project_name.cmp(&b.project_name))
                .then_with(|| a.path.cmp(&b.path))
        })
}

/// The files under `dir` (every file when `dir` is the root), build output
/// and vendored trees left out.
pub fn files_under(listing: &[(String, Option<i64>)], dir: &str) -> Vec<(String, Option<i64>)> {
    let dir = dir.trim().trim_matches('/');
    listing
        .iter()
        .filter(|(path, _)| dir.is_empty() || path.starts_with(&format!("{dir}/")))
        .filter(|(path, _)| {
            let rel = relative(path, dir);
            !rel.split('/').any(|seg| SKIPPED.contains(&seg))
        })
        .cloned()
        .collect()
}

/// Refuse a directory larger than a contribution carries.
pub fn bounded(files: &[(String, Option<i64>)]) -> Result<(), PublishError> {
    let bytes: u64 = files
        .iter()
        .map(|(_, s)| u64::try_from(s.unwrap_or(0)).unwrap_or(0))
        .sum();
    if files.len() > MAX_FILES || bytes > MAX_BYTES {
        return Err(PublishError::TooLarge {
            files: files.len(),
            bytes,
        });
    }
    Ok(())
}

fn relative<'a>(path: &'a str, dir: &str) -> &'a str {
    if dir.is_empty() {
        path
    } else {
        path.strip_prefix(dir)
            .map(|p| p.trim_start_matches('/'))
            .unwrap_or(path)
    }
}

/// The platform's parent directory for gears: the one most of its
/// catalogued gears' directories (`repo_path`) sit in, else
/// [`DEFAULT_PARENT`]. Ties go to the shorter, then the first by name.
pub fn contribution_parent(paths: &[String]) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for path in paths {
        let path = path.trim().trim_matches('/');
        if let Some((parent, _)) = path.rsplit_once('/')
            && !parent.is_empty()
        {
            *counts.entry(parent.to_owned()).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .max_by(|(a, x), (b, y)| {
            x.cmp(y)
                .then_with(|| b.len().cmp(&a.len()))
                .then_with(|| b.cmp(a))
        })
        .map(|(p, _)| p)
        .unwrap_or_else(|| DEFAULT_PARENT.to_owned())
}

/// The branch a contribution is written on.
pub fn branch_of(organization: &str, name: &str) -> String {
    let org = kebab(organization);
    let org = if org.is_empty() {
        "organization".to_owned()
    } else {
        org
    };
    format!("contribute/{org}/{}", kebab(name))
}

/// The branch the pull request goes back to: the platform source's ref,
/// unless it names no branch.
pub fn base_of(source: &RepoSource) -> String {
    match source.git_ref.trim() {
        "" | "HEAD" => "main".to_owned(),
        r => r.trim_start_matches("refs/heads/").to_owned(),
    }
}

/// The words of a contribution: the organization, the entry, its owner and
/// capabilities, and why it is given.
pub fn contribution_text(
    organization: &str,
    entry: &RegistryEntry,
    occ: &OccurrenceRecord,
    dest: &str,
    reason: Option<&str>,
    skipped: &[String],
) -> PullRequestText {
    let e = &entry.entry;
    let owner = e
        .owner
        .as_ref()
        .map(|o| format!("{} ({})", o.name, o.kind))
        .unwrap_or_else(|| "nobody named".to_owned());
    let capabilities = if e.capabilities.is_empty() {
        "none named".to_owned()
    } else {
        e.capabilities.join(", ")
    };
    let mut body = format!(
        "**{organization}** contributes the gear `{name}` to the platform.\n\n\
         - Organization: {organization}\n\
         - Component: `{name}` ({kind}){description}\n\
         - Owner: {owner}\n\
         - Capabilities: {capabilities}\n\
         - From: `{repo}` at `{path}`{commit}\n\
         - Placed at: `{dest}`\n\n\
         Why: {reason}\n\n\
         Opened by Studio's component registry. Once this is merged, the \
         platform's catalogue lists the gear and the organization's registry \
         marks it published.",
        name = e.name,
        kind = e.kind,
        description = e
            .description
            .as_deref()
            .map(|d| format!(" -- {d}"))
            .unwrap_or_default(),
        repo = occ.repo,
        path = occ.path,
        commit = occ
            .commit
            .as_deref()
            .map(|c| format!(" (commit {c})"))
            .unwrap_or_default(),
        reason = reason.unwrap_or("no reason given"),
    );
    if !skipped.is_empty() {
        body.push_str(&format!(
            "\n\nNot copied (not text): {}",
            skipped
                .iter()
                .map(|s| format!("`{s}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    PullRequestText {
        message: format!("contribute: {} from {organization}", e.name),
        title: format!("Contribute {} from {organization}", e.name),
        body,
    }
}

/// What a publish writes, before it is written: a dry run's answer.
#[derive(Clone, Debug, PartialEq)]
pub struct PublishPlan {
    /// The platform's gear repository and the connection it is written
    /// through, in the root tenant.
    pub target: RepositoryTarget,
    /// `contribute/<organization>/<name>`.
    pub branch: String,
    /// Where the gear is placed in the platform's repository.
    pub path: String,
    /// The files, at their places there.
    pub files: Vec<DeclarationFile>,
    /// What is not copied (not text), relative to the gear's directory.
    pub skipped: Vec<String>,
    pub text: PullRequestText,
    /// The platform's gear repository it goes into, by source id; `None`
    /// when the platform names its repository by a catalogue source.
    pub source_id: Option<String>,
    /// Every gear repository of the platform it could go into.
    pub targets: Vec<PublishTarget>,
}

impl CatalogService {
    /// What publishing the registered entry `name` would write, and where:
    /// its declaring directory read (bounded) and placed in the platform's
    /// gear repository. Nothing is written. Every refusal of
    /// [`Self::publish_registry`] is made here.
    pub async fn plan_publish(
        &self,
        ctx: &SecurityContext,
        name: &str,
        input: &DecisionInput,
        files: &dyn OccurrenceFiles,
    ) -> Result<(RegistryEntry, PublishPlan), PublishFailure> {
        let wanted = name.trim();
        let entry = self
            .registry_entry(ctx, wanted)
            .await?
            .ok_or_else(|| PublishFailure::Refused(PublishError::NotFound(wanted.to_owned())))?;
        // An extracted gear is what the platform should get (ADR-0044 §5);
        // a registered one still may.
        if transition(Action::Publish, &entry.entry.state, true).is_none()
            || (entry.entry.state != STATE_REGISTERED && entry.entry.state != STATE_EXTRACTED)
        {
            return Err(PublishFailure::Refused(PublishError::NotRegistered {
                state: entry.entry.state.clone(),
            }));
        }

        // The platform's gear repository: one of its gear repositories
        // (ADR-0046 phase 4), else its catalogue source as its administrator
        // saved it -- and written only through the platform's own connection,
        // in the root: a source naming any other tenant's is not the
        // platform's. The platform's tier is read as the catalogue reads it.
        let pctx = self.platform_reader(ctx).await?;
        let (source, source_id, targets) = self
            .publish_target(
                ctx,
                &pctx,
                entry.entry.category.as_deref(),
                input.target.as_deref(),
            )
            .await?;
        if source.tenant != super::tiers::PLATFORM_TENANT {
            return Err(PublishFailure::Refused(
                PublishError::PlatformConnectionNotOwned {
                    tenant: source.tenant,
                },
            ));
        }

        // The directory to give, read as the walk read it -- and only
        // through the organization's own connection, never the platform's
        // token it inherits.
        let occ = declaring_occurrence(&entry)
            .ok_or(PublishFailure::Refused(PublishError::NoOccurrence))?
            .clone();
        let Some(occ_tenant) = occ.tenant else {
            return Err(PublishFailure::Refused(PublishError::NoConnection));
        };
        if !self
            .connection_is_organizations(ctx, occ_tenant, occ.project_id)
            .await
        {
            return Err(PublishFailure::Refused(PublishError::NotOwnConnection {
                tenant: occ_tenant,
            }));
        }
        let octx = match occ.project_id {
            Some(project_id) => self.acting_in(ctx, project_id).await?.acting().clone(),
            None if occ.in_organization() => ctx.clone(),
            None => return Err(PublishFailure::Refused(PublishError::NoConnection)),
        };
        let listing = files.listing(&octx, &occ).await?;
        let wanted_files = files_under(&listing, &occ.path);
        if wanted_files.is_empty() {
            return Err(PublishFailure::Refused(PublishError::Empty {
                path: occ.path.clone(),
            }));
        }
        bounded(&wanted_files).map_err(PublishFailure::Refused)?;
        let paths: Vec<String> = wanted_files.into_iter().map(|(p, _)| p).collect();
        let texts = files.read(&octx, &occ, &paths).await?;

        // Where the platform keeps its gears.
        let platform_paths: Vec<String> = self
            .sink
            .list(&pctx, Some(gts::GEAR_TYPE))
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|n| {
                n.value
                    .get("synced_from")
                    .and_then(serde_json::Value::as_str)
                    .is_none_or(|s| s.eq_ignore_ascii_case(&source.repo))
            })
            .filter_map(|n| {
                n.value
                    .get("repo_path")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
            .collect();
        let dest = format!(
            "{}/{}",
            contribution_parent(&platform_paths),
            kebab(&entry.entry.name)
        );
        let src_dir = occ.path.trim().trim_matches('/').to_owned();
        let mut placed = Vec::new();
        let mut skipped = Vec::new();
        for (path, text) in texts {
            let rel = relative(&path, &src_dir).to_owned();
            match text {
                Some(content) => placed.push(DeclarationFile {
                    path: format!("{dest}/{rel}"),
                    content,
                }),
                None => skipped.push(rel),
            }
        }
        if placed.is_empty() {
            return Err(PublishFailure::Refused(PublishError::Empty {
                path: occ.path.clone(),
            }));
        }

        let org = ctx.subject_tenant_id();
        let organization = self.organization_name(ctx, org).await;
        let branch = branch_of(&organization, &entry.entry.name);
        let text = contribution_text(
            &organization,
            &entry,
            &occ,
            &dest,
            input
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty()),
            &skipped,
        );
        let target = RepositoryTarget {
            tenant: source.tenant,
            connection_id: source.connection_id,
            repo: source.repo.clone(),
            base_branch: base_of(&source),
        };
        Ok((
            entry,
            PublishPlan {
                target,
                branch,
                path: dest,
                files: placed,
                skipped,
                text,
                source_id,
                targets,
            },
        ))
    }

    /// Where a published gear goes: one of the platform's gear repositories
    /// -- `named`, else the one holding most gears of `category` -- as a
    /// source in the root, with its id and every repository it could have
    /// gone into; else, while the platform has none, its catalogue source in
    /// mode `gears`. `ctx` is the caller; `pctx` reads the platform's tier.
    async fn publish_target(
        &self,
        ctx: &SecurityContext,
        pctx: &SecurityContext,
        category: Option<&str>,
        named: Option<&str>,
    ) -> Result<(RepoSource, Option<String>, Vec<PublishTarget>), PublishFailure> {
        // The root's gear repositories, as the core reads them for the
        // platform (`Repositories::platform_gear_repositories`): listing them
        // needs no proof; reading one does (below).
        let ports = self.repositories();
        let repositories = match &ports {
            Some(ports) => ports.platform_gear_repositories().await.unwrap_or_default(),
            None => Vec::new(),
        };
        if repositories.is_empty() {
            if let Some(id) = named {
                return Err(PublishFailure::Refused(PublishError::UnknownTarget(
                    id.to_owned(),
                )));
            }
            let sources = self.list_sources(pctx).await?;
            let source = platform_gear_source(&sources)
                .cloned()
                .ok_or(PublishFailure::Refused(PublishError::NoPlatformRepository))?;
            return Ok((source, None, Vec::new()));
        }
        let counts = match self.gearbox.get() {
            Some(gearbox) => match gearbox.catalogue_json().await {
                Ok((raw, _)) => gears_in_category(&raw, category),
                Err(_) => BTreeMap::new(),
            },
            None => BTreeMap::new(),
        };
        let targets: Vec<PublishTarget> = repositories
            .iter()
            .map(|r| PublishTarget {
                source_id: r.source_id.clone(),
                repo: r.repo.clone(),
                gears_in_category: counts.get(&r.source_id).copied().unwrap_or(0),
            })
            .collect();
        let chosen = choose_target(&targets, named)
            .map_err(PublishFailure::Refused)?
            .ok_or(PublishFailure::Refused(PublishError::NoPlatformRepository))?
            .source_id
            .clone();
        let repo = repositories
            .iter()
            .find(|r| r.source_id == chosen)
            .ok_or(PublishFailure::Refused(PublishError::NoPlatformRepository))?;
        // A gear repository read at its default branch takes the pull
        // request there too.
        let git_ref = if repo.git_ref.is_empty() {
            match &ports {
                // Read on the core's word that the caller contributes to the
                // platform (`reach::contribute_to_platform`).
                Some(ports) => {
                    let contribution = platform_contribution(self, ctx).await?;
                    match ports
                        .open_platform_gear_repository(&contribution, repo.connection_id)
                        .await
                    {
                        Ok(r) => r.default_branch().await.unwrap_or_default(),
                        Err(_) => String::new(),
                    }
                }
                None => String::new(),
            }
        } else {
            repo.git_ref.clone()
        };
        let source = RepoSource {
            tenant: super::tiers::PLATFORM_TENANT,
            connection_id: Some(repo.connection_id),
            repo: repo.repo.clone(),
            git_ref,
            mode: "gears".to_owned(),
        };
        Ok((source, Some(chosen), targets))
    }

    /// Publish the registered entry `name`: plan it ([`Self::plan_publish`]),
    /// open a pull request into the platform's gear repository through
    /// `contributions`, and record a `publish` decision carrying the
    /// contribution. Whether `by` may is the caller's question.
    #[allow(clippy::too_many_arguments)]
    pub async fn publish_registry(
        &self,
        ctx: &SecurityContext,
        name: &str,
        input: &DecisionInput,
        by: &Decider,
        files: &dyn OccurrenceFiles,
        contributions: &dyn GearWrites,
    ) -> Result<(RegistryEntry, Vec<DecisionRecord>), PublishFailure> {
        let (entry, plan) = self.plan_publish(ctx, name, input, files).await?;
        let written = match (&plan.source_id, plan.target.connection_id) {
            // One of the platform's gear repositories: written on the core's
            // word that the caller contributes to the platform (a platform
            // administrator, or a curator the platform named), that
            // repository and nothing else in the root.
            (Some(_), Some(connection_id)) => {
                let contribution = platform_contribution(self, ctx).await?;
                let repositories = self.repositories().ok_or_else(|| {
                    PublishFailure::Failed(anyhow::anyhow!(
                        "no connector service is available to contribute to the platform"
                    ))
                })?;
                let repository = repositories
                    .open_platform_gear_repository(&contribution, connection_id)
                    .await?;
                contribute_to(repository.as_ref(), &plan).await?
            }
            // The platform's catalogue source, while it has no gear
            // repository: written in the root on its proof, a platform
            // administrator's (`reach::reach_platform`).
            _ => {
                let platform = platform_reached(self, ctx).await?;
                contributions
                    .contribute(
                        &platform,
                        &plan.target,
                        &plan.branch,
                        &plan.files,
                        &plan.text,
                    )
                    .await?
            }
        };
        let org = ctx.subject_tenant_id();
        tracing::info!(organization_id = %org, entry = %entry.entry.name, repo = %plan.target.repo, branch = %written.branch, pr = ?written.pr_url, files = plan.files.len(), "components-catalog: registry: a gear was contributed to the platform");

        let mut decided = input.clone();
        decided.dry_run = false;
        decided.contribution = Some(Contribution {
            repo: plan.target.repo.clone(),
            branch: written.branch,
            pr_url: written.pr_url,
            path: plan.path,
            files: plan.files.len(),
            at: registry::now(),
            by: by.id.clone(),
            by_name: by.name.clone(),
        });
        self.decide_registry(ctx, &entry.entry.name, &decided, by)
            .await
            .map_err(|e| match e {
                DecideFailure::Refused(e) => PublishFailure::Decision(e),
                DecideFailure::Failed(e) => PublishFailure::Failed(e),
            })
    }
}

/// The core's word that the caller (`ctx`, or the curator whose answer this
/// is: `service::asker`) contributes to the platform's gear repositories: a
/// platform administrator, or a gear curator in the core's own list
/// (`reach::contribute_to_platform`, ADR-0079 Amendment 4). Anybody else is
/// refused, not failed.
async fn platform_contribution(
    service: &CatalogService,
    ctx: &SecurityContext,
) -> Result<studio_kit_ports::reach::PlatformContribution, PublishFailure> {
    use studio_kit_ports::reach::NotReached;
    let hub = service.hub.get().ok_or_else(|| {
        PublishFailure::Failed(anyhow::anyhow!(
            "the core's reachability check is not running"
        ))
    })?;
    studio_kit_ports::reach::contribute_to_platform(hub, &super::service::asker(ctx))
        .await
        .map_err(|e| match e {
            NotReached::Refused(_) => PublishFailure::Refused(PublishError::NotAContributor),
            e => PublishFailure::Failed(anyhow::Error::new(e)),
        })
}

/// Commit `plan`'s files onto its branch of `repository` and open the pull
/// request back to its base branch: a contribution into one of the
/// platform's gear repositories.
async fn contribute_to(
    repository: &dyn studio_kit_ports::repositories::RepositoryAccess,
    plan: &PublishPlan,
) -> anyhow::Result<studio_kit_ports::product::DeclarationWritten> {
    let base = plan.target.base_branch.as_str();
    let files: Vec<studio_kit_ports::repositories::FileToWrite> = plan
        .files
        .iter()
        .map(|f| studio_kit_ports::repositories::FileToWrite {
            path: f.path.clone(),
            content: f.content.clone(),
        })
        .collect();
    let commit_sha = repository
        .commit_changes(base, &plan.branch, &files, &[], &plan.text.message)
        .await?;
    let pr_url = if plan.branch == base {
        None
    } else {
        repository
            .open_pull_request(&plan.branch, base, &plan.text.title, Some(&plan.text.body))
            .await?
            .url
    };
    Ok(studio_kit_ports::product::DeclarationWritten {
        branch: plan.branch.clone(),
        commit_sha,
        pr_url,
    })
}

/// The core's proof of the platform's root for the caller (`ctx`, or the
/// curator whose answer this is: `service::asker`): a platform
/// administrator's (`reach::reach_platform`, ADR-0079 Amendment 4), for the
/// platform's catalogue source. Anybody else is refused, not failed: a
/// curator answering a request, who contributes into a gear repository only
/// ([`PublishError::SourceIsTheAdministrators`]), and anybody else as not a
/// contributor.
async fn platform_reached(
    service: &CatalogService,
    ctx: &SecurityContext,
) -> Result<studio_kit_ports::reach::Reached, PublishFailure> {
    let refused = if super::service::answer().is_some() {
        PublishError::SourceIsTheAdministrators
    } else {
        PublishError::NotAContributor
    };
    service
        .acting_in(&super::service::asker(ctx), super::tiers::PLATFORM_TENANT)
        .await
        .map_err(
            |e| match e.downcast_ref::<studio_kit_ports::reach::NotReached>() {
                Some(studio_kit_ports::reach::NotReached::Refused(_)) => {
                    PublishFailure::Refused(refused)
                }
                _ => PublishFailure::Failed(e),
            },
        )
}

#[cfg(test)]
#[path = "registry_publish_tests.rs"]
mod tests;
