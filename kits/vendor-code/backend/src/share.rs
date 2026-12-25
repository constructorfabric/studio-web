//! A project share (ADR-0086): a vendor organization shares one of its
//! projects with a company organization, as numbered versions of the parts it
//! chose, each part copied when the version is published.
//!
//! This module is the model and its rules, and nothing that reaches out:
//! what a share is, which step may follow which, and what a version records.
//! `store` keeps it, `service` checks who asks and runs the steps.
//!
//! - A share is `invited` when it starts, then `accepted` or `declined` by an
//!   owner of the company organization; the vendor may revoke an invited or
//!   an accepted share at any time (`revoked`).
//! - The selection (its parts) may change while the share is live; a change
//!   is the share's at once and reaches the company only in the next
//!   published version.
//! - A version is numbered per share (1, 2, 3, …). It is `publishing` while
//!   its parts are copied, then `published` when every part was copied or
//!   `failed` when one was not; once it is either, nothing changes it.
//! - After revoke no version is published.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The account-management metadata type the shares are kept under, one row
/// per organization: the shares it gives (as the vendor) and the shares it
/// received (as the company). Written only by this gear, as itself
/// (`studio_kit_ports::access::GearHeldMetadata`).
pub const SHARES_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.vendor_code.project_shares.v1~";

/// The account-management metadata type the frozen artifact copies are kept
/// under, on the vendor's organization: content addressed by its SHA-256, so
/// an artifact unchanged across versions is kept once.
pub const ARTIFACTS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.vendor_code.share_artifacts.v1~";

/// Where a share stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareState {
    Invited,
    Accepted,
    Declined,
    Revoked,
}

impl ShareState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Invited => "invited",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Revoked => "revoked",
        }
    }
}

/// The kinds of part a share may hold: step 1 of ADR-0086 §4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PartKind {
    /// One of the project's repositories, copied as a one-commit snapshot.
    Repository,
    /// The project's specifications, copied as a frozen set of files.
    Specifications,
    /// The project's dependency and component map, copied as it reads; only
    /// where the dependency-map kit answers for the project (#1220).
    DependencyMap,
}

impl PartKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Repository => "repository",
            Self::Specifications => "specifications",
            Self::DependencyMap => "dependency-map",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "repository" => Some(Self::Repository),
            "specifications" => Some(Self::Specifications),
            "dependency-map" => Some(Self::DependencyMap),
            _ => None,
        }
    }

    /// Whether a part of this kind is a frozen artifact, not a repository.
    pub fn is_artifact(self) -> bool {
        !matches!(self, Self::Repository)
    }
}

/// Where a repository part goes when the company organization has no Git
/// space: a repository the vendor names, through a connection, as today's
/// snapshot does. Ignored once the company has a Git space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryTarget {
    pub tenant: Uuid,
    pub connection_id: Uuid,
    pub repository: String,
}

/// A repository of the vendor's project, selected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryPart {
    /// The vendor's connection that reaches the repository.
    pub connection_id: Uuid,
    /// `owner/name`, or a GitLab group path.
    pub full_path: String,
    /// The branch, tag or commit a version copies.
    pub git_ref: String,
    /// The repository's name in the company's Git space; its last segment
    /// when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<RepositoryTarget>,
}

/// One part of a selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharePart {
    pub kind: PartKind,
    /// For a `repository` part only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<RepositoryPart>,
}

impl SharePart {
    /// How the part is named on a version and in a refusal: its kind, and the
    /// repository's path for a repository.
    pub fn key(&self) -> String {
        match &self.repository {
            Some(r) => format!("repository:{}", r.full_path),
            None => self.kind.as_str().to_owned(),
        }
    }
}

/// Why a selection is not one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadSelection {
    pub field: String,
    pub why: String,
}

fn bad(field: impl Into<String>, why: impl Into<String>) -> BadSelection {
    BadSelection {
        field: field.into(),
        why: why.into(),
    }
}

