//! A vendor snapshot in git: the tree of the vendor's repository at one ref,
//! as one commit of the company's repository, without the vendor's history.
//!
//! Blocking; the task runs it off the async runtime. Every remote is reached
//! with its own token through a one-shot credential helper that reads the
//! token from this command's environment, so no token lands in a URL, argv,
//! `.git/config` or a log line; an error quotes git's stderr with the token
//! masked anyway.
//!
//! ## Which branch
//!
//! - The company's repository has no `main` (it was just made empty): the
//!   snapshot is `main`'s first and only commit.
//! - It was made in this run with a first commit (a provider that cannot make
//!   an empty repository): the snapshot goes on `main` over that commit.
//! - Otherwise `main` is the company's: the snapshot goes on `vendor`, over
//!   the previous snapshot (`vendor`'s tip, else the newest snapshot commit on
//!   `main`), so merging `vendor` into `main` brings exactly what the vendor
//!   changed between the two snapshots.
//!
//! A snapshot of a source commit the branch already holds is not made again.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, anyhow, bail};

/// The trailer naming the vendor's repository a snapshot was taken from.
pub const TRAILER_REPOSITORY: &str = "Vendor-Snapshot-Repository";
/// The trailer naming the ref asked for.
pub const TRAILER_REF: &str = "Vendor-Snapshot-Ref";
/// The trailer naming the vendor's commit the tree is.
pub const TRAILER_COMMIT: &str = "Vendor-Snapshot-Commit";

/// The company's branch a first snapshot starts.
pub const MAIN: &str = "main";
/// The branch later snapshots arrive on, for the company to merge.
pub const VENDOR: &str = "vendor";

/// One remote and how to authenticate to it.
#[derive(Clone, Copy)]
pub struct Remote<'a> {
    pub url: &'a str,
    pub username: &'a str,
    /// Empty: no credentials (a public repository, a local path in tests).
    pub token: &'a str,
}

/// What to snapshot and how to name it.
pub struct Request<'a> {
    pub source: Remote<'a>,
    /// The vendor's repository as the record names it (`frontend/learn`).
    pub source_repository: &'a str,
    /// A branch, a tag or a full commit id.
    pub git_ref: &'a str,
    pub target: Remote<'a>,
    /// The product's name for the commit's subject: "Learn".
    pub label: &'a str,
    /// The target repository was made in this run.
    pub created: bool,
    /// A repository that was there already is written only when its last
    /// snapshot is of the same vendor repository (ADR-0086 Amendment 1): a
    /// share never takes over a repository that holds anything else.
    pub strict: bool,
}

/// The refusal of a target that holds no snapshot of the same vendor
/// repository, for a client to branch on.
pub const TARGET_TAKEN: &str = "TARGET_TAKEN";

/// What was published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub branch: String,
    /// The snapshot commit on `branch`.
    pub commit: String,
    /// The vendor's commit whose tree it is.
    pub source_commit: String,
    /// The branch already held a snapshot of `source_commit`: nothing pushed.
    pub already: bool,
}

/// A ref a person may name: no option, no space, no climbing.
pub fn ref_ok(r: &str) -> bool {
    let r = r.trim();
    !r.is_empty()
        && r.len() <= 200
        && !r.starts_with('-')
        && !r.contains("..")
        && r.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c))
}

/// The commit message: a subject and the trailers that are the record.
pub fn message(label: &str, git_ref: &str, source_repository: &str, source_commit: &str) -> String {
    let label = label.trim();
    let label = if label.is_empty() { "Vendor" } else { label };
    format!(
        "{label} {git_ref} snapshot\n\n\
         {TRAILER_REPOSITORY}: {source_repository}\n\
         {TRAILER_REF}: {git_ref}\n\
         {TRAILER_COMMIT}: {source_commit}\n"
    )
}

