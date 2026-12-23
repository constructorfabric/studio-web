//! A fake kit set for the core's tests (`docs/design/core-names-no-kit.md`
//! §2.2): a test that asks what the built-in kits are, which of them run and
//! what they claim gets these kits instead of the ones this build links, so it
//! passes with any real kit switched off or not linked at all.
//!
//! [`fake_kits`] puts [`FakeKitSet::standard`] in place of the built-in kits
//! on this thread until its answer is dropped, across the awaits of a
//! current-thread test runtime too. In its place are:
//!
//! - the library: each kit's `kit.json` (`manifest::builtin_manifest`,
//!   `service::builtin_catalogue`, `builtin_manifest_text`), with the claims
//!   and model owners they say (`Claims::builtin`, `KitOwners::builtin`);
//! - the kit gears the composition switch knows (`composition::KitGear`);
//! - each edition's file (`composition_editions`);
//! - the official shelf Studio ships and its manifests' copies
//!   (`service::shipped_official_shelf`, `official_catalogue`,
//!   `contents::official_manifest_text`): [`SHELF_ONE`] and [`SHELF_TWO`].
//!
//! What the build links besides (its gears, its MCP tools, its ports'
//! registrations) is untouched: a test that needs a real gear runs on the
//! real kit set, generically, naming none.
//!
//! The standard set, each kit standing for a shape the real ones have:
//!
//! | kit | level | shape |
//! |---|---|---|
//! | [`NOTES`] | project | a base kit with its gear ([`NOTES_GEAR`]): screens, claimed types, tools and a write route, an inbox source, a model type |
//! | [`BOARD`] | organization | requires [`NOTES`], reads its gear, an organization may remove it; its own gear ([`BOARD_GEAR`]) |
//! | [`SHARED`] | project | brings [`NOTES_GEAR`] too (a gear two kits bring) and claims a tool of it |
//! | [`TOOLS`] | project | no gear of its own: claims a tool of [`BOARD_GEAR`]; opt-in |
//! | [`DEAL`] | project | a project type: its creation steps and next steps; a function on studio-kits; opt-in |
//! | [`GLASS`] | organization, project | Glasshouse's own: two project types; its gear ([`GLASS_GEAR`]) |
//! | [`GUARD`] | organization | Glasshouse requires it (at `^0.1`); its gear ([`GUARD_GEAR`]) |
//! | [`DOCS`] | platform | a section of the product menu and a read outside any gear |
//!
//! The Studio edition lists every kit but [`GLASS`]: [`TOOLS`] and [`DEAL`]
//! optional, the rest default. Glasshouse requires [`GUARD`], has [`NOTES`]
//! and [`BOARD`] by default and [`GLASS`] as an option.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{LazyLock, OnceLock};

use crate::kit_registry::claims::Claims;
use crate::kit_registry::manifest::KitManifest;
use crate::kit_registry::owners::KitOwners;
use crate::kit_registry::service::KitDescriptor;

// How the assembly finds the kit crates it links (`assembly/build.rs`), for
// the order of the repository's kits ([`FakeKitSet::repository`]).
#[path = "../../assembly/build/kit_crates.rs"]
#[allow(dead_code)]
mod kit_crates;

pub(crate) const NOTES: &str = "fx-notes";
pub(crate) const BOARD: &str = "fx-board";
pub(crate) const SHARED: &str = "fx-shared";
pub(crate) const TOOLS: &str = "fx-tools";
pub(crate) const DEAL: &str = "fx-deal";
pub(crate) const GLASS: &str = "fx-glass";
pub(crate) const GUARD: &str = "fx-guard";
pub(crate) const DOCS: &str = "fx-docs";

/// [`NOTES`]' gear, which [`SHARED`] brings too.
pub(crate) const NOTES_GEAR: &str = "studio-fx-notes";
pub(crate) const BOARD_GEAR: &str = "studio-fx-board";
pub(crate) const GLASS_GEAR: &str = "studio-fx-glass";
pub(crate) const GUARD_GEAR: &str = "studio-fx-guard";

