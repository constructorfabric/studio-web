//! The clone channel: a real working copy of the repository on disk.
//!
//! Unlike the tree-API channel (metadata only), this shells out to `git` to
//! clone the repository into a mounted volume, then walks the checkout from
//! disk so File nodes carry the actual file list — and, for text files, their
//! content. The clone is shallow (`--depth 1`, single branch) and idempotent:
//! a repo already on disk is fast-forwarded rather than re-cloned.
//!
//! Credentials never touch the clone URL, the process arguments, or any log
//! line — the token is handed to `git` through a one-shot credential helper
//! that reads it from an environment variable, so a failing clone can print the
//! remote URL without leaking the PAT.
//!
//! Moved from the core's studio-connector (`connectors::sdk::git_checkout`,
//! which re-exports it) when the sync moved into the Project Git kit's crate
//! (#1201): the sync and the core's readers share one working-copy code.

use std::path::{Path, PathBuf};
use std::process::Command;

// No ceiling on the number of files a walk lists: it used to stop at 10,000,
// and a larger repository came into the graph with the rest of its files
// missing and nothing pruned, because the listing was not complete. What a
// file costs a walk is its path and size; the text is only read for the files
// the caller names (see [`walk`]).
//
// No ceiling on a file's size, and none on a walk's text. There used to be
// both (256 KiB a file, 24 MiB a walk, from when the graph store lived in
// memory), and a document over either was walked without its text, which the
// classifier skips: a 343 KB architecture note on Insight sat in "not scanned"
// for good. What keeps a walk's text small now is the caller saying which files
// it reads at all (see [`walk`]), not a size a document can outgrow.

/// One file discovered in the checkout.
#[derive(Debug, Clone)]
pub struct WalkedFile {
    /// Repo-relative POSIX path, e.g. `src/main.rs`.
    pub path: String,
    /// Size in bytes on disk.
    pub size: u64,
    /// The content of a text file the walk was asked to read; `None` for a
    /// binary, a file it was not asked about, or one it could not read. Bytes
    /// that are not UTF-8 are replaced rather than costing the whole file.
    pub text: Option<String>,
}

/// What a walk of a checkout found, and whether that is every file in it.
///
/// `complete` is false when the walk could not read a directory or an entry
/// on the way. A sync forgets the files a
/// repository no longer has by comparing against this list, and a directory
/// the walk could not open looks, in the list, exactly like a directory
/// somebody deleted — so the caller must know which one it has before it
/// forgets anything.
#[derive(Debug, Clone, Default)]
pub struct Walk {
    pub files: Vec<WalkedFile>,
    pub complete: bool,
}

/// The result of a clone/update: where the checkout lives and its HEAD commit.
#[derive(Debug, Clone)]
pub struct CloneResult {
    pub dir: PathBuf,
    pub commit: Option<String>,
}

/// Extensions we read as text. Everything else is treated as binary (metadata
/// only). Deliberately conservative — prose specs, config and source.
const TEXT_EXT: &[&str] = &[
    "md",
    "markdown",
    "txt",
    "rst",
    "adoc",
    "org",
    "rs",
    "ts",
    "tsx",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "py",
    "go",
    "java",
    "kt",
    "kts",
    "rb",
    "php",
    "cs",
    "c",
    "h",
    "cpp",
    "hpp",
    "cc",
    "scala",
    "swift",
    "sh",
    "bash",
    "zsh",
    "ps1",
    "sql",
    "html",
    "htm",
    "css",
    "scss",
    "less",
    "json",
    "jsonc",
    // Studio's own comment logs are `.jsonl` (comment-log.js), and the sync
    // counts the threads in them (`comment_threads.rs`). Without this the file
    // is walked but never read, so every document's conversation reads as
    // empty — the count would be wrong, and wrong in the direction nobody
    // checks.
    "jsonl",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "env",
    "properties",
    "xml",
    "csv",
    "tsv",
    "graphql",
    "proto",
    "dockerfile",
    "makefile",
    "gradle",
    "tf",
    "hcl",
    "lua",
    "r",
    "jl",
    "vue",
    "svelte",
    "astro",
    "gitignore",
    "editorconfig",
];

fn is_text_path(path: &Path) -> bool {
    // Match by extension, or by well-known extension-less filenames.
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let ext = ext.to_ascii_lowercase();
        return TEXT_EXT.contains(&ext.as_str());
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let name = name.to_ascii_lowercase();
        return matches!(
            name.as_str(),
            "dockerfile" | "makefile" | "readme" | "license" | "notice" | "changelog"
        );
    }
    false
}

