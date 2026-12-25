//! The build Job's side of build protection (#1306).
//!
//! Where the edition guarantees it, the server hands the Job a protected
//! manifest ([`job_protected`]):
//!
//! - every step is told so ([`protection::ENV`], whose value is the work
//!   folder), and `prepare` and `publish` mask their own failure against the
//!   sources they cloned before it becomes the build's recorded reason
//!   ([`masked_failure`]);
//! - the `build` step (BuildKit) keeps no log text as its termination
//!   message: it writes a fixed sentence of its own, so the build's record
//!   never quotes what a compiler or a `RUN cat` printed. Its log is read
//!   live, and masked, by the server;
//! - BuildKit exports each image's final filesystem beside pushing it, and
//!   asks the Dockerfile for no source maps (`GENERATE_SOURCEMAP=false`, a
//!   build argument only a Dockerfile that declares it reads);
//! - `publish` checks each exported filesystem before it publishes anything
//!   ([`check_built_images`]): a file that is byte for byte one of the
//!   project's tracked code files, a copy of its source tree, a source map, or
//!   a script or style sheet with an inline source map refuses the build with
//!   [`IMAGE_CARRIES_SOURCE`]. The image was pushed by then, under its `sha-`
//!   tag in the organization's own registry; the build publishes no chart and
//!   no manifest, so Studio never deploys it.