/// Every kit of the standard set, in the library's order.
pub(crate) const STANDARD: [&str; 8] = [NOTES, BOARD, SHARED, TOOLS, DEAL, GLASS, GUARD, DOCS];

/// The Studio edition's kits: every kit but [`GLASS`].
pub(crate) const STUDIO_KITS: [&str; 7] = [NOTES, BOARD, SHARED, TOOLS, DEAL, GUARD, DOCS];

/// The Glasshouse edition's kits.
pub(crate) const GLASSHOUSE_KITS: [&str; 4] = [NOTES, BOARD, GLASS, GUARD];

const NOTES_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-notes",
  "version": "0.1.0",
  "icon": "lucide:notebook",
  "name": "Notes",
  "description": "A project's notes: a fixture kit with a gear of its own.",
  "publisher": "Fixture",
  "levels": ["project"],
  "screens": [
    { "kind": "tab", "level": "project", "label": "Notes", "route": "/fx-notes", "mfe": "fx-notes-mfe" },
    { "kind": "section", "level": "project", "label": "Note drafts", "route": "/fx-notes", "needs": ["gts.cf.studio.domain.fx_note.v1~"], "mfe": "fx-notes-mfe" }
  ],
  "model": {
    "types": [
      {
        "name": "fx-note",
        "label": "Note",
        "description": "A note on a project.",
        "fields": [
          { "name": "title", "type": "string", "required": true, "description": "What the note says in a line" },
          { "name": "state", "type": "draft | kept", "description": "Whether it is kept" }
        ]
      }
    ]
  },
  "inbox": [
    {
      "id": "fx-notes-review",
      "label": "Notes waiting for your review",
      "kind": "endpoint",
      "path": "/studio-fx-notes/v1/inbox",
      "destination": { "route": "/fx-notes" }
    }
  ],
  "permissions": {
    "reads": ["GET /studio-fx-notes/v1/notes", "GET /studio-fx-notes/v1/inbox"],
    "writes": ["POST /studio-fx-notes/v1/notes"]
  },
  "gears": [
    {
      "gear": "studio-fx-notes",
      "types": ["fx-note"],
      "mcp_tools": ["fx_notes_list", "fx_note_write"],
      "routes": ["POST /studio-fx-notes/v1/notes"]
    }
  ]
}"#;

const BOARD_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-board",
  "version": "0.1.0",
  "icon": "lucide:layout-dashboard",
  "name": "Board",
  "description": "An organization's board over its projects' notes: a fixture kit that reads another kit's gear.",
  "publisher": "Fixture",
  "levels": ["organization"],
  "organization_removable": true,
  "requires": ["fx-notes"],
  "screens": [
    { "kind": "tab", "level": "organization", "label": "Board", "route": "/fx-board", "mfe": "fx-board-mfe" }
  ],
  "permissions": {
    "reads": ["GET /studio-fx-notes/v1/notes", "GET /studio-fx-board/v1/summary"]
  },
  "gears": [
    { "gear": "studio-fx-board", "mcp_tools": ["fx_board_summary"] }
  ]
}"#;

const SHARED_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-shared",
  "version": "0.1.0",
  "name": "Shared notes",
  "description": "A fixture kit that brings another kit's gear too and claims a tool of it.",
  "publisher": "Fixture",
  "levels": ["project"],
  "gears": [
    { "gear": "studio-fx-notes", "mcp_tools": ["fx_notes_plan"] }
  ]
}"#;

const TOOLS_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-tools",
  "version": "0.1.0",
  "name": "Board tools",
  "description": "A fixture kit with no gear of its own: it claims a tool of another kit's gear.",
  "publisher": "Fixture",
  "levels": ["organization"],
  "requires": ["fx-board"],
  "gears": [
    { "gear": "studio-fx-board", "mcp_tools": ["fx_board_match"] }
  ]
}"#;