/// A filesystem-safe directory name for one connection+repo pair, so two
/// connections to the same host stay on separate checkouts.
pub fn checkout_key(connector_id: &str, repo_full_path: &str) -> String {
    let sanitize = |s: &str| -> String {
        s.chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect()
    };
    format!("{}__{}", sanitize(connector_id), sanitize(repo_full_path))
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

/// A full commit id: 40 (SHA-1) or 64 (SHA-256) hex digits, which `clone
/// --branch` cannot take.
fn is_commit_id(git_ref: &str) -> bool {
    matches!(git_ref.len(), 40 | 64) && git_ref.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Clone (or fast-forward an existing checkout of) one repository into
/// `work_root`, shallow and single-branch. Blocking — call under
/// `spawn_blocking`.
pub fn clone_or_update(
    work_root: &Path,
    connector_id: &str,
    repo_full_path: &str,
    clone_url: &str,
    username: &str,
    token: &str,
    git_ref: Option<&str>,
) -> anyhow::Result<CloneResult> {
    std::fs::create_dir_all(work_root)
        .map_err(|e| anyhow::anyhow!("cannot create clone root {}: {e}", work_root.display()))?;
    let dir = work_root.join(checkout_key(connector_id, repo_full_path));
    clone_or_update_into(&dir, clone_url, username, token, git_ref)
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

/// What a Re-sync did to the shared checkout before reading it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutUpdate {
    /// Already at the remote's tip, or it tracks no branch of `origin`.
    Current,
    /// Fast-forwarded from one commit to the other.
    Advanced { from: String, to: String },
    /// Left where it is -- local edits, or history the remote does not have --
    /// and read as it stands. The reason is for the sync's report.
    Kept { reason: String },
    /// The tracked branch no longer exists on `origin`; the checkout is read
    /// as it stands.
    BranchGone { branch: String },
}

/// Whether git's answer says the ref asked for is not on the remote: what a
/// fetch of a deleted branch prints (`couldn't find remote ref …`), or a
/// clone of one (`Remote branch … not found`).
pub fn is_missing_ref(stderr: &str) -> bool {
    let s = stderr.to_ascii_lowercase();
    s.contains("couldn't find remote ref")
        || (s.contains("remote branch") && s.contains("not found"))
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

/// **Re-sync pulls the project's checkout up to the remote, then reads it.**
///
/// The shared checkout is the one the IDE works in, cloned when a session
/// first opened. Nothing advanced it but a person pulling in the IDE, so a sync
/// that only walked it kept reporting the repository as it was that day: a
/// merged PR's documents never arrived, however often Re-sync was pressed.
///
/// So the tracked branch is fetched and the checkout fast-forwarded -- what a
/// pull does, and only when a pull would lose nothing: a clean working tree
/// whose history the remote extends. Local edits or diverged history leave it
/// alone (`Kept`); the sync reads it as it stands and says why, rather than
/// overwriting somebody's work.
pub fn update_shared_checkout(
    checkout: &Path,
    username: &str,
    token: &str,
) -> anyhow::Result<CheckoutUpdate> {
    let Some(branch) = tracked_branch(checkout) else {
        return Ok(CheckoutUpdate::Current);
    };
    let safe = format!("safe.directory={}", checkout.display());
    let mut fetch = git(username, token);
    fetch
        .arg("-c")
        .arg(&safe)
        .arg("-C")
        .arg(checkout)
        .args(["fetch", "--quiet", "origin"])
        .arg(format!("+refs/heads/{branch}:refs/remotes/origin/{branch}"));
    if let Err(e) = run(fetch, "fetch") {
        // The branch was deleted on the host (merged, say): no fetch will
        // ever find it, and the caller can say so instead of "fetch failed".
        if is_missing_ref(&format!("{e:#}")) {
            return Ok(CheckoutUpdate::BranchGone { branch });
        }
        return Err(e);
    }
    fetch_other_branches(checkout, &safe, username, token);

    let head = local(checkout, &["rev-parse", "HEAD"]);
    let remote = local(checkout, &["rev-parse", &format!("origin/{branch}")]);
    let (Some(head), Some(remote)) = (head, remote) else {
        return Ok(CheckoutUpdate::Current);
    };
    if head == remote {
        return Ok(CheckoutUpdate::Current);
    }
    if local(checkout, &["status", "--porcelain"]).is_some_and(|s| !s.is_empty()) {
        return Ok(CheckoutUpdate::Kept {
            reason: format!(
                "the checkout has local changes; origin/{branch} is ahead and was not merged"
            ),
        });
    }
    let fast_forward = Command::new("git")
        .arg("-c")
        .arg(&safe)
        .arg("-C")
        .arg(checkout)
        .args(["merge-base", "--is-ancestor", &head, &remote])
        .status()
        .is_ok_and(|s| s.success());
    if !fast_forward {
        return Ok(CheckoutUpdate::Kept {
            reason: format!("the checkout has commits origin/{branch} does not; it was not moved"),
        });
    }
    let mut merge = Command::new("git");
    merge
        .arg("-c")
        .arg(&safe)
        .arg("-C")
        .arg(checkout)
        .args(["merge", "--ff-only", "--quiet"])
        .arg(format!("origin/{branch}"));
    run(merge, "fast-forward")?;
    Ok(CheckoutUpdate::Advanced {
        from: head,
        to: remote,
    })
}

/// The other branches of `origin`, fetched beside the tracked one so the
/// checkout knows what was pushed to them -- a branch committed in the IDE and
/// pushed, which Releases offers to build. Best effort: a failure is logged
/// and the sync goes on with the branch it tracks. A shallow checkout is left
/// alone, since a branch new to it could bring its whole history.
fn fetch_other_branches(checkout: &Path, safe: &str, username: &str, token: &str) {
    if is_shallow(checkout) {
        return;
    }
    let mut fetch = git(username, token);
    fetch
        .arg("-c")
        .arg(safe)
        .arg("-C")
        .arg(checkout)
        .args(["fetch", "--quiet", "--prune", "origin"])
        .arg("+refs/heads/*:refs/remotes/origin/*");
    if let Err(e) = run(fetch, "fetch branches") {
        tracing::warn!(
            dir = %checkout.display(), error = %format!("{e:#}"),
            "studio-connector: the repository's other branches could not be fetched"
        );
    }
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

/// What [`refresh_branch_heads`] changed in a checkout's
/// `refs/remotes/origin/*`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeadsRefreshed {
    /// Branches that appeared or moved.
    pub updated: usize,
    /// Branches gone from the remote, dropped.
    pub dropped: usize,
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
// The delivery kit reads a file at a ref with its own copy (#1201); kept
// for the tests below, which pin the behaviour both share.
#[cfg(test)]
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

/// Walk a checkout depth-first, skipping `.git` and symlinks, reading the
/// content of the text files `read_text` names by their repo-relative path.
/// Blocking — call under `spawn_blocking`.
///
/// Every file is listed; only the text is chosen. A sync reads what it
/// classifies and counts (documents and comment logs) and lists the rest by
/// path, so a repository of source never sits in memory whole.
///
/// Unreadable directories and entries are still skipped rather than failing
/// the walk — one of them must not cost a sync every other file — but the walk
/// says that it skipped something (see [`Walk::complete`]).
pub fn walk(dir: &Path, read_text: &dyn Fn(&str) -> bool) -> anyhow::Result<Walk> {
    let mut out: Vec<WalkedFile> = Vec::new();
    let mut complete = true;
    let mut stack: Vec<PathBuf> = vec![dir.to_path_buf()];

    while let Some(current) = stack.pop() {
        let entries = match std::fs::read_dir(&current) {
            Ok(e) => e,
            Err(_) => {
                complete = false;
                continue;
            }
        };
        for entry in entries {
            let Ok(entry) = entry else {
                complete = false;
                continue;
            };
            let path = entry.path();
            // Skip symlinks entirely — don't follow them or record them.
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(_) => {
                    complete = false;
                    continue;
                }
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if path.file_name().and_then(|n| n.to_str()) == Some(".git") {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }

            let rel = path.strip_prefix(dir).unwrap_or(&path);
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let size = meta.len();

            let text = (is_text_path(&path) && read_text(&rel_str))
                .then(|| std::fs::read(&path).ok().map(utf8))
                .flatten();
            out.push(WalkedFile {
                path: rel_str,
                size,
                text,
            });
        }
    }

    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Walk {
        files: out,
        complete,
    })
}

/// Text as a reader wants it: the file's own when it is UTF-8, and with the
/// stray bytes replaced when it is not.
fn utf8(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// One file of a checkout, as [`walk`] would have read it: `None` unless it is
/// a regular text file outside `.git`, reached without a symlink.
///
/// `rel` is repo-relative with `/` separators. A path that is absolute, empty
/// in a segment or climbs with `..` reads nothing rather than leaving `dir`.
pub fn read_text_file(dir: &Path, rel: &str) -> Option<String> {
    let segments: Vec<&str> = rel.split('/').collect();
    if rel.starts_with('/')
        || segments
            .iter()
            .any(|seg| seg.is_empty() || *seg == "." || *seg == ".." || seg.contains('\\'))
        || segments.contains(&".git")
    {
        return None;
    }

    // Every step is checked, not only the file: `walk` never descends a
    // symlinked directory, so a file below one is not in the checkout.
    let mut path = dir.to_path_buf();
    for seg in &segments {
        path.push(seg);
        if std::fs::symlink_metadata(&path)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
    }
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || !is_text_path(&path) {
        return None;
    }
    std::fs::read(&path).ok().map(utf8)
}

/// One commit of a checkout's history, with the files it changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoggedCommit {
    pub sha: String,
    pub author_name: Option<String>,
    pub author_email: Option<String>,
    /// RFC 3339.
    pub committed_at: Option<String>,
    /// Repo-relative paths, `/`-separated.
    pub paths: Vec<String>,
}

/// The newest `max` non-merge commits of `HEAD` in a checkout already on
/// disk, newest first, each with the files it changed: one local `git log`,
/// no network and no credentials. `None` when the directory is not a
/// checkout or git cannot read it. Blocking -- call under `spawn_blocking`.
///
/// A shallow checkout answers only the commits it holds; [`is_shallow`]
/// tells a caller that the history is cut.
pub fn log_with_files(dir: &Path, max: usize) -> Option<Vec<LoggedCommit>> {
    log_at(dir, "HEAD", None, max)
}

/// [`log_with_files`] from `rev` rather than `HEAD`, and only the commits
/// that touched `path` (a file or a directory) when one is given: the
/// history a reader asks of the commit a sync read ([`SYNCED_REF`]).
/// Blocking.
pub fn log_at(dir: &Path, rev: &str, path: Option<&str>, max: usize) -> Option<Vec<LoggedCommit>> {
    let rev = checked_rev(rev)?;
    let mut cmd = local_git(dir);
    cmd.args([
        "log",
        "--no-merges",
        "--no-renames",
        "-n",
        &max.max(1).to_string(),
        "--format=%x1e%H%x1f%an%x1f%ae%x1f%cI",
        "--name-only",
        rev,
    ]);
    if let Some(path) = history_path(path) {
        cmd.arg("--").arg(checked_rel(path)?);
    }
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    Some(parse_log(&String::from_utf8_lossy(&out.stdout)))
}

/// Every file of `HEAD` in a checkout already on disk, as `(path, blob sha,
/// size)`: `git ls-tree`, what a provider's tree listing answers, read from
/// the clone. `None` when the directory is not a checkout. Blocking.
pub fn ls_tree(dir: &Path) -> Option<Vec<(String, String, Option<i64>)>> {
    ls_tree_at(dir, "HEAD")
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

// ── The project checkout, read offline at the commit a sync read ─────────────
//
// One clone of each project source lives on the server
// (`{STUDIO_WORKSPACES_ROOT}/{project_id}/{source dir}`, shared with the IDE;
// under `STUDIO_ARTIFACT_WORKDIR` instead when no workspaces root is set),
// and only the artifact sync fetches it from the provider. Everything else
// reads it here, locally, at [`SYNCED_REF`]: never the working tree, which
// the IDE may have moved on or edited, and never the provider.

/// The ref a sync leaves on the commit it read. Readers read the checkout at
/// this commit (`cat-file`, `ls-tree`, `log`), so what the portal shows is
/// what the sync ingested. Local only: never fetched, pushed or shown by the
/// IDE's branch lists.
pub const SYNCED_REF: &str = "refs/studio/synced";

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

/// A history path: `None` for the whole repository (`""`, `.`, `/`).
fn history_path(path: Option<&str>) -> Option<&str> {
    path.map(|p| p.trim().trim_end_matches('/'))
        .filter(|p| !p.is_empty() && *p != ".")
}

/// `file://` and the checkout's path: what [`clone_or_update_into`] mirrors
/// from the local disk instead of a provider.
pub fn local_url(dir: &Path) -> String {
    format!("file://{}", dir.display())
}

/// The checkout a [`local_url`] names.
fn local_source(url: &str) -> Option<PathBuf> {
    url.trim()
        .strip_prefix("file://")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

/// Point [`SYNCED_REF`] at `commit`: what a sync does once it has read the
/// checkout at it. Blocking.
pub fn mark_synced(dir: &Path, commit: &str) -> anyhow::Result<()> {
    let commit = checked_rev(commit).ok_or_else(|| anyhow::anyhow!("no commit to mark"))?;
    let mut cmd = local_git(dir);
    cmd.args(["update-ref", SYNCED_REF, commit]);
    run(cmd, "update-ref")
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

/// The commit the last sync read: [`SYNCED_REF`], else `HEAD` for a checkout
/// no sync has marked yet (the IDE's own, or one cloned before the ref
/// existed). `None` when `dir` is not a checkout. Blocking.
pub fn synced_commit(dir: &Path) -> Option<String> {
    resolve_commit(dir, SYNCED_REF).or_else(|| head_commit(dir))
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

/// The newest `max` non-merge commits from `rev`, touching `path` when one is
/// given, each with its message: what a provider's commit history answers,
/// from the checkout. The login is never known locally (`author` is `None`);
/// the name is. Blocking.
pub fn history_at(
    dir: &Path,
    rev: &str,
    path: Option<&str>,
    max: usize,
) -> Option<Vec<crate::git_host::RemoteCommit>> {
    let rev = checked_rev(rev)?;
    let mut cmd = local_git(dir);
    cmd.args([
        "log",
        "--no-merges",
        "-n",
        &max.max(1).to_string(),
        "--format=%x1e%H%x1f%an%x1f%aI%x1f%cI%x1f%B",
        rev,
    ]);
    if let Some(path) = history_path(path) {
        cmd.arg("--").arg(checked_rel(path)?);
    }
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    Some(parse_history(&String::from_utf8_lossy(&out.stdout)))
}

/// [`history_at`]'s output, read: records start with `\x1e`, fields are split
/// by `\x1f`, and the message is the last field, whole.
fn parse_history(text: &str) -> Vec<crate::git_host::RemoteCommit> {
    let nonempty = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    text.split('\x1e')
        .filter_map(|record| {
            let mut fields = record.splitn(5, '\x1f');
            let sha = nonempty(fields.next()?)?;
            Some(crate::git_host::RemoteCommit {
                sha,
                author_name: fields.next().and_then(nonempty),
                created_at: fields.next().and_then(nonempty),
                committed_at: fields.next().and_then(nonempty),
                message: fields.next().and_then(nonempty),
                author: None,
                url: None,
            })
        })
        .collect()
}

/// Every tag the checkout holds. A shallow checkout holds only the tags on
/// the history it has. Blocking.
pub fn tags(dir: &Path) -> Option<Vec<String>> {
    let out = local_git(dir)
        .args(["tag", "--list"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// Clone `clone_url` into exactly `dir` as a project source's one checkout on
/// the server: every branch with its whole history, or the last `depth`
/// commits of `branch` when a depth is given. A directory that is there and
/// is not a checkout is refused rather than cloned over. Blocking.
pub fn clone_project_checkout(
    dir: &Path,
    clone_url: &str,
    username: &str,
    token: &str,
    branch: Option<&str>,
    depth: Option<u32>,
) -> anyhow::Result<CloneResult> {
    if dir.join(".git").exists() {
        anyhow::bail!("{} is already a checkout", dir.display());
    }
    if std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some()) {
        anyhow::bail!(
            "{} is there and is not a git checkout; it is left alone",
            dir.display()
        );
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow::anyhow!("cannot create clone root {}: {e}", parent.display()))?;
    }
    let mut clone = git(username, token);
    clone.arg("clone").arg("--quiet");
    if let Some(depth) = depth.filter(|d| *d > 0) {
        clone.arg("--depth").arg(depth.to_string());
    }
    if let Some(b) = branch.map(str::trim).filter(|b| !b.is_empty()) {
        clone.arg("--branch").arg(b);
    }
    clone.arg(clone_url).arg(dir);
    run(clone, "clone")?;
    Ok(CloneResult {
        dir: dir.to_path_buf(),
        commit: head_commit(dir),
    })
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

/// The blobs among `shas` whose content `is_binary` says is binary. One `git
/// cat-file --batch` for all of them, fed from a thread while this one reads,
/// so neither pipe fills up. `None` when git could not be run or its answer
/// could not be read. Blocking.
pub fn binary_blobs(
    dir: &Path,
    shas: &[String],
    is_binary: &dyn Fn(&[u8]) -> bool,
) -> Option<std::collections::HashSet<String>> {
    use std::io::{BufRead, BufReader, Read, Write};
    let mut found = std::collections::HashSet::new();
    if shas.is_empty() {
        return Some(found);
    }
    let mut child = local_git(dir)
        .args(["cat-file", "--batch"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let ask: Vec<String> = shas
        .iter()
        .filter(|s| s.chars().all(|c| c.is_ascii_hexdigit()) && !s.is_empty())
        .cloned()
        .collect();
    let asked = ask.len();
    let writer = std::thread::spawn(move || {
        for sha in ask {
            if writeln!(stdin, "{sha}").is_err() {
                break;
            }
        }
    });
    let mut out = BufReader::new(child.stdout.take()?);
    let mut ok = true;
    let mut header = String::new();
    let mut body = Vec::new();
    for _ in 0..asked {
        header.clear();
        if out.read_line(&mut header).ok().filter(|n| *n > 0).is_none() {
            ok = false;
            break;
        }
        // `<sha> <type> <size>`, or `<sha> missing`.
        let mut fields = header.split_whitespace();
        let (Some(sha), Some(_kind), Some(size)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(size) = size.parse::<usize>() else {
            ok = false;
            break;
        };
        body.clear();
        body.resize(size + 1, 0);
        if out.read_exact(&mut body).is_err() {
            ok = false;
            break;
        }
        if is_binary(&body[..size]) {
            found.insert(sha.to_owned());
        }
    }
    // Killed before the writer is joined: a read that gave up leaves the
    // writer blocked on a full pipe until git is gone.
    if !ok {
        let _ = child.kill();
    }
    drop(out);
    let _ = writer.join();
    let _ = child.wait();
    ok.then_some(found)
}

/// A checkout's files at one commit, read from its objects by one `git
/// cat-file --batch` that lives as long as this does.
pub struct GitSnapshot {
    dir: PathBuf,
    commit: String,
    committed_at: String,
    /// Path to blob.
    files: std::collections::BTreeMap<String, String>,
    reader: std::sync::Mutex<Option<BlobReader>>,
}

struct BlobReader {
    child: std::process::Child,
    ask: std::process::ChildStdin,
    answers: std::io::BufReader<std::process::ChildStdout>,
}

impl Drop for BlobReader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl BlobReader {
    fn start(dir: &Path) -> std::io::Result<Self> {
        let mut child = local_git(dir)
            .args(["cat-file", "--batch"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let pipes = child.stdin.take().zip(child.stdout.take());
        let (ask, answers) = pipes.ok_or(std::io::ErrorKind::BrokenPipe)?;
        Ok(Self {
            child,
            ask,
            answers: std::io::BufReader::new(answers),
        })
    }

    fn read(&mut self, blob: &str) -> std::io::Result<Vec<u8>> {
        use std::io::{BufRead, Error, Read, Write};
        writeln!(self.ask, "{blob}")?;
        self.ask.flush()?;
        // `<sha> <type> <size>`, or `<sha> missing`.
        let mut header = String::new();
        self.answers.read_line(&mut header)?;
        let size = header.split_whitespace().nth(2);
        let size = size.and_then(|n| n.parse::<usize>().ok()).ok_or_else(|| {
            Error::other(format!("git answered `{}` for {blob}", header.trim_end()))
        })?;
        // a newline follows
        let mut bytes = vec![0; size + 1];
        self.answers.read_exact(&mut bytes)?;
        bytes.truncate(size);
        Ok(bytes)
    }
}

impl GitSnapshot {
    /// The files of `rev`: a full commit id, or a ref by its full name.
    /// `None` when the checkout does not hold it. Blocking.
    pub fn open(dir: &Path, rev: &str) -> anyhow::Result<Option<Self>> {
        let rev = checked_rev(rev).ok_or_else(|| anyhow::anyhow!("not a revision: `{rev}`"))?;
        let verify = format!("{rev}^{{commit}}");
        let commit = local(dir, &["rev-parse", "--verify", "-q", &verify]);
        let Some(commit) = commit.filter(|c| !c.is_empty()) else {
            return Ok(None);
        };
        let mut when = local_git(dir);
        when.env("TZ", "UTC").args([
            "show",
            "--no-patch",
            "--no-show-signature",
            "--format=%cd",
            "--date=format-local:%Y-%m-%dT%H:%M:%SZ",
            &commit,
        ]);
        let when = when.output()?;
        anyhow::ensure!(when.status.success(), "{commit} could not be read");
        let files = ls_tree_at(dir, &commit)
            .ok_or_else(|| anyhow::anyhow!("{commit}'s files could not be listed"))?;
        Ok(Some(Self {
            dir: dir.to_path_buf(),
            commit,
            committed_at: String::from_utf8_lossy(&when.stdout).trim().to_owned(),
            files: files
                .into_iter()
                .map(|(path, sha, _)| (path, sha))
                .collect(),
            reader: std::sync::Mutex::default(),
        }))
    }
}

impl crate::project::SourceSnapshot for GitSnapshot {
    fn commit(&self) -> &str {
        &self.commit
    }

    fn committed_at(&self) -> &str {
        &self.committed_at
    }

    fn files(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }

    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        let blob = self.files.get(path).ok_or(std::io::ErrorKind::NotFound)?;
        let mut reader = self
            .reader
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Out of its place, so a reader that failed halfway is not asked again.
        let mut git = match reader.take() {
            Some(git) => git,
            None => BlobReader::start(&self.dir)?,
        };
        let bytes = git.read(blob)?;
        *reader = Some(git);
        Ok(bytes)
    }

    fn patches(&self, base: &str) -> anyhow::Result<Vec<(String, String)>> {
        let base = checked_rev(base).ok_or_else(|| anyhow::anyhow!("not a commit: `{base}`"))?;
        let mut diff = local_git(&self.dir);
        // Whatever the checkout's own configuration says of diffs.
        diff.args(["-c", "core.quotePath=false", "diff", "--no-color", "-U3"])
            .args(["--no-ext-diff", "--no-textconv", "--find-renames"])
            .args(["--src-prefix=a/", "--dst-prefix=b/", base, &self.commit]);
        let out = diff.output()?;
        anyhow::ensure!(
            out.status.success(),
            "git diff failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(parse_patches(&String::from_utf8_lossy(&out.stdout)))
    }
}

/// `git diff` by the file it changes, from the first hunk on; a deleted file
/// is left out.
fn parse_patches(diff: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut named = false;
    let mut hunks = false;
    for line in diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            (named, hunks) = (false, false);
        } else if !hunks && line.starts_with("+++ ") {
            // git ends a name that holds a space with a tab
            let path = line.trim_end_matches('\n').trim_end_matches('\t');
            if let Some(path) = path.strip_prefix("+++ b/") {
                out.push((path.to_owned(), String::new()));
                named = true;
            }
        } else if named && (hunks || line.starts_with("@@")) {
            hunks = true;
            if let Some((_, patch)) = out.last_mut() {
                patch.push_str(line);
            }
        }
    }
    out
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

/// [`log_with_files`]'s output, read: records start with `\x1e`, the header
/// fields are split by `\x1f`, and the changed files follow one per line.
fn parse_log(text: &str) -> Vec<LoggedCommit> {
    let nonempty = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    text.split('\x1e')
        .filter_map(|record| {
            let mut lines = record.lines();
            let header = lines.next()?;
            let mut fields = header.split('\x1f');
            let sha = nonempty(fields.next()?)?;
            Some(LoggedCommit {
                sha,
                author_name: fields.next().and_then(nonempty),
                author_email: fields.next().and_then(nonempty),
                committed_at: fields.next().and_then(nonempty),
                paths: lines.filter_map(nonempty).collect(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_listing_keeps_blobs_with_their_sha_and_size() {
        let text = "100644 blob aaa     120\tsrc/a.rs\x00040000 tree bbb       -\tsrc\0\
                    160000 commit ccc       -\tvendor/x\x00100644 blob ddd 7\tname with space.md\0";
        assert_eq!(
            parse_ls_tree(text),
            vec![
                ("src/a.rs".to_owned(), "aaa".to_owned(), Some(120)),
                ("name with space.md".to_owned(), "ddd".to_owned(), Some(7)),
            ]
        );
    }

    #[test]
    fn a_log_with_files_is_read_commit_by_commit() {
        let text = "\x1eaaa\x1fAnn\x1fann@x.io\x1f2026-11-20T10:00:00+01:00\n\nsrc/a.rs\nREADME.md\n\
                    \x1ebbb\x1fBob\x1f\x1f2026-11-19T10:00:00Z\n\n";
        let log = parse_log(text);
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].sha, "aaa");
        assert_eq!(log[0].author_email.as_deref(), Some("ann@x.io"));
        assert_eq!(log[0].paths, vec!["src/a.rs", "README.md"]);
        assert_eq!(log[1].author_email, None);
        assert!(log[1].paths.is_empty());
    }

    /// A source pinned to a deleted branch is told apart from a fetch that
    /// failed for any other reason: the portal says "branch gone" for it.
    #[test]
    fn a_deleted_branch_is_told_apart_from_other_fetch_failures() {
        assert!(is_missing_ref(
            "git fetch failed (exit status: 128): fatal: couldn't find remote ref AndrejK666/gone"
        ));
        assert!(is_missing_ref(
            "warning: Could not find remote branch x to clone.\nfatal: Remote branch x not found in upstream origin"
        ));
        assert!(!is_missing_ref(
            "fatal: Authentication failed for 'https://github.com/acme/app/'"
        ));
        assert!(!is_missing_ref("fatal: repository not found"));
    }

    /// The sync counts a document's comment threads by reading the logs the IDE
    /// writes beside it, and it can only read what the walk read.
    ///
    /// This is here rather than in `comment_threads.rs` because the dependency
    /// runs the other way: that module is correct whatever this list says, and
    /// silently useless if `jsonl` leaves it. A reader trimming the extension
    /// list has no reason to suspect the connection, which is what a test is
    /// for.
    #[test]
    fn a_comment_log_is_read_as_text() {
        assert!(is_text_path(Path::new(
            ".studio/comments/docs/prd.md/oidc-sub-1.jsonl"
        )));
        assert!(is_text_path(Path::new(".studio/comments/docs/prd.md.json")));
    }

    fn sh(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn init_pair(root: &Path) -> (PathBuf, PathBuf) {
        let (bare, seed, ide) = (root.join("origin.git"), root.join("seed"), root.join("ide"));
        std::fs::create_dir_all(root).expect("root");
        sh(root, &["init", "--quiet", "--bare", "origin.git"]);
        sh(
            root,
            &["clone", "--quiet", bare.to_str().expect("path"), "seed"],
        );
        std::fs::write(seed.join("README.md"), "one\n").expect("write");
        sh(&seed, &["add", "."]);
        sh(&seed, &["commit", "--quiet", "-m", "one"]);
        sh(&seed, &["push", "--quiet", "origin", "HEAD:main"]);
        sh(
            root,
            &["clone", "--quiet", bare.to_str().expect("path"), "ide"],
        );
        (seed, ide)
    }

    fn push_prd(seed: &Path) {
        std::fs::create_dir_all(seed.join("docs/prd")).expect("dir");
        std::fs::write(seed.join("docs/prd/p.md"), "---\ntype: prd\n---\n").expect("write");
        sh(seed, &["add", "."]);
        sh(seed, &["commit", "--quiet", "-m", "two"]);
        sh(seed, &["push", "--quiet", "origin", "HEAD:main"]);
    }

    /// A protected environment builds a pinned commit, not a branch head,
    /// and `clone --branch` takes no commit: the clone fetches it instead.
    #[test]
    fn a_pinned_commit_is_cloned_though_it_is_no_branch() {
        let root = std::env::temp_dir().join(format!("pinned-{}", uuid::Uuid::new_v4()));
        let (seed, _) = init_pair(&root);
        let first = String::from_utf8(
            Command::new("git")
                .arg("-C")
                .arg(&seed)
                .args(["rev-parse", "HEAD"])
                .output()
                .expect("git runs")
                .stdout,
        )
        .expect("utf-8")
        .trim()
        .to_owned();
        push_prd(&seed);
        let bare = root.join("origin.git");
        let cloned = clone_or_update_into(
            &root.join("pinned"),
            bare.to_str().expect("path"),
            "",
            "",
            Some(&first),
        )
        .expect("clone");
        assert_eq!(cloned.commit.as_deref(), Some(first.as_str()));
        assert!(!root.join("pinned/docs/prd/p.md").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remote_branches_are_read_without_origin_head() {
        let text = "refs/remotes/origin/HEAD\x1faaa\x1f2026-12-01T10:00:00Z\x1fx\n\
                    refs/remotes/origin/feature/x\x1fbbb\x1f2026-12-02T10:00:00+01:00\x1fFix the form\n\
                    refs/remotes/origin/main\x1fccc\x1f\x1f\n\
                    refs/remotes/upstream/main\x1fddd\x1f\x1f\n";
        let branches = parse_remote_branches(text);
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].name, "feature/x");
        assert_eq!(branches[0].commit, "bbb");
        assert_eq!(branches[0].subject.as_deref(), Some("Fix the form"));
        assert_eq!(
            branches[0].committed_at.as_deref(),
            Some("2026-12-02T10:00:00+01:00")
        );
        assert_eq!(branches[1].name, "main");
        assert_eq!(branches[1].committed_at, None);
    }

    /// A branch pushed from the IDE reaches the project's checkout on
    /// Re-sync, beside the branch it tracks, so a build can be asked for it.
    #[test]
    fn re_sync_learns_the_branches_pushed_since() {
        let root = std::env::temp_dir().join(format!("branches-{}", uuid::Uuid::new_v4()));
        let (seed, ide) = init_pair(&root);
        sh(&seed, &["switch", "--quiet", "-c", "feature/x"]);
        std::fs::write(seed.join("app.txt"), "x\n").expect("write");
        sh(&seed, &["add", "."]);
        sh(&seed, &["commit", "--quiet", "-m", "feature"]);
        sh(&seed, &["push", "--quiet", "origin", "feature/x"]);
        let before = remote_branches(&ide).expect("branches");
        assert!(before.iter().all(|b| b.name != "feature/x"));
        update_shared_checkout(&ide, "", "").expect("update");
        let after = remote_branches(&ide).expect("branches");
        let feature = after
            .iter()
            .find(|b| b.name == "feature/x")
            .expect("the pushed branch");
        assert_eq!(Some(feature.commit.clone()), head_commit(&seed));
        assert_eq!(feature.subject.as_deref(), Some("feature"));
        assert!(after.iter().any(|b| b.name == "main"));
        assert!(after.iter().all(|b| b.name != "HEAD"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A merged PR reaches the project's checkout on Re-sync, the way a pull
    /// would bring it.
    #[test]
    fn re_sync_fast_forwards_a_clean_checkout() {
        let root = std::env::temp_dir().join(format!("resync-{}", uuid::Uuid::new_v4()));
        let (seed, ide) = init_pair(&root);
        assert_eq!(
            update_shared_checkout(&ide, "", "").expect("update"),
            CheckoutUpdate::Current
        );
        push_prd(&seed);
        assert!(matches!(
            update_shared_checkout(&ide, "", "").expect("update"),
            CheckoutUpdate::Advanced { .. }
        ));
        assert!(ide.join("docs/prd/p.md").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A build of a product branch reads only the description from it: the
    /// checkout stays on the branch it cloned (ADR-0053 §4).
    #[test]
    fn a_file_is_read_from_another_ref_without_moving_the_checkout() {
        let root = std::env::temp_dir().join(format!("fileref-{}", uuid::Uuid::new_v4()));
        let (seed, ide) = init_pair(&root);
        sh(&seed, &["switch", "--quiet", "-c", "product/shop-1a2b"]);
        std::fs::create_dir_all(seed.join("products/shop")).expect("dir");
        std::fs::write(seed.join("products/shop/product.gdl"), "product shop {}\n").expect("w");
        std::fs::write(seed.join("README.md"), "stale code\n").expect("write");
        sh(&seed, &["add", "."]);
        sh(&seed, &["commit", "--quiet", "-m", "product"]);
        sh(
            &seed,
            &["push", "--quiet", "origin", "HEAD:product/shop-1a2b"],
        );

        let (text, commit) = file_at_ref(
            &ide,
            "",
            "",
            "product/shop-1a2b",
            "products/shop/product.gdl",
        )
        .expect("fetch")
        .expect("the file is on the branch");
        assert_eq!(text, "product shop {}\n");
        assert_eq!(commit.len(), 40);
        assert_eq!(
            std::fs::read_to_string(ide.join("README.md")).expect("read"),
            "one\n"
        );
        assert!(!ide.join("products/shop/product.gdl").exists());
        assert_eq!(
            file_at_ref(&ide, "", "", "product/shop-1a2b", "nowhere.gdl").expect("fetch"),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What a reader sees is the commit the sync read, not where the IDE's
    /// working copy has gone since.
    #[test]
    fn a_reader_reads_the_synced_commit_not_the_working_tree() {
        let root = std::env::temp_dir().join(format!("synced-{}", uuid::Uuid::new_v4()));
        let (seed, ide) = init_pair(&root);
        let first = head_commit(&ide).expect("head");
        // Before any sync marked it, HEAD stands in.
        assert_eq!(synced_commit(&ide).as_deref(), Some(first.as_str()));
        mark_synced(&ide, &first).expect("mark");
        push_prd(&seed);
        update_shared_checkout(&ide, "", "").expect("update");
        std::fs::write(ide.join("README.md"), "edited in the IDE\n").expect("write");

        assert_eq!(synced_commit(&ide).as_deref(), Some(first.as_str()));
        assert_eq!(
            show_file_at(&ide, SYNCED_REF, "README.md").as_deref(),
            Some("one\n")
        );
        assert_eq!(show_file_at(&ide, SYNCED_REF, "docs/prd/p.md"), None);
        assert!(show_file_at(&ide, "HEAD", "docs/prd/p.md").is_some());
        assert_eq!(show_file_at(&ide, SYNCED_REF, "../README.md"), None);
        assert_eq!(show_file_at(&ide, "--output=x", "README.md"), None);
        let listed = ls_tree_at(&ide, SYNCED_REF).expect("tree");
        assert_eq!(listed.len(), 1);
        let log = log_at(&ide, "HEAD", Some("docs"), 10).expect("log");
        assert_eq!(log.len(), 1, "only the commit that touched docs/");
        let history = history_at(&ide, "HEAD", None, 10).expect("history");
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].message.as_deref(), Some("two"));
        assert_eq!(history[1].author_name.as_deref(), Some("t"));
        assert_eq!(resolve_commit(&ide, "main"), head_commit(&ide));
        assert_eq!(resolve_commit(&ide, "no-such-branch"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The copy Gearbox reads a project root from is filled from the server's
    /// checkout, at the commit asked for, without a provider.
    #[test]
    fn a_copy_is_mirrored_from_the_local_checkout() {
        let root = std::env::temp_dir().join(format!("mirror-{}", uuid::Uuid::new_v4()));
        let (seed, ide) = init_pair(&root);
        let first = head_commit(&ide).expect("head");
        push_prd(&seed);
        update_shared_checkout(&ide, "", "").expect("update");
        let second = head_commit(&ide).expect("head");

        let copy = root.join("gearbox-roots/k/repo");
        let at =
            clone_or_update_into(&copy, &local_url(&ide), "", "", Some(&first)).expect("mirror");
        assert_eq!(at.commit.as_deref(), Some(first.as_str()));
        assert!(!copy.join("docs/prd/p.md").exists());
        let at = clone_or_update_into(&copy, &local_url(&ide), "", "", Some(&second))
            .expect("mirror again");
        assert_eq!(at.commit.as_deref(), Some(second.as_str()));
        assert!(copy.join("docs/prd/p.md").is_file());
        assert!(
            mirror_local_into(&copy, &root.join("nowhere"), "HEAD").is_err(),
            "no checkout, no copy"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The sync's own clone keeps the whole history unless a depth is set, and
    /// never clones over a directory it does not recognise.
    #[test]
    fn a_project_checkout_is_cloned_whole_and_never_over_a_stranger() {
        let root = std::env::temp_dir().join(format!("project-{}", uuid::Uuid::new_v4()));
        let (seed, _) = init_pair(&root);
        push_prd(&seed);
        let bare = root.join("origin.git");
        let url = format!("file://{}", bare.display());
        let whole = root.join("checkouts/p1/app");
        let cloned =
            clone_project_checkout(&whole, &url, "", "", Some("main"), None).expect("clone");
        assert!(cloned.commit.is_some());
        assert!(!is_shallow(&whole));
        assert_eq!(log_with_files(&whole, 10).expect("log").len(), 2);
        assert!(clone_project_checkout(&whole, &url, "", "", None, None).is_err());

        let shallow = root.join("checkouts/p1/shallow");
        clone_project_checkout(&shallow, &url, "", "", None, Some(1)).expect("clone");
        assert!(is_shallow(&shallow));

        let stranger = root.join("checkouts/p1/stranger");
        std::fs::create_dir_all(&stranger).expect("dir");
        std::fs::write(stranger.join("notes.txt"), "mine\n").expect("write");
        assert!(clone_project_checkout(&stranger, &url, "", "", None, None).is_err());
        assert!(stranger.join("notes.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_history_with_messages_is_read_commit_by_commit() {
        let text = "\x1eaaa\x1fAnn\x1f2026-11-20T10:00:00+01:00\x1f2026-11-20T11:00:00+01:00\x1ffix: a\n\nSigned-off-by: Ann <a@x>\n\n\
                    \x1ebbb\x1fBob\x1f\x1f\x1f\n";
        let log = parse_history(text);
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].sha, "aaa");
        assert_eq!(log[0].author_name.as_deref(), Some("Ann"));
        assert!(
            log[0]
                .message
                .as_deref()
                .is_some_and(|m| m.contains("Signed-off-by"))
        );
        assert_eq!(log[0].author, None, "no login is known locally");
        assert_eq!(log[1].message, None);
        assert_eq!(log[1].committed_at, None);
    }

    /// Somebody's unsaved work is never overwritten to get there.
    #[test]
    fn re_sync_leaves_a_checkout_with_local_changes_alone() {
        let root = std::env::temp_dir().join(format!("resync-{}", uuid::Uuid::new_v4()));
        let (seed, ide) = init_pair(&root);
        push_prd(&seed);
        std::fs::write(ide.join("README.md"), "edited in the IDE\n").expect("write");
        assert!(matches!(
            update_shared_checkout(&ide, "", "").expect("update"),
            CheckoutUpdate::Kept { .. }
        ));
        assert!(!ide.join("docs/prd/p.md").exists());
        assert_eq!(
            std::fs::read_to_string(ide.join("README.md")).expect("read"),
            "edited in the IDE\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A checkout the walk read end to end is a complete listing: it is what a
    /// sync may forget files against.
    #[test]
    fn a_walk_that_read_everything_is_complete() {
        let root = std::env::temp_dir().join(format!("walk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("docs")).expect("dir");
        std::fs::write(root.join("README.md"), "one\n").expect("write");
        std::fs::write(root.join("docs/a.md"), "two\n").expect("write");
        let walked = walk(&root, &|_| true).expect("walk");
        assert!(walked.complete);
        let paths: Vec<&str> = walked.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["README.md", "docs/a.md"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every file is listed and only the asked-for ones are read, whatever
    /// their size.
    #[test]
    fn a_walk_reads_the_text_it_is_asked_for_and_lists_the_rest() {
        let root = std::env::temp_dir().join(format!("walk-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("src")).expect("dir");
        let big = "# Note\n".repeat(100_000);
        std::fs::write(root.join("NOTE.md"), &big).expect("write");
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").expect("write");
        let walked = walk(&root, &|p: &str| p.ends_with(".md")).expect("walk");
        let text = |p: &str| {
            walked
                .files
                .iter()
                .find(|f| f.path == p)
                .map(|f| f.text.as_ref().map(String::len))
        };
        assert_eq!(text("NOTE.md"), Some(Some(big.len())));
        assert_eq!(text("src/main.rs"), Some(None), "listed, not read");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A checkout that is not there reads as no files at all. That must not be
    /// mistaken for a repository somebody emptied, or the sync would forget
    /// every file it has.
    #[test]
    fn a_walk_that_could_not_read_its_root_is_not_complete() {
        let root = std::env::temp_dir().join(format!("walk-missing-{}", uuid::Uuid::new_v4()));
        let walked = walk(&root, &|_| true).expect("walk");
        assert!(walked.files.is_empty());
        assert!(!walked.complete);
    }

    /// One file reads as the walk would read it, and nothing outside it.
    #[test]
    fn read_text_file_reads_one_file_and_refuses_to_leave_the_checkout() {
        let root = std::env::temp_dir().join(format!("read-one-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(
            root.join("docs/prd.md"),
            "# PRD
",
        )
        .unwrap();
        std::fs::write(root.join("docs/logo.png"), [0x89, b'P', b'N', b'G']).unwrap();
        std::fs::write(root.join(".git/config"), "secret").unwrap();
        let big = "x".repeat(2 * 1024 * 1024);
        std::fs::write(root.join("big.md"), &big).unwrap();
        std::fs::write(root.join("latin1.md"), b"caf\xe9\n").unwrap();

        assert_eq!(
            read_text_file(&root, "docs/prd.md").as_deref(),
            Some(
                "# PRD
"
            )
        );
        assert_eq!(read_text_file(&root, "docs/missing.md"), None);
        assert_eq!(
            read_text_file(&root, "docs/logo.png"),
            None,
            "not a text path"
        );
        assert_eq!(
            read_text_file(&root, "big.md").map(|t| t.len()),
            Some(big.len()),
            "no size is too large to read"
        );
        assert_eq!(
            read_text_file(&root, "latin1.md").as_deref(),
            Some("caf\u{fffd}\n"),
            "a stray byte is replaced, not the file dropped"
        );
        for escape in [
            "../etc/passwd",
            "docs/../../x.md",
            "/etc/passwd",
            ".git/config",
            "docs//prd.md",
        ] {
            assert_eq!(
                read_text_file(&root, escape),
                None,
                "{escape} must read nothing"
            );
        }

        std::fs::remove_dir_all(&root).ok();
    }

    fn head(name: &str, commit: &str) -> (String, String) {
        (name.to_owned(), commit.to_owned())
    }

    fn held(name: &str, commit: &str) -> RemoteBranch {
        RemoteBranch {
            name: name.to_owned(),
            commit: commit.to_owned(),
            committed_at: None,
            subject: None,
        }
    }

    #[test]
    fn heads_are_read_from_ls_remote_and_other_lines_skipped() {
        let a = "a".repeat(40);
        let text = format!(
            "{a}\trefs/heads/main\n{a}\trefs/heads/feature/x\n{a}\trefs/tags/v1\nshort\trefs/heads/y\n"
        );
        assert_eq!(
            parse_ls_remote_heads(&text),
            vec![head("main", &a), head("feature/x", &a)]
        );
    }

    #[test]
    fn a_pushed_branch_is_fetched_a_known_commit_only_set_and_a_gone_one_dropped() {
        let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
        let heads = [
            head("main", &a),
            head("same", &a),
            head("moved", &c),
            head("test-red-branch", &b),
            head("-x", &b),
            head("x..y", &b),
        ];
        let local = [held("main", &a), held("moved", &a), held("old", &a)];
        let has = |commit: &str| commit == a || commit == c;
        let plan = plan_branch_heads(&heads, &local, Some("main"), false, &has);
        assert_eq!(plan.set, vec![head("same", &a), head("moved", &c)]);
        assert_eq!(plan.fetch, vec!["test-red-branch".to_owned()]);
        assert!(plan.fetch_tip.is_empty());
        assert_eq!(plan.drop, vec!["old".to_owned()]);
    }

    #[test]
    fn a_shallow_checkout_takes_other_branches_as_their_tip_and_keeps_its_own() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let none = |_: &str| false;
        let plan = plan_branch_heads(
            &[head("main", &a), head("feature", &b)],
            &[],
            Some("main"),
            true,
            &none,
        );
        assert_eq!(plan.fetch, vec!["main".to_owned()]);
        assert_eq!(plan.fetch_tip, vec!["feature".to_owned()]);
        // The tracked branch gone from the remote is the sync's to report.
        let plan = plan_branch_heads(&[], &[held("main", &a)], Some("main"), true, &none);
        assert_eq!(plan, HeadsPlan::default());
    }

    /// A branch pushed to the remote shows in the checkout's branch list
    /// after the cheap refresh, and a deleted one leaves it; the checked-out
    /// branch and the working tree stay as they were.
    #[test]
    fn a_branch_pushed_elsewhere_reaches_the_checkout_without_a_sync() {
        let root = std::env::temp_dir().join(format!("heads-{}", uuid::Uuid::new_v4()));
        let (seed, ide) = init_pair(&root);
        let before = head_commit(&ide);
        std::fs::write(seed.join("red.txt"), "red\n").expect("write");
        sh(&seed, &["add", "."]);
        sh(&seed, &["commit", "--quiet", "-m", "Make it red"]);
        sh(
            &seed,
            &["push", "--quiet", "origin", "HEAD:test-red-branch"],
        );
        let names = |dir: &Path| -> Vec<String> {
            remote_branches(dir)
                .expect("branches")
                .into_iter()
                .map(|b| b.name)
                .collect()
        };
        assert!(!names(&ide).contains(&"test-red-branch".to_owned()));

        let done = refresh_branch_heads(&ide, "", "").expect("refresh");
        assert_eq!(done.updated, 1);
        let branches = remote_branches(&ide).expect("branches");
        let red = branches
            .iter()
            .find(|b| b.name == "test-red-branch")
            .expect("the pushed branch");
        assert_eq!(red.subject.as_deref(), Some("Make it red"));
        assert_eq!(head_commit(&ide), before);
        assert_eq!(head_ref(&ide).as_deref(), Some("main"));
        // Nothing moved: nothing to do.
        assert_eq!(
            refresh_branch_heads(&ide, "", "").expect("refresh"),
            HeadsRefreshed::default()
        );

        sh(
            &seed,
            &["push", "--quiet", "origin", "--delete", "test-red-branch"],
        );
        let done = refresh_branch_heads(&ide, "", "").expect("refresh");
        assert_eq!(done.dropped, 1);
        assert_eq!(names(&ide), vec!["main".to_owned()]);
        std::fs::remove_dir_all(&root).ok();
    }

    /// The files of one commit, whatever the working tree says, and what they
    /// change against another.
    #[test]
    fn a_snapshot_reads_a_commit_and_what_it_changes() {
        use crate::project::SourceSnapshot as _;
        let root = std::env::temp_dir().join(format!("snapshot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("docs")).unwrap();
        sh(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("docs/a b.md"), "one\ntwo\n").unwrap();
        std::fs::write(root.join("gone.md"), "old\n").unwrap();
        std::fs::write(root.join("raw.bin"), [0u8, 255, 10, 10]).unwrap();
        sh(&root, &["add", "-A"]);
        sh(&root, &["commit", "-q", "-m", "first"]);
        let first = GitSnapshot::open(&root, "refs/heads/main")
            .unwrap()
            .unwrap();
        std::fs::write(root.join("docs/a b.md"), "one\n++ b/x\ntwo\n").unwrap();
        std::fs::write(root.join("empty.md"), "").unwrap();
        std::fs::remove_file(root.join("gone.md")).unwrap();
        sh(&root, &["add", "-A"]);
        sh(&root, &["commit", "-q", "-m", "second"]);
        let second = GitSnapshot::open(&root, "HEAD").unwrap().unwrap();
        std::fs::write(root.join("docs/a b.md"), "edited, not committed").unwrap();

        assert_eq!(first.files(), ["docs/a b.md", "gone.md", "raw.bin"]);
        assert_eq!(first.read("docs/a b.md").unwrap(), b"one\ntwo\n");
        assert_eq!(first.read("raw.bin").unwrap(), [0, 255, 10, 10]);
        assert_eq!(second.read("empty.md").unwrap(), b"");
        assert_eq!(second.read("docs/a b.md").unwrap(), b"one\n++ b/x\ntwo\n");
        let gone = second.read("gone.md").unwrap_err();
        assert_eq!(gone.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(second.commit().len(), 40);
        let at = second.committed_at();
        assert!(at.len() == 20 && at.ends_with('Z'), "{at}");

        let patches = second.patches(first.commit()).unwrap();
        let [(path, patch)] = patches.as_slice() else {
            panic!("{patches:?}")
        };
        assert_eq!(path, "docs/a b.md");
        assert_eq!(patch, "@@ -1,2 +1,3 @@\n one\n+++ b/x\n two\n");
        assert!(
            GitSnapshot::open(&root, "refs/heads/none")
                .unwrap()
                .is_none()
        );
        assert!(GitSnapshot::open(&root, "--help").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