/// The value of `trailer` in a commit message, when it has one.
pub fn trailer<'a>(message: &'a str, trailer: &str) -> Option<&'a str> {
    message.lines().rev().find_map(|l| {
        l.strip_prefix(trailer)
            .and_then(|rest| rest.strip_prefix(':'))
            .map(str::trim)
            .filter(|v| !v.is_empty())
    })
}

/// `token` masked out of `text`.
fn masked(text: &str, token: &str) -> String {
    if token.trim().is_empty() {
        text.to_owned()
    } else {
        text.replace(token, "***")
    }
}

/// git in `dir`, authenticated to `remote` when it carries a token.
fn git(dir: &Path, remote: Option<&Remote<'_>>) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "credential.helper=",
            "-c",
            "protocol.file.allow=always",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
        ]);
    if let Some(r) = remote.filter(|r| !r.token.is_empty()) {
        let username = if r.username.trim().is_empty() {
            "oauth2"
        } else {
            r.username
        };
        cmd.env("STUDIO_GIT_TOKEN", r.token).arg("-c").arg(format!(
            "credential.helper=!f() {{ echo username={username}; echo password=$STUDIO_GIT_TOKEN; }}; f"
        ));
    }
    cmd
}

/// Run `cmd`; its stdout, trimmed. A failure says `what` and git's stderr.
fn out(mut cmd: Command, what: &str, token: &str) -> anyhow::Result<String> {
    let o = cmd
        .output()
        .map_err(|e| anyhow!("git could not be run ({what}): {e}"))?;
    if !o.status.success() {
        let stderr = String::from_utf8_lossy(&o.stderr);
        bail!(
            "{what} failed: {}",
            masked(stderr.trim(), token)
                .chars()
                .take(400)
                .collect::<String>()
        );
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

fn local(dir: &Path, args: &[&str], what: &str) -> anyhow::Result<String> {
    let mut cmd = git(dir, None);
    cmd.args(args);
    out(cmd, what, "")
}

/// The branches of `remote`, by name, with their commits. An empty
/// repository has none; an error when the repository cannot be read (it does
/// not exist, or the token does not reach it).
pub fn remote_heads(work: &Path, remote: &Remote<'_>) -> anyhow::Result<BTreeMap<String, String>> {
    let mut cmd = git(work, Some(remote));
    cmd.args(["ls-remote", "--heads", remote.url]);
    let text = out(cmd, "reading the company's repository", remote.token)?;
    Ok(text
        .lines()
        .filter_map(|l| {
            let (sha, name) = l.split_once('\t')?;
            Some((
                name.trim().strip_prefix("refs/heads/")?.to_owned(),
                sha.trim().to_owned(),
            ))
        })
        .collect())
}

/// Fetch `refspec` of `remote` into the scratch repository; `depth` 0 is the
/// whole history.
fn fetch(
    work: &Path,
    remote: &Remote<'_>,
    refspec: &str,
    depth: u32,
    what: &str,
) -> anyhow::Result<()> {
    let mut cmd = git(work, Some(remote));
    cmd.args(["fetch", "--quiet", "--no-tags"]);
    if depth > 0 {
        cmd.arg(format!("--depth={depth}"));
    }
    cmd.args([remote.url, refspec]);
    out(cmd, what, remote.token).map(|_| ())
}

/// The snapshot commit to build on in a company repository that has `main`:
/// `vendor`'s tip, else the newest snapshot on `main`, else `main`'s tip.
fn previous_snapshot(
    work: &Path,
    target: &Remote<'_>,
    heads: &BTreeMap<String, String>,
) -> anyhow::Result<String> {
    if heads.contains_key(VENDOR) {
        fetch(
            work,
            target,
            &format!("+refs/heads/{VENDOR}:refs/target/{VENDOR}"),
            1,
            "reading the vendor branch",
        )?;
        return local(
            work,
            &["rev-parse", &format!("refs/target/{VENDOR}")],
            "rev-parse",
        );
    }
    fetch(
        work,
        target,
        &format!("+refs/heads/{MAIN}:refs/target/{MAIN}"),
        0,
        "reading the company's main",
    )?;
    let grep = format!("--grep=^{TRAILER_COMMIT}:");
    let found = local(
        work,
        &[
            "log",
            "-1",
            "--format=%H",
            &grep,
            &format!("refs/target/{MAIN}"),
        ],
        "finding the last snapshot",
    )?;
    if !found.is_empty() {
        return Ok(found);
    }
    local(
        work,
        &["rev-parse", &format!("refs/target/{MAIN}")],
        "rev-parse",
    )
}

/// Publish the snapshot `req` asks for, working in the empty directory
/// `work`.
pub fn publish(work: &Path, req: &Request<'_>) -> anyhow::Result<Published> {
    if !ref_ok(req.git_ref) {
        bail!("'{}' is not a branch, tag or commit", req.git_ref);
    }
    std::fs::create_dir_all(work).context("the scratch directory could not be made")?;
    local(work, &["init", "--quiet", "--bare"], "git init")?;

    // The vendor's tree at the ref, without its history.
    fetch(
        work,
        &req.source,
        req.git_ref,
        1,
        "reading the vendor's repository",
    )?;
    let source_commit = local(work, &["rev-parse", "FETCH_HEAD^{commit}"], "rev-parse")?;
    let tree = local(work, &["rev-parse", "FETCH_HEAD^{tree}"], "rev-parse")?;

    // Where it goes, and over what.
    let heads = remote_heads(work, &req.target)?;
    let (branch, parent) = match heads.get(MAIN) {
        None => (MAIN, None),
        Some(tip) if req.created => {
            fetch(
                work,
                &req.target,
                &format!("+refs/heads/{MAIN}:refs/target/{MAIN}"),
                1,
                "reading the new repository's first commit",
            )?;
            (MAIN, Some(tip.clone()))
        }
        Some(_) => (VENDOR, Some(previous_snapshot(work, &req.target, &heads)?)),
    };

    if let Some(parent) = &parent {
        let body = local(
            work,
            &["log", "-1", "--format=%B", parent],
            "reading a commit",
        )?;
        if req.strict
            && branch == VENDOR
            && trailer(&body, TRAILER_REPOSITORY) != Some(req.source_repository)
        {
            bail!(
                "{TARGET_TAKEN}: the company's repository is there already and holds no snapshot \
                 of {}; choose another name for it",
                req.source_repository
            );
        }
        if trailer(&body, TRAILER_COMMIT) == Some(source_commit.as_str())
            && trailer(&body, TRAILER_REPOSITORY) == Some(req.source_repository)
        {
            return Ok(Published {
                branch: branch.to_owned(),
                commit: parent.clone(),
                source_commit,
                already: true,
            });
        }
    }

    let msg = message(
        req.label,
        req.git_ref,
        req.source_repository,
        &source_commit,
    );
    let mut commit = git(work, None);
    commit
        .env("GIT_AUTHOR_NAME", "Vendor snapshot")
        .env("GIT_AUTHOR_EMAIL", "vendor-snapshot@studio.invalid")
        .env("GIT_COMMITTER_NAME", "Vendor snapshot")
        .env("GIT_COMMITTER_EMAIL", "vendor-snapshot@studio.invalid")
        .args(["commit-tree", &tree, "-m", &msg]);
    if let Some(p) = &parent {
        commit.args(["-p", p]);
    }
    let sha = out(commit, "making the snapshot commit", "")?;

    let mut push = git(work, Some(&req.target));
    push.args([
        "push",
        "--quiet",
        req.target.url,
        &format!("{sha}:refs/heads/{branch}"),
    ]);
    out(push, "pushing the snapshot", req.target.token)?;

    Ok(Published {
        branch: branch.to_owned(),
        commit: sha,
        source_commit,
        already: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(name: &str) -> Dir {
        let d =
            std::env::temp_dir().join(format!("vendor-snapshot-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn sh(dir: &Path, args: &[&str]) -> String {
        let mut cmd = git(dir, None);
        cmd.env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .args(args);
        out(cmd, &args.join(" "), "").unwrap()
    }

    /// A vendor repository with two commits on `main` and a tag on the first.
    fn vendor(root: &Path) -> PathBuf {
        let v = root.join("vendor");
        std::fs::create_dir_all(&v).unwrap();
        sh(&v, &["init", "--quiet", "-b", "main"]);
        std::fs::write(v.join("app.txt"), "one\n").unwrap();
        sh(&v, &["add", "."]);
        sh(&v, &["commit", "--quiet", "-m", "first"]);
        sh(&v, &["tag", "v1"]);
        std::fs::write(v.join("app.txt"), "two\n").unwrap();
        std::fs::write(v.join("new.txt"), "new\n").unwrap();
        sh(&v, &["add", "."]);
        sh(&v, &["commit", "--quiet", "-m", "second"]);
        v
    }

    fn bare(root: &Path, name: &str) -> PathBuf {
        let b = root.join(name);
        std::fs::create_dir_all(&b).unwrap();
        sh(&b, &["init", "--quiet", "--bare", "-b", "main"]);
        b
    }

    fn remote(p: &Path) -> String {
        p.to_string_lossy().replace('\\', "/")
    }

    fn request<'a>(src: &'a str, git_ref: &'a str, dst: &'a str, created: bool) -> Request<'a> {
        Request {
            source: Remote {
                url: src,
                username: "",
                token: "",
            },
            source_repository: "frontend/learn",
            git_ref,
            target: Remote {
                url: dst,
                username: "",
                token: "",
            },
            label: "Learn",
            created,
            strict: false,
        }
    }

    #[test]
    fn a_first_snapshot_is_main_s_only_commit_with_the_record_in_its_trailers() {
        let root = dir("first");
        let v = remote(&vendor(&root.0));
        let t = remote(&bare(&root.0, "company.git"));
        let p = publish(&root.0.join("w1"), &request(&v, "v1", &t, true)).unwrap();
        assert_eq!(p.branch, MAIN);
        assert!(!p.already);
        let target = Path::new(&t);
        assert_eq!(sh(target, &["rev-list", "--count", "main"]), "1");
        let body = sh(target, &["log", "-1", "--format=%B", "main"]);
        assert!(body.starts_with("Learn v1 snapshot"), "{body}");
        assert_eq!(trailer(&body, TRAILER_REF), Some("v1"));
        assert_eq!(trailer(&body, TRAILER_REPOSITORY), Some("frontend/learn"));
        assert_eq!(
            trailer(&body, TRAILER_COMMIT),
            Some(p.source_commit.as_str())
        );
        assert_eq!(sh(target, &["show", "main:app.txt"]), "one");
    }

    #[test]
    fn a_later_snapshot_lands_on_vendor_over_the_last_one_and_is_not_made_twice() {
        let root = dir("later");
        let v = remote(&vendor(&root.0));
        let t = remote(&bare(&root.0, "company.git"));
        let first = publish(&root.0.join("w1"), &request(&v, "v1", &t, true)).unwrap();

        // The company works on main meanwhile.
        let c = root.0.join("company");
        sh(&root.0, &["clone", "--quiet", t.as_str(), "company"]);
        std::fs::write(c.join("ours.txt"), "ours\n").unwrap();
        sh(&c, &["add", "."]);
        sh(&c, &["commit", "--quiet", "-m", "company change"]);
        sh(&c, &["push", "--quiet", "origin", "main"]);

        let second = publish(&root.0.join("w2"), &request(&v, "main", &t, false)).unwrap();
        assert_eq!(second.branch, VENDOR);
        assert!(!second.already);
        let target = Path::new(&t);
        // Over the first snapshot, not over the company's work.
        assert_eq!(sh(target, &["rev-parse", "vendor^"]), first.commit);
        assert_eq!(sh(target, &["show", "vendor:new.txt"]), "new");

        let again = publish(&root.0.join("w3"), &request(&v, "main", &t, false)).unwrap();
        assert!(again.already);
        assert_eq!(again.commit, second.commit);
        assert_eq!(sh(target, &["rev-list", "--count", "vendor"]), "2");
    }

    #[test]
    fn a_repository_made_with_a_first_commit_takes_the_snapshot_on_main() {
        let root = dir("init");
        let v = remote(&vendor(&root.0));
        let t = remote(&bare(&root.0, "company.git"));
        let c = root.0.join("seed");
        sh(&root.0, &["clone", "--quiet", t.as_str(), "seed"]);
        std::fs::write(c.join("README.md"), "x\n").unwrap();
        sh(&c, &["add", "."]);
        sh(&c, &["commit", "--quiet", "-m", "Initial commit"]);
        sh(&c, &["push", "--quiet", "origin", "HEAD:main"]);
        let p = publish(&root.0.join("w"), &request(&v, "v1", &t, true)).unwrap();
        assert_eq!(p.branch, MAIN);
        let target = Path::new(&t);
        assert_eq!(sh(target, &["rev-list", "--count", "main"]), "2");
        // The tree is the vendor's alone: the README is gone.
        assert_eq!(sh(target, &["ls-tree", "--name-only", "main"]), "app.txt");
    }

    #[test]
    fn a_strict_snapshot_never_takes_over_a_repository_that_holds_something_else() {
        let root = dir("strict");
        let v = remote(&vendor(&root.0));
        let t = remote(&bare(&root.0, "company.git"));
        // The company's own repository, no snapshot in it.
        let c = root.0.join("own");
        sh(&root.0, &["clone", "--quiet", t.as_str(), "own"]);
        std::fs::write(c.join("ours.txt"), "ours\n").unwrap();
        sh(&c, &["add", "."]);
        sh(&c, &["commit", "--quiet", "-m", "ours"]);
        sh(&c, &["push", "--quiet", "origin", "HEAD:main"]);
        let mut strict = request(&v, "v1", &t, false);
        strict.strict = true;
        let err = publish(&root.0.join("w1"), &strict).unwrap_err();
        assert!(format!("{err:#}").contains(TARGET_TAKEN), "{err:#}");
        let target = Path::new(&t);
        assert!(sh(target, &["branch", "--list", "vendor"]).is_empty());

        // A repository whose snapshot is of the same vendor repository takes the next one.
        let t2 = remote(&bare(&root.0, "ours.git"));
        publish(&root.0.join("w2"), &request(&v, "v1", &t2, true)).unwrap();
        let mut again = request(&v, "main", &t2, false);
        again.strict = true;
        assert_eq!(publish(&root.0.join("w3"), &again).unwrap().branch, VENDOR);
        // ... and one of another vendor repository does not.
        let mut other = request(&v, "main", &t2, false);
        other.strict = true;
        other.source_repository = "backend/learn";
        let err = publish(&root.0.join("w4"), &other).unwrap_err();
        assert!(format!("{err:#}").contains(TARGET_TAKEN), "{err:#}");
    }

    #[test]
    fn refs_that_could_be_options_or_paths_are_refused() {
        for good in ["main", "v1.2.3", "release/2026-12", "a1b2c3d4"] {
            assert!(ref_ok(good), "{good}");
        }
        for bad in ["", "-u", "--upload-pack=x", "a b", "../x", "x;y", "$(id)"] {
            assert!(!ref_ok(bad), "{bad}");
        }
    }

    #[test]
    fn a_token_never_reaches_an_error() {
        assert_eq!(
            masked(
                "fatal: https://oauth2:glpat-s3cret@host denied",
                "glpat-s3cret"
            ),
            "fatal: https://oauth2:***@host denied"
        );
    }
}
