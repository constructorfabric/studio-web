//! The build Job's side of build protection (#1306).
//!
//! Where the edition guarantees it, the server hands the Job a protected
//! manifest ([`job_protected`]):
//!
//! - every step is told so ([`protection::ENV`], whose value is the work
//!   folder), and `prepare` and `publish` mask their own failure against the
//!   sources they cloned before it becomes the build's recorded reason
//!   ([`masked_failure`]);
//! - `prepare` is told the vendor's code imported into the project's
//!   repositories ([`IMPORTS_ENV`]: each import's revisions and the vendor's
//!   runtime paths, from the vendor-code kit). It fetches each revision and
//!   indexes the vendor's code files there, leaving out the ones the vendor
//!   lets ship ([`index_vendor`]). Without an import the index is empty;
//! - the `build` step (BuildKit) keeps no log text as its termination
//!   message: it writes a fixed sentence of its own, so the build's record
//!   never quotes what a compiler or a `RUN cat` printed. Its log is read
//!   live, and masked, by the server;
//! - BuildKit pushes nothing: it exports each image as an OCI layout in the
//!   work folder, and asks the Dockerfile for no source maps
//!   (`GENERATE_SOURCEMAP=false`, a build argument only a Dockerfile that
//!   declares it reads);
//! - `publish` reads every layer of every image ([`check_and_push`]): a copy
//!   of one of the vendor's files, a copy of the vendor's tree, a source map
//!   or a script or style sheet with an inline source map refuses the build
//!   with [`IMAGE_CARRIES_SOURCE`], and nothing is pushed. Only when every
//!   image passes are they pushed (`protection_push`), exactly as checked.

use std::collections::{BTreeSet, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::protection::{self, ENV, MAX_FILE, MAX_FILES, ProtectedLines};

/// The code a build refused for what its image carries starts its reason
/// with.
pub const IMAGE_CARRIES_SOURCE: &str = "BUILD_IMAGE_CARRIES_SOURCE";
/// The code of a protected build whose images could not be checked.
pub const IMAGE_UNCHECKED: &str = "BUILD_IMAGE_UNCHECKED";

/// The `prepare` step's variable naming the vendor's imports, as JSON.
pub const IMPORTS_ENV: &str = "STUDIO_VENDOR_IMPORTS";

/// The work folder the Job mounts.
const WORK: &str = "/work";

/// Where `prepare` leaves the vendor's index, under the work folder.
const VENDOR_INDEX: &str = "protection/vendor.json";

/// A file smaller than this matches too much by its bytes alone (an empty
/// `index.ts`, a one-line re-export).
const MIN_BLOB: u64 = 64;

/// How many of the vendor's code files found at their repository path in an
/// image make it a copy of the vendor's tree.
const SOURCE_TREE_MIN: usize = 3;

/// How many paths of each kind a refusal names.
const NAMED: usize = 5;

/// What the `build` step says when it fails under protection: no log text.
const BUILD_FAILED_SAYS: &str =
    "the image build failed; its log is masked: read it in the build log";

/// The vendor's code imported into one of the build's repositories, as the
/// server read it from the vendor-code kit when it queued the build.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VendorImportRef {
    /// The build's own repository (`/work/repo`); otherwise one of an own
    /// build's other repositories, by [`Self::repository`].
    #[serde(default)]
    pub home: bool,
    /// `full_path` of the repository.
    pub repository: String,
    /// The commits of the vendor's imports.
    pub revisions: Vec<String>,
    /// `*` globs on repository paths of the vendor's files that may ship.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_paths: Vec<String>,
}

/// `manifest` as the edition asks: protected where it guarantees build
/// protection, untouched elsewhere.
pub fn job_protected(manifest: Value, imports: &[VendorImportRef]) -> Value {
    if protection::guaranteed() {
        protect_job(manifest, WORK, imports)
    } else {
        manifest
    }
}

