//! What the documents gear and the gears around it say to each other: the
//! documents port (ADR-0079 §4). The sync of a project's repositories (the
//! Project Git kit's studio-artifact-ingest) hands each file it walked to the
//! documents gear ([`DocumentClassifier`]) and asks what each one is called
//! ([`BindingNames`]); both filter by the one rule of what path could hold a
//! document at all ([`is_prose_path`]). Moved from the core's
//! `documents::port`, which re-exports each item, when the sync moved into
//! its kit's crate (#1201).

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// One file offered for classification, as the gear that walked it has it.
#[derive(Debug, Clone)]
pub struct IngestedDocument {
    /// Instance id of the `gts.cf.studio.artifact.file` node holding the bytes.
    pub node_id: String,
    /// Repo-relative path, e.g. `docs/adr/0007-shell-tokens.md`.
    pub path: String,
    /// The file's text. Read to classify and validate; never stored here.
    ///
    /// Empty for a file whose path is not prose. The verdict for one is the
    /// path alone, so the walker does not copy a repository's source bytes to
    /// be told what its own extensions already say.
    pub content: String,
}

/// What a classification pass did.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClassifiedCounts {
    /// Files given a type, or left undetermined for a person to settle.
    pub classified: usize,
    /// Files recorded as not documents, by their path.
    pub not_documents: usize,
    /// Files left exactly as they were, because a person had already ruled on
    /// them or Spec Quality had paid for the answer.
    pub kept: usize,
    /// Typed documents whose text is new or different since the last sync.
    pub changed_documents: usize,
    /// Spec Quality runs queued for them, which record their own results.
    pub analyses_queued: usize,
}

/// What the documents gear decides about each file a sync walked, published
/// on the ClientHub by the documents gear.
#[async_trait]
pub trait DocumentClassifier: Send + Sync + 'static {
    /// Decide what each file is and record it, against the workspace's
    /// effective type catalogue.
    ///
    /// Idempotent by `(tenant, project, node)`: running it again after a
    /// re-sync updates the same rows, and never overturns a verdict a person
    /// settled or a detector paid for.
    async fn classify_ingested(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        files: Vec<IngestedDocument>,
    ) -> anyhow::Result<ClassifiedCounts>;

    /// Forget files the repository no longer has: delete this scope's
    /// bindings for `node_ids` and return how many rows went.
    ///
    /// On this trait rather than a sibling because it is the other half of the
    /// same job. The walker is the only gear that can tell a file is gone, and
    /// `classify_ingested` only ever hears about the files that are there, so
    /// without this a binding outlives its file for good.
    ///
    /// Scoped exactly as `classify_ingested` writes: `(tenant, project, node)`
    /// with the same `project_id`, so a project's sync never deletes a binding
    /// the workspace itself recorded. A node with no binding is not an error.
    async fn forget_ingested(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        node_ids: Vec<String>,
    ) -> anyhow::Result<usize>;

    /// Move the bindings of files whose node is gone onto the node that now
    /// has their path, and return how many moved.
    ///
    /// A file node's id is derived from the attachment (project, connection,
    /// repository, path), so the same repository attached again through
    /// another connection writes every file under a new id. Bindings are keyed
    /// on the node, so without this every decision a person made about those
    /// files (a confirmed type, "not a document") stayed on a node nothing
    /// lists any more: the Specs list read "No longer connected" on every row
    /// and the Sources tab counted 0 specs for the repository.
    ///
    /// `alive` is every file node the scope still has, across all its
    /// repositories, and `by_path` the files of the repository just walked
    /// whose path no other live repository of the scope also has. A binding
    /// moves only when its node is not alive and its path is in `by_path`,
    /// and never onto a node that already has a binding of its own. Scoped
    /// like [`Self::classify_ingested`]: `(tenant, project, node)`.
    async fn adopt_ingested(
        &self,
        _ctx: &SecurityContext,
        _workspace_id: Uuid,
        _project_id: Option<Uuid>,
        _alive: std::collections::HashSet<String>,
        _by_path: std::collections::HashMap<String, String>,
    ) -> anyhow::Result<usize> {
        Ok(0)
    }

    /// Of `ids`, the documents written in Studio that still exist in
    /// `workspace_id` — the tenant they are stored against, the parent
    /// workspace for a project's document.
    ///
    /// For the walker sweeping verdicts whose document is gone: a verdict on
    /// `studio-doc:<id>` is only removed when this says `id` is not here, so
    /// an `Err` must leave every such verdict alone.
    async fn existing_documents(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        ids: Vec<Uuid>,
    ) -> anyhow::Result<std::collections::HashSet<Uuid>>;
}