const DEAL_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-deal",
  "version": "0.1.0",
  "icon": "lucide:handshake",
  "name": "Deal",
  "description": "A fixture project type: a deal, its creation steps and next steps.",
  "publisher": "Fixture",
  "levels": ["project"],
  "project_type": true,
  "screens": [
    { "kind": "tab", "level": "project", "label": "Deal", "route": "/fx-deal", "mfe": "fx-deal-mfe" }
  ],
  "mcp_tools": [
    { "name": "fx_deal_get", "description": "A deal and its verdict" },
    { "name": "fx_deal_items", "description": "What a deal found" }
  ],
  "model": {
    "types": [
      {
        "name": "project",
        "extends": "project",
        "label": "Deal",
        "description": "A project that weighs a deal.",
        "fields": [
          { "name": "target", "type": "string?", "description": "What the deal is about" },
          { "name": "verdict", "type": "go | stop", "description": "The deal's verdict" }
        ]
      },
      {
        "name": "fx-deal-item",
        "label": "Deal item",
        "description": "Something the deal found.",
        "fields": [
          { "name": "title", "type": "string", "required": true, "description": "What was found" }
        ]
      }
    ]
  },
  "project_creation": {
    "mode": "greenfield",
    "steps": ["repository", "sources"],
    "next_steps": [
      {
        "id": "connect-deal-sources",
        "label": "Connect the target's repositories",
        "description": "Attach what the deal reads.",
        "route": "/projects/sources",
        "done_when": "repos"
      },
      {
        "id": "write-verdict",
        "label": "Write the verdict",
        "description": "Say whether the deal goes on.",
        "route": "/fx-deal",
        "done_when": "field:verdict"
      }
    ]
  },
  "permissions": {
    "reads": ["GET /studio-kits/v1/fx-deal/deal"],
    "writes": ["PUT /studio-kits/v1/fx-deal/deal"]
  },
  "gears": [
    { "gear": "studio-kits", "routes": ["PUT /studio-kits/v1/fx-deal/deal"] }
  ]
}"#;

const GLASS_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-glass",
  "version": "0.1.0",
  "icon": "lucide:git-fork",
  "name": "Glass",
  "description": "Glasshouse's own fixture kit: two project types over other kits' screens.",
  "publisher": "Fixture",
  "levels": ["organization", "project"],
  "requires": ["fx-notes"],
  "project_type": true,
  "screens": [
    { "kind": "tab", "level": "organization", "label": "Glass snapshots", "route": "/fx-glass-snapshots", "mfe": "fx-glass-mfe" },
    { "kind": "tab", "level": "project", "label": "Glass shares", "route": "/fx-glass-shares", "mfe": "fx-glass-mfe" }
  ],
  "model": {
    "types": [
      {
        "name": "project",
        "extends": "project",
        "label": "Work on glass",
        "description": "A project on another organization's code."
      },
      {
        "name": "fx-glass-existing",
        "extends": "project",
        "label": "Existing glass",
        "description": "A project on the organization's existing repositories."
      }
    ]
  },
  "project_creation": {
    "mode": "modernize",
    "steps": ["sources"],
    "next_steps": [
      {
        "id": "connect-glass",
        "label": "Connect the repository",
        "description": "Attach the repository the work is on.",
        "route": "/projects/sources",
        "done_when": "repos"
      },
      { "id": "open-notes", "label": "Write notes", "description": "Note what the work is about.", "route": "/fx-notes" }
    ]
  },
  "project_types": [
    {
      "type": "fx-glass-existing",
      "project_creation": {
        "mode": "modernize",
        "steps": [],
        "next_steps": [
          {
            "id": "connect-existing",
            "label": "Connect the existing repositories",
            "description": "Attach the product's repositories.",
            "route": "/projects/sources",
            "done_when": "repos"
          }
        ]
      }
    }
  ],
  "gears": [
    { "gear": "studio-fx-glass" }
  ]
}"#;

