//! The connector driver contract.
//!
//! A driver knows how to talk to one flavour of provider — a source host
//! (GitLab, GitHub, …), a model provider, or a chat platform. It is
//! deliberately narrow: authenticate, then whatever the one thing that
//! provider is good for happens to be — enumerate repositories, publish a
//! file, or post a message. Everything tenant-shaped — which connections
//! exist, who may see them, where the token is kept — belongs to the connector
//! service, not here, so adding a provider stays a small, local job.
//!
//! Every capability past `test()` is a defaulted method that refuses in the
//! provider's own words, so a driver implements only what its provider can
//! actually do: a Slack driver never learns what a repository is, and the REST
//! layer turns the refusal into a 4xx rather than an empty listing.
//!
//! The write side is deliberately four small calls rather than one "publish"
//! call: resolving a default branch, looking up a branch head, creating a
//! branch, opening a pull request. Each is a thin provider round-trip, and the
//! order they go in is provider-independent — so the composition lives in the
//! service, where it can be read and tested without a provider at all.

use super::references::{NumberRef, ReferenceSyntax};
use super::url_guard::HostRule;
use async_trait::async_trait;

pub const OPTION_PLATFORM_AUTH: &str = "platform_auth";

pub fn platform_auth(options: &std::collections::BTreeMap<String, String>) -> bool {
    options
        .get(OPTION_PLATFORM_AUTH)
        .is_some_and(|v| v == "true")
}

/// Everything a driver needs to reach an installation. Assembled per call by
/// the service from the stored connection plus the credstore secret; drivers
/// never see the catalogue and never cache credentials.
#[derive(Debug, Clone)]
pub struct ConnectionAuth {
    /// Installation root, e.g. `https://gitlab.constr.dev` or
    /// `https://api.github.com`. Trailing slashes are tolerated.
    pub base_url: String,
    /// Personal access token.
    pub token: String,
}

impl ConnectionAuth {
    /// `base_url` without trailing slashes, for safe path concatenation.
    pub fn root(&self) -> &str {
        self.base_url.trim_end_matches('/')
    }
}

/// What a provider is for. Decides which affordances the UI offers: only a
/// source host can be browsed for repositories, only a notification target
/// can be posted to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorCategory {
    /// Git hosting — repositories can be listed and attached to a workspace.
    SourceCode,
    /// Model provider — the credential is handed to agents, nothing to browse.
    Ai,
    /// Chat platform — Studio posts messages into it. Nothing is read back:
    /// the credential is an egress, not a source.
    Notification,
    /// A Kubernetes cluster products are deployed into (ADR-0043). Nothing to
    /// browse: an organization's environments name it, and only the server
    /// uses its credential.
    Cluster,
    /// A repository of gears a tier's corpus is read from (ADR-0046). The
    /// connection is the repository itself; the server clones it for the
    /// Gearbox engine.
    Gears,
    /// An OCI registry a product's images and chart are pushed to and its
    /// clusters pull from (ADR-0048). Nothing to browse: an environment names
    /// it, and only the server uses its credential.
    Registry,
    /// A platform that builds and runs products on hardware it allocates
    /// (Constructor Research, ADR-0049). Signed in to, or its own key pasted.
    Compute,
    /// A service an assembly strategy runs on (ADR-0074, amendment): an
    /// organization's kit names the strategy, the connection holds the
    /// service's address and secret. Nothing to browse; only the server uses
    /// it.
    Service,
}

impl ConnectorCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SourceCode => "source_code",
            Self::Ai => "ai",
            Self::Notification => "notification",
            Self::Cluster => "cluster",
            Self::Registry => "registry",
            Self::Gears => "gears",
            Self::Compute => "compute",
            Self::Service => "service",
        }
    }
}

/// What a credential resolves to, shown after a successful test so a human can
/// confirm they pasted the one they meant to.
///
/// Source hosts answer with a username. Model providers have no account
/// endpoint at all, so their drivers put a short capability summary here
/// instead (e.g. how many models the key can see) — the honest maximum the
/// provider is willing to tell us.
#[derive(Debug, Clone)]
pub struct DriverIdentity {
    pub account: String,
    pub display_name: Option<String>,
    /// The account's picture, when the provider serves one with the
    /// identity (GitLab's `/user` does). Shown beside the account so a
    /// person recognises it; never fetched by Studio itself.
    pub avatar_url: Option<String>,
    /// What else the test looked at, beside the credential working: a
    /// cluster's rights the bootstrap manifest gives (ADR-0043). Reported,
    /// never a failed test. Empty for most providers.
    pub checks: Vec<DriverCheck>,
}

/// One thing a connection test looked at, and what it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverCheck {
    /// What was asked, in a sentence's words: `create namespaces`.
    pub name: String,
    /// Whether it holds.
    pub ok: bool,
    /// Why it does not, or what to do; empty when it holds.
    pub detail: String,
}

/// The credential one call is made with ([`ConnectorDriver::access_token`]).
pub struct AccessToken {
    pub token: String,
    /// A replacement for the stored credential, when the provider rotated it.
    pub rotated: Option<String>,
}

/// What a finished sign-in is kept as ([`ConnectorDriver::signed_in`]).
pub struct SignedIn {
    /// The credential stored for the connection.
    pub stored: String,
    /// The credential the connection is tested with right away.
    pub token: String,
}

/// One repository as the provider describes it.
#[derive(Debug, Clone)]
pub struct RemoteRepo {
    /// Provider-native id, stringified (GitLab numeric, GitHub node id).
    pub id: String,
    /// Short name — the default directory name inside a workspace.
    pub name: String,
    /// Namespaced path, e.g. `hypotheses/hypothesis-workspace`.
    pub full_path: String,
    /// HTTPS clone URL as advertised by the provider.
    pub clone_url: String,
    pub default_branch: Option<String>,
    pub description: Option<String>,
    /// `private` | `internal` | `public` when the provider reports it.
    pub visibility: Option<String>,
}

/// One issue as the provider describes it. Provider-native ids are stringified
/// so the ingest can key GTS instances on them stably across syncs.
#[derive(Debug, Clone)]
pub struct RemoteIssue {
    /// Provider-native id, stringified.
    pub id: String,
    /// Human-facing number within the repository (`#42`).
    pub number: i64,
    pub title: String,
    /// `open` | `closed` as the provider reports it.
    pub state: String,
    /// Login of the author, when the provider exposes it.
    pub author: Option<String>,
    pub body: Option<String>,
    pub url: Option<String>,
    /// RFC 3339 timestamps, passed through verbatim.
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub labels: Vec<String>,
    /// The work item this one is part of (a sub-issue's parent, an epic),
    /// when the provider says.
    pub parent: Option<NumberRef>,
    /// The iteration it is planned into, by name: a milestone, a sprint, a
    /// fix version.
    pub iteration: Option<String>,
}

/// One file (or directory) entry in a repository tree, as the provider
/// describes it. Produced from a recursive tree listing — no file content, just
/// the shape of the repo — so the ingest can turn each path into a File node.
#[derive(Debug, Clone)]
pub struct RemoteFile {
    /// Repo-relative path, e.g. `src/main.rs`.
    pub path: String,
    /// Provider blob/tree sha, stringified — the stable key for the GTS
    /// instance (content-addressed, so it changes only when the file does).
    pub sha: String,
    /// `true` for a directory (tree), `false` for a file (blob).
    pub is_dir: bool,
    /// Size in bytes for blobs, when the provider reports it.
    pub size: Option<i64>,
}

