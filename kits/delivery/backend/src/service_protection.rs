//! The server's side of build protection (#1306): a build's log masked
//! before Studio returns it, and the protection's refusals in the
//! organization's audit.
//!
//! A build's log is protected where the edition guarantees build protection,
//! or where the project's repository holds a vendor's code (the vendor-code
//! kit's revisions, `studio_kit_ports::session::SessionCodeOrigin`). It is
//! masked against the protected code read from this server's checkout of
//! each of the project's sources:
//!
//! - the vendor's files as they stood at each imported revision, when the
//!   checkout holds them all: a line the company wrote later stays readable;
//! - otherwise every tracked code file at the commit the last sync read:
//!   fails closed, the company's own lines are withheld with the vendor's.
//!
//! No checkout to read (a source never synced here, a checkout git cannot
//! read) withholds the whole log: it is never shown unmasked. The index is
//! kept a few minutes per checkout commit, in this process only, and holds
//! fingerprints of lines, never their text.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use account_management_sdk::AccountManagementClient;
use anyhow::{Context, bail};
use serde_json::json;
use studio_kit_ports::audit::{Audit, AuditAction, AuditEvent, Gate, Outcome};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::protection::{self, MAX_FILE, MAX_FILES, ProtectedLines};
use crate::ttl_cache::TtlCache;

use super::{BuildLog, EnvironmentService, Refusal, Result};

/// The code a build is refused with when build protection cannot read the
/// vendor's code it would check the images for.
pub(crate) const PROTECTION_UNAVAILABLE: &str = "BUILD_PROTECTION_UNAVAILABLE";

const GEAR: &str = "studio-environments";

pub(crate) const BUILD_LOG_MASKED: &str = "build_log.masked";
pub(crate) const DEPLOYMENT_LOG_MASKED: &str = "deployment_log.masked";
pub(crate) const DEPLOYMENT_CRASH_LOG_MASKED: &str = "deployment.crash_log_masked";
pub(crate) const BUILD_PROTECTION_REFUSED: &str = "build.protection_refused";
pub(crate) const DEPLOYMENT_PROTECTION_REFUSED: &str = "deployment.protection_refused";

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: BUILD_LOG_MASKED,
        gate: Gate::Noted,
        routes: &["GET /studio-environments/v1/builds/{build_id}/log"],
        detail: &["build_id", "withheld", "secrets", "blocks", "whole"],
        summary: "A build's log was shown with protected code, long code blocks or secrets \
                  withheld.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: DEPLOYMENT_LOG_MASKED,
        gate: Gate::Noted,
        routes: &["GET /studio-environments/v1/deployments/{deployment_id}/logs"],
        detail: &["deployment_id", "withheld", "secrets", "blocks", "whole"],
        summary: "A deployed release's container logs were shown with protected code, long \
                  code blocks or secrets withheld.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: DEPLOYMENT_CRASH_LOG_MASKED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["deployment_id", "withheld", "secrets", "blocks", "whole"],
        summary: "A deploy's failure reason quoted a crashing container's last lines with \
                  protected code, long code blocks or secrets withheld.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: BUILD_PROTECTION_REFUSED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["build_id", "code"],
        summary: "A build was refused by build protection: its image carried the project's \
                  source or a source map, could not be checked, or came from a runner Studio \
                  cannot check.",
    }
}

inventory::submit! {
    AuditAction {
        gear: GEAR,
        action: DEPLOYMENT_PROTECTION_REFUSED,
        gate: Gate::Noted,
        routes: &[],
        detail: &["deployment_id", "code"],
        summary: "A deploy was refused by build protection: its chart turns on a debugger, \
                  source maps or a directory listing.",
    }
}

/// The protected code of a project, by its checkouts' commits and the
/// revisions read: a few minutes, in this process.
static INDEXES: LazyLock<TtlCache<String, Option<Arc<ProtectedLines>>>> =
    LazyLock::new(|| TtlCache::new(Duration::from_secs(10 * 60), 4));

/// How a protected log is masked: against the protected code (`None`: it
/// could not be read, the log is withheld whole), and, in the Glasshouse
/// edition, its long code blocks withheld too.
pub(crate) struct Masker {
    index: Option<Arc<ProtectedLines>>,
    blocks: bool,
}