const GUARD_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-guard",
  "version": "0.1.3",
  "name": "Guard",
  "description": "A fixture kit an edition requires.",
  "publisher": "Fixture",
  "levels": ["organization"],
  "gears": [
    { "gear": "studio-fx-guard" }
  ]
}"#;

const DOCS_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-docs",
  "version": "0.1.0",
  "name": "Fixture docs",
  "description": "A fixture section of the product menu.",
  "publisher": "Fixture",
  "levels": [],
  "screens": [
    { "kind": "section", "level": "platform", "label": "Fixture docs", "route": "/fx-docs", "slot": "product-menu", "mfe": "fx-docs-mfe" }
  ],
  "permissions": {
    "reads": ["GET /fx-docs.json"]
  }
}"#;

const STUDIO_EDITION: &str = r#"{
  "edition": "studio",
  "kits": {
    "required": [],
    "default": ["fx-notes", "fx-board", "fx-shared", "fx-guard", "fx-docs"],
    "optional": ["fx-tools", "fx-deal"]
  }
}"#;

const GLASSHOUSE_EDITION: &str = r#"{
  "edition": "glasshouse",
  "kits": {
    "required": [
      { "slug": "fx-guard", "version": "^0.1", "reason": "Glasshouse does not run without the guard." }
    ],
    "default": ["fx-notes", "fx-board"],
    "optional": ["fx-glass"]
  }
}"#;

/// The fake official shelf: two kits of material, each pinned at a commit of
/// its repository, with the copy of its manifest the library describes it by.
pub(crate) const SHELF_ONE: &str = "fx-shelf-one";
pub(crate) const SHELF_TWO: &str = "fx-shelf-two";

const OFFICIAL_SHELF: &str = r#"[
  {
    "slug": "fx-shelf-one",
    "name": "Shelf one",
    "description": "A fixture kit of the official shelf: templates and a workflow.",
    "publisher": "Fixture",
    "visibility": "public",
    "source": "github",
    "repository_url": "https://github.com/example/fx-shelf-one",
    "default_version": "1111111111111111111111111111111111111111",
    "manifest_path": ".cf-studio-kit.toml",
    "shelf": "official",
    "levels": ["project"],
    "icon": "lucide:workflow"
  },
  {
    "slug": "fx-shelf-two",
    "name": "Shelf two",
    "description": "A second fixture kit of the official shelf.",
    "publisher": "Fixture",
    "visibility": "public",
    "source": "github",
    "repository_url": "https://github.com/example/fx-shelf-two",
    "default_version": "2222222222222222222222222222222222222222",
    "manifest_path": ".cf-studio-kit.toml",
    "shelf": "official",
    "levels": ["project"],
    "icon": "lucide:scale"
  }
]"#;

const SHELF_ONE_MANIFEST: &str = r#"# A copy of .cf-studio-kit.toml from example/fx-shelf-one at
# 1111111111111111111111111111111111111111.
manifest_version = "1.0"

[[kits]]
slug = "fx-shelf-one"

[[kits.resources]]
install_path = "artifacts/NOTE/template.md"
description = "NOTE artifact template"

[kits.resources.artifacts]
[kits.resources.artifacts."NOTE"]
template = "artifacts/NOTE/template.md"

[[kits.resources]]
install_path = "workflows"
type = "directory"
description = "The kit's workflows"
"#;

const SHELF_TWO_MANIFEST: &str = r#"# A copy of .cf-studio-kit.toml from example/fx-shelf-two at
# 2222222222222222222222222222222222222222.
manifest_version = "1.0"

[[kits]]
slug = "fx-shelf-two"

[[kits.resources]]
install_path = "workflows/compare.md"
description = "How to compare"

[kits.resources.artifacts]
[kits.resources.artifacts."MATRIX"]
template = "artifacts/MATRIX/template.md"
"#;

const OFFICIAL_COPIES: &[(&str, &str)] = &[
    (SHELF_ONE, SHELF_ONE_MANIFEST),
    (SHELF_TWO, SHELF_TWO_MANIFEST),
];