/// What each ingested file was decided to BE CALLED, for whoever lists what
/// happened to it.
///
/// The Activity feed names a check by the document it is about. A
/// `spec_finding` node carries its subject's node id and, usually, its path —
/// but the binding is the record that says which file this project decided
/// that node is, and it is the better name when both exist. The browser used
/// to read all the bindings itself to build this map, beside the two graph
/// walks it was already doing.
///
/// Absent is a normal state: losing the names leaves rows reading by path,
/// which is worse than a name and very much better than no feed.
#[async_trait]
pub trait BindingNames: Send + Sync + 'static {
    /// `node id -> display name` for every binding in this project.
    ///
    /// The name is the path's last segment, which is what a reader recognises
    /// — the same rule the Specs list uses, so one file does not read as two
    /// different things on two screens.
    ///
    /// The PROJECT alone: bindings are stored against its parent workspace and
    /// scoped to it, and a caller asking what a file is called should not have
    /// to know that. Resolving the parent is this gear's job because it is
    /// this gear's storage layout.
    async fn names_for(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<std::collections::HashMap<String, String>>;
}

/* ── What path could hold a document ── */

/// Extensions that can hold a specification document. Everything else (source,
/// images, lockfiles, build output) is not prose and is never classified.
const DOC_EXT: &[&str] = &["md", "markdown", "txt", "rst", "adoc", "asciidoc"];

/// Where a repository keeps instructions for its tools rather than its own
/// documents: a kit's templates and examples, an agent's skills and prompts,
/// CI workflows. Prose by extension, never a specification of the project.
///
/// On Insight these were a third of "Needs review" (2026-10-05): 47 files
/// under `.cf-studio/`, 43 under `.claude/`, and a kit's ADR example bound
/// as one of the project's decisions.
///
/// A directory counts at any depth, not only at the root: a monorepo keeps an
/// agent's setup beside the package it works on (`UI/.cursor/`,
/// `UI/.cypilot/`), and it is no more the project's writing there.
const TOOLING_DIRS: &[&str] = &[
    ".cf-studio",
    ".claude",
    ".github",
    // Agent and editor setup: rules, prompts, skills, a kit's copy.
    ".cypilot",
    ".cursor",
    ".windsurf",
    ".agents",
    ".drover",
];

/// Files at the repository root that brief an agent, not a reader.
const TOOLING_FILES: &[&str] = &["claude.md", "agents.md"];

/// True when `path` is tool configuration (see [`TOOLING_DIRS`]).
pub fn is_tooling_path(path: &str) -> bool {
    let segments: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let Some((file, dirs)) = segments.split_last() else {
        return false;
    };
    if dirs.is_empty() {
        return TOOLING_FILES.contains(&file.to_ascii_lowercase().as_str());
    }
    dirs.iter()
        .any(|d| TOOLING_DIRS.contains(&d.to_ascii_lowercase().as_str()))
}

/// Directories inside a kit that hold its scaffolding: the artifact
/// templates a kit generates documents from, and the examples it shows.
const KIT_SCAFFOLDING_DIRS: &[&str] = &["artifacts", "templates", "examples"];