/// A repository's files as the provider listed them, and whether that is all
/// of them.
///
/// The flag is what lets a sync forget a file the repository no longer has. A
/// listing the provider cut short looks exactly like a repository that lost
/// its tail, and forgetting on it would delete files that are still there, so
/// a reader has to be able to tell the two apart.
#[derive(Debug, Clone, Default)]
pub struct RemoteFileList {
    pub files: Vec<RemoteFile>,
    /// Whether the provider truncated the tree for a very large repository.
    pub truncated: bool,
}

/// A pull request opened for a published change — or the one that was already
/// open for the same head and base.
#[derive(Debug, Clone)]
pub struct OpenedPullRequest {
    pub number: i64,
    pub url: Option<String>,
    /// False when a pull request for this head → base was already open and was
    /// reused. Publishing twice should update the branch, not pile up requests.
    pub created: bool,
}

/// An issue opened in a repository.
#[derive(Debug, Clone)]
pub struct CreatedIssue {
    pub number: i64,
    pub url: Option<String>,
}

/// The result of writing one file into a repository.
///
/// Reported back so the caller can link to what it just published and can tell
/// a first publish from a subsequent one without asking the provider again.
#[derive(Debug, Clone)]
pub struct WrittenFile {
    /// Repo-relative path actually written.
    pub path: String,
    /// Branch the commit landed on, as the provider resolved it (the
    /// repository default when the caller named none).
    pub branch: Option<String>,
    /// Blob sha after the write.
    pub sha: String,
    /// The commit the write produced, when the provider reports it.
    pub commit: Option<String>,
    /// Browser URL for the file, when the provider gives one.
    pub url: Option<String>,
    /// False when the file did not exist before this call.
    pub updated: bool,
}

/// One text file read at a ref, and the blob it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFileText {
    pub text: String,
    /// Blob sha, when the provider reports it.
    pub sha: Option<String>,
}

/// One file of a multi-file commit.
#[derive(Debug, Clone)]
pub struct FileToWrite {
    /// Repo-relative path.
    pub path: String,
    pub content: String,
}

/// A repository created through a connection.
#[derive(Debug, Clone)]
pub struct CreatedRepository {
    /// `owner/name`.
    pub full_name: String,
    pub html_url: String,
    pub default_branch: String,
}

/// One pull/merge request as the provider describes it.
#[derive(Debug, Clone, Default)]
pub struct RemotePullRequest {
    pub id: String,
    pub number: i64,
    pub title: String,
    /// `open` | `closed` | `merged`, normalized by the driver.
    pub state: String,
    pub author: Option<String>,
    pub body: Option<String>,
    pub url: Option<String>,
    pub source_branch: Option<String>,
    pub target_branch: Option<String>,
    pub merged: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    /// Whether the author marked it as not ready for review, or `None` when
    /// the provider does not say.
    pub draft: Option<bool>,
    /// Logins asked to review it and not yet answered. GitHub drops a login
    /// from this list when its review arrives and puts it back when review is
    /// asked for again, so the list is "still owed", not "ever asked".
    pub requested_reviewers: Vec<String>,
    /// Teams asked to review it, by name, for the same reason: a team is
    /// owed a review until one of its members gives it.
    pub requested_teams: Vec<String>,
    /// Logins it is assigned to.
    pub assignees: Vec<String>,
    /// The commit at the head of its source branch.
    pub head_sha: Option<String>,
    /// The commit its merge made on the target branch; `None` until merged.
    pub merge_sha: Option<String>,
}

/// One reviewer's standing on a pull request: the last thing they said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteReview {
    pub login: String,
    /// `approved`, `changes_requested` or `commented`. An approval or a
    /// request for changes outweighs a later comment from the same person,
    /// as it does on the provider's own page.
    pub state: String,
}

/// Unresolved review conversations on one open pull request.
///
/// A review thread is not a comment: it is a chain somebody has to either
/// answer or mark resolved. A pull request with forty comments and nothing
/// unresolved is waiting on no one, and a pull request with one open thread
/// is blocked — which is why this is counted separately from
/// [`RemoteComment`] rather than derived from it.
///
/// The reviews ride on the same query: they are read for the same open pull
/// requests, and a second walk of them would double the calls for nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestThreads {
    /// The pull request's number in its repository.
    pub number: i64,
    /// Threads nobody has resolved yet.
    pub open: usize,
    /// Every thread on the pull request, resolved or not.
    pub total: usize,
    /// Each reviewer's last word, one entry per login. Empty when nobody has
    /// reviewed it.
    pub reviews: Vec<RemoteReview>,
}

/// One comment on an issue or pull request. GitHub returns comments for both
/// from a single repo-wide endpoint; `target_number` is the issue/PR number the
/// comment belongs to, so the ingest can link it to that node.
#[derive(Debug, Clone)]
pub struct RemoteComment {
    /// Provider-native id, stringified — the stable key for the GTS instance.
    pub id: String,
    /// Number of the issue/PR this comment is on.
    pub target_number: i64,
    /// Whether it is on a pull request (`Some(true)`) or an issue
    /// (`Some(false)`), for a provider that numbers the two separately
    /// (GitLab: issue 5 and merge request 5 are different items). `None`
    /// where one sequence of numbers covers both, as on GitHub.
    pub target_is_pull_request: Option<bool>,
    pub author: Option<String>,
    pub body: Option<String>,
    pub url: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// A commit status to set: what a check says on a pull request's head.
#[derive(Debug, Clone)]
pub struct CommitStatus {
    pub state: String,
    pub context: String,
    pub description: String,
    pub target_url: Option<String>,
}

/// One commit in a repository.
#[derive(Debug, Clone)]
pub struct RemoteCommit {
    /// Full commit sha — the stable key (content-addressed).
    pub sha: String,
    pub message: Option<String>,
    /// Author login, when the provider maps the commit to an account.
    pub author: Option<String>,
    /// Author display name from the commit metadata.
    pub author_name: Option<String>,
    pub url: Option<String>,
    /// Authored-at RFC 3339 timestamp from the commit metadata.
    pub created_at: Option<String>,
    /// Committed-at RFC 3339 timestamp: when the commit landed, which a
    /// rebase or a squash moves and the authored date does not.
    pub committed_at: Option<String>,
}

/// One CI run on a repository: one run of one workflow, on one commit
/// (ADR-0045). Keyed by the provider's run id; a re-run is the same run with
/// a higher `attempt`.
#[derive(Debug, Clone, Default)]
pub struct RemoteWorkflowRun {
    pub id: i64,
    /// The workflow's name (`Studio Delivery`).
    pub workflow: String,
    /// The workflow's file (`.github/workflows/studio-delivery.yml`).
    pub workflow_path: Option<String>,
    /// What the run shows as its title: the commit subject, a PR title.
    pub title: Option<String>,
    /// What started it: `push`, `pull_request`, `workflow_dispatch`, …
    pub event: Option<String>,
    pub branch: Option<String>,
    pub sha: String,
    /// `queued`, `in_progress`, `completed`, …
    pub status: Option<String>,
    /// For a completed run: `success`, `failure`, `cancelled`, `skipped`, …
    pub conclusion: Option<String>,
    /// Who started it.
    pub actor: Option<String>,
    pub url: Option<String>,
    pub run_number: Option<i64>,
    pub attempt: Option<i64>,
    pub created_at: Option<String>,
    pub started_at: Option<String>,
    pub updated_at: Option<String>,
}

/// A file a CI run uploaded and kept: a build's output, retained by the
/// provider until `expires_at`. The bytes stay with the provider.
#[derive(Debug, Clone, Default)]
pub struct RemoteBuildArtifact {
    pub id: i64,
    pub name: String,
    pub size_in_bytes: Option<i64>,
    /// The provider dropped it: listed, no longer downloadable.
    pub expired: bool,
    pub created_at: Option<String>,
    pub expires_at: Option<String>,
    /// The run that uploaded it ([`RemoteWorkflowRun::id`]).
    pub run_id: Option<i64>,
    pub branch: Option<String>,
    pub sha: Option<String>,
}

/// A release of a repository: a tag with notes and the files attached to it.
#[derive(Debug, Clone, Default)]
pub struct RemoteRelease {
    pub id: i64,
    pub tag: String,
    pub name: Option<String>,
    pub draft: bool,
    pub prerelease: bool,
    pub url: Option<String>,
    pub created_at: Option<String>,
    pub published_at: Option<String>,
    pub assets: Vec<RemoteReleaseAsset>,
}

/// A file attached to a [`RemoteRelease`].
#[derive(Debug, Clone, Default)]
pub struct RemoteReleaseAsset {
    pub id: i64,
    pub name: String,
    pub size: Option<i64>,
    pub content_type: Option<String>,
    pub download_count: Option<i64>,
}

/// What a download link is asked for: a CI run's artifact or a release's
/// asset, by the provider's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadTarget {
    BuildArtifact(i64),
    ReleaseAsset(i64),
}

