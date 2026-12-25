//! Local `git`, as this gear reads and clones a project's code: a working
//! copy cloned for a build (shallow, through a credential helper, never the
//! token in the URL or the arguments), a file at a ref, and the reads of this
//! server's checkout of a source (`studio_kit_ports::project::CheckoutDir`).
//!
//! The core's working-copy helpers (`connectors::clone`), as this kit's crate
//! needs them (a kit names the ports and external crates only): the same
//! commands, so a build clones and reads exactly as the core's sync does.
//! Every function blocks: call it under `spawn_blocking`.

use std::path::{Path, PathBuf};
use std::process::Command;

pub use studio_kit_ports::git::HeadsRefreshed;

/// Connection `id`, found from `tenant` and read as `ctx`, opened for a clone
/// (`studio_kit_ports::git::GitConnections`, the core's studio-connector):
/// its clone URL and credentials, never its token in a URL.
pub async fn open_connection(
    hub: &toolkit::client_hub::ClientHub,
    ctx: &toolkit_security::SecurityContext,
    tenant: uuid::Uuid,
    id: uuid::Uuid,
) -> anyhow::Result<Box<dyn studio_kit_ports::git::GitConnection>> {
    hub.get::<dyn studio_kit_ports::git::GitConnections>()
        .map_err(|_| anyhow::anyhow!("connections are not available in this deployment"))?
        .open(ctx, tenant, id)
        .await
}

/// Build a `git` command pre-seeded with a credential helper that supplies the
/// token from `$STUDIO_GIT_TOKEN` (kept out of argv and the URL).
fn git(username: &str, token: &str) -> Command {
    let mut cmd = Command::new("git");
    // Never block on an interactive credential/prompt in a headless clone.
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("STUDIO_GIT_TOKEN", token);
    // Reset any inherited helpers, then install ours. The username is not
    // secret; the password is read from the env var by the helper's shell.
    cmd.arg("-c").arg("credential.helper=");
    cmd.arg("-c").arg(format!(
        "credential.helper=!f() {{ echo username={username}; echo password=$STUDIO_GIT_TOKEN; }}; f"
    ));
    cmd
}

fn run(mut cmd: Command, what: &str) -> anyhow::Result<()> {
    let out = cmd
        .output()
        .map_err(|e| anyhow::anyhow!("failed to run git ({what}): {e} — is git installed?"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!(
            "git {what} failed ({}): {}",
            out.status,
            stderr.trim().chars().take(400).collect::<String>()
        );
    }
    Ok(())
}

/// Bring commit `rev` into the clone at `dir` from `origin`, shallowly, with
/// the repository's credentials: a revision the build did not check out (a
/// vendor's import, which build protection indexes, #1306). Nothing when the
/// clone already holds it.
pub(crate) fn fetch_commit(
    dir: &Path,
    username: &str,
    token: &str,
    rev: &str,
) -> anyhow::Result<()> {
    let mut has = git(username, token);
    has.arg("-C")
        .arg(dir)
        .args(["cat-file", "-e"])
        .arg(format!("{rev}^{{commit}}"));
    if has.output().is_ok_and(|o| o.status.success()) {
        return Ok(());
    }
    let mut fetch = git(username, token);
    fetch
        .arg("-C")
        .arg(dir)
        .args(["fetch", "-q", "--depth", "1", "origin", rev]);
    run(fetch, "fetch of an import")
}

/// A full commit id: 40 (SHA-1) or 64 (SHA-256) hex digits, which `clone
/// --branch` cannot take.
fn is_commit_id(git_ref: &str) -> bool {
    matches!(git_ref.len(), 40 | 64) && git_ref.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The result of a clone/update: where the checkout lives and its HEAD commit.
/// This gear reads HEAD with [`head_commit`] after the clone, as it did
/// before it had a copy of these commands; the fields stay the core's shape.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct CloneResult {
    pub dir: PathBuf,
    pub commit: Option<String>,
}

/// [`clone_or_update`] into exactly `dir`, for a caller whose directory's
/// name means something: the Gearbox engine names a source root by it.
///
/// A `file://` URL names a project checkout on this server ([`local_url`]):
/// `dir` is then brought to `git_ref` of it from the local disk alone
/// ([`mirror_local_into`]), and the provider is never asked.
pub fn clone_or_update_into(
    dir: &Path,
    clone_url: &str,
    username: &str,
    token: &str,
    git_ref: Option<&str>,
) -> anyhow::Result<CloneResult> {
    if let Some(source) = local_source(clone_url) {
        return mirror_local_into(dir, &source, git_ref.unwrap_or("HEAD"));
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow::anyhow!("cannot create clone root {}: {e}", parent.display()))?;
    }
    let dir = dir.to_path_buf();

    if !dir.join(".git").is_dir() && git_ref.is_some_and(is_commit_id) {
        // `clone --branch` takes a branch or a tag, never a commit, and a
        // protected environment builds a pinned commit: start an empty
        // repository and let the fetch below bring the commit in.
        std::fs::create_dir_all(&dir)
            .map_err(|e| anyhow::anyhow!("cannot create {}: {e}", dir.display()))?;
        let mut init = git(username, token);
        init.arg("-C").arg(&dir).arg("init").arg("-q");
        run(init, "init")?;
        let mut remote = git(username, token);
        remote
            .arg("-C")
            .arg(&dir)
            .arg("remote")
            .arg("add")
            .arg("origin")
            .arg(clone_url);
        run(remote, "remote add")?;
    }

    if dir.join(".git").is_dir() {
        // Existing checkout: fetch the tip shallowly and hard-reset onto it, so
        // a re-sync reflects the latest commit without accumulating history.
        let mut fetch = git(username, token);
        fetch
            .arg("-C")
            .arg(&dir)
            .arg("fetch")
            .arg("--depth")
            .arg("1")
            .arg("origin");
        if let Some(b) = git_ref {
            fetch.arg(b);
        }
        run(fetch, "fetch")?;

        let mut reset = git(username, token);
        reset
            .arg("-C")
            .arg(&dir)
            .arg("reset")
            .arg("--hard")
            .arg("FETCH_HEAD");
        run(reset, "reset")?;
    } else {
        let mut clone = git(username, token);
        clone
            .arg("clone")
            .arg("--depth")
            .arg("1")
            .arg("--single-branch");
        if let Some(b) = git_ref {
            clone.arg("--branch").arg(b);
        }
        clone.arg(clone_url).arg(&dir);
        run(clone, "clone")?;
    }

    // Capture the checked-out commit for snapshot ids on the file nodes.
    let commit = git(username, token)
        .arg("-C")
        .arg(&dir)
        .arg("rev-parse")
        .arg("HEAD")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    Ok(CloneResult { dir, commit })
}