/// True when `path` is a kit's own scaffolding rather than the project's
/// writing: anything under `kits/<kit>/artifacts/`, `kits/<kit>/**/templates/`
/// or `kits/<kit>/**/examples/`, and any `template.md` inside a kit.
///
/// [`TOOLING_DIRS`] catches a kit vendored under `.cf-studio/`; this catches
/// the same kit wherever else a repository keeps it (`kits/` at the root,
/// `docs/kits/`, a monorepo package). A kit's example ADR declares its type
/// and fills every section, so the classifier bound it as one of the
/// project's decisions and a person had to reject each one by hand.
pub fn is_kit_scaffolding(path: &str) -> bool {
    let segments: Vec<String> = path
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let Some(kits) = segments.iter().position(|s| s == "kits") else {
        return false;
    };
    // `kits/<kit>/.../<file>`: the kit's name, then at least the file.
    let inside = &segments[kits + 1..];
    let Some((file, dirs)) = inside.split_last() else {
        return false;
    };
    if dirs.is_empty() {
        return false;
    }
    file == "template.md"
        || dirs[1..]
            .iter()
            .any(|d| KIT_SCAFFOLDING_DIRS.contains(&d.as_str()))
}

/// Directories that hold data a program loads or a test reads, not writing:
/// seed rows, fixtures, test data. Matched at any depth, ignoring case.
const DATA_DIRS: &[&str] = &[
    "seeds",
    "seed",
    "fixtures",
    "fixture",
    "__fixtures__",
    "testdata",
    "test-data",
    "test_data",
];

/// Name parts that make a file a template a program fills: `mail.tpl.txt`,
/// `body.tmpl`, `page.mustache.md`, `card.hbs.txt`.
const TEMPLATE_MARKS: &[&str] = &["tpl", "tmpl", "mustache", "hbs", "handlebars"];

/// True when `path` is a template a program fills or data it loads -- a
/// notification's `*.tpl.txt` under `resources/seeds/` -- rather than a
/// document: prose by its extension, never a specification (#1131).
pub fn is_template_or_data(path: &str) -> bool {
    let segments: Vec<String> = path
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let Some((file, dirs)) = segments.split_last() else {
        return false;
    };
    // Every dot-separated part after the stem: `a.tpl.txt` -> tpl, txt.
    let template = file
        .split('.')
        .skip(1)
        .any(|part| TEMPLATE_MARKS.contains(&part));
    template || dirs.iter().any(|d| DATA_DIRS.contains(&d.as_str()))
}

/// True when a path looks like it could hold a specification document: prose
/// by its extension, and neither tool configuration, a kit's scaffolding nor
/// a program's template or data.
pub fn is_prose_path(path: &str) -> bool {
    if is_tooling_path(path) || is_kit_scaffolding(path) || is_template_or_data(path) {
        return false;
    }
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    // A path with no dot after the last separator has no extension at all.
    let has_ext = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .contains('.');
    has_ext && DOC_EXT.contains(&ext.as_str())
}

/// The tool directories that keep a CyPilot registry, at any depth.
const TOOL_DIRS: &[&str] = &[".cypilot", ".cf-studio"];

/// True when `path` is a CyPilot artifact registry:
/// `<root>/.cypilot/config/artifacts.toml`, the root being the repository's
/// or a package's (`UI/.cypilot/…`).
pub fn is_layout_manifest(path: &str) -> bool {
    layout_manifest_root(path).is_some()
}

/// The directory a manifest's paths are relative to: the one holding the tool
/// directory, `""` for the repository's root, `UI/` for a package's.
pub fn layout_manifest_root(path: &str) -> Option<String> {
    let segments: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let n = segments.len();
    if n < 3
        || !segments[n - 1].eq_ignore_ascii_case("artifacts.toml")
        || !segments[n - 2].eq_ignore_ascii_case("config")
        || !TOOL_DIRS
            .iter()
            .any(|d| segments[n - 3].eq_ignore_ascii_case(d))
    {
        return None;
    }
    Some(
        segments[..n - 3]
            .iter()
            .map(|s| format!("{s}/"))
            .collect::<String>(),
    )
}

/// The GTS type every document type is an instance of (a catalogue key such
/// as `prd`, `adr` or a workspace's own, ADR-0014 §2): a component the
/// components catalogue lists and describes, while the documents kit owns
/// it. Moved from studio-documents' `gts`, which re-exports it (#1201).
pub const DOCUMENT_TYPE: &str = "gts.cf.studio.doc.document_type.v1~";