use std::collections::{BTreeSet, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::protection::{self, ENV, MAX_FILE, MAX_FILES, ProtectedLines};

/// The code a build refused for what its image carries starts its reason
/// with.
pub const IMAGE_CARRIES_SOURCE: &str = "BUILD_IMAGE_CARRIES_SOURCE";
/// The code of a protected build whose images could not be checked.
pub const IMAGE_UNCHECKED: &str = "BUILD_IMAGE_UNCHECKED";

/// The work folder the Job mounts.
const WORK: &str = "/work";

/// A file smaller than this matches too much by its bytes alone (an empty
/// `index.ts`, a one-line re-export).
const MIN_BLOB: u64 = 64;

/// How many tracked code files found at their repository path in an image
/// make it a copy of the source tree.
const SOURCE_TREE_MIN: usize = 3;

/// How many paths of each kind a refusal names.
const NAMED: usize = 5;

/// What the `build` step says when it fails under protection: no log text.
const BUILD_FAILED_SAYS: &str =
    "the image build failed; its log is masked: read it in the build log";

/// `manifest` as the edition asks: protected where it guarantees build
/// protection, untouched elsewhere.
pub fn job_protected(manifest: Value) -> Value {
    if protection::guaranteed() {
        protect_job(manifest, WORK)
    } else {
        manifest
    }
}

/// The build Job `job`, protected: each step told so, the `build` step's
/// script exporting each image's filesystem and keeping no log text.
pub fn protect_job(mut job: Value, work: &str) -> Value {
    let Some(spec) = job.pointer_mut("/spec/template/spec") else {
        return job;
    };
    for list in ["initContainers", "containers"] {
        let Some(containers) = spec.get_mut(list).and_then(Value::as_array_mut) else {
            continue;
        };
        for c in containers.iter_mut() {
            let env = c
                .as_object_mut()
                .map(|o| o.entry("env").or_insert_with(|| json!([])));
            if let Some(env) = env.and_then(Value::as_array_mut) {
                env.push(json!({ "name": ENV, "value": work }));
            }
            if c.get("name").and_then(Value::as_str) != Some("build") {
                continue;
            }
            let script = c
                .pointer("/command/2")
                .and_then(Value::as_str)
                .and_then(protected_script);
            c["command"] = match script {
                Some(s) => json!(["sh", "-c", s]),
                // A script this module does not know cannot be protected:
                // the build fails, never runs unprotected.
                None => json!([
                    "sh",
                    "-c",
                    format!(
                        "echo '{IMAGE_UNCHECKED}: the build step is not the one build \
                         protection knows, so it does not run' | tee /dev/termination-log >&2; exit 1"
                    ),
                ]),
            };
            c["terminationMessagePolicy"] = json!("File");
        }
    }
    job
}

/// The build step's script with each image's filesystem exported for the
/// check, no source maps asked for, and a failure that says no log text;
/// `None` when the script is not the one this knows.
pub fn protected_script(script: &str) -> Option<String> {
    const SET: &str = "set -eu\n";
    const META: &str = "mkdir -p /work/meta\n";
    const OUTPUT: &str = "--metadata-file \"/work/meta/$app.json\"";
    if !script.starts_with(SET) || !script.contains(META) || script.matches(OUTPUT).count() != 1 {
        return None;
    }
    let trap = format!(
        "trap 'rc=$?; if [ \"$rc\" -ne 0 ]; then echo \"{BUILD_FAILED_SAYS} (exit $rc)\" > /dev/termination-log; fi' EXIT\n"
    );
    Some(
        script
            .replacen(SET, &format!("{SET}{trap}"), 1)
            .replacen(META, "mkdir -p /work/meta /work/rootfs\n", 1)
            .replacen(
                OUTPUT,
                "--output \"type=tar,dest=/work/rootfs/$app.tar\" \
                 --opt build-arg:GENERATE_SOURCEMAP=false \
                 --metadata-file \"/work/meta/$app.json\"",
                1,
            ),
    )
}

/// The project's sources as the Job cloned them: each tracked code file's
/// bytes (by digest), its repository path, and its lines.
#[derive(Debug, Default)]
pub struct TreeIndex {
    blobs: HashSet<[u8; 32]>,
    paths: HashSet<String>,
    pub lines: ProtectedLines,
}

impl TreeIndex {
    /// The repositories a build cloned under `work`: `repo`, and each of
    /// `sources/*`.
    pub fn of_work(work: &Path) -> anyhow::Result<Self> {
        let mut repos = Vec::new();
        if work.join("repo").join(".git").exists() {
            repos.push(work.join("repo"));
        }
        if let Ok(dir) = std::fs::read_dir(work.join("sources")) {
            for e in dir.flatten() {
                if e.path().join(".git").exists() {
                    repos.push(e.path());
                }
            }
        }
        if repos.is_empty() {
            bail!("no cloned repository under {}", work.display());
        }
        let mut index = Self::default();
        let mut read = 0;
        for repo in repos {
            for name in tracked(&repo)? {
                if read >= MAX_FILES {
                    break;
                }
                if !protection::is_code(&name) {
                    continue;
                }
                let path = repo.join(&name);
                let Ok(meta) = std::fs::metadata(&path) else {
                    continue;
                };
                if !meta.is_file() || meta.len() > MAX_FILE {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                read += 1;
                index.add(&name, &bytes);
            }
        }
        Ok(index)
    }

    /// One tracked file, `name` its repository path.
    pub fn add(&mut self, name: &str, bytes: &[u8]) {
        if bytes.len() as u64 >= MIN_BLOB {
            self.blobs.insert(Sha256::digest(bytes).into());
        }
        if name.contains('/') && !in_modules(name) {
            self.paths.insert(name.to_owned());
        }
        self.lines.add(&String::from_utf8_lossy(bytes));
    }
}

/// The files `git ls-files` says the repository at `dir` tracks.
fn tracked(dir: &Path) -> anyhow::Result<Vec<String>> {
    let out = Command::new("git")
        .args(["-c", "safe.directory=*", "ls-files", "-z"])
        .current_dir(dir)
        .output()
        .with_context(|| format!("git could not list {}", dir.display()))?;
    if !out.status.success() {
        bail!("git could not list {}", dir.display());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect())
}

fn in_modules(path: &str) -> bool {
    path.starts_with("node_modules/") || path.contains("/node_modules/")
}

/// A source map by its name: `app.js.map`, `site.css.map`.
fn is_source_map(path: &str) -> bool {
    path.strip_suffix(".map")
        .and_then(|stem| stem.rsplit_once('.'))
        .is_some_and(|(_, ext)| {
            matches!(
                ext,
                "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "css" | "scss"
            )
        })
}

/// A script or a style sheet, which can carry its source map inline.
fn may_inline_map(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| matches!(ext, "js" | "mjs" | "cjs" | "css"))
}

/// What an image's filesystem was found to carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// A file byte for byte one of the project's tracked code files.
    Source(String),
    /// A source map.
    SourceMap(String),
    /// A script or style sheet with its source map inline.
    InlineSourceMap(String),
    /// The project's code files at their repository paths: the tree copied.
    SourceTree(Vec<String>),
}

/// Check each built application's exported filesystem under `work`, as
/// `publish` does before it publishes: nothing when the build is not
/// protected; an error naming what was found, or why it could not be
/// checked, otherwise. Each filesystem is removed once checked.
pub fn check_built_images(work: &Path, apps: &[(String, String)]) -> anyhow::Result<()> {
    if std::env::var_os(ENV).is_none() {
        return Ok(());
    }
    let index = TreeIndex::of_work(work)
        .map_err(|e| anyhow!("{IMAGE_UNCHECKED}: the build's sources could not be read: {e:#}"))?;
    let mut refused = Vec::new();
    for (app, _) in apps {
        let tar = work.join("rootfs").join(format!("{app}.tar"));
        let file = File::open(&tar).map_err(|e| {
            anyhow!("{IMAGE_UNCHECKED}: {app}'s filesystem was not exported for its check ({e})")
        })?;
        let found = scan_tar(BufReader::with_capacity(1 << 20, file), &index).map_err(|e| {
            anyhow!("{IMAGE_UNCHECKED}: {app}'s filesystem could not be read: {e:#}")
        })?;
        let _ = std::fs::remove_file(&tar);
        if !found.is_empty() {
            refused.push(describe(app, &found));
        }
    }
    if refused.is_empty() {
        println!(
            "build protection: {} checked, no source or source map in any",
            super::plural::plural(apps.len(), "image", "images")
        );
        return Ok(());
    }
    bail!("{IMAGE_CARRIES_SOURCE}: {}", refused.join("; "))
}