/// The checkout a [`local_url`] names.
fn local_source(url: &str) -> Option<PathBuf> {
    url.trim()
        .strip_prefix("file://")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

/// Bring `dir` to `rev` of the checkout at `source`, from the local disk
/// alone: how a copy of a project's checkout that has to sit somewhere else
/// (the Gearbox engine names a root by its directory) is refreshed. Shallow,
/// since the copy is read for its tree, never its history. Blocking.
pub fn mirror_local_into(dir: &Path, source: &Path, rev: &str) -> anyhow::Result<CloneResult> {
    let rev = checked_rev(rev)
        .ok_or_else(|| anyhow::anyhow!("no revision of {} to read", source.display()))?;
    if !source.join(".git").exists() {
        anyhow::bail!(
            "{} is not a checkout on this server: sync the project first",
            source.display()
        );
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| anyhow::anyhow!("cannot create {}: {e}", dir.display()))?;
    if !dir.join(".git").is_dir() {
        let mut init = local_git(dir);
        init.args(["init", "-q"]);
        run(init, "init")?;
    }
    // The source may belong to the IDE's user. The upload-pack this fetch
    // starts on it does not inherit `-c` settings (git clears them for the
    // other repository), so it is given its own.
    let mut fetch = local_git(dir);
    fetch
        .arg("fetch")
        .arg("--quiet")
        .arg("--no-tags")
        .arg("--depth")
        .arg("1")
        .arg(format!(
            "--upload-pack=git -c safe.directory='{}' upload-pack",
            source.display()
        ))
        .arg(local_url(source))
        .arg(rev);
    run(fetch, "fetch from the project checkout")?;
    let mut reset = local_git(dir);
    reset.args(["reset", "--hard", "--quiet", "FETCH_HEAD"]);
    run(reset, "reset")?;
    Ok(CloneResult {
        dir: dir.to_path_buf(),
        commit: head_commit(dir),
    })
}

/// A read-only git question about the checkout, answered or `None`.
fn local(checkout: &Path, args: &[&str]) -> Option<String> {
    Command::new("git")
        .arg("-c")
        .arg(format!("safe.directory={}", checkout.display()))
        .arg("-C")
        .arg(checkout)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// One branch of `origin` as the checkout last fetched it
/// ([`remote_branches`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBranch {
    /// `main`, `feature/x`: without `origin/`.
    pub name: String,
    /// The full SHA of its tip.
    pub commit: String,
    /// When its tip was committed, RFC 3339.
    pub committed_at: Option<String>,
    /// Its tip's subject line.
    pub subject: Option<String>,
}

/// The branches of `origin` the checkout holds, newest tip first: what a
/// build can be asked to take, read from the checkout alone. `None` when
/// `dir` is not a checkout. Blocking.
pub fn remote_branches(dir: &Path) -> Option<Vec<RemoteBranch>> {
    let out = local_git(dir)
        .args([
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%1f%(objectname)%1f%(committerdate:iso-strict)%1f%(contents:subject)",
            "refs/remotes/origin/",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(parse_remote_branches(&String::from_utf8_lossy(&out.stdout)))
}

/// [`remote_branches`]' output, read: one ref a line, fields split by
/// `\x1f`; `origin/HEAD` (a pointer, not a branch) left out.
fn parse_remote_branches(text: &str) -> Vec<RemoteBranch> {
    let nonempty = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    text.lines()
        .filter_map(|line| {
            let mut f = line.split('\x1f');
            let name = f.next()?.trim().strip_prefix("refs/remotes/origin/")?;
            if name.is_empty() || name == "HEAD" {
                return None;
            }
            let commit = nonempty(f.next()?)?;
            Some(RemoteBranch {
                name: name.to_owned(),
                commit,
                committed_at: f.next().and_then(nonempty),
                subject: f.next().and_then(nonempty),
            })
        })
        .collect()
}

/// How a checkout's branch list is brought up to the remote's branch heads
/// ([`plan_branch_heads`]).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct HeadsPlan {
    /// Heads whose commit the checkout already holds: only the ref is set,
    /// nothing is fetched.
    pub set: Vec<(String, String)>,
    /// Heads fetched with their history.
    pub fetch: Vec<String>,
    /// Heads fetched as their tip alone: in a shallow checkout a branch new
    /// to it would otherwise bring its whole history.
    pub fetch_tip: Vec<String>,
    /// Branches the remote no longer has.
    pub drop: Vec<String>,
}

/// A branch name git could take for an option or a refspec operator is
/// never put in a refspec.
fn plain_branch_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("@{")
        && !name
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || ":^~?*[\\".contains(c))
}