/// A kit set a test runs on in place of the built-in kits ([`use_kit_set`]).
pub(crate) struct FakeKitSet {
    /// Each kit's `kit.json` with its slug, in the library's order.
    pub(crate) index: Vec<(String, &'static str)>,
    /// The kit gears registered, `(gear, kit)`, as `composition::KitGear`.
    pub(crate) gears: Vec<(&'static str, &'static str)>,
    /// Each edition's file, by edition.
    pub(crate) editions: Vec<(&'static str, &'static str)>,
    /// The official shelf Studio ships, as `shelves/official.json` says it,
    /// and the copies of its kits' manifests, `(slug, body)`.
    pub(crate) official: &'static str,
    pub(crate) official_copies: &'static [(&'static str, &'static str)],
    /// Whether the kits' crates are not linked ([`Self::repository`]): what
    /// each registers through the ports, the Inbox sources Studio reads
    /// itself among it, is not in the test binary, so a `kit.json` that
    /// names one is taken at its word. The assembly, which links them, reads
    /// them with the check.
    pub(crate) unlinked: bool,
    // What the hooks read once from the above, as they read the real set
    // once: the manifests checked, the strategies, the claims, the owners,
    // the kits known, the editions read.
    pub(crate) read: OnceLock<Vec<KitManifest>>,
    pub(crate) strategies: OnceLock<Vec<(String, String, bool)>>,
    pub(crate) claims: OnceLock<Claims>,
    pub(crate) owners: OnceLock<KitOwners>,
    pub(crate) known: OnceLock<BTreeSet<String>>,
    pub(crate) official_read: OnceLock<Result<Vec<KitDescriptor>, String>>,
    pub(crate) editions_read: OnceLock<Result<Vec<crate::composition::EditionManifest>, String>>,
}

impl FakeKitSet {
    /// A set of `manifests` (`kit.json` bodies, in the library's order), the
    /// kit gears `gears` and the editions' files `editions`.
    pub(crate) fn new(
        manifests: &[&'static str],
        gears: &[(&'static str, &'static str)],
        editions: &[(&'static str, &'static str)],
    ) -> Self {
        let slug = |body: &str| -> String {
            serde_json::from_str::<serde_json::Value>(body).expect("a fixture kit.json reads")
                ["slug"]
                .as_str()
                .expect("a fixture kit.json has a slug")
                .to_owned()
        };
        Self {
            index: manifests.iter().map(|b| (slug(b), *b)).collect(),
            gears: gears.to_vec(),
            editions: editions.to_vec(),
            official: "[]",
            official_copies: &[],
            unlinked: false,
            read: OnceLock::new(),
            strategies: OnceLock::new(),
            claims: OnceLock::new(),
            owners: OnceLock::new(),
            known: OnceLock::new(),
            official_read: OnceLock::new(),
            editions_read: OnceLock::new(),
        }
    }

    /// The set with `official` (a catalogue, as `shelves/official.json`)
    /// as the official shelf Studio ships, its manifests' copies `copies`.
    pub(crate) fn with_official(
        mut self,
        official: &'static str,
        copies: &'static [(&'static str, &'static str)],
    ) -> Self {
        self.official = official;
        self.official_copies = copies;
        self
    }

    /// The standard set (the module's table).
    pub(crate) fn standard() -> &'static Self {
        static SET: LazyLock<FakeKitSet> = LazyLock::new(|| {
            FakeKitSet::new(
                &[
                    NOTES_JSON,
                    BOARD_JSON,
                    SHARED_JSON,
                    TOOLS_JSON,
                    DEAL_JSON,
                    GLASS_JSON,
                    GUARD_JSON,
                    DOCS_JSON,
                ],
                &[
                    (NOTES_GEAR, NOTES),
                    (NOTES_GEAR, SHARED),
                    (BOARD_GEAR, BOARD),
                    (GLASS_GEAR, GLASS),
                    (GUARD_GEAR, GUARD),
                ],
                &[
                    (crate::composition::EDITION_STUDIO, STUDIO_EDITION),
                    (crate::composition::EDITION_GLASSHOUSE, GLASSHOUSE_EDITION),
                ],
            )
            .with_official(OFFICIAL_SHELF, OFFICIAL_COPIES)
        });
        &SET
    }