/// The build Job `job`, protected: each step told so, `prepare` told the
/// vendor's imports, the `build` step's script exporting each image instead
/// of pushing it and keeping no log text.
pub fn protect_job(mut job: Value, work: &str, imports: &[VendorImportRef]) -> Value {
    let imports = serde_json::to_string(imports).unwrap_or_else(|_| "[]".into());
    let Some(spec) = job.pointer_mut("/spec/template/spec") else {
        return job;
    };
    for list in ["initContainers", "containers"] {
        let Some(containers) = spec.get_mut(list).and_then(Value::as_array_mut) else {
            continue;
        };
        for c in containers.iter_mut() {
            let name = c
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let env = c
                .as_object_mut()
                .map(|o| o.entry("env").or_insert_with(|| json!([])));
            if let Some(env) = env.and_then(Value::as_array_mut) {
                env.push(json!({ "name": ENV, "value": work }));
                if name == "prepare" {
                    env.push(json!({ "name": IMPORTS_ENV, "value": imports }));
                }
            }
            if name != "build" {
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

/// The build step's script with each image exported as an OCI layout
/// instead of pushed, no source maps asked for, and a failure that says no
/// log text; `None` when the script is not the one this knows.
pub fn protected_script(script: &str) -> Option<String> {
    const SET: &str = "set -eu\n";
    const META: &str = "mkdir -p /work/meta\n";
    const PUSHED: &str = "--output \"type=image,name=$PREFIX/$name:$TAG,push=true$ANN\"";
    if !script.starts_with(SET) || !script.contains(META) || script.matches(PUSHED).count() != 1 {
        return None;
    }
    let trap = format!(
        "trap 'rc=$?; if [ \"$rc\" -ne 0 ]; then echo \"{BUILD_FAILED_SAYS} (exit $rc)\" > /dev/termination-log; fi' EXIT\n"
    );
    Some(
        script
            .replacen(SET, &format!("{SET}{trap}"), 1)
            .replacen(META, "mkdir -p /work/meta /work/images\n", 1)
            .replacen(
                PUSHED,
                "--output \"type=oci,name=$PREFIX/$name:$TAG,tar=false,dest=/work/images/$app$ANN\" \
                 --opt build-arg:GENERATE_SOURCEMAP=false",
                1,
            ),
    )
}

/// The vendor's code files, by their bytes (digest) and repository paths,
/// without the ones the vendor lets ship.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct TreeIndex {
    #[serde(with = "hex_set")]
    blobs: HashSet<[u8; 32]>,
    paths: HashSet<String>,
}

mod hex_set {
    use std::collections::HashSet;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(set: &HashSet<[u8; 32]>, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(set.iter().map(hex::encode))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<HashSet<[u8; 32]>, D::Error> {
        let items: Vec<String> = Vec::deserialize(d)?;
        items
            .iter()
            .map(|h| {
                let mut out = [0u8; 32];
                hex::decode_to_slice(h, &mut out).map_err(serde::de::Error::custom)?;
                Ok(out)
            })
            .collect()
    }
}

impl TreeIndex {
    /// Whether no vendor's code is known: the project has no vendor import,
    /// and only source maps are looked for.
    pub fn is_empty(&self) -> bool {
        self.blobs.is_empty() && self.paths.is_empty()
    }

    /// One of the vendor's files, `name` its repository path.
    pub fn add(&mut self, name: &str, bytes: &[u8]) {
        if bytes.len() as u64 >= MIN_BLOB {
            self.blobs.insert(Sha256::digest(bytes).into());
        }
        if name.contains('/') && !in_modules(name) {
            self.paths.insert(name.to_owned());
        }
    }
}

/// `prepare`'s last act under protection: index the vendor's code imported
/// into the build's repositories ([`IMPORTS_ENV`]) and leave the index for
/// `publish`. Each revision is fetched with the repository's own
/// credentials (the variables the Job set). Nothing when the build is not
/// protected; an error, which fails the build, when an import cannot be
/// read.
pub fn index_vendor(work: &Path, own_sources: Option<&str>) -> anyhow::Result<()> {
    if std::env::var_os(ENV).is_none() {
        return Ok(());
    }
    let imports: Vec<VendorImportRef> = match std::env::var(IMPORTS_ENV) {
        Ok(text) if !text.trim().is_empty() => serde_json::from_str(&text)
            .map_err(|e| anyhow!("{IMAGE_UNCHECKED}: the vendor's imports are unreadable: {e}"))?,
        _ => Vec::new(),
    };
    let others: Vec<super::build::OwnClone> = match own_sources {
        Some(text) => serde_json::from_str(text).unwrap_or_default(),
        None => Vec::new(),
    };
    let mut index = TreeIndex::default();
    for import in imports.iter().filter(|i| !i.revisions.is_empty()) {
        let (dir, user, pass) = if import.home {
            (
                work.join("repo"),
                std::env::var("GIT_USERNAME").unwrap_or_default(),
                std::env::var("GIT_PASSWORD").unwrap_or_default(),
            )
        } else {
            let Some((n, clone)) = others
                .iter()
                .enumerate()
                .find(|(_, c)| c.full_path.eq_ignore_ascii_case(&import.repository))
            else {
                // A repository of the project this build does not clone
                // cannot be in its images.
                continue;
            };
            let creds = |k: &str| {
                clone
                    .credentials
                    .and_then(|c| std::env::var(format!("{k}_{c}")).ok())
                    .unwrap_or_default()
            };
            (
                work.join("sources").join(format!(
                    "{}-{}",
                    n + 1,
                    crate::checkout::checkout_dir(&clone.full_path)
                )),
                creds("GIT_USERNAME"),
                creds("GIT_PASSWORD"),
            )
        };
        for rev in &import.revisions {
            add_vendor_files(&mut index, &dir, (&user, &pass), rev, &import.runtime_paths)
                .map_err(|e| {
                    anyhow!(
                        "{IMAGE_UNCHECKED}: the vendor's code in {} at {rev} could not be read: \
                         {e:#}",
                        import.repository
                    )
                })?;
        }
    }
    let path = work.join(VENDOR_INDEX);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, serde_json::to_vec(&index)?)?;
    println!(
        "build protection: {} of the vendor's code indexed",
        super::plural::plural(index.blobs.len(), "file", "files")
    );
    Ok(())
}

/// The vendor's code files at `rev` in the clone at `dir` into `index`,
/// fetched first when the clone lacks it; those `runtime` globs name are
/// left out.
fn add_vendor_files(
    index: &mut TreeIndex,
    dir: &Path,
    creds: (&str, &str),
    rev: &str,
    runtime: &[String],
) -> anyhow::Result<()> {
    if rev.len() < 7 || !rev.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("`{rev}` is not a commit");
    }
    crate::git::fetch_commit(dir, creds.0, creds.1, rev)?;
    let listing = git_out(dir, &["ls-tree", "-r", "-z", "-l", rev])?;
    let mut read = 0;
    for entry in String::from_utf8_lossy(&listing).split('\0') {
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let mut f = meta.split_whitespace();
        let (_, kind, sha, size) = (f.next(), f.next(), f.next(), f.next());
        let size: u64 = size.and_then(|s| s.parse().ok()).unwrap_or(u64::MAX);
        if kind != Some("blob") || size > MAX_FILE || !protection::is_code(path) {
            continue;
        }
        if runtime
            .iter()
            .any(|g| studio_kit_ports::ide_boundary::glob_matches(g, path))
        {
            continue;
        }
        if read >= MAX_FILES {
            break;
        }
        let Some(sha) = sha.filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit())) else {
            continue;
        };
        let bytes = git_out(dir, &["cat-file", "blob", sha])?;
        read += 1;
        index.add(path, &bytes);
    }
    Ok(())
}

