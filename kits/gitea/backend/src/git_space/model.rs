//! The Git space's records and rules, with no IO: the platform's ledger of
//! requests, a request's states and the steps its provisioning has taken,
//! and the names it gives things in the installation's Git.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const STATUS_PENDING: &str = "pending";
pub const STATUS_PROVISIONING: &str = "provisioning";
pub const STATUS_READY: &str = "ready";
pub const STATUS_FAILED: &str = "failed";
pub const STATUS_REJECTED: &str = "rejected";

/// Who decided an automatically approved request.
pub const AUTO_APPROVED_BY: &str = "auto";

/// Where the installation Git connection came from: the deployment's Secret.
pub const SOURCE_DEPLOYMENT_SECRET: &str = "deployment_secret";
/// ... or a platform administrator's choice of a root connection.
pub const SOURCE_PLATFORM_ADMIN: &str = "platform_admin";

/// Longest note or rejection reason accepted.
pub const MAX_TEXT_LEN: usize = 2000;

/// The one row the platform's root keeps: its settings and every
/// organization's request (one per organization).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub requests: Vec<GitSpaceRequest>,
    /// Studio's people and their own Gitea accounts (#1330): the link a
    /// push's pusher is read back through.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<PersonAccount>,
}

/// A Studio person's own Gitea account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonAccount {
    /// The person's subject id.
    pub person: Uuid,
    /// The Gitea user ([`person_login`]).
    pub login: String,
    /// Gitea's id of the user, which its events name.
    pub gitea_id: i64,
    /// The organizations whose space it works in.
    #[serde(default)]
    pub orgs: Vec<Uuid>,
    /// The projects whose team it is in, each with its organization.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ProjectSeat>,
    /// RFC 3339.
    pub linked_at: String,
}

/// A person's account's place in one project's team (#1330).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSeat {
    pub project: Uuid,
    pub org: Uuid,
}

impl Ledger {
    /// The person's own account, when linked.
    pub fn person(&self, person: Uuid) -> Option<&PersonAccount> {
        self.people.iter().find(|p| p.person == person)
    }

    pub fn request(&self, org: Uuid) -> Option<&GitSpaceRequest> {
        self.requests.iter().find(|r| r.organization_id == org)
    }

    pub fn request_mut(&mut self, org: Uuid) -> Option<&mut GitSpaceRequest> {
        self.requests.iter_mut().find(|r| r.organization_id == org)
    }
}

/// The platform's settings of the Git space.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The root's Gitea connection Git spaces are provisioned through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<Installation>,
    /// Approve a request the moment it is made.
    #[serde(default)]
    pub auto_approve: bool,
    /// The cluster organizations' CI runners are provisioned on, as a
    /// platform administrator set it (ADR-0090 §5). While it is here it wins
    /// over the deployment's `STUDIO_RUNNER_*` variables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runners: Option<RunnerSettings>,
}

/// Where organizations' runners go and what they run (ADR-0090 §5): the
/// cluster's API server and CA, the runner's image and the job image, both
/// pinned by digest. The cluster's token is in credstore
/// ([`studio_kit_ports::git_space::RUNNER_CLUSTER_SECRET_REF`]), never here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerSettings {
    /// The cluster's API server, `https://`.
    pub cluster_url: String,
    /// The cluster's CA, PEM: not a secret.
    pub cluster_ca: String,
    /// The Gitea runner's image, `…@sha256:<digest>`.
    pub runner_image: String,
    /// The image each job pod runs, `…@sha256:<digest>`.
    pub job_image: String,
    /// RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// The platform administrator who set them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

/// The installation Git: which root connection, and where it came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installation {
    pub connection_id: Uuid,
    /// [`SOURCE_DEPLOYMENT_SECRET`] or [`SOURCE_PLATFORM_ADMIN`].
    pub source: String,
    /// A hash of the Secret's values the seed last applied; never a value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed_hash: Option<String>,
    /// The installation's own organization in its Git, as the Secret names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    /// Whether an admin-scoped token for provisioning is kept
    /// ([`studio_kit_ports::git_space::PROVISIONER_SECRET_REF`]); without one the connection's own
    /// token is used, which must then be an administrator's with `write:admin`.
    #[serde(default)]
    pub provisioner: bool,
    /// RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