/// What to do so the checkout's `origin/*` branches are the remote's `heads`
/// (`name`, commit), given the branches it holds (`local`), the branch it
/// tracks and whether it is shallow. The tracked branch is never dropped --
/// the sync says when it is gone -- and is fetched with its history, as the
/// sync fetches it; any other branch of a shallow checkout comes as its tip.
pub fn plan_branch_heads(
    heads: &[(String, String)],
    local: &[RemoteBranch],
    tracked: Option<&str>,
    shallow: bool,
    has_commit: &dyn Fn(&str) -> bool,
) -> HeadsPlan {
    let mut plan = HeadsPlan::default();
    for (name, commit) in heads {
        if !plain_branch_name(name) {
            continue;
        }
        if local.iter().any(|b| &b.name == name && &b.commit == commit) {
            continue;
        }
        if has_commit(commit) {
            plan.set.push((name.clone(), commit.clone()));
        } else if !shallow || tracked == Some(name.as_str()) {
            plan.fetch.push(name.clone());
        } else {
            plan.fetch_tip.push(name.clone());
        }
    }
    for b in local {
        if tracked != Some(b.name.as_str())
            && plain_branch_name(&b.name)
            && !heads.iter().any(|(name, _)| name == &b.name)
        {
            plan.drop.push(b.name.clone());
        }
    }
    plan
}

/// `git ls-remote --heads` output, read: (`branch`, commit) a line.
fn parse_ls_remote_heads(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (commit, name) = line.split_once('\t')?;
            let name = name.trim().strip_prefix("refs/heads/")?;
            let commit = commit.trim();
            is_commit_id(commit).then(|| (name.to_owned(), commit.to_owned()))
        })
        .collect()
}