fn git_out(dir: &Path, args: &[&str]) -> anyhow::Result<Vec<u8>> {
    let out = Command::new("git")
        .args(["-c", "safe.directory=*"])
        .args(args)
        .current_dir(dir)
        .output()
        .with_context(|| format!("git could not run in {}", dir.display()))?;
    if !out.status.success() {
        bail!(
            "git {} failed in {}",
            args.first().copied().unwrap_or_default(),
            dir.display()
        );
    }
    Ok(out.stdout)
}

/// Every tracked code file's lines in the repositories a build cloned under
/// `work`: what the Job masks its own failures against.
fn tracked_lines(work: &Path) -> anyhow::Result<ProtectedLines> {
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
    let mut lines = ProtectedLines::default();
    let mut read = 0;
    for repo in repos {
        let listing = git_out(&repo, &["ls-files", "-z"])?;
        for name in String::from_utf8_lossy(&listing).split('\0') {
            if read >= MAX_FILES {
                break;
            }
            if name.is_empty() || !protection::is_code(name) {
                continue;
            }
            let path = repo.join(name);
            if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE)
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                read += 1;
                lines.add(&text);
            }
        }
    }
    Ok(lines)
}

fn in_modules(path: &str) -> bool {
    path.starts_with("node_modules/") || path.contains("/node_modules/")
}