    /// No kit at all: a build that links none. Each edition lists no kit.
    pub(crate) fn empty() -> &'static Self {
        static SET: LazyLock<FakeKitSet> = LazyLock::new(|| {
            FakeKitSet::new(
                &[],
                &[],
                &[
                    (
                        crate::composition::EDITION_STUDIO,
                        r#"{ "edition": "studio", "kits": {} }"#,
                    ),
                    (
                        crate::composition::EDITION_GLASSHOUSE,
                        r#"{ "edition": "glasshouse", "kits": {} }"#,
                    ),
                ],
            )
        });
        &SET
    }

    /// The kits of this repository as their files say, read from disk: each
    /// kit's `kit.json`, in the order the assembly links their crates (its
    /// `Cargo.toml`, as its `build.rs` reads it), each edition's file
    /// (`editions/`) and the official shelf Studio ships with its manifests'
    /// copies (`shelves/`). No kit gear: the composition switch knows none.
    ///
    /// The core's tests link no kit. A check of what the product's kits say
    /// as data (an edition's kits, a retired slug's successors, the portal's
    /// screens, the kits a moved type went to) reads them here instead, as
    /// the core's tests read the kits' sections of the profiles from disk
    /// (`kit_config::kits_on_disk`); the assembly checks that each kit it
    /// links registers its folder's `kit.json`.
    pub(crate) fn repository() -> &'static Self {
        static SET: LazyLock<FakeKitSet> = LazyLock::new(|| {
            fn read(path: &Path) -> &'static str {
                let text = std::fs::read_to_string(path)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                Box::leak(text.into_boxed_str())
            }
            let root = Path::new(env!("CARGO_MANIFEST_DIR"));
            let assembly = root.join("assembly");
            // A kit at a git tag has no folder here: only those by path.
            let manifests: Vec<&'static str> =
                kit_crates::kit_crate_paths(read(&assembly.join("Cargo.toml")))
                    .into_iter()
                    .filter_map(|(_, path)| path)
                    .map(|path| read(&assembly.join(path).join("..").join("kit.json")))
                    .collect();
            let editions: Vec<(&'static str, &'static str)> = crate::composition::EDITIONS
                .iter()
                .map(|e| (*e, read(&root.join("editions").join(format!("{e}.json")))))
                .collect();
            let suffix = ".cf-studio-kit.toml";
            let mut copies: Vec<(&'static str, &'static str)> =
                std::fs::read_dir(root.join("shelves").join("official"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| {
                        let name = e.file_name().into_string().ok()?;
                        let slug: &'static str =
                            Box::leak(name.strip_suffix(suffix)?.to_owned().into_boxed_str());
                        Some((slug, read(&e.path())))
                    })
                    .collect();
            copies.sort_unstable();
            let mut set = FakeKitSet::new(&manifests, &[], &editions).with_official(
                read(&root.join("shelves").join("official.json")),
                Box::leak(copies.into_boxed_slice()),
            );
            set.unlinked = true;
            set
        });
        &SET
    }

    /// Kit `slug`'s `kit.json` as written.
    pub(crate) fn body(&self, slug: &str) -> &'static str {
        self.index
            .iter()
            .find(|(s, _)| s == slug)
            .map(|(_, b)| *b)
            .unwrap_or_else(|| panic!("no fixture kit {slug}"))
    }
}

thread_local! {
    static ACTIVE: Cell<Option<&'static FakeKitSet>> = const { Cell::new(None) };
}

/// The kit set in place of the built-in kits on this thread, if a test put
/// one there.
pub(crate) fn kit_set() -> Option<&'static FakeKitSet> {
    ACTIVE.with(Cell::get)
}