/// One application's findings, in words: paths only, never content.
pub fn describe(app: &str, found: &[Finding]) -> String {
    let mut sources = Vec::new();
    let mut maps = Vec::new();
    let mut inline = Vec::new();
    let mut tree = Vec::new();
    for f in found {
        match f {
            Finding::Source(p) => sources.push(p.as_str()),
            Finding::SourceMap(p) => maps.push(p.as_str()),
            Finding::InlineSourceMap(p) => inline.push(p.as_str()),
            Finding::SourceTree(ps) => tree.extend(ps.iter().map(String::as_str)),
        }
    }
    let named = |what: &str, paths: &[&str]| {
        let shown: Vec<&str> = paths.iter().take(NAMED).copied().collect();
        let more = paths.len().saturating_sub(NAMED);
        let mut s = format!("{} {what} ({}", paths.len(), shown.join(", "));
        if more > 0 {
            s.push_str(&format!(", {more} more"));
        }
        s.push(')');
        s
    };
    let mut parts = Vec::new();
    if !sources.is_empty() {
        parts.push(named("of the project's code files", &sources));
    }
    if !tree.is_empty() {
        parts.push(named("files of its source tree", &tree));
    }
    if !maps.is_empty() {
        parts.push(named("source maps", &maps));
    }
    if !inline.is_empty() {
        parts.push(named("files with an inline source map", &inline));
    }
    format!(
        "the image of {app} carries {}: build it in stages and copy only what runs, without \
         source maps",
        parts.join(", ")
    )
}

/* ── the image's filesystem, a tar as BuildKit's `type=tar` exporter writes it ── */

const BLOCK: usize = 512;
const INLINE_MAP: &[u8] = b"sourceMappingURL=data:";

/// What `r`, a tar of an image's whole filesystem, carries of the
/// project's sources and of source maps.
pub fn scan_tar(mut r: impl Read, index: &TreeIndex) -> anyhow::Result<Vec<Finding>> {
    let mut found = Vec::new();
    let mut tree: BTreeSet<String> = BTreeSet::new();
    let mut next_name: Option<String> = None;
    let mut header = [0u8; BLOCK];
    loop {
        if !read_block(&mut r, &mut header)? || header.iter().all(|b| *b == 0) {
            break;
        }
        if !checksum_ok(&header) {
            bail!("a header's checksum does not match: not a tar");
        }
        let size = entry_size(&header)?;
        let kind = header[156];
        let name = next_name.take().unwrap_or_else(|| header_name(&header));
        match kind {
            b'L' => next_name = Some(read_text(&mut r, size)?),
            b'x' => {
                let pax = read_text(&mut r, size)?;
                next_name = pax_path(&pax);
            }
            b'0' | 0 | b'7' => {
                examine(&name, size, &mut r, index, &mut found, &mut tree)?;
                skip(&mut r, padding(size))?;
            }
            _ => skip(&mut r, size + padding(size))?,
        }
    }
    if tree.len() >= SOURCE_TREE_MIN {
        found.push(Finding::SourceTree(tree.into_iter().collect()));
    }
    Ok(found)
}

fn read_block(r: &mut impl Read, buf: &mut [u8; BLOCK]) -> anyhow::Result<bool> {
    let mut at = 0;
    while at < BLOCK {
        let n = r.read(&mut buf[at..])?;
        if n == 0 {
            if at == 0 {
                return Ok(false);
            }
            bail!("the tar ends inside a header");
        }
        at += n;
    }
    Ok(true)
}

fn checksum_ok(h: &[u8; BLOCK]) -> bool {
    let Ok(said) = octal(&h[148..156]) else {
        return false;
    };
    let sum: u64 = h
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if (148..156).contains(&i) {
                32
            } else {
                u64::from(*b)
            }
        })
        .sum();
    sum == said
}

fn octal(field: &[u8]) -> anyhow::Result<u64> {
    let text: String = field
        .iter()
        .take_while(|b| **b != 0)
        .map(|b| *b as char)
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(text, 8).map_err(|_| anyhow!("`{text}` is not an octal number"))
}