impl Masker {
    pub(crate) fn mask(&self, text: &str) -> protection::Masked {
        let masked = match &self.index {
            Some(index) => index.mask(text),
            None => return protection::withheld_whole(text),
        };
        if self.blocks {
            protection::mask_code_blocks(masked)
        } else {
            masked
        }
    }

    /// `text` masked in place, its counts added to `total`.
    fn mask_into(&self, text: &mut String, total: &mut Tally) {
        let masked = self.mask(text);
        total.add(&masked);
        *text = masked.text;
    }
}

/// What the masking of a log's parts came to.
#[derive(Default)]
struct Tally {
    withheld: usize,
    secrets: usize,
    blocks: usize,
}

impl Tally {
    /// Nothing was masked: nothing to note.
    fn is_empty(&self) -> bool {
        self.withheld == 0 && self.secrets == 0
    }

    fn add(&mut self, m: &protection::Masked) {
        self.withheld += m.withheld;
        self.secrets += m.secrets;
        self.blocks += m.blocks;
    }
}

/// One source's checkout, and the vendor's revisions in it.
struct Protected {
    dir: PathBuf,
    commit: String,
    revisions: Vec<String>,
}

impl EnvironmentService {
    /// [`Self::build_log`], as the caller is shown it: masked where the
    /// build is protected, and the masking noted in the organization's
    /// audit.
    pub async fn build_log_shown(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        build_id: &str,
    ) -> Result<BuildLog> {
        let mut log = self.build_log(ctx, project, build_id).await?;
        let Some(masker) = masker(&self.hub, ctx, project).await else {
            return Ok(log);
        };
        let mut total = Tally::default();
        for step in &mut log.steps {
            masker.mask_into(&mut step.log, &mut total);
        }
        self.note_masked(
            ctx,
            project,
            BUILD_LOG_MASKED,
            ("build_id", build_id),
            &total,
            &masker,
        )
        .await?;
        Ok(log)
    }

    /// [`Self::logs`], as the caller is shown them: each container's log of
    /// a deployed release masked as a build's log is, where it is protected
    /// -- a running server can print its own sources too -- and the masking
    /// noted in the organization's audit.
    pub async fn logs_shown(
        &self,
        ctx: &SecurityContext,
        caller: &SecurityContext,
        org: Uuid,
        project: Option<Uuid>,
        id: Uuid,
        lines: i64,
    ) -> Result<Vec<crate::deploy::ContainerLog>> {
        let project_id = self.deployment_of(ctx, org, project, id).await?.project_id;
        let mut logs = self.logs(ctx, caller, org, project, id, lines).await?;
        let Some(masker) = masker(&self.hub, ctx, project_id).await else {
            return Ok(logs);
        };
        let mut total = Tally::default();
        for log in &mut logs {
            masker.mask_into(&mut log.text, &mut total);
        }
        self.note_masked(
            ctx,
            project_id,
            DEPLOYMENT_LOG_MASKED,
            ("deployment_id", &id.to_string()),
            &total,
            &masker,
        )
        .await?;
        Ok(logs)
    }