/// Why a provider gives no download link for a file it does have: it serves
/// the file itself rather than through a signed link (a GitLab with its
/// artifacts on local storage). The caller then fetches it with
/// [`ConnectorDriver::download`], on the connection's credential, and
/// streams it on: the credential never reaches the browser.
#[derive(Debug, Clone)]
pub struct DownloadNeedsProxy {
    pub provider: &'static str,
}

impl std::fmt::Display for DownloadNeedsProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} serves this file itself rather than through a signed link; Studio \
             downloads it on the caller's behalf",
            self.provider
        )
    }
}

impl std::error::Error for DownloadNeedsProxy {}

/// One CI workflow of a repository: what the sync reads its runs by. Its
/// name comes with every run.
#[derive(Debug, Clone, Default)]
pub struct RemoteWorkflow {
    pub id: i64,
    /// `active`, or why it does not run (`disabled_manually`, …).
    pub state: Option<String>,
}

/// One job of a CI run's latest attempt (`build-backend`, `test-prototype`):
/// what a run's single result does not say — which part of it failed, and at
/// which step.
#[derive(Debug, Clone, Default)]
pub struct RemoteWorkflowJob {
    pub id: i64,
    pub name: String,
    /// `queued`, `in_progress`, `completed`, …
    pub status: Option<String>,
    /// For a completed job: `success`, `failure`, `skipped`, …
    pub conclusion: Option<String>,
    /// The first step that failed, when one did.
    pub failed_step: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub url: Option<String>,
}

/// A repository tree read at a ref, for the knowledge-graph sync.
#[derive(Debug, Clone)]
pub struct RepoTree {
    /// The ref the tree was actually read at (default branch when none asked).
    pub git_ref: String,
    /// Every entry (files and directories) in the tree.
    pub entries: Vec<RepoTreeEntry>,
    /// Whether the provider truncated the tree for a very large repository.
    pub truncated: bool,
}

/// One entry of a [`RepoTree`].
#[derive(Debug, Clone)]
pub struct RepoTreeEntry {
    /// Repo-relative path.
    pub path: String,
    /// `true` for a directory (tree), `false` for a file (blob).
    pub is_dir: bool,
}

/// A contributor to a repository, for the knowledge-graph sync.
#[derive(Debug, Clone)]
pub struct Contributor {
    /// Provider login.
    pub login: String,
    /// Display name, when the provider exposes it.
    pub display_name: Option<String>,
    /// Commit count attributed to this contributor.
    pub contributions: u64,
}

/* ── Notifications ── */

/// One place a notification can be delivered: a Slack channel, a Zulip
/// channel, a Discord text channel.
///
/// Only channel-shaped targets are listed. Direct messages to a person are
/// deliberately absent: they need a mapping from a Studio subject to a
/// platform account, which is `studio-identity`'s job (ADR-0012) and not a
/// thing to guess from a display name.
#[derive(Debug, Clone)]
pub struct NotifyTarget {
    /// Provider-native id, and exactly what [`ConnectorDriver::send_message`]
    /// expects back: a Slack channel id (`C0123…`), a Zulip channel name, a
    /// Discord channel id. Opaque to everything above the driver.
    pub id: String,
    /// Human name, without the platform's sigil (`releases`, not `#releases`).
    pub name: String,
    /// Where the target lives, when the platform nests them — a Discord guild,
    /// a Slack team. `None` where the installation *is* the container.
    pub container: Option<String>,
    /// Whether posting needs an invite. Reported so a human can tell why an
    /// otherwise valid channel refuses the message.
    pub private: bool,
    /// Whether a message to this target must carry a topic. True for Zulip,
    /// whose channels are threaded by construction, false everywhere else —
    /// the UI reads it to decide whether to ask for one.
    pub topic_required: bool,
}

/// A notification to deliver.
///
/// Deliberately not a provider payload: no Slack blocks, no Discord embeds. A
/// caller says what happened and, optionally, where to look; each driver
/// renders that into its own platform's idiom. The alternative — passing
/// provider-shaped JSON through — would make every caller know which platform
/// it is talking to, which is the whole thing a connector exists to avoid.
#[derive(Debug, Clone, Default)]
pub struct NotifyMessage {
    /// The message body. Markdown-ish: emphasis and links survive on all three
    /// platforms, anything more exotic is on the caller.
    pub text: String,
    /// A short headline, rendered bold above the body — none of the three
    /// platforms has a first-class title for a plain message.
    pub title: Option<String>,
    /// A link to the thing the message is about, appended as its own line.
    pub link: Option<String>,
    /// Thread/topic within the target. Required by Zulip, ignored by the
    /// others — see [`NotifyTarget::topic_required`].
    pub topic: Option<String>,
}

/// What the platform said about a delivered message.
#[derive(Debug, Clone)]
pub struct SentMessage {
    /// The target it landed in, as the driver resolved it. Echoed because a
    /// webhook driver knows the channel only after the fact — the caller sent
    /// no target at all.
    pub target: String,
    /// Provider-native message id, where the platform returns one. Slack gives
    /// a `ts`, Zulip a numeric id, Discord a snowflake; a Discord webhook
    /// returns nothing unless asked to wait.
    pub id: Option<String>,
}