/// A repository path: `owner/name`, or a GitLab group path of any depth.
pub fn repository_ok(r: &str) -> bool {
    let r = r.trim().trim_matches('/');
    r.contains('/')
        && r.split('/').all(|s| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && !s.starts_with('-')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
}

/// A repository's name in a Git space: one path segment.
pub fn name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 100
        && !n.starts_with(['-', '.'])
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The selection, checked and put in order: at least one part, a kind other
/// than `repository` once, a repository once, each repository a path and a
/// ref. Repositories keep the order given; the artifacts follow them.
pub fn checked_selection(parts: Vec<SharePart>) -> Result<Vec<SharePart>, BadSelection> {
    if parts.is_empty() {
        return Err(bad("parts", "a share holds at least one part"));
    }
    let mut repositories: Vec<SharePart> = Vec::new();
    let mut artifacts: Vec<SharePart> = Vec::new();
    for (i, mut part) in parts.into_iter().enumerate() {
        let field = format!("parts[{i}]");
        match part.kind {
            PartKind::Repository => {
                let Some(r) = part.repository.as_mut() else {
                    return Err(bad(field, "a repository part names its repository"));
                };
                r.full_path = r.full_path.trim().trim_matches('/').to_owned();
                if !repository_ok(&r.full_path) {
                    return Err(bad(
                        format!("{field}.repository.full_path"),
                        "a repository is owner/name or group/subgroup/name",
                    ));
                }
                r.git_ref = r.git_ref.trim().to_owned();
                if !crate::snapshot::ref_ok(&r.git_ref) {
                    return Err(bad(
                        format!("{field}.repository.git_ref"),
                        "a branch, tag or commit",
                    ));
                }
                if let Some(n) = &r.name
                    && !name_ok(n.trim())
                {
                    return Err(bad(
                        format!("{field}.repository.name"),
                        "one path segment: letters, digits, `.`, `_` and `-`",
                    ));
                }
                if let Some(t) = &r.target
                    && !repository_ok(&t.repository)
                {
                    return Err(bad(
                        format!("{field}.repository.target.repository"),
                        "a repository is owner/name or group/subgroup/name",
                    ));
                }
                let path = r.full_path.to_ascii_lowercase();
                if repositories.iter().any(|p| {
                    p.repository
                        .as_ref()
                        .is_some_and(|q| q.full_path.to_ascii_lowercase() == path)
                }) {
                    return Err(bad(field, "this repository is selected twice"));
                }
                repositories.push(part);
            }
            kind => {
                if part.repository.is_some() {
                    return Err(bad(
                        format!("{field}.repository"),
                        format!("a {} part names no repository", kind.as_str()),
                    ));
                }
                if artifacts.iter().any(|p| p.kind == kind) {
                    return Err(bad(
                        field,
                        format!("the {} part is selected twice", kind.as_str()),
                    ));
                }
                artifacts.push(part);
            }
        }
    }
    let mut names: Vec<String> = Vec::new();
    for (i, part) in repositories.iter().enumerate() {
        let Some(r) = &part.repository else {
            continue;
        };
        if r.target.is_some() {
            continue;
        }
        let name = target_name(r).to_ascii_lowercase();
        if names.contains(&name) {
            return Err(bad(
                format!("parts[{i}].repository.name"),
                format!("two repositories would go to one company repository, `{name}`"),
            ));
        }
        names.push(name);
    }
    artifacts.sort_by_key(|p| p.kind);
    repositories.extend(artifacts);
    Ok(repositories)
}

/// A repository part's name in the company's Git space: the one it was
/// given, else its path's last segment.
pub fn target_name(r: &RepositoryPart) -> String {
    r.name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| sanitized(r.full_path.rsplit('/').next().unwrap_or("")))
}

/// `segment` as a repository name in a Git space: letters, digits, `.`, `_`
/// and `-`, anything else `-`, not starting with `-` or `.`.
pub fn sanitized(segment: &str) -> String {
    let s: String = segment
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_start_matches(['-', '.']).to_owned();
    if s.is_empty() {
        "repository".to_owned()
    } else {
        s.chars().take(100).collect()
    }
}

/// The names proposed for the repositories `paths` in a company's Git space
/// (ADR-0086 Amendment 1), in order. A repository with a name in `fixed`
/// keeps it. Any other is its path's last segment, so the company project's
/// checkout directories are the vendor's; where two would share one, each
/// is its path without the vendor's top group, flattened with `-`
/// (`acme/billing/core` → `billing-core`), else its whole path flattened;
/// a name still taken gets `-2`, `-3`.
pub fn proposed_names(paths: &[String], fixed: &[Option<String>]) -> Vec<String> {
    let segments = |p: &str| -> Vec<String> {
        p.trim()
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let last = |p: &str| sanitized(segments(p).last().map(String::as_str).unwrap_or(""));
    let fixed_of = |i: usize| -> Option<String> {
        fixed
            .get(i)
            .and_then(|f| f.as_deref())
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(str::to_owned)
    };
    let mut taken: Vec<String> = (0..paths.len())
        .filter_map(fixed_of)
        .map(|n| n.to_ascii_lowercase())
        .collect();
    let lasts: Vec<String> = paths.iter().map(|p| last(p).to_ascii_lowercase()).collect();
    let mut out = Vec::with_capacity(paths.len());
    for (i, path) in paths.iter().enumerate() {
        if let Some(name) = fixed_of(i) {
            out.push(name);
            continue;
        }
        let own = last(path);
        let shared = (0..paths.len())
            .filter(|&j| j != i && fixed_of(j).is_none())
            .any(|j| lasts[j] == lasts[i]);
        let mut name = if !shared && !taken.contains(&own.to_ascii_lowercase()) {
            own.clone()
        } else {
            let segs = segments(path);
            let without_top = if segs.len() > 2 {
                sanitized(&segs[1..].join("-"))
            } else {
                sanitized(&segs.join("-"))
            };
            if taken.contains(&without_top.to_ascii_lowercase()) && segs.len() > 2 {
                sanitized(&segs.join("-"))
            } else {
                without_top
            }
        };
        if taken.contains(&name.to_ascii_lowercase()) {
            let base = name.clone();
            let mut n = 2;
            while taken.contains(&name.to_ascii_lowercase()) {
                name = format!("{base}-{n}");
                n += 1;
            }
        }
        taken.push(name.to_ascii_lowercase());
        out.push(name);
    }
    out
}

/// One of the project's repositories, as its Sources name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRepository {
    pub connection_id: Uuid,
    pub full_path: String,
    /// The branch Sources check it out at.
    pub branch: Option<String>,
}