/// One organization's request for a Git space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitSpaceRequest {
    pub organization_id: Uuid,
    /// The organization's name when it asked, for the administrator's list.
    pub organization_name: String,
    pub status: String,
    /// The subject who asked.
    pub requested_by: String,
    /// RFC 3339.
    pub requested_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The platform administrator who decided, or [`AUTO_APPROVED_BY`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    /// Why it was rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub progress: Progress,
    /// Why the last provisioning attempt stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// The background run provisioning it, when one was queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<Uuid>,
    pub updated_at: String,
}

/// What provisioning has done so far: each step is recorded when done, so a
/// retry continues where the last attempt stopped.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// The Gitea organization, once made or claimed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gitea_org: Option<String>,
    /// The service user, once made or claimed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_user: Option<String>,
    /// The team that gives the service user write on the organization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_id: Option<i64>,
    #[serde(default)]
    pub member_added: bool,
    /// The organization's Studio connection, the last step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<Uuid>,
}

/// Why a request cannot be made or decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No installation Git is set for the platform.
    NoInstallation,
    /// The organization has no request.
    NotFound,
    /// The request is in a status the action does not apply to.
    WrongStatus(String),
    /// A note or reason is too long, or a reason is missing; or a runner
    /// setting is not what a runner can be provisioned with.
    BadText(&'static str),
    /// No runner settings are stored to clear.
    NoRunnerSettings,
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoInstallation => "NO_INSTALLATION_GIT",
            Self::NotFound => "GIT_SPACE_REQUEST_NOT_FOUND",
            Self::WrongStatus(_) => "GIT_SPACE_REQUEST_STATUS",
            Self::BadText(_) => "GIT_SPACE_TEXT",
            Self::NoRunnerSettings => "RUNNER_SETTINGS_NOT_FOUND",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::NoInstallation => {
                "this platform has no installation Git to make a Git space in".to_owned()
            }
            Self::NotFound => "this organization has not asked for a Git space".to_owned(),
            Self::WrongStatus(s) => format!("the Git space request is {s}"),
            Self::BadText(why) => (*why).to_owned(),
            Self::NoRunnerSettings => "no runner settings are stored".to_owned(),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for Refusal {}

/// Whether a new request may replace `existing`: none, or a rejected one.
/// Any other is answered as it stands (asking twice is the same request).
pub fn may_file_over(existing: Option<&GitSpaceRequest>) -> bool {
    existing.is_none_or(|r| r.status == STATUS_REJECTED)
}

/// Whether approving applies: a pending request, a failed one (a retry), or
/// one provisioning (a run that died is started again; every step is
/// idempotent).
pub fn may_approve(status: &str) -> bool {
    matches!(status, STATUS_PENDING | STATUS_FAILED | STATUS_PROVISIONING)
}

/// Whether rejecting applies: not to a ready space nor one being made.
pub fn may_reject(status: &str) -> bool {
    matches!(status, STATUS_PENDING | STATUS_FAILED)
}

/// A note or reason, trimmed; refused when too long.
pub fn checked_text(raw: Option<&str>) -> Result<Option<String>, Refusal> {
    let text = raw.map(str::trim).filter(|t| !t.is_empty());
    match text {
        Some(t) if t.chars().count() > MAX_TEXT_LEN => Err(Refusal::BadText(
            "a note or reason is at most 2000 characters",
        )),
        t => Ok(t.map(str::to_owned)),
    }
}

/// Longest base name: room for the bot's `-studio` and a `-NN` suffix inside
/// Gitea's 40.
const MAX_BASE_LEN: usize = 28;

/// The Gitea name an organization's Git space starts from: its Studio name
/// as a slug (lower case letters, digits and single dashes), or `org-` and
/// the id's first eight characters when nothing of the name is left.
pub fn base_name(organization_name: &str, org: Uuid) -> String {
    let mut slug = String::new();
    for c in organization_name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let mut slug: String = slug.chars().take(MAX_BASE_LEN).collect();
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        format!("org-{}", &org.simple().to_string()[..8])
    } else {
        slug
    }
}

/// The `n`th name to try for `base` (`n` from 1): `base`, then `base-2`, ….
pub fn candidate(base: &str, n: u32) -> String {
    if n <= 1 {
        base.to_owned()
    } else {
        format!("{base}-{n}")
    }
}

/// How many names are tried before provisioning gives up on collisions.
pub const MAX_CANDIDATES: u32 = 20;

/// The service user of the Git space in the Gitea organization `org`.
pub fn service_user_base(gitea_org: &str) -> String {
    format!("{gitea_org}-studio")
}

/// The Gitea user of Studio person `person`: one per person, whatever the
/// organization (39 characters, under Gitea's 40).
pub fn person_login(person: Uuid) -> String {
    format!("studio-{}", person.simple())
}