/* ── The form a connection is made with ──
 *
 * What the portal draws when somebody adds a connection, said by the driver
 * so a client needs no code of its own per provider: which fields, in which
 * order, of what kind, and who may hold the connection.
 */

/// What kind of input a form field is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// One line of text.
    Text,
    /// A credential: hidden while typed, never shown back.
    Secret,
    /// An address.
    Url,
    /// One of [`FormField::choices`] (a model gateway's API flavour).
    Select,
}

impl FieldKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Secret => "secret",
            Self::Url => "url",
            Self::Select => "select",
        }
    }
}

/// One field of the form a connection is made with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormField {
    /// Where the value goes: [`FormField::BASE_URL`], [`FormField::TOKEN`],
    /// or else the name of one of the connection's options.
    pub name: String,
    /// What the field is called above it.
    pub label: String,
    pub kind: FieldKind,
    /// Whether the connection cannot be saved without it.
    pub required: bool,
    /// A sentence beside the field; empty when there is none.
    pub hint: String,
    /// What the empty field shows.
    pub placeholder: String,
    /// A shape the value comes in that a client may help with: `kubeconfig`
    /// (a file or pasted YAML whose cluster server is the address).
    pub format: Option<&'static str>,
    /// A regular expression the whole value matches.
    pub pattern: Option<&'static str>,
    pub max_length: Option<u32>,
    /// A [`FieldKind::Select`]'s choices: value, then label.
    pub choices: Vec<(String, String)>,
}

impl FormField {
    /// The field whose value is the connection's address.
    pub const BASE_URL: &'static str = "base_url";
    /// The field whose value is the connection's credential.
    pub const TOKEN: &'static str = "token";

    fn new(name: &str, label: &str, kind: FieldKind) -> Self {
        Self {
            name: name.to_owned(),
            label: label.to_owned(),
            kind,
            required: false,
            hint: String::new(),
            placeholder: String::new(),
            format: None,
            pattern: None,
            max_length: None,
            choices: Vec::new(),
        }
    }

    /// The address, offered with the provider's default: required when it
    /// has none.
    pub fn base_url(default_base_url: &str) -> Self {
        Self {
            required: default_base_url.is_empty(),
            placeholder: default_base_url.to_owned(),
            ..Self::new(Self::BASE_URL, "Instance URL", FieldKind::Url)
        }
    }

    /// The credential.
    pub fn token(label: &str, placeholder: &str, required: bool) -> Self {
        Self {
            required,
            placeholder: placeholder.to_owned(),
            ..Self::new(Self::TOKEN, label, FieldKind::Secret)
        }
    }

    /// One of the connection's options.
    pub fn option(name: &str, label: &str, kind: FieldKind) -> Self {
        Self::new(name, label, kind)
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn hint(mut self, hint: &str) -> Self {
        self.hint = hint.to_owned();
        self
    }

    pub fn placeholder(mut self, placeholder: &str) -> Self {
        self.placeholder = placeholder.to_owned();
        self
    }

    /// A [`FieldKind::Select`]'s choices: value, then label.
    pub fn choices(mut self, choices: &[(&str, &str)]) -> Self {
        self.choices = choices
            .iter()
            .map(|(value, label)| ((*value).to_owned(), (*label).to_owned()))
            .collect();
        self
    }

    pub fn format(mut self, format: &'static str) -> Self {
        self.format = Some(format);
        self
    }

    pub fn pattern(mut self, pattern: &'static str) -> Self {
        self.pattern = Some(pattern);
        self
    }

    pub fn max_length(mut self, max_length: u32) -> Self {
        self.max_length = Some(max_length);
        self
    }
}

/// Who may hold a connection of a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// The organization or a person: the form offers both.
    Any,
    /// Only the organization uses it (a cluster, a registry, a service): a
    /// person's own profile does not offer it, and the form starts there.
    Organization,
    /// A person's own account (one signed in to): the form starts there.
    Personal,
}

impl Holder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Organization => "organization",
            Self::Personal => "personal",
        }
    }
}