/// What a row of Share project asks for one repository: another name, another
/// ref. Absent fields keep what the share has, else the proposal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepositoryChoice {
    pub full_path: String,
    pub name: Option<String>,
    pub git_ref: Option<String>,
}

/// The repository parts of a whole-project share (ADR-0086 Amendment 1):
/// every repository of the project, in its order; each keeps the name and
/// ref `previous` gave it unless `choices` says otherwise, a new one gets its
/// proposed name and its branch in Sources (else `main`). A choice for a
/// repository the project does not have is refused.
pub fn whole_project_parts(
    repositories: &[ProjectRepository],
    previous: &[SharePart],
    choices: &[RepositoryChoice],
) -> Result<Vec<SharePart>, BadSelection> {
    let same = |a: &str, b: &str| {
        a.trim()
            .trim_matches('/')
            .eq_ignore_ascii_case(b.trim().trim_matches('/'))
    };
    for (i, c) in choices.iter().enumerate() {
        if !repositories
            .iter()
            .any(|r| same(&r.full_path, &c.full_path))
        {
            return Err(bad(
                format!("repositories[{i}].full_path"),
                format!("{} is not one of the project's repositories", c.full_path),
            ));
        }
    }
    let prior = |path: &str| {
        previous
            .iter()
            .filter_map(|p| p.repository.as_ref())
            .find(|r| same(&r.full_path, path))
    };
    let choice = |path: &str| choices.iter().find(|c| same(&c.full_path, path));
    let paths: Vec<String> = repositories
        .iter()
        .map(|r| r.full_path.trim().trim_matches('/').to_owned())
        .collect();
    let fixed: Vec<Option<String>> = repositories
        .iter()
        .map(|r| {
            choice(&r.full_path)
                .and_then(|c| c.name.clone())
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty())
                .or_else(|| prior(&r.full_path).and_then(|p| p.name.clone()))
        })
        .collect();
    let names = proposed_names(&paths, &fixed);
    Ok(repositories
        .iter()
        .zip(names)
        .map(|(r, name)| {
            let git_ref = choice(&r.full_path)
                .and_then(|c| c.git_ref.clone())
                .map(|g| g.trim().to_owned())
                .filter(|g| !g.is_empty())
                .or_else(|| prior(&r.full_path).map(|p| p.git_ref.clone()))
                .or_else(|| r.branch.clone().filter(|b| !b.trim().is_empty()))
                .unwrap_or_else(|| "main".to_owned());
            SharePart {
                kind: PartKind::Repository,
                repository: Some(RepositoryPart {
                    connection_id: r.connection_id,
                    full_path: r.full_path.trim().trim_matches('/').to_owned(),
                    git_ref,
                    name: Some(name),
                    target: prior(&r.full_path).and_then(|p| p.target.clone()),
                }),
            }
        })
        .collect())
}

/// The id of the company's project of share `share`: derived from it, so
/// asking for it again is the same project.
pub fn linked_project_id(share: Uuid) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("studio:vendor-code:share-project:{share}").as_bytes(),
    )
}

/// Where a version stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionState {
    Publishing,
    Published,
    Failed,
}

impl VersionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Publishing => "publishing",
            Self::Published => "published",
            Self::Failed => "failed",
        }
    }
}

/// Where one part of a version stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartState {
    Copying,
    Copied,
    Failed,
}

impl PartState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Copying => "copying",
            Self::Copied => "copied",
            Self::Failed => "failed",
        }
    }
}