/// Puts back the kit set this thread had when dropped.
#[must_use = "the fake kits are in place only while this is held"]
pub(crate) struct KitSetReset(Option<&'static FakeKitSet>);

impl Drop for KitSetReset {
    fn drop(&mut self) {
        ACTIVE.with(|a| a.set(self.0));
    }
}

/// Use `set` in place of the built-in kits on this thread until the answer
/// is dropped.
pub(crate) fn use_kit_set(set: &'static FakeKitSet) -> KitSetReset {
    KitSetReset(ACTIVE.with(|a| a.replace(Some(set))))
}

/// Use the standard fake kits ([`FakeKitSet::standard`]) in place of the
/// built-in kits on this thread until the answer is dropped.
pub(crate) fn fake_kits() -> KitSetReset {
    use_kit_set(FakeKitSet::standard())
}

/// Use the repository's kits, read from disk ([`FakeKitSet::repository`]),
/// in place of the built-in kits on this thread until the answer is dropped.
pub(crate) fn repository_kits() -> KitSetReset {
    use_kit_set(FakeKitSet::repository())
}

/// Use no kit at all in place of the built-in kits on this thread until the
/// answer is dropped.
pub(crate) fn no_fake_kits() -> KitSetReset {
    use_kit_set(FakeKitSet::empty())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// The standard set reads as the built-in kits do: each `kit.json` passes
    /// a built-in kit's checks, the claims do not conflict, both editions'
    /// files read against the kits, and the composition knows every kit.
    #[test]
    fn the_standard_fake_kits_read_as_built_in_kits() {
        let _kits = fake_kits();
        let slugs: Vec<String> = crate::kit_registry::service::builtin_catalogue()
            .into_iter()
            .map(|k| k.slug)
            .collect();
        assert_eq!(slugs, STANDARD);
        let claims = Claims::builtin();
        assert_eq!(
            claims.tool_claim("fx_board_match").map(|c| c.kit.as_str()),
            Some(TOOLS)
        );
        let known: BTreeSet<String> = STANDARD.iter().map(|k| (*k).to_owned()).collect();
        assert_eq!(crate::composition::known_kits(), known);
        let studio = crate::composition::edition_kits(crate::composition::EDITION_STUDIO);
        assert_eq!(studio.len(), STUDIO_KITS.len());
        let glasshouse = crate::composition::edition_kits(crate::composition::EDITION_GLASSHOUSE);
        assert_eq!(glasshouse.len(), GLASSHOUSE_KITS.len());
        assert!(
            FakeKitSet::standard()
                .body(DEAL)
                .contains("project_creation")
        );
        // The official shelf, and its kits described from their copies.
        let official = crate::kit_registry::service::official_catalogue();
        let slugs: Vec<&str> = official.iter().map(|k| k.slug.as_str()).collect();
        assert_eq!(slugs, [SHELF_ONE, SHELF_TWO]);
        let one = crate::kit_registry::contents::describe(official[0].clone());
        assert_eq!(one.contents.kinds, ["NOTE"]);
        let paths: Vec<&str> = one
            .contents
            .material
            .iter()
            .map(|m| m.path.as_str())
            .collect();
        assert_eq!(paths, ["artifacts/NOTE/template.md", "workflows/"]);
    }

    /// With the fake kits dropped, the thread reads the kits it read before.
    #[test]
    fn the_fake_kits_go_when_dropped() {
        let before = crate::kit_registry::service::builtin_catalogue().len();
        {
            let _none = no_fake_kits();
            assert!(crate::kit_registry::service::builtin_catalogue().is_empty());
            assert!(crate::composition::known_kits().is_empty());
            {
                let _kits = fake_kits();
                assert_eq!(
                    crate::kit_registry::service::builtin_catalogue().len(),
                    STANDARD.len()
                );
            }
            assert!(crate::kit_registry::service::builtin_catalogue().is_empty());
        }
        assert_eq!(
            crate::kit_registry::service::builtin_catalogue().len(),
            before
        );
    }
}