#[async_trait]
pub trait ConnectorDriver: Send + Sync + 'static {
    /// Stable provider key used in the API and the UI (`gitlab`, `github`).
    fn provider(&self) -> &'static str;

    /// Human label for the provider picker.
    fn display_name(&self) -> &'static str;

    /// Default installation root, offered as a placeholder in the UI. Empty
    /// when there is none: a connection then has to name its address.
    fn default_base_url(&self) -> &'static str;

    /// What a configured address for this provider may point at.
    ///
    /// The driver decides because only the driver knows whether the provider
    /// has a self-hosted form. A GitLab or a Bitbucket Server lives at whatever
    /// address the deployment runs it at, so the answer there is any public
    /// host; a model provider has exactly one set of endpoints, and an address
    /// outside them is a typo at best.
    ///
    /// Defaulted to the open rule so a new driver is never accidentally
    /// pinned to the wrong hosts — the guard's other checks (https, no
    /// internal target) apply either way, and they are the ones that matter.
    fn base_url_rule(&self) -> HostRule {
        HostRule::AnyPublic
    }

    /// What this provider is for.
    fn category(&self) -> ConnectorCategory;

    /// How this provider's text names a work item or a change request, for
    /// the one resolver of references (ADR-0047 §3). Every git host Studio
    /// knows writes `#42`, `group/repo#42` and links.
    fn reference_syntax(&self) -> ReferenceSyntax {
        match self.category() {
            ConnectorCategory::SourceCode => ReferenceSyntax::Numbered,
            _ => ReferenceSyntax::None,
        }
    }

    /// Label for the credential field: source hosts say "Personal Access
    /// Token", model providers say "API Key".
    fn credential_label(&self) -> &'static str {
        match self.category() {
            ConnectorCategory::SourceCode => "Personal Access Token (PAT)",
            ConnectorCategory::Ai => "API Key",
            ConnectorCategory::Notification => "Bot Token",
            ConnectorCategory::Cluster => "Service-account token",
            ConnectorCategory::Registry => "username:token",
            ConnectorCategory::Gears => "Read token",
            ConnectorCategory::Compute => "Signed in",
            ConnectorCategory::Service => "Shared secret",
        }
    }

    /* ── Signing in (ADR-0049 §1) ──
     *
     * A provider whose credential is obtained by sending the person to its
     * identity provider, rather than pasted. The service keeps the state
     * between the two halves and stores what comes back; the driver knows
     * the provider's client and its endpoints. Defaulted to "pasted", so a
     * driver that is not signed in to implements none of it.
     */

    /// Whether a connection is made by signing in rather than by pasting a
    /// credential. A signed-in provider's connections are created from a
    /// pasted one only when it also [takes a pasted key](Self::takes_pasted_key):
    /// what a sign-in stores is otherwise not what a call is made with.
    fn signs_in(&self) -> bool {
        false
    }

    /// Whether a connection may be made with a pasted credential. Every
    /// provider that does not sign in does; one that signs in may too, when
    /// its own access key is a credential a call is made with as it is
    /// (Constructor Research's `rk-` key).
    fn takes_pasted_key(&self) -> bool {
        !self.signs_in()
    }

    /// Refuse a pasted credential that cannot be this provider's, in a
    /// sentence a person can act on, before it is tested. Most providers take
    /// any text and let the test decide.
    fn check_pasted_key(&self, token: &str) -> anyhow::Result<()> {
        let _ = token;
        Ok(())
    }

    /// Where to send the person to sign in, bound to `state` and the PKCE
    /// challenge, and the callback they come back to: `redirect_uri` when the
    /// portal named one this driver allows, its default when it named none.
    fn sign_in_url(
        &self,
        state: &str,
        pkce: &super::oauth::Pkce,
        redirect_uri: Option<&str>,
    ) -> anyhow::Result<(String, String)> {
        let _ = (state, pkce, redirect_uri);
        Err(anyhow::anyhow!(
            "{} is not signed in to -- its credential is pasted",
            self.display_name()
        ))
    }

    /// The code the identity provider sent back, for tokens. `redirect_uri` is
    /// the callback [`Self::sign_in_url`] chose.
    async fn exchange_code(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> anyhow::Result<super::oauth::Tokens> {
        let _ = (code, verifier, redirect_uri);
        Err(anyhow::anyhow!(
            "{} is not signed in to -- its credential is pasted",
            self.display_name()
        ))
    }

    /// What the connection keeps from a sign-in's tokens: by default the
    /// refresh token, traded for an access token on every use
    /// ([`Self::access_token`]). `base_url` is the connection's address.
    async fn signed_in(
        &self,
        base_url: &str,
        tokens: super::oauth::Tokens,
    ) -> anyhow::Result<SignedIn> {
        let _ = base_url;
        let Some(refresh) = tokens.refresh_token.filter(|t| !t.is_empty()) else {
            return Err(anyhow::anyhow!(
                "{} gave no lasting sign-in (no refresh token); its client needs \
                 the offline_access scope",
                self.display_name()
            ));
        };
        Ok(SignedIn {
            stored: refresh,
            token: tokens.access_token,
        })
    }

    /// The credential a call is made with, from the one stored. A pasted
    /// credential is both. A signed-in provider stores a refresh token and
    /// calls with an access token, and may hand back a new refresh token the
    /// service must store in place of the old one.
    async fn access_token(&self, stored: &str) -> anyhow::Result<AccessToken> {
        Ok(AccessToken {
            token: stored.to_owned(),
            rotated: None,
        })
    }

    /// Whether a connection may be stored without a credential: a public
    /// repository of gears is read anonymously. Every other kind needs one.
    fn token_optional(&self) -> bool {
        false
    }

    /// The connection's options as they are stored, from what was given,
    /// or why they are refused. A driver that takes none refuses any.
    fn check_options(
        &self,
        _base_url: &str,
        options: &std::collections::BTreeMap<String, String>,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        match options.keys().next() {
            Some(k) => Err(anyhow::anyhow!(
                "a {} connection takes no options (`{k}` was given)",
                self.display_name()
            )),
            None => Ok(Default::default()),
        }
    }

    /// Placeholder hinting at the credential's shape (`glpat-…`, `sk-ant-…`).
    fn credential_hint(&self) -> &'static str {
        ""
    }

    /// The form a connection of this provider is made with, in the order a
    /// client draws it. By default the address (none for a
    /// [fixed target](Self::fixed_target), whose credential is its whole
    /// address) and the credential.
    fn form_fields(&self) -> Vec<FormField> {
        let mut fields = Vec::new();
        if !self.fixed_target() {
            fields.push(FormField::base_url(self.default_base_url()));
        }
        fields.push(FormField::token(
            self.credential_label(),
            self.credential_hint(),
            !self.token_optional(),
        ));
        fields
    }

    /// Who may hold a connection of this provider. By default a signed-in
    /// account is a person's own, and what only the server uses (a cluster,
    /// a registry, a service) is the organization's.
    fn holder(&self) -> Holder {
        if self.signs_in() {
            return Holder::Personal;
        }
        match self.category() {
            ConnectorCategory::Cluster
            | ConnectorCategory::Registry
            | ConnectorCategory::Service => Holder::Organization,
            _ => Holder::Any,
        }
    }

    /// Whether the [holder](Self::holder) is the only one: the form then
    /// offers no choice.
    fn holder_fixed(&self) -> bool {
        false
    }

    /// Verify the credential and report whose it is.
    async fn test(&self, auth: &ConnectionAuth) -> anyhow::Result<DriverIdentity>;

    /// [`Self::test`] for a connection with options, which say more of what
    /// to check (a gear repository's ref). Most drivers have none.
    async fn test_with_options(
        &self,
        auth: &ConnectionAuth,
        _options: &std::collections::BTreeMap<String, String>,
    ) -> anyhow::Result<DriverIdentity> {
        self.test(auth).await
    }

    /// Repositories the credential can reach. `search` narrows server-side
    /// where the provider supports it; `limit` caps one page.
    ///
    /// Defaulted so a model-provider driver does not have to implement a
    /// concept it has no notion of; the REST layer turns this into a 400
    /// rather than pretending the listing is empty.
    async fn list_repositories(
        &self,
        auth: &ConnectionAuth,
        search: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteRepo>> {
        let _ = (auth, search, limit);
        Err(anyhow::anyhow!(
            "{} is not a source host — it has no repositories to list",
            self.display_name()
        ))
    }

    /// Issues in one repository. `since` (RFC 3339) narrows to items updated at
    /// or after that instant for incremental sync; `page` is 1-based and
    /// `per_page` caps one page — the caller pages until an empty page comes
    /// back ([`Self::list_issue_page`] says when an empty answer is not the
    /// end). Defaulted so a non-source driver stays a small, local job.
    ///
    /// Ordered newest *created* first -- as are pull requests and the
    /// repository-wide comments, and commits newest first. A sync out of time
    /// stops at a page and the next attempt asks for that page again
    /// (`artifact_ingest::listing_cursor`); that holds only while a page
    /// boundary stays put as the repository changes, which an order by last
    /// update does not give.
    async fn list_issues(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteIssue>> {
        let _ = (auth, repo_full_path, since, page, per_page);
        Err(anyhow::anyhow!(
            "{} does not expose issues",
            self.display_name()
        ))
    }

    /// One page of [`Self::list_issues`], and whether the provider had
    /// anything on that page at all.
    ///
    /// The two differ where the provider's issue listing holds more than
    /// issues: GitHub's lists pull requests too, and the driver drops them, so
    /// a page of nothing but pull requests answers no issues although the
    /// listing goes on. The sync walks until this says the provider's page was
    /// empty; walking until no issues came back stopped a repository's issues
    /// at its first page of pull requests.
    async fn list_issue_page(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<(Vec<RemoteIssue>, bool)> {
        let issues = self
            .list_issues(auth, repo_full_path, since, page, per_page)
            .await?;
        let more = !issues.is_empty();
        Ok((issues, more))
    }

    /// Pull/merge requests in one repository. Same paging and `since` contract
    /// as [`Self::list_issues`].
    async fn list_pull_requests(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemotePullRequest>> {
        let _ = (auth, repo_full_path, since, page, per_page);
        Err(anyhow::anyhow!(
            "{} does not expose pull requests",
            self.display_name()
        ))
    }

    /// The file paths one pull/merge request changed. Used to link PR nodes to
    /// File nodes in the artifact graph. Defaulted to empty (not an error): a
    /// driver that cannot answer simply leaves those PR↔file links unbuilt
    /// rather than failing the whole sync.
    async fn pull_request_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        number: i64,
    ) -> anyhow::Result<Vec<String>> {
        let _ = (auth, repo_full_path, number);
        Ok(Vec::new())
    }

    /// How many reads about single items of one repository -- one pull
    /// request's files, above -- a sync may keep in flight at once.
    ///
    /// One by default, which keeps a provider that asks for serial requests
    /// (GitHub's secondary rate limits punish concurrency) as it was. A
    /// driver that waits out a throttle for all of its requests together can
    /// say more: a repository with thousands of pull requests is thousands of
    /// round trips, and one after another they do not fit in a sync.
    fn item_read_concurrency(&self) -> usize {
        1
    }

    /// Whether this provider's comments are read item by item
    /// ([`Self::list_item_comments`]) rather than as one repository-wide
    /// listing ([`Self::list_comments`]).
    ///
    /// GitLab has no project-wide listing of notes: they hang off each merge
    /// request and issue, one call per item. GitHub has one, but reads its
    /// comments per item too, for the cursor below. The sync then reads them per
    /// item, several in flight, and marks each item read at the state it was
    /// read in, so a sync that runs out of time leaves a cursor the next one
    /// goes on from (`artifact_ingest::item_comments`).
    fn comments_per_item(&self) -> bool {
        false
    }

    /// The comments on one issue (`is_pull_request` false) or pull request,
    /// every one of them, for a driver whose [`Self::comments_per_item`] is
    /// true. `since` narrows as in [`Self::list_comments`]. Defaulted to none.
    async fn list_item_comments(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        is_pull_request: bool,
        number: i64,
    ) -> anyhow::Result<Vec<RemoteComment>> {
        let _ = (auth, repo_full_path, since, is_pull_request, number);
        Ok(Vec::new())
    }

    /// Comments on issues and pull requests in one repository. `since` (RFC
    /// 3339) narrows to comments updated at or after that instant; `page` is
    /// 1-based and `per_page` caps one page. Defaulted to empty (not an error)
    /// so a driver without comments simply contributes none to the graph.
    async fn list_comments(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteComment>> {
        let _ = (auth, repo_full_path, since, page, per_page);
        Ok(Vec::new())
    }

    /// Commits in one repository. Same paging + `since` contract as
    /// [`Self::list_issues`]. Defaulted to empty so a non-source driver
    /// contributes no commit nodes.
    async fn list_commits(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        since: Option<&str>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteCommit>> {
        let _ = (auth, repo_full_path, since, page, per_page);
        Ok(Vec::new())
    }

    /// The CI workflows of one repository. Defaulted to empty so a driver
    /// without CI lists none.
    async fn list_workflows(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<Vec<RemoteWorkflow>> {
        let _ = (auth, repo_full_path);
        Ok(Vec::new())
    }

    /// CI runs in one repository, newest first: `page` of `per_page`
    /// (1-based), of one workflow when `workflow` names its id, else of all.
    /// Defaulted to empty so a driver without CI contributes no runs.
    async fn list_workflow_runs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: Option<i64>,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteWorkflowRun>> {
        let _ = (auth, repo_full_path, workflow, page, per_page);
        Ok(Vec::new())
    }

    /// The files CI runs kept in one repository, newest first: `page` of
    /// `per_page` (1-based). Defaulted to empty so a driver without CI
    /// contributes none.
    async fn list_build_artifacts(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteBuildArtifact>> {
        let _ = (auth, repo_full_path, page, per_page);
        Ok(Vec::new())
    }

    /// One repository's releases with their assets, newest first: `page` of
    /// `per_page` (1-based). Defaulted to empty.
    async fn list_releases(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<RemoteRelease>> {
        let _ = (auth, repo_full_path, page, per_page);
        Ok(Vec::new())
    }

    /// A short-lived link that downloads `target` without any credential:
    /// the provider signs it, so the bytes go from the provider to the
    /// browser and never through Studio. Defaulted to an error.
    async fn download_link(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: DownloadTarget,
    ) -> anyhow::Result<String> {
        let _ = (auth, repo_full_path, target);
        Err(anyhow::anyhow!(
            "{} cannot hand out download links through this connection",
            self.display_name()
        ))
    }

    /// The file `target` names, as a response to read or stream: what a
    /// server-side reader (a pipeline's manifest) and Studio's own download
    /// route use, for a provider whose [`Self::download_link`] may answer
    /// [`DownloadNeedsProxy`]. Defaulted to fetching the signed link, with no
    /// credential, as it is meant to be fetched.
    async fn download(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        target: DownloadTarget,
    ) -> anyhow::Result<reqwest::Response> {
        let url = self.download_link(auth, repo_full_path, target).await?;
        Ok(reqwest::get(&url).await?.error_for_status()?)
    }

    /// The jobs of one CI run's latest attempt, by the provider's run id.
    /// Defaulted to empty so a driver without CI contributes no jobs.
    async fn list_workflow_jobs(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        run_id: i64,
    ) -> anyhow::Result<Vec<RemoteWorkflowJob>> {
        let _ = (auth, repo_full_path, run_id);
        Ok(Vec::new())
    }

    /// The log of one CI job as plain text, by the provider's job id
    /// ([`RemoteWorkflowJob::id`]). Defaulted to an error: a driver without
    /// CI has no logs to read.
    #[allow(
        dead_code,
        reason = "read by build_log once a build starts on the repository's CI (ADR-0090 §4, phase 4)"
    )]
    async fn workflow_job_log(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        job_id: i64,
    ) -> anyhow::Result<String> {
        let _ = (auth, repo_full_path, job_id);
        Err(anyhow::anyhow!(
            "{} cannot read CI job logs through this connection",
            self.display_name()
        ))
    }

    /// Files in one repository as a flat, recursive tree of the given ref (or
    /// the repo's default branch when `git_ref` is `None`). There is no paging
    /// contract — providers return the whole tree in one response, which they
    /// may truncate for very large repos; the driver logs when that happens and
    /// says so in [`RemoteFileList::truncated`]. Defaulted so a non-source
    /// driver stays a small, local job.
    async fn list_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RemoteFileList> {
        let _ = (auth, repo_full_path, git_ref);
        Err(anyhow::anyhow!(
            "{} does not expose files",
            self.display_name()
        ))
    }

    /// Plain HTTPS clone URL (no credentials) for `repo_full_path` under this
    /// installation. `base_url` is the API root the connection uses; the driver
    /// maps it to the git host (e.g. `api.github.com` → `github.com`).
    /// Defaulted to an error for non-source drivers.
    fn clone_url(&self, base_url: &str, repo_full_path: &str) -> anyhow::Result<String> {
        let _ = (base_url, repo_full_path);
        Err(anyhow::anyhow!(
            "{} is not a source host — nothing to clone",
            self.display_name()
        ))
    }

    /// Username/password pair to authenticate a clone with the given token.
    /// Fed to git through a credential helper so the token never lands in the
    /// URL, the process arguments, or any log line. Defaulted to the common
    /// "token as password" shape; providers override the username.
    fn clone_credentials<'a>(&self, token: &'a str) -> (&'static str, &'a str) {
        ("x-access-token", token)
    }

    /// The full recursive tree of a repository at `git_ref` (the default branch
    /// when `None`), for the knowledge-graph sync. Defaulted to an error for a
    /// non-source driver.
    async fn repo_tree(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<RepoTree> {
        let _ = (auth, repo_full_path, git_ref);
        Err(anyhow::anyhow!(
            "{} does not expose a repository tree",
            self.display_name()
        ))
    }

    /// Create or replace one file on a branch, as a single commit.
    ///
    /// The write is a whole-file replacement, not a patch: the caller owns the
    /// content and the provider records one commit for it. `branch` is the
    /// repository's default when `None`. Existing content at `path` is
    /// overwritten — the caller decides whether that is what it wants.
    ///
    /// Defaulted to an error: writing is the one capability a connection may
    /// legitimately lack (a read-only token, a provider whose driver has not
    /// grown a write path yet), and the REST layer turns this into a clear 400
    /// rather than pretending the publish happened.
    async fn put_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: Option<&str>,
        path: &str,
        content: &str,
        message: &str,
    ) -> anyhow::Result<WrittenFile> {
        let _ = (auth, repo_full_path, branch, path, content, message);
        Err(anyhow::anyhow!(
            "{} cannot write files through this connection",
            self.display_name()
        ))
    }

    /// The repository's default branch — what a caller means when it names no
    /// branch at all. Defaulted to an error for a driver with no write path.
    /// Start a run of `workflow` (its file name, `build.yml`, or its id) on
    /// `git_ref` (ADR-0045 phase 3). The provider queues it; the run arrives
    /// in the next sync like any other. Defaulted to an error: only a CI host
    /// has workflows, and a token may lack the right to start them.
    async fn dispatch_workflow(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        workflow: &str,
        git_ref: &str,
    ) -> anyhow::Result<()> {
        let _ = (auth, repo_full_path, workflow, git_ref);
        Err(anyhow::anyhow!(
            "{} cannot start CI workflows through this connection",
            self.display_name()
        ))
    }

    async fn default_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
    ) -> anyhow::Result<String> {
        let _ = (auth, repo_full_path);
        Err(anyhow::anyhow!(
            "{} cannot resolve a default branch through this connection",
            self.display_name()
        ))
    }

    /// The commit sha a branch points at, or `None` when the branch does not
    /// exist. The absence is a normal answer here — it is how a caller decides
    /// whether to create the branch — so it is not an error.
    async fn branch_head(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: &str,
    ) -> anyhow::Result<Option<String>> {
        let _ = (auth, repo_full_path, branch);
        Err(anyhow::anyhow!(
            "{} cannot look up branches through this connection",
            self.display_name()
        ))
    }

    /// Create `branch` pointing at `from_sha`. The caller has already checked
    /// that it does not exist; a provider that disagrees should say so.
    async fn create_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        branch: &str,
        from_sha: &str,
    ) -> anyhow::Result<()> {
        let _ = (auth, repo_full_path, branch, from_sha);
        Err(anyhow::anyhow!(
            "{} cannot create branches through this connection",
            self.display_name()
        ))
    }

    /// Open a pull request from `head` into `base`, or return the one already
    /// open between them. Reuse rather than failure: publishing a second
    /// revision of the same document should land on the open request, not
    /// collide with it.
    async fn open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        head: &str,
        base: &str,
        title: &str,
        body: Option<&str>,
    ) -> anyhow::Result<OpenedPullRequest> {
        let _ = (auth, repo_full_path, head, base, title, body);
        Err(anyhow::anyhow!(
            "{} cannot open pull requests through this connection",
            self.display_name()
        ))
    }

    /// Open an issue, assigned to the given accounts of the host. A host
    /// that has no issues through this connection refuses.
    async fn create_issue(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<CreatedIssue> {
        let _ = (auth, repo_full_path, title, body, assignees);
        Err(anyhow::anyhow!(
            "{} cannot open issues through this connection",
            self.display_name()
        ))
    }

    /// Whether [`Self::open_pull_request`] does anything but refuse. Asked
    /// before offering a pull request at all, so a caller can say "this
    /// provider cannot" up front instead of after a push.
    fn supports_pull_requests(&self) -> bool {
        false
    }

    /// The pull request open from `head` into `base`, when there is one.
    /// `None` is also the answer of a driver that cannot open requests: there
    /// is then nothing open through it to find.
    async fn find_open_pull_request(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        head: &str,
        base: &str,
    ) -> anyhow::Result<Option<OpenedPullRequest>> {
        let _ = (auth, repo_full_path, head, base);
        Ok(None)
    }

    /// Unresolved review threads on the repository's open pull requests, at
    /// most `max_pulls` of them, most recently updated first.
    ///
    /// `None` is "this provider cannot say", which is not the same fact as
    /// `Some(vec![])` — "nothing is open". Resolution state is absent from
    /// every REST API we speak; only GitHub's GraphQL schema carries it. So
    /// this is defaulted to `None` rather than to an error: a driver that
    /// cannot answer leaves the metric unset, and the sync that asked carries
    /// on with everything else.
    async fn open_review_threads(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        max_pulls: u32,
    ) -> anyhow::Result<Option<Vec<PullRequestThreads>>> {
        let _ = (auth, repo_full_path, max_pulls);
        Ok(None)
    }

    /// The top contributors to a repository (up to `max`), for the
    /// knowledge-graph sync. Defaulted to an error for a non-source driver.
    async fn contributors(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        max: u32,
    ) -> anyhow::Result<Vec<Contributor>> {
        let _ = (auth, repo_full_path, max);
        Err(anyhow::anyhow!(
            "{} does not expose contributors",
            self.display_name()
        ))
    }

    /// One text file at `git_ref` (the default branch when `None`), or `None`
    /// when the repository has no such file. Defaulted to an error for a
    /// non-source driver.
    async fn read_file(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<RemoteFileText>> {
        let _ = (auth, repo_full_path, path, git_ref);
        Err(anyhow::anyhow!(
            "{} does not expose file contents",
            self.display_name()
        ))
    }

    /// One file's bytes at `git_ref` (the default branch when `None`), text or
    /// not, or `None` when the repository has no such file: a kit's built
    /// bundle (fonts, images, wasm) as well as its scripts. Defaulted to an
    /// error for a driver that cannot.
    async fn read_file_bytes(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let _ = (auth, repo_full_path, path, git_ref);
        Err(anyhow::anyhow!(
            "{} does not expose file bytes",
            self.display_name()
        ))
    }

    /// The newest commits (up to `limit`) that touched `path` -- a file or a
    /// directory -- on `git_ref`, newest first. Defaulted to empty.
    async fn path_history(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        path: &str,
        git_ref: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<RemoteCommit>> {
        let _ = (auth, repo_full_path, path, git_ref, limit);
        Ok(Vec::new())
    }

    /// One page of the repository's tag names, in the provider's order.
    /// Defaulted to empty.
    async fn list_tags(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        page: u32,
        per_page: u32,
    ) -> anyhow::Result<Vec<String>> {
        let _ = (auth, repo_full_path, page, per_page);
        Ok(Vec::new())
    }

    /// Commit `files` in ONE commit on top of `base_branch`, onto `branch`.
    /// `branch == base_branch` moves the base (never forced); otherwise the
    /// branch is created, and a branch already holding exactly these files is
    /// the answer rather than a conflict. Returns the commit `branch` points
    /// at. Defaulted to an error: writing is a capability a connection may
    /// lack.
    /// Set a commit status on `sha`: `state` is `success`, `failure`,
    /// `pending` or `error`; `context` names the check, `description` is at
    /// most 140 characters. Defaulted to an error: not every host has
    /// statuses, and not every connection may write them.
    async fn set_commit_status(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        sha: &str,
        status: &CommitStatus,
    ) -> anyhow::Result<()> {
        let _ = (auth, repo_full_path, sha, status);
        Err(anyhow::anyhow!(
            "{} cannot set commit statuses through this connection",
            self.display_name()
        ))
    }

    async fn commit_files(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        message: &str,
    ) -> anyhow::Result<String> {
        let _ = (auth, repo_full_path, base_branch, branch, files, message);
        Err(anyhow::anyhow!(
            "{} cannot commit files through this connection",
            self.display_name()
        ))
    }

    /// [`Self::commit_files`], and in the same commit `deleted` removed: what
    /// moving code out of a repository writes (ADR-0044 Extract). Without
    /// deletions it is `commit_files`; a driver that cannot delete refuses
    /// the rest.
    #[allow(clippy::too_many_arguments)]
    async fn commit_changes(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        deleted: &[String],
        message: &str,
    ) -> anyhow::Result<String> {
        if deleted.is_empty() {
            return self
                .commit_files(auth, repo_full_path, base_branch, branch, files, message)
                .await;
        }
        Err(anyhow::anyhow!(
            "{} cannot delete files through this connection",
            self.display_name()
        ))
    }

    /// One commit of `files` on top of `base_branch`, and `branch` pointed at
    /// it: created, or moved there by force when it exists. What publishing a
    /// product's description writes (ADR-0053 §3) -- one branch per product,
    /// recreated from the base each time, so a pull request open from it stays
    /// the same request. Returns the commit.
    async fn commit_replacing_branch(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        base_branch: &str,
        branch: &str,
        files: &[FileToWrite],
        message: &str,
    ) -> anyhow::Result<String> {
        let _ = (auth, repo_full_path, base_branch, branch, files, message);
        Err(anyhow::anyhow!(
            "{} cannot recreate branches through this connection",
            self.display_name()
        ))
    }

    /// The branches whose names start with `prefix` (`product/`), each with
    /// the commit it points at.
    async fn branches_with_prefix(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        prefix: &str,
    ) -> anyhow::Result<Vec<(String, String)>> {
        let _ = (auth, repo_full_path, prefix);
        Err(anyhow::anyhow!(
            "{} cannot list branches through this connection",
            self.display_name()
        ))
    }

    /// Tag `sha` as `tag` (a lightweight tag). A tag already at `sha` is not
    /// an error; one at another commit is.
    async fn create_tag(
        &self,
        auth: &ConnectionAuth,
        repo_full_path: &str,
        tag: &str,
        sha: &str,
    ) -> anyhow::Result<()> {
        let _ = (auth, repo_full_path, tag, sha);
        Err(anyhow::anyhow!(
            "{} cannot create tags through this connection",
            self.display_name()
        ))
    }

    /// Create a repository: under organization `owner` when `is_org`,
    /// otherwise under the connection's own account, with a first commit so a
    /// base branch exists. Defaulted to an error.
    async fn create_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        let _ = (auth, owner, is_org, name, private);
        Err(anyhow::anyhow!(
            "{} cannot create repositories through this connection",
            self.display_name()
        ))
    }

    /// [`Self::create_repository`] with no first commit: an empty repository
    /// whose first push names its branches, for content that must arrive as
    /// the repository's own first commit (a vendor snapshot). Defaulted to
    /// [`Self::create_repository`]: a provider that cannot make an empty one
    /// answers a repository with a first commit, which the caller builds on.
    async fn create_empty_repository(
        &self,
        auth: &ConnectionAuth,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        self.create_repository(auth, owner, is_org, name, private)
            .await
    }

    /// One GraphQL request, answered as the provider sent it. The reply's
    /// `errors` are the caller's to read: GraphQL answers 200 with them, and
    /// only the caller knows which ones mean "ask another way". Defaulted to
    /// an error for a provider without GraphQL.
    async fn graphql(
        &self,
        auth: &ConnectionAuth,
        body: &serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        let _ = (auth, body);
        Err(anyhow::anyhow!(
            "{} has no GraphQL API",
            self.display_name()
        ))
    }

    /// Whether the credential itself decides where messages land.
    ///
    /// True for an incoming webhook: the channel is fixed when a human creates
    /// the URL, so there is nothing to enumerate and nothing to pick —
    /// [`Self::list_targets`] refuses and [`Self::send_message`] ignores the
    /// target it is handed. A bot token is the other shape: one connection
    /// reaches every channel the bot was invited to, and the target is part of
    /// the send. The UI reads this to decide whether to show a channel picker
    /// at all.
    fn fixed_target(&self) -> bool {
        false
    }

    /// Channels this credential can post to. `search` filters by name —
    /// client-side, since none of the chat platforms offer a channel search —
    /// and `limit` caps the result.
    ///
    /// Defaulted to a refusal: a source host has no channels, and a webhook
    /// has exactly one it will not name up front.
    async fn list_targets(
        &self,
        auth: &ConnectionAuth,
        search: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<NotifyTarget>> {
        let _ = (auth, search, limit);
        Err(anyhow::anyhow!(
            "{} does not expose notification channels",
            self.display_name()
        ))
    }

    /// Deliver one message. `target` is a [`NotifyTarget::id`]; it is `None`
    /// only for a [`Self::fixed_target`] driver, which would ignore it anyway.
    async fn send_message(
        &self,
        auth: &ConnectionAuth,
        target: Option<&str>,
        message: &NotifyMessage,
    ) -> anyhow::Result<SentMessage> {
        let _ = (auth, target, message);
        Err(anyhow::anyhow!(
            "{} is not a notification provider — there is nothing to post to",
            self.display_name()
        ))
    }
}

/// What a connector driver registered under: published by its plugin beside
/// the driver, under the same GTS instance id, so studio-connector can select
/// drivers by vendor in its `init` -- the types registry does not serve an
/// instance registered during init until the assembly is ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverRegistration {
    pub vendor: String,
    pub priority: i16,
}

/// Every driver one plugin registered under one instance id, when it
/// registered several ([`super::plugin::register_drivers`]): one per
/// provider an installation configures as data (its OpenAI-compatible
/// gateways), each with its own provider id. Published beside the first of
/// them, which is what the instance id resolves to alone.
pub struct DriverSet(pub Vec<std::sync::Arc<dyn ConnectorDriver>>);