/// What a version copied of one part: the copy's references, never its
/// content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopiedPart {
    pub kind: Option<PartKind>,
    pub state: Option<PartState>,
    // A repository: the vendor's side and the copy's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    /// The vendor's commit whose tree was copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_tenant: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_connection_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_repository: Option<String>,
    /// The company's branch the snapshot went on, and its commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// What the company's project clones the copy from: no credential in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_url: Option<String>,
    /// The `vendor_code.snapshot` run that copies it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<Uuid>,
    // An artifact: the frozen copy's id and its content hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    /// How many files a frozen set holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl CopiedPart {
    pub fn key(&self) -> String {
        match (&self.kind, &self.source_repository) {
            (Some(PartKind::Repository), Some(r)) => format!("repository:{r}"),
            (Some(k), _) => k.as_str().to_owned(),
            (None, _) => String::new(),
        }
    }
}

/// One publication of a share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareVersion {
    pub number: u32,
    pub state: VersionState,
    pub created_at: String,
    pub created_by: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    pub parts: Vec<CopiedPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A project share, as the vendor's organization keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectShare {
    pub id: Uuid,
    pub vendor_organization_id: Uuid,
    pub project_id: Uuid,
    pub company_organization_id: Uuid,
    /// The project's and the vendor's names, as the invitation shows them:
    /// a company reads nothing else of the vendor's project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_name: Option<String>,
    pub state: ShareState,
    /// What the next version copies.
    pub selection: Vec<SharePart>,
    pub invited_by: Uuid,
    pub invited_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_by: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
    /// The company's linked "Work on vendor code" project, once one is made
    /// (#1216).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_project_id: Option<Uuid>,
    #[serde(default)]
    pub versions: Vec<ShareVersion>,
    pub updated_at: String,
    /// The share follows the project (ADR-0086 Amendment 1): each version
    /// reads the project's repositories again, so one added later joins it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_project: bool,
    /// A company repository a version makes is private.
    #[serde(default = "yes")]
    pub private: bool,
    /// The product's name in a snapshot's commit subject; the project's name
    /// when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_name: Option<String>,
    /// The company project's last creation run, and the version it holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_run_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_version: Option<u32>,
    /// The company's workspace its project goes to, chosen when the share
    /// was accepted (ADR-0086 Amendment 3); the company's first workspace
    /// when absent (a share accepted before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_workspace_id: Option<Uuid>,
    /// The models the share's code may be sent to, as the vendor set them
    /// (#1307, `model_rules`); the installation's default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_models: Option<Vec<String>>,
    /// The company's narrowing of [`Self::allowed_models`]: a model must be
    /// on both. Written by the company, in the vendor's ledger, as an answer
    /// to the share is; none when the company did not narrow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_models: Option<Vec<String>>,
    /// The vendor's files that ship as they are in a company's running
    /// product (static assets, `public/…`), as `*` globs on their repository
    /// paths (#1306): build protection lets an image carry these and refuses
    /// any other copy of the vendor's files. Set by the vendor alone; the
    /// company cannot widen it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_paths: Vec<String>,
}

fn yes() -> bool {
    true
}

/// A share another organization gives this one, as the company keeps it: a
/// pointer to the vendor's record, so the company finds its invitations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivedShare {
    pub share_id: Uuid,
    pub vendor_organization_id: Uuid,
    pub at: String,
}

/// One organization's row: the shares it gives and those it received.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    #[serde(default)]
    pub given: Vec<ProjectShare>,
    #[serde(default)]
    pub received: Vec<ReceivedShare>,
}

impl Ledger {
    pub fn share(&self, id: Uuid) -> Option<&ProjectShare> {
        self.given.iter().find(|s| s.id == id)
    }

    pub fn share_mut(&mut self, id: Uuid) -> Option<&mut ProjectShare> {
        self.given.iter_mut().find(|s| s.id == id)
    }

    pub fn received(&self, id: Uuid) -> Option<&ReceivedShare> {
        self.received.iter().find(|r| r.share_id == id)
    }
}

/// Why a step may not follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The share is not in a state the step follows from (`reason`, said).
    State(&'static str, String),
    /// A version that is published or failed does not change.
    VersionFinal(u32),
    /// No such version.
    NoVersion(u32),
    /// No such share.
    NoShare,
}

/// Reasons a refusal names, for a client to branch on.
pub const SHARE_REVOKED: &str = "SHARE_REVOKED";
pub const SHARE_DECLINED: &str = "SHARE_DECLINED";
pub const SHARE_ANSWERED: &str = "SHARE_ANSWERED";
pub const VERSION_PUBLISHING: &str = "VERSION_PUBLISHING";