/// The repository folder (`.git`, as a path in the image) a file of the
/// image is in, if it is in one.
fn git_folder(path: &str) -> Option<&str> {
    if path.starts_with(".git/") {
        return Some(".git");
    }
    path.find("/.git/").map(|at| &path[..at + 5])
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
    /// A file byte for byte one of the vendor's code files.
    Source(String),
    /// A source map.
    SourceMap(String),
    /// A script or style sheet with its source map inline.
    InlineSourceMap(String),
    /// The vendor's code files at their repository paths: the tree copied.
    SourceTree(Vec<String>),
    /// A repository's own folder (`.git`): its objects carry every file of
    /// its history, compressed, where no byte comparison sees them.
    GitMetadata(String),
}

/// Check each built application's image under `work` and push it only
/// when every one passes, as `publish` does under protection: nothing when
/// the build is not protected (BuildKit pushed already); an error naming
/// what was found, or why it could not be checked or pushed, otherwise.
/// Each application's digest, as pushed, is left in its metadata file for
/// `publish` to read as before.
pub fn check_and_push(
    work: &Path,
    prefix: &str,
    registry_config: &Path,
    apps: &[(String, String)],
) -> anyhow::Result<()> {
    if std::env::var_os(ENV).is_none() {
        return Ok(());
    }
    let index: TreeIndex = std::fs::read(work.join(VENDOR_INDEX))
        .map_err(anyhow::Error::from)
        .and_then(|b| serde_json::from_slice(&b).map_err(anyhow::Error::from))
        .map_err(|e| anyhow!("{IMAGE_UNCHECKED}: the vendor's index was not left: {e:#}"))?;
    let mut refused = Vec::new();
    for (app, _) in apps {
        let layout = work.join("images").join(app);
        let found = scan_layout(&layout, &index).map_err(|e| {
            anyhow!("{IMAGE_UNCHECKED}: the image of {app} could not be read: {e:#}")
        })?;
        if !found.is_empty() {
            refused.push(describe(app, &found));
        }
    }
    if !refused.is_empty() {
        bail!("{IMAGE_CARRIES_SOURCE}: {}", refused.join("; "));
    }
    println!(
        "build protection: {} checked, no vendor's code or source map in any; pushing",
        super::plural::plural(apps.len(), "image", "images")
    );
    let tag = std::fs::read_to_string(work.join("tag"))?.trim().to_owned();
    for (app, name) in apps {
        let layout = work.join("images").join(app);
        let digest =
            super::protection_push::push_layout(&layout, prefix, name, &tag, registry_config)
                .map_err(|e| anyhow!("the checked image of {app} could not be pushed: {e:#}"))?;
        std::fs::write(
            work.join("meta").join(format!("{app}.json")),
            json!({ "containerimage.digest": digest }).to_string(),
        )?;
        let _ = std::fs::remove_dir_all(&layout);
    }
    Ok(())
}

/// What an image in an OCI layout carries, read layer by layer: every
/// manifest the layout's index names, an index's manifests too.
pub fn scan_layout(layout: &Path, index: &TreeIndex) -> anyhow::Result<Vec<Finding>> {
    let top: Value = serde_json::from_slice(&std::fs::read(layout.join("index.json"))?)?;
    let mut manifests: Vec<String> = descriptors(&top, "manifests");
    let mut found = Vec::new();
    let mut tree = BTreeSet::new();
    let mut seen = 0;
    while let Some(digest) = manifests.pop() {
        seen += 1;
        if seen > 64 {
            bail!("the image names too many manifests");
        }
        let doc: Value = serde_json::from_slice(&std::fs::read(blob_path(layout, &digest)?)?)?;
        if doc.get("manifests").is_some() {
            manifests.extend(descriptors(&doc, "manifests"));
            continue;
        }
        for layer in doc
            .get("layers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let media = layer
                .get("mediaType")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let digest = layer
                .get("digest")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if media.contains("in-toto") {
                // An attestation, not a filesystem.
                continue;
            }
            let file = BufReader::with_capacity(1 << 20, File::open(blob_path(layout, digest)?)?);
            if media.ends_with("+gzip") || media.ends_with(".gzip") {
                scan_into(
                    flate2::read::GzDecoder::new(file),
                    index,
                    &mut found,
                    &mut tree,
                )?;
            } else if media.ends_with("tar") {
                scan_into(file, index, &mut found, &mut tree)?;
            } else {
                bail!("a layer of type `{media}` cannot be read");
            }
        }
    }
    if tree.len() >= SOURCE_TREE_MIN {
        found.push(Finding::SourceTree(tree.into_iter().collect()));
    }
    Ok(found)
}