/// **The checkout's branch list, brought up to the remote's branch heads.**
///
/// The cheap half of a sync: asks the remote for its heads (`ls-remote`),
/// sets the `origin/*` ref of a head whose commit is already here, fetches
/// the others (a shallow checkout's other branches as their tip), and drops
/// the branches the remote no longer has. The working tree, `HEAD`, the
/// branch the IDE has checked out and the commit the sync read
/// ([`SYNCED_REF`]) are not touched; reading the code stays the sync's job.
/// So a branch pushed a moment ago is offered to a build without waiting for
/// one. Blocking -- call under `spawn_blocking`.
pub fn refresh_branch_heads(
    dir: &Path,
    username: &str,
    token: &str,
) -> anyhow::Result<HeadsRefreshed> {
    if !dir.join(".git").exists() {
        anyhow::bail!("{} is not a checkout", dir.display());
    }
    let safe = format!("safe.directory={}", dir.display());
    let remote_git = || {
        let mut cmd = git(username, token);
        // A host that stops answering ends the command rather than holding
        // a blocking thread for good.
        cmd.args([
            "-c",
            "http.lowSpeedLimit=1000",
            "-c",
            "http.lowSpeedTime=20",
        ])
        .arg("-c")
        .arg(&safe)
        .arg("-C")
        .arg(dir);
        cmd
    };
    let mut ls = remote_git();
    ls.args(["ls-remote", "--heads", "origin"]);
    let out = ls
        .output()
        .map_err(|e| anyhow::anyhow!("failed to run git (ls-remote): {e} — is git installed?"))?;
    if !out.status.success() {
        anyhow::bail!(
            "git ls-remote failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
                .trim()
                .chars()
                .take(400)
                .collect::<String>()
        );
    }
    let heads = parse_ls_remote_heads(&String::from_utf8_lossy(&out.stdout));
    let local = remote_branches(dir).unwrap_or_default();
    let tracked = tracked_branch(dir);
    let has_commit = |commit: &str| {
        local_git(dir)
            .args(["cat-file", "-e", format!("{commit}^{{commit}}").as_str()])
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let plan = plan_branch_heads(
        &heads,
        &local,
        tracked.as_deref(),
        is_shallow(dir),
        &has_commit,
    );

    let refspec = |name: &String| format!("+refs/heads/{name}:refs/remotes/origin/{name}");
    for (names, depth) in [(&plan.fetch, None), (&plan.fetch_tip, Some("--depth=1"))] {
        if names.is_empty() {
            continue;
        }
        let mut fetch = remote_git();
        fetch.args(["fetch", "--quiet", "--no-tags"]);
        if let Some(depth) = depth {
            fetch.arg(depth);
        }
        fetch.arg("origin").args(names.iter().map(refspec));
        run(fetch, "fetch branch heads")?;
    }
    for (name, commit) in &plan.set {
        let mut set = local_git(dir);
        set.args([
            "update-ref",
            format!("refs/remotes/origin/{name}").as_str(),
            commit.as_str(),
        ]);
        run(set, "update-ref")?;
    }
    for name in &plan.drop {
        let mut gone = local_git(dir);
        gone.args([
            "update-ref",
            "-d",
            format!("refs/remotes/origin/{name}").as_str(),
        ]);
        run(gone, "update-ref -d")?;
    }
    Ok(HeadsRefreshed {
        updated: plan.set.len() + plan.fetch.len() + plan.fetch_tip.len(),
        dropped: plan.drop.len(),
    })
}

/// One file as it is at `git_ref` of `origin`, fetched into a checkout that
/// is on another branch, and the commit it was read at. The checkout's tree is
/// not touched: a build takes its code from the branch it cloned and only the
/// product's description from a product branch (ADR-0053 §4). `None` when the
/// ref has no such file. Blocking -- call under `spawn_blocking`.
pub fn file_at_ref(
    dir: &Path,
    username: &str,
    token: &str,
    git_ref: &str,
    path: &str,
) -> anyhow::Result<Option<(String, String)>> {
    let mut fetch = git(username, token);
    fetch
        .arg("-C")
        .arg(dir)
        .args(["fetch", "--depth", "1", "origin"])
        .arg(git_ref);
    run(fetch, "fetch of the description's ref")?;
    let commit = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "FETCH_HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let shown = Command::new("git")
        .arg("-C")
        .arg(dir)
        .arg("show")
        .arg(format!("FETCH_HEAD:{}", path.trim_start_matches("./")))
        .output()
        .map_err(|e| anyhow::anyhow!("failed to run git (show): {e}"))?;
    if !shown.status.success() {
        return Ok(None);
    }
    Ok(Some((utf8(shown.stdout), commit)))
}

/// The HEAD commit of a checkout already on disk (no credentials needed —
/// a local `rev-parse`). `None` if git is unavailable or the dir is not a repo.
pub fn head_commit(dir: &Path) -> Option<String> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .arg("rev-parse")
        .arg("HEAD")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The branch a checkout has checked out (`main`), or `None` on a detached
/// HEAD or when the directory is not a checkout. Blocking.
pub fn head_ref(dir: &Path) -> Option<String> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["symbolic-ref", "--short", "-q", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

/// A local git command in `dir`, which may belong to the IDE's user:
/// `safe.directory` names it so git does not refuse it.
fn local_git(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .arg("-c")
        .arg(format!("safe.directory={}", dir.display()))
        .arg("-C")
        .arg(dir);
    cmd
}

/// A revision as a reader names it, refused when git could read it as an
/// option or it is empty.
fn checked_rev(rev: &str) -> Option<&str> {
    let rev = rev.trim();
    (!rev.is_empty() && !rev.starts_with('-') && !rev.contains(char::is_whitespace)).then_some(rev)
}

/// A repo-relative path a reader may ask git for: no absolute path, no `..`
/// and no empty segment.
fn checked_rel(rel: &str) -> Option<&str> {
    let rel = rel.trim();
    let rel = rel.strip_prefix("./").unwrap_or(rel);
    let ok = !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.starts_with('-')
        && !rel.contains('\\')
        && !rel
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..");
    ok.then_some(rel)
}

/// `file://` and the checkout's path: what [`clone_or_update_into`] mirrors
/// from the local disk instead of a provider.
pub fn local_url(dir: &Path) -> String {
    format!("file://{}", dir.display())
}

/// `rev` as a full commit id, read from the checkout alone: a commit, a tag,
/// a local branch or else `origin/<rev>`. `None` when the checkout does not
/// hold it -- a branch pushed since the last sync, say. Blocking.
pub fn resolve_commit(dir: &Path, rev: &str) -> Option<String> {
    let rev = checked_rev(rev)?;
    [rev.to_owned(), format!("origin/{rev}")]
        .iter()
        .find_map(|r| {
            local(
                dir,
                &["rev-parse", "--verify", "-q", &format!("{r}^{{commit}}")],
            )
            .filter(|s| !s.is_empty())
        })
}

/// How many commits `to` has that `from` lacks (`git rev-list --count
/// from..to`), read from the checkout alone. `None` when it does not hold
/// either. Blocking.
pub fn count_between(dir: &Path, from: &str, to: &str) -> Option<u32> {
    let (from, to) = (checked_rev(from)?, checked_rev(to)?);
    local(dir, &["rev-list", "--count", &format!("{from}..{to}")])?
        .parse()
        .ok()
}

/// One file's text at `rev`, from the checkout's objects -- the working tree
/// is not looked at. `None` when `rev` holds no such file (a directory is not
/// one), or the path would leave the repository. Bytes that are not UTF-8
/// are replaced. Blocking.
pub fn show_file_at(dir: &Path, rev: &str, rel: &str) -> Option<String> {
    let (rev, rel) = (checked_rev(rev)?, checked_rel(rel)?);
    let out = local_git(dir)
        .arg("cat-file")
        .arg("blob")
        .arg(format!("{rev}:{rel}"))
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(utf8(out.stdout))
}

/// [`ls_tree`] at `rev`. Blocking.
pub fn ls_tree_at(dir: &Path, rev: &str) -> Option<Vec<(String, String, Option<i64>)>> {
    let rev = checked_rev(rev)?;
    let out = local_git(dir)
        .args(["ls-tree", "-r", "-l", "-z", rev])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(parse_ls_tree(&String::from_utf8_lossy(&out.stdout)))
}

/// `git ls-tree -r -l -z` read: `<mode> <type> <sha> <size>\t<path>\0`.
fn parse_ls_tree(text: &str) -> Vec<(String, String, Option<i64>)> {
    text.split('\0')
        .filter_map(|entry| {
            let (meta, path) = entry.split_once('\t')?;
            let mut f = meta.split_whitespace();
            let (_mode, kind, sha, size) = (f.next()?, f.next()?, f.next()?, f.next()?);
            (kind == "blob").then(|| (path.to_owned(), sha.to_owned(), size.parse().ok()))
        })
        .collect()
}

/// Text as a reader wants it: the file's own when it is UTF-8, and with the
/// stray bytes replaced when it is not.
fn utf8(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}
/// The branch of `origin` the checkout tracks: its upstream, else the
/// remote's default branch. `None` when it tracks nothing, and the checkout is
/// then read as it stands.
fn tracked_branch(checkout: &Path) -> Option<String> {
    let full = local(
        checkout,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .or_else(|| {
        local(
            checkout,
            &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        )
    })?;
    full.strip_prefix("origin/").map(str::to_string)
}

/// Whether a checkout holds only part of its history (`--depth`). Blocking.
pub fn is_shallow(dir: &Path) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--is-shallow-repository"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "true")
}