/// What marks a Gitea user as Studio person `person`'s.
pub fn person_marker(person: Uuid) -> String {
    format!("Studio person {person}")
}

/// The team of an organization's space Studio's people were put in before
/// their rights followed each project (#1330): write on every repository.
/// Nobody is put in it now, and a person is taken out of it when their next
/// token is made.
pub const PEOPLE_TEAM: &str = "studio-people";

/// The team of a project's people in its organization's space (#1330).
pub fn project_team(project: Uuid) -> String {
    format!("studio-p-{}", project.simple())
}

/// The repository of Gitea organization `gitea_org` clone URL `url` names:
/// its last two path segments, the first being the organization.
pub fn space_repository(url: &str, gitea_org: &str) -> Option<String> {
    let path = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let mut segments = path.trim_end_matches('/').rsplit('/');
    let repo = segments.next()?.trim_end_matches(".git");
    let owner = segments.next()?;
    (owner.eq_ignore_ascii_case(gitea_org)
        && !repo.is_empty()
        && repo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
    .then(|| repo.to_owned())
}

#[cfg(test)]
mod space_repository_tests {
    use super::space_repository;

    #[test]
    fn a_clone_url_names_its_repository_in_the_space() {
        assert_eq!(
            space_repository("https://git.example/acme/app.git", "acme").as_deref(),
            Some("app")
        );
        assert_eq!(
            space_repository("http://gitea:3000/ACME/app", "acme").as_deref(),
            Some("app")
        );
        assert_eq!(
            space_repository("https://git.example/other/app.git", "acme"),
            None
        );
        assert_eq!(space_repository("https://git.example/acme/", "acme"), None);
    }
}

/// What marks a Gitea organization or user as this Studio organization's, so
/// a retry claims what an earlier attempt made and never one somebody else
/// made with the same name.
pub fn marker(org: Uuid) -> String {
    format!("Studio organization {org}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORG: Uuid = Uuid::from_u128(0x1234_5678_9abc_4def_8000_0000_0000_0001);

    #[test]
    fn a_name_becomes_a_gitea_slug() {
        assert_eq!(base_name("Acme Corp.", ORG), "acme-corp");
        assert_eq!(base_name("  --Ünïcode  & Co --", ORG), "n-code-co");
        assert_eq!(base_name("ÄÖÜ", ORG), "org-12345678");
        let long = base_name(&"x".repeat(100), ORG);
        assert_eq!(long.len(), MAX_BASE_LEN);
        assert!(service_user_base(&candidate(&long, MAX_CANDIDATES)).len() <= 40);
    }

    #[test]
    fn collisions_are_numbered_from_two() {
        assert_eq!(candidate("acme", 1), "acme");
        assert_eq!(candidate("acme", 2), "acme-2");
    }

    #[test]
    fn a_request_is_filed_again_only_over_a_rejected_one() {
        let mut r = GitSpaceRequest {
            organization_id: ORG,
            organization_name: "Acme".into(),
            status: STATUS_PENDING.into(),
            requested_by: "u".into(),
            requested_at: "t".into(),
            note: None,
            decided_by: None,
            decided_at: None,
            reason: None,
            progress: Progress::default(),
            last_error: None,
            run_id: None,
            updated_at: "t".into(),
        };
        assert!(may_file_over(None));
        assert!(!may_file_over(Some(&r)));
        r.status = STATUS_REJECTED.into();
        assert!(may_file_over(Some(&r)));
    }

    #[test]
    fn approving_and_rejecting_apply_to_their_statuses() {
        for s in [STATUS_PENDING, STATUS_FAILED, STATUS_PROVISIONING] {
            assert!(may_approve(s), "{s}");
        }
        assert!(!may_approve(STATUS_READY));
        assert!(!may_approve(STATUS_REJECTED));
        assert!(may_reject(STATUS_PENDING));
        assert!(may_reject(STATUS_FAILED));
        assert!(!may_reject(STATUS_READY));
        assert!(!may_reject(STATUS_PROVISIONING));
    }

    #[test]
    fn a_text_is_trimmed_and_bounded() {
        assert_eq!(checked_text(Some("  hi ")).unwrap().as_deref(), Some("hi"));
        assert_eq!(checked_text(Some("   ")).unwrap(), None);
        assert!(checked_text(Some(&"x".repeat(MAX_TEXT_LEN + 1))).is_err());
    }

    #[test]
    fn the_ledger_reads_an_empty_row() {
        let ledger: Ledger = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(ledger, Ledger::default());
    }
}