fn descriptors(doc: &Value, key: &str) -> Vec<String> {
    doc.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|d| d.get("digest").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

/// A blob's file in the layout, its digest checked for shape.
fn blob_path(layout: &Path, digest: &str) -> anyhow::Result<PathBuf> {
    let (alg, hex) = digest
        .split_once(':')
        .ok_or_else(|| anyhow!("`{digest}` is not a digest"))?;
    if !matches!(alg, "sha256" | "sha512") || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("`{digest}` is not a digest");
    }
    Ok(layout.join("blobs").join(alg).join(hex))
}

/// One application's findings, in words: paths only, never content.
pub fn describe(app: &str, found: &[Finding]) -> String {
    let mut sources = Vec::new();
    let mut maps = Vec::new();
    let mut inline = Vec::new();
    let mut tree = Vec::new();
    let mut git = Vec::new();
    for f in found {
        match f {
            Finding::Source(p) => sources.push(p.as_str()),
            Finding::SourceMap(p) => maps.push(p.as_str()),
            Finding::InlineSourceMap(p) => inline.push(p.as_str()),
            Finding::SourceTree(ps) => tree.extend(ps.iter().map(String::as_str)),
            Finding::GitMetadata(p) => git.push(p.as_str()),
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
        parts.push(named("copies of the vendor's code files", &sources));
    }
    if !tree.is_empty() {
        parts.push(named("files of the vendor's tree", &tree));
    }
    if !git.is_empty() {
        parts.push(named("repository folders (.git)", &git));
    }
    if !maps.is_empty() {
        parts.push(named("source maps", &maps));
    }
    if !inline.is_empty() {
        parts.push(named("files with an inline source map", &inline));
    }
    format!(
        "the image of {app} carries {}: build it in stages and copy only what runs, without \
         source maps; a vendor's file that has to ship as it is goes on the vendor's runtime \
         paths of the share",
        parts.join(", ")
    )
}

/* ── an image's filesystem, a tar: one layer of it ── */

const BLOCK: usize = 512;
const INLINE_MAP: &[u8] = b"sourceMappingURL=data:";

/// What `r`, a tar of an image's filesystem (or one layer of it), carries
/// of the vendor's code and of source maps.
#[cfg(test)]
pub fn scan_tar(r: impl Read, index: &TreeIndex) -> anyhow::Result<Vec<Finding>> {
    let mut found = Vec::new();
    let mut tree: BTreeSet<String> = BTreeSet::new();
    scan_into(r, index, &mut found, &mut tree)?;
    if tree.len() >= SOURCE_TREE_MIN {
        found.push(Finding::SourceTree(tree.into_iter().collect()));
    }
    Ok(found)
}

/// [`scan_tar`]'s reading of one tar into `found`, the vendor's paths met
/// into `tree`.
fn scan_into(
    mut r: impl Read,
    index: &TreeIndex,
    found: &mut Vec<Finding>,
    tree: &mut BTreeSet<String>,
) -> anyhow::Result<()> {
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
                examine(&name, size, &mut r, index, found, tree)?;
                skip(&mut r, padding(size))?;
            }
            _ => skip(&mut r, size + padding(size))?,
        }
    }
    Ok(())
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
    if !modules
        && !index.is_empty()
        && let Some(dir) = git_folder(path)
    {
        if !found
            .iter()
            .any(|f| matches!(f, Finding::GitMetadata(d) if d == dir))
        {
            found.push(Finding::GitMetadata(dir.to_owned()));
        }
        return skip(r, size);
    }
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
    match tracked_lines(&work) {
        Ok(lines) => lines.mask(text).text,
        Err(_) => protection::withheld_whole(text).text,
    }
}