    /// The masking of one log read, in the organization's audit: how many
    /// lines, secrets and blocks, never what they said. Nothing when
    /// nothing was masked.
    async fn note_masked(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        action: &'static str,
        subject: (&'static str, &str),
        total: &Tally,
        masker: &Masker,
    ) -> Result<()> {
        if total.is_empty() {
            return Ok(());
        }
        let org = self.organization_of_project(ctx, project).await?;
        note_masked(&self.hub, ctx, org, project, action, subject, total, masker).await;
        Ok(())
    }

    /// The vendor's code imported into the build's repositories (`repo` and
    /// an own build's `own`), as the vendor-code kit answers for the
    /// project's workspace: what the build's images are checked for under
    /// build protection, with the files the vendor lets ship. Empty where
    /// protection is off or no kit answers; a refusal when the answer cannot
    /// be had (fails closed).
    pub(crate) async fn vendor_imports(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        repo: &crate::build::RepoRef,
        own: &[crate::build::OwnSource],
    ) -> Result<Vec<crate::protection_image::VendorImportRef>> {
        if !protection::guaranteed() {
            return Ok(Vec::new());
        }
        let Ok(port) = self
            .hub
            .get::<dyn studio_kit_ports::session::VendorCodeImports>()
        else {
            return Ok(Vec::new());
        };
        let unavailable = |why: String| {
            Refusal::Unavailable(format!(
                "{PROTECTION_UNAVAILABLE}: build protection cannot read the vendor's code in \
                 this project ({why}), so the build does not start"
            ))
        };
        let workspace = self
            .store
            .am()
            .get_tenant(ctx, project)
            .await
            .map_err(|e| unavailable(format!("{e}")))?
            .parent_id
            .map(|p| p.0)
            .ok_or_else(|| unavailable("the project has no workspace".into()))?;
        let sources = self
            .project_sources(ctx, project)
            .await
            .map_err(unavailable)?
            .unwrap_or_default();
        let home_url = sources
            .iter()
            .find(|s| s.full_path.eq_ignore_ascii_case(&repo.repo))
            .map(|s| s.clone_url.clone())
            .ok_or_else(|| unavailable(format!("{} is not one of its sources", repo.repo)))?;
        let mut out = Vec::new();
        let all = std::iter::once((true, repo.repo.as_str(), home_url.as_str())).chain(
            own.iter()
                .map(|o| (false, o.full_path.as_str(), o.clone_url.as_str())),
        );
        for (home, full_path, url) in all {
            let import = port
                .import_of(ctx, workspace, url)
                .await
                .map_err(|e| unavailable(format!("{e:#}")))?;
            if !import.revisions.is_empty() {
                out.push(crate::protection_image::VendorImportRef {
                    home,
                    repository: full_path.to_owned(),
                    revisions: import.revisions.clone(),
                    runtime_paths: import.runtime_paths.clone(),
                });
            }
        }
        Ok(out)
    }
}

/// Each of the project's sources with its checkout on this server and
/// the vendor's revisions imported into it; `None` for a source never
/// synced here. Empty when the sources cannot be read.
async fn protected_sources(
    hub: &Arc<ClientHub>,
    ctx: &SecurityContext,
    project: Uuid,
) -> Vec<Option<Protected>> {
    let Ok(port) = hub.get::<dyn studio_kit_ports::project::SourceCheckouts>() else {
        return Vec::new();
    };
    let origin = hub
        .get::<dyn studio_kit_ports::session::SessionCodeOrigin>()
        .ok();
    // The vendor's share went to the project's workspace: the tenant
    // above the project.
    let workspace = match (&origin, hub.get::<dyn AccountManagementClient>()) {
        (Some(_), Ok(am)) => am
            .get_tenant(ctx, project)
            .await
            .ok()
            .and_then(|t| t.parent_id)
            .map(|p| p.0),
        _ => None,
    };
    let mut out = Vec::new();
    for (entry, checkout) in port.checkouts(ctx, project).await {
        let Some(checkout) = checkout else {
            out.push(None);
            continue;
        };
        let revisions = match (&origin, workspace) {
            (Some(origin), Some(workspace)) => studio_kit_ports::session::vendor_revisions(
                &origin
                    .origin_env(ctx, workspace, std::slice::from_ref(&entry.clone_url))
                    .await,
            ),
            _ => Vec::new(),
        };
        out.push(Some(Protected {
            dir: checkout.dir,
            commit: checkout.commit,
            revisions,
        }));
    }
    out
}

/// What the Studio MCP's safe answers read a project's protected code
/// through (`port.rs`): build protection's own index, read once per checkout
/// commit (#1306), so an answer is held to the same lines as a build's log.
pub struct VendorLinesPort(pub Arc<EnvironmentService>);

#[async_trait::async_trait]
impl studio_kit_ports::session::ProjectVendorLines for VendorLinesPort {
    async fn vendor_lines(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> Option<Arc<dyn studio_kit_ports::session::VendorLines>> {
        let sources = protected_sources(&self.0.hub, ctx, project_id).await;
        protected_lines(sources)
            .await
            .map(|index| index as Arc<dyn studio_kit_ports::session::VendorLines>)
    }
}

/// Whether a project's logs are masked: where the edition guarantees build
/// protection, or where one of its sources holds a vendor's code.
fn is_protected(sources: &[Option<Protected>]) -> bool {
    protection::guaranteed()
        || sources
            .iter()
            .any(|s| s.as_ref().is_some_and(|s| !s.revisions.is_empty()))
}

/// The one masking entry point: how a project's logs are masked -- a build's
/// log, a deployed release's container logs and the crashing container's
/// lines a deploy's failure reason quotes alike. `None` where they are not
/// protected (not the Glasshouse edition and no vendor's code).
pub(crate) async fn masker(
    hub: &Arc<ClientHub>,
    ctx: &SecurityContext,
    project: Uuid,
) -> Option<Masker> {
    let sources = protected_sources(hub, ctx, project).await;
    if !is_protected(&sources) {
        return None;
    }
    Some(Masker {
        index: protected_lines(sources).await,
        blocks: protection::guaranteed(),
    })
}

/// The masking of one log read, in organization `org`'s audit as `action`
/// on `project`: how many lines, secrets and blocks, never what they said.
#[allow(clippy::too_many_arguments)]
async fn note_masked(
    hub: &Arc<ClientHub>,
    ctx: &SecurityContext,
    org: Uuid,
    project: Uuid,
    action: &'static str,
    subject: (&'static str, &str),
    total: &Tally,
    masker: &Masker,
) {
    let mut detail = serde_json::Map::new();
    detail.insert(subject.0.to_owned(), json!(subject.1));
    detail.insert("withheld".to_owned(), json!(total.withheld));
    detail.insert("secrets".to_owned(), json!(total.secrets));
    detail.insert("blocks".to_owned(), json!(total.blocks));
    detail.insert("whole".to_owned(), json!(masker.index.is_none()));
    let event = AuditEvent::new(ctx, org, GEAR, action)
        .on(project.to_string())
        .with(serde_json::Value::Object(detail));
    Audit::new(hub.clone()).note(ctx, event).await;
}

/// The deploy that quotes a crashing container's lines: what its failure
/// reason is masked for and noted against.
pub(crate) struct CrashOf {
    pub organization: Uuid,
    pub project: Uuid,
    pub deployment: Uuid,
}

/// What a project's container wrote, as a person is shown it: masked as a
/// build's log is ([`masker`]) where the project is protected, as it is
/// otherwise. A deploy's failure reason quotes a crashing container's last
/// lines through it; a masking is noted in the organization's audit as
/// `deployment.crash_log_masked` (counts, never content), by the run that
/// deploys (`ctx`).
pub(crate) async fn logs_masked(
    hub: &Arc<ClientHub>,
    ctx: &SecurityContext,
    of: &CrashOf,
    text: &str,
) -> String {
    let Some(masker) = masker(hub, ctx, of.project).await else {
        return text.to_owned();
    };
    let mut text = text.to_owned();
    let mut total = Tally::default();
    masker.mask_into(&mut text, &mut total);
    if !total.is_empty() {
        note_masked(
            hub,
            ctx,
            of.organization,
            of.project,
            DEPLOYMENT_CRASH_LOG_MASKED,
            ("deployment_id", &of.deployment.to_string()),
            &total,
            &masker,
        )
        .await;
    }
    text
}

/// The protected code of `sources`, read once per checkout commit; `None`
/// when there is nothing to read it from or a checkout cannot be read.
async fn protected_lines(sources: Vec<Option<Protected>>) -> Option<Arc<ProtectedLines>> {
    if sources.is_empty() || sources.iter().any(Option::is_none) {
        return None;
    }
    let sources: Vec<Protected> = sources.into_iter().flatten().collect();
    let key = sources
        .iter()
        .map(|s| format!("{}@{}:{}", s.dir.display(), s.commit, s.revisions.join(",")))
        .collect::<Vec<_>>()
        .join("|");
    INDEXES
        .get_or_compute(
            key,
            0,
            || async move {
                tokio::task::spawn_blocking(move || {
                    let mut index = ProtectedLines::default();
                    for s in &sources {
                        if let Err(e) = read_into(&mut index, &s.dir, &s.commit, &s.revisions) {
                            tracing::warn!(
                                "studio-environments: a checkout could not be read to mask a \
                                 build's log ({e:#}); the log is withheld"
                            );
                            return None;
                        }
                    }
                    Some(Arc::new(index))
                })
                .await
                .ok()
                .flatten()
            },
            Option::is_some,
        )
        .await
}

/// The code files of the checkout at `dir` into `index`: as they stood at
/// each of `revisions` when the checkout holds every one, else at `commit`.
/// Blocking.
fn read_into(
    index: &mut ProtectedLines,
    dir: &Path,
    commit: &str,
    revisions: &[String],
) -> anyhow::Result<()> {
    use studio_kit_ports::git_checkout::{ls_tree_at, resolve_commit};
    let held = !revisions.is_empty()
        && revisions
            .iter()
            .all(|r| resolve_commit(dir, &format!("{r}^{{commit}}")).is_some());
    let at: Vec<&str> = if held {
        revisions.iter().map(String::as_str).collect()
    } else {
        vec![commit]
    };
    let mut blobs: Vec<String> = Vec::new();
    for rev in at {
        let tree = ls_tree_at(dir, rev)
            .with_context(|| format!("{} cannot be listed at {rev}", dir.display()))?;
        for (path, sha, size) in tree {
            if !protection::is_code(&path) || blobs.contains(&sha) {
                continue;
            }
            let small = size.is_some_and(|n| n >= 0 && n as u64 <= MAX_FILE);
            if !small || blobs.len() >= MAX_FILES {
                // Left out: the index must not claim to know this file.
                index.mark_incomplete();
                continue;
            }
            blobs.push(sha);
        }
    }
    for content in cat_blobs(dir, &blobs)? {
        index.add(&content);
    }
    Ok(())
}

/// The text of each of `blobs` in the checkout at `dir`, read in one
/// `git cat-file --batch`. Blocking.
fn cat_blobs(dir: &Path, blobs: &[String]) -> anyhow::Result<Vec<String>> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};
    if blobs.is_empty() {
        return Ok(Vec::new());
    }
    if blobs
        .iter()
        .any(|b| b.len() < 7 || !b.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        bail!("git listed a blob that is not one");
    }
    let mut child = Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("-c")
        .arg(format!("safe.directory={}", dir.display()))
        .arg("-C")
        .arg(dir)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("git cat-file could not start")?;
    let mut stdin = child.stdin.take().context("git cat-file took no input")?;
    let list = blobs.join("\n") + "\n";
    let writer = std::thread::spawn(move || stdin.write_all(list.as_bytes()));
    let mut out = BufReader::new(child.stdout.take().context("git cat-file gave no output")?);
    let mut texts = Vec::with_capacity(blobs.len());
    let mut header = String::new();
    for _ in blobs {
        header.clear();
        if out.read_line(&mut header)? == 0 {
            break;
        }
        let mut f = header.split_whitespace();
        let (_, kind, size) = (f.next(), f.next(), f.next());
        let Some(size) = size.and_then(|s| s.parse::<u64>().ok()) else {
            // `<sha> missing`: nothing follows.
            continue;
        };
        let mut body = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        (&mut out).take(size).read_to_end(&mut body)?;
        let mut newline = [0u8; 1];
        out.read_exact(&mut newline)?;
        if kind == Some("blob") {
            texts.push(String::from_utf8_lossy(&body).into_owned());
        }
    }
    let _ = writer.join();
    let status = child.wait()?;
    if !status.success() {
        bail!("git cat-file failed in {}", dir.display());
    }
    Ok(texts)
}

/// The refusal `code` of a build or a deploy, noted in organization `org`'s
/// audit as `action`, by the run that refused it (`ctx`, the run's worker).
pub(crate) async fn note_refused(
    hub: &Arc<ClientHub>,
    ctx: &SecurityContext,
    org: Uuid,
    action: &'static str,
    subject: (&'static str, &str),
    code: &str,
) {
    let mut detail = serde_json::Map::new();
    detail.insert(subject.0.to_owned(), json!(subject.1));
    detail.insert("code".to_owned(), json!(code));
    let mut event = AuditEvent::new(ctx, org, GEAR, action)
        .on(subject.1.to_owned())
        .with(serde_json::Value::Object(detail));
    event.outcome = Outcome::Refused;
    Audit::new(hub.clone()).note(ctx, event).await;
}

/// The code a build's failure starts with, when build protection refused
/// it.
pub(crate) fn protection_code(why: &str) -> Option<&'static str> {
    use crate::protection_image::{IMAGE_CARRIES_SOURCE, IMAGE_UNCHECKED};
    [
        IMAGE_CARRIES_SOURCE,
        IMAGE_UNCHECKED,
        RUNNER_IMAGES_UNCHECKED,
        RESEARCH_IMAGES_UNCHECKED,
    ]
    .into_iter()
    .find(|code| why.contains(code))
}

/// The code a build of images a CI runner pushed is refused with where the
/// edition guarantees build protection: Studio never saw those images built,
/// so it cannot say they carry no source.
pub(crate) const RUNNER_IMAGES_UNCHECKED: &str = "BUILD_RUNNER_IMAGES_UNCHECKED";

/// Refuse, under build protection, a build whose images a CI runner pushed,
/// and note it.
pub(crate) async fn refuse_runner_images(
    hub: &Arc<ClientHub>,
    ctx: &SecurityContext,
    org: Uuid,
    build_id: &str,
) -> anyhow::Result<()> {
    if !protection::guaranteed() {
        return Ok(());
    }
    note_refused(
        hub,
        ctx,
        org,
        BUILD_PROTECTION_REFUSED,
        ("build_id", build_id),
        RUNNER_IMAGES_UNCHECKED,
    )
    .await;
    bail!(
        "{RUNNER_IMAGES_UNCHECKED}: build protection deploys only images Studio built and \
         checked; images a CI runner pushed are not taken"
    )
}

/// The code a build in a Constructor Research environment is refused with
/// where the edition guarantees build protection: Research builds the
/// images and keeps them in its own registry, so Studio cannot check them
/// for the source, nor say they stay in the organization's registry.
pub(crate) const RESEARCH_IMAGES_UNCHECKED: &str = "BUILD_RESEARCH_IMAGES_UNCHECKED";

/// Under build protection, the refusal of a build Research would make: its
/// code and why. `None` where protection is off.
pub(crate) fn research_refused() -> Option<(&'static str, String)> {
    protection::guaranteed().then(|| {
        (
            RESEARCH_IMAGES_UNCHECKED,
            "build protection builds images only in the organization's own cluster, where \
             Studio checks each one for the project's source before it is pushed to the \
             organization's registry; Constructor Research builds and keeps its images \
             itself. Build for an environment on one of the organization's clusters"
                .to_owned(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_containers_lines_are_masked_as_a_build_log_is() {
        let mut index = ProtectedLines::default();
        index.add("    let licence_key = vendor::derive(seed, &salt);\n");
        let log = "starting\n    let licence_key = vendor::derive(seed, &salt);\nError: boom";
        let masker = Masker {
            index: Some(Arc::new(index)),
            blocks: false,
        };
        let masked = masker.mask(log);
        assert_eq!(masked.withheld, 1);
        assert!(!masked.text.contains("vendor::derive"), "{}", masked.text);
        assert!(masked.text.contains("Error: boom"), "{}", masked.text);
        // Nothing to mask against: nothing of it is shown.
        let whole = Masker {
            index: None,
            blocks: false,
        }
        .mask(log);
        assert!(!whole.text.contains("starting"), "{}", whole.text);
        assert_eq!(whole.withheld, 3);
    }

    #[test]
    fn a_source_holding_a_vendors_code_protects_the_project() {
        let vendor = Some(Protected {
            dir: PathBuf::from("/x"),
            commit: "c".into(),
            revisions: vec!["r1".into()],
        });
        assert!(is_protected(&[None, vendor]));
    }
}