impl ProjectShare {
    /// The share as it starts: invited, its selection as given.
    #[allow(clippy::too_many_arguments)]
    pub fn invite(
        id: Uuid,
        vendor_organization_id: Uuid,
        project_id: Uuid,
        company_organization_id: Uuid,
        selection: Vec<SharePart>,
        by: Uuid,
        at: &str,
    ) -> Self {
        Self {
            id,
            vendor_organization_id,
            project_id,
            company_organization_id,
            project_name: None,
            vendor_name: None,
            company_name: None,
            state: ShareState::Invited,
            selection,
            invited_by: by,
            invited_at: at.to_owned(),
            answered_by: None,
            answered_at: None,
            revoked_by: None,
            revoked_at: None,
            linked_project_id: None,
            versions: Vec::new(),
            updated_at: at.to_owned(),
            whole_project: false,
            private: true,
            product_name: None,
            linked_run_id: None,
            linked_version: None,
            company_workspace_id: None,
            allowed_models: None,
            company_models: None,
            runtime_paths: Vec::new(),
        }
    }

    /// Whether the share is invited or accepted: a step may follow.
    pub fn is_live(&self) -> bool {
        matches!(self.state, ShareState::Invited | ShareState::Accepted)
    }

    fn live(&self) -> Result<(), Refused> {
        match self.state {
            ShareState::Revoked => Err(Refused::State(
                SHARE_REVOKED,
                "the share was revoked".to_owned(),
            )),
            ShareState::Declined => Err(Refused::State(
                SHARE_DECLINED,
                "the company declined the share; start a new one".to_owned(),
            )),
            ShareState::Invited | ShareState::Accepted => Ok(()),
        }
    }

    /// Change what the next version copies. Versions already published keep
    /// what they copied.
    pub fn select(&mut self, selection: Vec<SharePart>, at: &str) -> Result<(), Refused> {
        self.live()?;
        self.selection = selection;
        self.updated_at = at.to_owned();
        Ok(())
    }

    /// The newest published version's number.
    pub fn latest_published(&self) -> Option<u32> {
        self.versions
            .iter()
            .filter(|v| v.state == VersionState::Published)
            .map(|v| v.number)
            .max()
    }

    pub fn version(&self, number: u32) -> Option<&ShareVersion> {
        self.versions.iter().find(|v| v.number == number)
    }

    /// Start the next version from the selection as it is now: numbered one
    /// after the last, `publishing`, each part `copying`. One version is
    /// published at a time.
    pub fn begin_version(&mut self, by: Uuid, at: &str) -> Result<u32, Refused> {
        self.live()?;
        if let Some(v) = self
            .versions
            .iter()
            .find(|v| v.state == VersionState::Publishing)
        {
            return Err(Refused::State(
                VERSION_PUBLISHING,
                format!("version {} is still being published", v.number),
            ));
        }
        let number = self.versions.iter().map(|v| v.number).max().unwrap_or(0) + 1;
        let parts = self
            .selection
            .iter()
            .map(|p| CopiedPart {
                kind: Some(p.kind),
                state: Some(PartState::Copying),
                source_repository: p.repository.as_ref().map(|r| r.full_path.clone()),
                git_ref: p.repository.as_ref().map(|r| r.git_ref.clone()),
                ..CopiedPart::default()
            })
            .collect();
        self.versions.push(ShareVersion {
            number,
            state: VersionState::Publishing,
            created_at: at.to_owned(),
            created_by: by,
            finished_at: None,
            parts,
            error: None,
        });
        self.updated_at = at.to_owned();
        Ok(number)
    }

    /// Record what was copied of part `key` of version `number`, and settle
    /// the version once no part is copying: `published` when every part was
    /// copied, `failed` when one was not. Answers the version's state.
    pub fn record_part(
        &mut self,
        number: u32,
        key: &str,
        copied: CopiedPart,
        at: &str,
    ) -> Result<VersionState, Refused> {
        let version = self
            .versions
            .iter_mut()
            .find(|v| v.number == number)
            .ok_or(Refused::NoVersion(number))?;
        if version.state != VersionState::Publishing {
            return Err(Refused::VersionFinal(number));
        }
        let Some(part) = version.parts.iter_mut().find(|p| p.key() == key) else {
            return Err(Refused::NoVersion(number));
        };
        let kind = part.kind;
        *part = CopiedPart { kind, ..copied };
        if part.state.is_none() {
            part.state = Some(PartState::Copied);
        }
        settle(version, at);
        self.updated_at = at.to_owned();
        Ok(version.state)
    }

    /// The company's owner accepts.
    pub fn accept(&mut self, by: Uuid, at: &str) -> Result<(), Refused> {
        self.answer(ShareState::Accepted, by, at)
    }

    /// The company's owner declines. A declined share stays declined.
    pub fn decline(&mut self, by: Uuid, at: &str) -> Result<(), Refused> {
        self.answer(ShareState::Declined, by, at)
    }