fn entry_size(h: &[u8; BLOCK]) -> anyhow::Result<u64> {
    let field = &h[124..136];
    if field[0] & 0x80 != 0 {
        // Base-256, for a file of 8 GiB or more.
        return Ok(field[1..].iter().fold(0u64, |n, b| {
            n.saturating_mul(256).saturating_add(u64::from(*b))
        }));
    }
    octal(field)
}

fn header_name(h: &[u8; BLOCK]) -> String {
    let field = |b: &[u8]| {
        let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).into_owned()
    };
    let name = field(&h[0..100]);
    if &h[257..262] == b"ustar" {
        let prefix = field(&h[345..500]);
        if !prefix.is_empty() {
            return format!("{prefix}/{name}");
        }
    }
    name
}

/// The `path` record of a PAX extended header.
fn pax_path(pax: &str) -> Option<String> {
    pax.lines().find_map(|record| {
        let (_, kv) = record.split_once(' ')?;
        kv.strip_prefix("path=").map(str::to_owned)
    })
}

fn padding(size: u64) -> u64 {
    (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64
}

fn skip(r: &mut impl Read, n: u64) -> anyhow::Result<()> {
    let copied = std::io::copy(&mut r.by_ref().take(n), &mut std::io::sink())?;
    if copied != n {
        bail!("the tar ends inside an entry");
    }
    Ok(())
}

fn read_text(r: &mut impl Read, size: u64) -> anyhow::Result<String> {
    if size > 1024 * 1024 {
        bail!("an extended header of {size} bytes");
    }
    let mut buf = Vec::with_capacity(size as usize);
    r.by_ref().take(size).read_to_end(&mut buf)?;
    if buf.len() as u64 != size {
        bail!("the tar ends inside an extended header");
    }
    skip(r, padding(size))?;
    Ok(String::from_utf8_lossy(&buf)
        .trim_end_matches('\0')
        .to_owned())
}

/// One regular file of the image, `size` bytes read from `r`.
fn examine(
    name: &str,
    size: u64,
    r: &mut impl Read,
    index: &TreeIndex,
    found: &mut Vec<Finding>,
    tree: &mut BTreeSet<String>,
) -> anyhow::Result<()> {
    let path = name.trim_start_matches("./").trim_start_matches('/');
    let modules = in_modules(path);
    if is_source_map(path) && !modules {
        found.push(Finding::SourceMap(path.to_owned()));
        return skip(r, size);
    }
    if !protection::is_code(path) {
        return skip(r, size);
    }
    if !modules {
        // Each tail of the path, from a folder down, that is a tracked
        // file's repository path.
        for (i, _) in path.match_indices('/') {
            let tail = &path[i + 1..];
            if index.paths.contains(tail) {
                tree.insert(tail.to_owned());
                break;
            }
        }
        if index.paths.contains(path) {
            tree.insert(path.to_owned());
        }
    }
    let look_inline = !modules && may_inline_map(path);
    let mut hasher = Sha256::new();
    let mut inline = false;
    let mut carry: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut left = size;
    let mut limited = r.by_ref().take(size);
    while left > 0 {
        let n = limited.read(&mut buf)?;
        if n == 0 {
            bail!("the tar ends inside {path}");
        }
        left -= n as u64;
        hasher.update(&buf[..n]);
        if look_inline && !inline {
            carry.extend_from_slice(&buf[..n]);
            inline = carry.windows(INLINE_MAP.len()).any(|w| w == INLINE_MAP);
            let keep = INLINE_MAP.len().min(carry.len());
            carry.drain(..carry.len() - keep);
        }
    }
    let digest: [u8; 32] = hasher.finalize().into();
    if (MIN_BLOB..=MAX_FILE).contains(&size) && index.blobs.contains(&digest) {
        found.push(Finding::Source(path.to_owned()));
    }
    if inline {
        found.push(Finding::InlineSourceMap(path.to_owned()));
    }
    Ok(())
}

/// A failure of a protected build's own step, as the build records it: its
/// secrets removed and every line of the build's sources withheld. Untouched
/// where the build is not protected; withheld whole where the sources exist
/// but cannot be read.
pub fn masked_failure(text: &str) -> String {
    let Some(work) = std::env::var_os(ENV).map(PathBuf::from) else {
        return text.to_owned();
    };
    if !work.join("repo").exists() && !work.join("sources").exists() {
        // Nothing was cloned yet: there is no source the text could quote.
        return protection::without_secrets(text).0;
    }
    match TreeIndex::of_work(&work) {
        Ok(index) => index.lines.mask(text).text,
        Err(_) => protection::withheld_whole(text).text,
    }
}