    fn answer(&mut self, to: ShareState, by: Uuid, at: &str) -> Result<(), Refused> {
        self.live()?;
        if self.state != ShareState::Invited {
            return Err(Refused::State(
                SHARE_ANSWERED,
                format!("the share was {} already", self.state.as_str()),
            ));
        }
        self.state = to;
        self.answered_by = Some(by);
        self.answered_at = Some(at.to_owned());
        self.updated_at = at.to_owned();
        Ok(())
    }

    /// The vendor revokes: no version is published after. What the company
    /// received stays with it (ADR-0086 §7, recommendation).
    pub fn revoke(&mut self, by: Uuid, at: &str) -> Result<(), Refused> {
        if self.state == ShareState::Revoked {
            return Err(Refused::State(
                SHARE_REVOKED,
                "the share was revoked already".to_owned(),
            ));
        }
        self.state = ShareState::Revoked;
        self.revoked_by = Some(by);
        self.revoked_at = Some(at.to_owned());
        self.updated_at = at.to_owned();
        Ok(())
    }
}

/// A publishing version with no part copying any more is settled.
fn settle(version: &mut ShareVersion, at: &str) {
    if version
        .parts
        .iter()
        .any(|p| p.state == Some(PartState::Copying))
    {
        return;
    }
    let failed: Vec<String> = version
        .parts
        .iter()
        .filter(|p| p.state == Some(PartState::Failed))
        .map(|p| {
            format!(
                "{}: {}",
                p.key(),
                p.error.as_deref().unwrap_or("not copied")
            )
        })
        .collect();
    version.state = if failed.is_empty() {
        VersionState::Published
    } else {
        version.error = Some(failed.join("; "));
        VersionState::Failed
    };
    version.finished_at = Some(at.to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-12-15T10:00:00Z";
    const LATER: &str = "2026-12-15T11:00:00Z";

    fn repo(path: &str) -> SharePart {
        SharePart {
            kind: PartKind::Repository,
            repository: Some(RepositoryPart {
                connection_id: Uuid::from_u128(1),
                full_path: path.to_owned(),
                git_ref: "main".to_owned(),
                name: None,
                target: None,
            }),
        }
    }

    fn artifact(kind: PartKind) -> SharePart {
        SharePart {
            kind,
            repository: None,
        }
    }

    fn share(selection: Vec<SharePart>) -> ProjectShare {
        ProjectShare::invite(
            Uuid::from_u128(9),
            Uuid::from_u128(0x7e),
            Uuid::from_u128(0x7e1),
            Uuid::from_u128(0xc0),
            selection,
            Uuid::from_u128(7),
            AT,
        )
    }

    #[test]
    fn a_selection_is_checked_and_its_artifacts_follow_its_repositories() {
        let checked = checked_selection(vec![
            artifact(PartKind::DependencyMap),
            repo(" acme/web/ "),
            artifact(PartKind::Specifications),
            repo("acme/api"),
        ])
        .unwrap();
        let keys: Vec<String> = checked.iter().map(SharePart::key).collect();
        assert_eq!(
            keys,
            [
                "repository:acme/web",
                "repository:acme/api",
                "specifications",
                "dependency-map"
            ]
        );
        for bad in [
            vec![],
            vec![repo("acme/web"), repo("ACME/web")],
            vec![
                artifact(PartKind::Specifications),
                artifact(PartKind::Specifications),
            ],
            vec![SharePart {
                kind: PartKind::Repository,
                repository: None,
            }],
            vec![repo("web")],
            vec![SharePart {
                kind: PartKind::Specifications,
                repository: repo("acme/web").repository,
            }],
        ] {
            assert!(checked_selection(bad.clone()).is_err(), "{bad:?}");
        }
        let mut bad_ref = repo("acme/web");
        bad_ref.repository.as_mut().unwrap().git_ref = "-x".to_owned();
        assert!(checked_selection(vec![bad_ref]).is_err());
    }

    #[test]
    fn names_are_the_last_segment_flattened_where_two_would_collide() {
        let paths: Vec<String> = [
            "acme/web/shop",
            "acme/billing/core",
            "acme/mobile/shop",
            "acme/billing/api",
            "other/api",
        ]
        .map(str::to_owned)
        .to_vec();
        let names = proposed_names(&paths, &[]);
        assert_eq!(
            names,
            [
                "web-shop",
                "core",
                "mobile-shop",
                "billing-api",
                "other-api"
            ]
        );
        // A name given is kept; a proposal steps around it.
        let names = proposed_names(
            &["acme/web".to_owned(), "acme/site".to_owned()],
            &[None, Some("web".to_owned())],
        );
        assert_eq!(names, ["acme-web", "web"]);
        assert_eq!(sanitized(" My Repo!"), "My-Repo-");
        assert_eq!(sanitized("..."), "repository");
    }

    #[test]
    fn a_whole_project_share_takes_every_repository_and_keeps_what_it_had() {
        let repos = vec![
            ProjectRepository {
                connection_id: Uuid::from_u128(1),
                full_path: "acme/web".into(),
                branch: Some("develop".into()),
            },
            ProjectRepository {
                connection_id: Uuid::from_u128(1),
                full_path: "acme/api".into(),
                branch: None,
            },
        ];
        let first = whole_project_parts(&repos, &[], &[]).unwrap();
        let r0 = first[0].repository.as_ref().unwrap();
        assert_eq!(
            (r0.name.as_deref(), r0.git_ref.as_str()),
            (Some("web"), "develop")
        );
        assert_eq!(first[1].repository.as_ref().unwrap().git_ref, "main");

        // Shared again: a renamed row keeps its name, a new repository joins.
        let renamed = whole_project_parts(
            &repos,
            &first,
            &[RepositoryChoice {
                full_path: "acme/api".into(),
                name: Some("backend".into()),
                git_ref: Some("v2".into()),
            }],
        )
        .unwrap();
        let mut more = repos.clone();
        more.push(ProjectRepository {
            connection_id: Uuid::from_u128(1),
            full_path: "acme/docs".into(),
            branch: None,
        });
        let again = whole_project_parts(&more, &renamed, &[]).unwrap();
        let names: Vec<String> = again
            .iter()
            .map(|p| target_name(p.repository.as_ref().unwrap()))
            .collect();
        assert_eq!(names, ["web", "backend", "docs"]);
        assert_eq!(again[1].repository.as_ref().unwrap().git_ref, "v2");

        // A choice for a repository the project lacks is refused.
        assert!(
            whole_project_parts(
                &repos,
                &[],
                &[RepositoryChoice {
                    full_path: "acme/none".into(),
                    ..RepositoryChoice::default()
                }]
            )
            .is_err()
        );
        // Two rows may not name one company repository.
        let mut clash = first.clone();
        clash[1].repository.as_mut().unwrap().name = Some("WEB".into());
        assert!(checked_selection(clash).is_err());
        assert_eq!(
            linked_project_id(Uuid::from_u128(9)),
            linked_project_id(Uuid::from_u128(9))
        );
        assert_ne!(
            linked_project_id(Uuid::from_u128(9)),
            linked_project_id(Uuid::from_u128(8))
        );
    }

    #[test]
    fn a_share_kept_before_these_fields_reads_as_private_and_not_whole() {
        let mut v = serde_json::to_value(share(vec![repo("acme/web")])).unwrap();
        let o = v.as_object_mut().unwrap();
        o.remove("private");
        o.remove("whole_project");
        let back: ProjectShare = serde_json::from_value(v).unwrap();
        assert!(back.private && !back.whole_project);
    }

    #[test]
    fn a_share_is_invited_then_accepted_or_declined_once() {
        let mut s = share(vec![repo("acme/web")]);
        assert_eq!(s.state, ShareState::Invited);
        s.accept(Uuid::from_u128(5), LATER).unwrap();
        assert_eq!(s.state, ShareState::Accepted);
        assert_eq!(s.answered_by, Some(Uuid::from_u128(5)));
        assert!(matches!(
            s.decline(Uuid::from_u128(5), LATER),
            Err(Refused::State(SHARE_ANSWERED, _))
        ));

        let mut d = share(vec![repo("acme/web")]);
        d.decline(Uuid::from_u128(5), LATER).unwrap();
        assert!(matches!(
            d.accept(Uuid::from_u128(5), LATER),
            Err(Refused::State(SHARE_DECLINED, _))
        ));
        // Nothing is published of a declined share, nor is it selected.
        assert!(d.begin_version(Uuid::from_u128(7), LATER).is_err());
        assert!(d.select(vec![repo("acme/api")], LATER).is_err());
    }

    #[test]
    fn versions_are_numbered_and_settle_when_every_part_is_copied() {
        let mut s = share(vec![repo("acme/web"), artifact(PartKind::Specifications)]);
        let n = s.begin_version(Uuid::from_u128(7), AT).unwrap();
        assert_eq!(n, 1);
        // One version at a time.
        assert!(matches!(
            s.begin_version(Uuid::from_u128(7), AT),
            Err(Refused::State(VERSION_PUBLISHING, _))
        ));
        let state = s
            .record_part(
                1,
                "specifications",
                CopiedPart {
                    state: Some(PartState::Copied),
                    artifact_id: Some("sha256:abc".to_owned()),
                    content_hash: Some("abc".to_owned()),
                    files: Some(3),
                    ..CopiedPart::default()
                },
                AT,
            )
            .unwrap();
        assert_eq!(state, VersionState::Publishing);
        let state = s
            .record_part(
                1,
                "repository:acme/web",
                CopiedPart {
                    state: Some(PartState::Copied),
                    source_repository: Some("acme/web".to_owned()),
                    source_commit: Some("def".to_owned()),
                    commit: Some("123".to_owned()),
                    ..CopiedPart::default()
                },
                LATER,
            )
            .unwrap();
        assert_eq!(state, VersionState::Published);
        let v = s.version(1).unwrap();
        assert_eq!(v.finished_at.as_deref(), Some(LATER));
        assert_eq!(v.parts[0].kind, Some(PartKind::Repository));
        assert_eq!(v.parts[0].source_commit.as_deref(), Some("def"));
        assert_eq!(v.parts[1].content_hash.as_deref(), Some("abc"));
        assert_eq!(s.latest_published(), Some(1));
        // A published version does not change.
        assert_eq!(
            s.record_part(1, "specifications", CopiedPart::default(), LATER),
            Err(Refused::VersionFinal(1))
        );
        assert_eq!(s.begin_version(Uuid::from_u128(7), LATER), Ok(2));
    }

    #[test]
    fn a_failed_part_fails_the_version() {
        let mut s = share(vec![repo("acme/web"), repo("acme/api")]);
        s.begin_version(Uuid::from_u128(7), AT).unwrap();
        s.record_part(
            1,
            "repository:acme/web",
            CopiedPart {
                state: Some(PartState::Failed),
                source_repository: Some("acme/web".to_owned()),
                error: Some("unreachable".to_owned()),
                ..CopiedPart::default()
            },
            AT,
        )
        .unwrap();
        let state = s
            .record_part(
                1,
                "repository:acme/api",
                CopiedPart {
                    source_repository: Some("acme/api".to_owned()),
                    ..CopiedPart::default()
                },
                AT,
            )
            .unwrap();
        assert_eq!(state, VersionState::Failed);
        let v = s.version(1).unwrap();
        assert!(v.error.as_deref().unwrap().contains("unreachable"));
        assert_eq!(v.parts[1].state, Some(PartState::Copied));
        assert_eq!(s.latest_published(), None);
    }

    #[test]
    fn a_selection_change_reaches_only_the_next_version() {
        let mut s = share(vec![repo("acme/web")]);
        s.begin_version(Uuid::from_u128(7), AT).unwrap();
        s.select(
            vec![repo("acme/web"), artifact(PartKind::Specifications)],
            LATER,
        )
        .unwrap();
        // On the share at once ...
        assert_eq!(s.selection.len(), 2);
        // ... and version 1 still copies what it started with.
        assert_eq!(s.version(1).unwrap().parts.len(), 1);
        s.record_part(1, "repository:acme/web", CopiedPart::default(), LATER)
            .unwrap();
        s.begin_version(Uuid::from_u128(7), LATER).unwrap();
        assert_eq!(s.version(2).unwrap().parts.len(), 2);
    }

    #[test]
    fn after_revoke_nothing_is_published_or_answered() {
        let mut s = share(vec![repo("acme/web")]);
        s.accept(Uuid::from_u128(5), AT).unwrap();
        s.revoke(Uuid::from_u128(7), LATER).unwrap();
        assert_eq!(s.state, ShareState::Revoked);
        assert!(matches!(
            s.begin_version(Uuid::from_u128(7), LATER),
            Err(Refused::State(SHARE_REVOKED, _))
        ));
        assert!(s.select(vec![repo("acme/api")], LATER).is_err());
        assert!(s.accept(Uuid::from_u128(5), LATER).is_err());
        assert!(s.revoke(Uuid::from_u128(7), LATER).is_err());
        // An invited share is revoked too: the invitation is withdrawn.
        let mut i = share(vec![repo("acme/web")]);
        i.revoke(Uuid::from_u128(7), LATER).unwrap();
        assert!(i.accept(Uuid::from_u128(5), LATER).is_err());
    }

    #[test]
    fn the_ledger_reads_a_row_written_before_a_field() {
        let l: Ledger = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(l.given.is_empty() && l.received.is_empty());
        let mut s = share(vec![repo("acme/web")]);
        s.begin_version(Uuid::from_u128(7), AT).unwrap();
        let ledger = Ledger {
            given: vec![s.clone()],
            received: vec![],
        };
        let back: Ledger = serde_json::from_value(serde_json::to_value(&ledger).unwrap()).unwrap();
        assert_eq!(back.share(s.id), Some(&s));
        assert_eq!(
            serde_json::to_value(PartKind::DependencyMap).unwrap(),
            "dependency-map"
        );
    }
}
