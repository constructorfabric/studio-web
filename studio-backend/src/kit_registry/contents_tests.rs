use super::{
    KitContents, MANIFEST_BUILTIN, MANIFEST_CF_STUDIO_KIT, OFFICIAL_MANIFEST_COPIES, describe,
    find, read_manifest,
};
use crate::kit_registry::service::{builtin_catalogue, official_catalogue};
use crate::kit_registry::testing::{BOARD, DEAL, DOCS, GLASS, NOTES, fake_kits, repository_kits};

#[test]
fn every_builtin_kit_has_a_detail() {
    for kit in builtin_catalogue() {
        let slug = kit.slug.clone();
        let detail = describe(kit);
        assert_eq!(detail.kit.slug, slug);
        assert_eq!(detail.manifest, Some(MANIFEST_BUILTIN), "{slug}");
        // A built-in kit brings nothing into a checkout.
        assert!(detail.contents.material.is_empty(), "{slug}");
        for screen in &detail.contents.screens {
            assert!(matches!(screen.kind, "tab" | "section"), "{slug}");
            assert!(detail.kit.levels.contains(&screen.level), "{slug}");
        }
    }
}

/// A built-in kit's detail is what its `kit.json` says: each screen's kind,
/// level, label, route and slot, what it reads and writes, its tools (its
/// own and those it claims of a gear), what it requires and its Inbox
/// sources; a kit with a platform section is listed on the platform level.
#[test]
fn a_builtin_kit_s_detail_is_its_kit_json() {
    let _kits = fake_kits();
    let detail = |slug: &str| {
        describe(
            builtin_catalogue()
                .into_iter()
                .find(|kit| kit.slug == slug)
                .unwrap(),
        )
    };
    let screens = |slug: &str| {
        detail(slug)
            .contents
            .screens
            .into_iter()
            .map(|s| (s.kind, s.level, s.label, s.route, s.slot))
            .collect::<Vec<_>>()
    };
    let at = |kind: &'static str, level: &str, label: &str, route: &str| {
        (
            kind,
            level.to_owned(),
            label.to_owned(),
            Some(route.to_owned()),
            None::<String>,
        )
    };
    assert_eq!(
        screens(NOTES),
        [
            at("tab", "project", "Notes", "/fx-notes"),
            at("section", "project", "Note drafts", "/fx-notes"),
        ]
    );
    assert_eq!(
        screens(GLASS),
        [
            at(
                "tab",
                "organization",
                "Glass snapshots",
                "/fx-glass-snapshots"
            ),
            at("tab", "project", "Glass shares", "/fx-glass-shares"),
        ]
    );
    let notes = detail(NOTES);
    assert_eq!(
        notes.contents.screens[1].needs,
        ["gts.cf.studio.domain.fx_note.v1~"]
    );
    assert_eq!(
        notes.contents.permissions.reads,
        [
            "GET /studio-fx-notes/v1/notes",
            "GET /studio-fx-notes/v1/inbox"
        ]
    );
    assert_eq!(
        notes.contents.permissions.writes,
        ["POST /studio-fx-notes/v1/notes"]
    );
    let inbox: Vec<&str> = notes.contents.inbox.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(inbox, ["fx-notes-review"]);
    // Its tools are the ones it claims of its gear.
    let tools = |slug: &str| -> Vec<String> {
        detail(slug)
            .contents
            .mcp_tools
            .into_iter()
            .map(|t| t.name)
            .collect()
    };
    assert_eq!(tools(NOTES), ["fx_notes_list", "fx_note_write"]);
    // A kit's own tools, then those it claims.
    assert_eq!(tools(DEAL), ["fx_deal_get", "fx_deal_items"]);
    assert_eq!(detail(BOARD).contents.requires, [NOTES]);
    // A section of the product menu, not a tab: the kit is the platform's.
    let docs = detail(DOCS);
    assert_eq!(docs.kit.levels, ["platform"]);
    let screen = &docs.contents.screens[0];
    assert_eq!(
        (screen.kind, screen.level.as_str(), screen.slot.as_deref()),
        ("section", "platform", Some("product-menu"))
    );
    assert_eq!(screen.route.as_deref(), Some("/fx-docs"));
    assert_eq!(docs.contents.permissions.reads, ["GET /fx-docs.json"]);
}

/// The assembly's check: the tools a linked kit's `kit.json` says it brings
/// are tools MCP serves.
#[test]
fn every_builtin_kit_s_own_tools_are_served() {
    let mcp: Vec<&str> = crate::mcp::tools().iter().map(|t| t.name).collect();
    for kit in builtin_catalogue() {
        let m = crate::kit_registry::manifest::builtin_manifest(&kit.slug).unwrap();
        for tool in &m.mcp_tools {
            assert!(
                mcp.contains(&tool.name.as_str()),
                "{}: {} is not served",
                kit.slug,
                tool.name
            );
        }
    }
}

#[test]
fn a_builtin_kit_names_only_routes_the_backend_serves() {
    // The gateway's own documents are no gear's operation: a read of a
    // `.json` document at the root, outside every gear's prefix.
    let gateway = |route: &str| {
        route
            .strip_prefix("GET /")
            .is_some_and(|doc| !doc.contains('/') && doc.ends_with(".json"))
    };
    let contract: serde_json::Value =
        serde_json::from_str(include_str!("../../docs/api-contract.json")).unwrap();
    let served: std::collections::BTreeSet<String> = contract["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| {
            format!(
                "{} {}",
                op["method"].as_str().unwrap(),
                op["path"].as_str().unwrap()
            )
        })
        .collect();
    for kit in builtin_catalogue() {
        let slug = kit.slug.clone();
        let permissions = describe(kit).contents.permissions;
        for route in permissions.reads.iter().chain(&permissions.writes) {
            assert!(
                served.contains(route) || gateway(route),
                "{slug}: {route} is not a route of the backend"
            );
        }
        // A read never changes anything, so it is never a PUT, PATCH or DELETE.
        for route in &permissions.reads {
            assert!(
                route.starts_with("GET ") || route.starts_with("POST "),
                "{slug}: {route}"
            );
        }
        for route in &permissions.writes {
            assert!(!route.starts_with("GET "), "{slug}: {route}");
        }
        let mut all: Vec<&String> = permissions
            .reads
            .iter()
            .chain(&permissions.writes)
            .collect();
        let total = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), total, "{slug}: a route named twice");
    }
}

#[test]
fn the_official_kits_are_read_from_their_pinned_manifests() {
    let kits = official_catalogue();
    let first = describe(kits[0].clone());
    assert_eq!(first.manifest, Some(MANIFEST_CF_STUDIO_KIT));
    assert_eq!(
        first.contents.kinds,
        ["ADR", "DECOMPOSITION", "DESIGN", "FEATURE", "PRD"]
    );
    let paths: Vec<&str> = first
        .contents
        .material
        .iter()
        .map(|m| m.path.as_str())
        .collect();
    assert!(paths.contains(&"artifacts/PRD/template.md"));
    assert!(paths.contains(&"workflows/pr-review.md"));
    assert!(paths.contains(&"AGENTS.md"));
    assert!(paths.contains(&"scripts/"), "a directory ends in a slash");
    assert!(
        first
            .contents
            .material
            .iter()
            .all(|m| m.description.is_some())
    );

    let second = describe(kits[1].clone());
    assert_eq!(second.manifest, Some(MANIFEST_CF_STUDIO_KIT));
    assert_eq!(second.contents.kinds.len(), 11);
    assert!(
        second
            .contents
            .kinds
            .contains(&"COMPARISON-MATRIX".to_owned())
    );
    assert!(
        second
            .contents
            .material
            .iter()
            .any(|m| m.path == "workflows/compare.md")
    );
    // Neither brings screens, types or code of its own: material only.
    for detail in [&first, &second] {
        assert!(detail.contents.screens.is_empty());
        assert!(detail.contents.types.is_empty());
        assert!(detail.contents.functions.is_empty());
        assert!(detail.contents.mcp_tools.is_empty());
    }
}

#[test]
fn each_manifest_copy_is_at_the_commit_the_catalogue_pins() {
    // Moving a pin in `shelves/official.json` without replacing the copy
    // would describe a version nobody installs: each copy says, in its
    // header, the repository and the commit it was taken from.
    assert!(
        !OFFICIAL_MANIFEST_COPIES.is_empty(),
        "build.rs listed no copy"
    );
    for (slug, body) in OFFICIAL_MANIFEST_COPIES {
        let kit = official_catalogue()
            .into_iter()
            .find(|kit| kit.slug == *slug)
            .unwrap_or_else(|| {
                panic!("a copy of `{slug}`, which the official shelf does not hold")
            });
        assert!(body.contains(&kit.default_version), "{slug}");
        let repository = kit
            .repository_url
            .trim_start_matches("https://github.com/")
            .trim_end_matches(".git");
        assert!(
            body.contains(repository),
            "{slug}: not a copy from {repository}"
        );
    }
}

#[test]
fn an_unknown_slug_is_not_found_and_a_known_one_lists_every_section() {
    let library = || {
        let mut all = builtin_catalogue();
        all.extend(official_catalogue());
        all
    };
    assert!(find(library(), "no-such-kit").is_none());
    assert!(find(library(), "not a slug!").is_none());
    let official = official_catalogue().remove(0).slug;
    assert!(find(Vec::new(), &official).is_none());
    // A slug is matched as the installer normalises it.
    assert_eq!(
        find(library(), &official.to_uppercase()).unwrap().kit.slug,
        official
    );
    // Every section is present on the wire, empty or not.
    for kit in library() {
        let detail = find(library(), &kit.slug).unwrap();
        let dto = crate::kit_registry::rest::KitDetailDto::from(detail);
        let json = serde_json::to_value(&dto).unwrap();
        assert!(json.get("manifest").is_some(), "{}", kit.slug);
        let contents = json["contents"].as_object().unwrap();
        for field in [
            "screens",
            "types",
            "rules",
            "functions",
            "services",
            "inbox",
            "mcp_tools",
            "run_gears",
            "material",
            "kinds",
            "docs",
        ] {
            assert!(contents[field].is_array(), "{} {field}", kit.slug);
        }
        for field in ["reads", "writes", "listens"] {
            assert!(
                contents["permissions"][field].is_array(),
                "{} {field}",
                kit.slug
            );
        }
        for screen in contents["screens"].as_array().unwrap() {
            assert!(screen.get("route").is_some() && screen.get("slot").is_some());
        }
    }
}

#[test]
fn a_kit_pinned_elsewhere_is_not_described() {
    let mut kit = official_catalogue().remove(0);
    kit.default_version = "v9.9.9".to_owned();
    let detail = describe(kit);
    assert_eq!(detail.manifest, None);
    assert_eq!(detail.contents, KitContents::default());

    let mut kit = official_catalogue().remove(0);
    kit.repository_url = "https://github.com/acme/studio-kit-sdlc".to_owned();
    assert_eq!(describe(kit).manifest, None);
}

#[test]
fn a_multi_kit_manifest_answers_for_the_kit_asked() {
    let body = r#"
manifest_version = "1.0"

[[kits]]
slug = "one"

[[kits.resources]]
install_path = "a.md"
description = "A"

[kits.resources.artifacts]
[kits.resources.artifacts."X-ONE"]
template = "a"

[[kits]]
slug = "two"

[[kits.resources]]
install_path = "tools"
type = "directory"
"#;
    let one = read_manifest(body, "one").unwrap();
    assert_eq!(one.material.len(), 1);
    assert_eq!(one.material[0].path, "a.md");
    assert_eq!(one.material[0].description.as_deref(), Some("A"));
    assert_eq!(one.kinds, ["X-ONE"]);
    let two = read_manifest(body, "two").unwrap();
    assert_eq!(two.material[0].path, "tools/");
    assert_eq!(two.material[0].description, None);
    assert!(two.kinds.is_empty());
    assert!(read_manifest(body, "three").is_none());
}

/// A built-in kit's `kit.json` names the micro-frontend that draws each of
/// its screens, and the portal says the same from its side: every
/// `mfe_packages/<package>/mfe.json` extension with `presentation.kit = X`
/// is in a package kit X lists, and every package a kit lists names the kit.
/// A package may draw several kits' screens (`infrastructure-mfe`:
/// `delivery`'s and `constructor-research`'s); the core's packages draw
/// none, the project frame (`projects-mfe`) included. A kit's own package
/// (`kits/<slug>/mfe`) that only fills a core screen's slot draws no screen,
/// so its kit lists it nowhere (`gitea-mfe`, the runners in Admin › Git
/// spaces). Both sides as the repository has them, read from disk.
#[test]
fn builtin_kits_and_the_portal_s_mfes_name_each_other() {
    let _kits = repository_kits();
    use std::collections::BTreeSet;

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    // `src-app/mfe_packages/<package>/` and `kits/<slug>/mfe/`, by package.
    let packages = crate::kits_layout::portal_mfe_packages(root);
    if packages.is_empty() {
        // A checkout without the frontend (a crate-only build) has nothing to
        // hold the manifests to.
        return;
    }
    // (package, kit) and (package, route, kit), as the portal declares them.
    let mut portal: BTreeSet<(String, String)> = BTreeSet::new();
    let mut portal_routes: BTreeSet<(String, String, String)> = BTreeSet::new();
    // (package, kit) for a slot contribution from the kit's own folder.
    let mut own_slots: BTreeSet<(String, String)> = BTreeSet::new();
    for (package, dir) in packages {
        let Ok(body) = std::fs::read_to_string(dir.join("mfe.json")) else {
            continue;
        };
        let doc: serde_json::Value = serde_json::from_str(&body).unwrap();
        let own_kit = dir
            .parent()
            .filter(|kit| kit.join("kit.json").is_file())
            .and_then(|kit| kit.file_name())
            .map(|slug| slug.to_string_lossy().into_owned());
        for ext in doc["extensions"].as_array().into_iter().flatten() {
            let Some(kit) = ext["presentation"]["kit"].as_str() else {
                continue;
            };
            portal.insert((package.clone(), kit.to_owned()));
            let slot = ext["domain"]
                .as_str()
                .is_some_and(|d| d.contains("~constructor_studio.shell.slots."));
            if slot && ext["presentation"]["route"].is_null() && own_kit.as_deref() == Some(kit) {
                own_slots.insert((package.clone(), kit.to_owned()));
            }
            if let Some(route) = ext["presentation"]["route"].as_str() {
                portal_routes.insert((package.clone(), route.to_owned(), kit.to_owned()));
            }
        }
    }
    assert!(!portal.is_empty(), "no mfe.json under {}", root.display());

    let mut kits: BTreeSet<(String, String)> = BTreeSet::new();
    let mut kit_routes: BTreeSet<(String, String, String)> = BTreeSet::new();
    for kit in builtin_catalogue() {
        let m = crate::kit_registry::manifest::builtin_manifest(&kit.slug).unwrap();
        for s in m.screens {
            let package = s.mfe.unwrap_or_else(|| {
                panic!(
                    "builtin/{}.kit.json: screen `{}` names no `mfe`",
                    kit.slug, s.label
                )
            });
            kits.insert((package.clone(), kit.slug.clone()));
            if let Some(route) = s.route {
                kit_routes.insert((package, route, kit.slug.clone()));
            }
        }
    }

    let unlisted: Vec<_> = portal
        .difference(&kits)
        .filter(|pair| !own_slots.contains(*pair))
        .collect();
    assert!(
        unlisted.is_empty(),
        "(package, kit): an mfe.json gives the kit a screen its kit.json does not list: {unlisted:?}"
    );
    let unclaimed: Vec<_> = kits.difference(&portal).collect();
    assert!(
        unclaimed.is_empty(),
        "(package, kit): a kit.json lists a package whose mfe.json does not name the kit: \
         {unclaimed:?}"
    );
    let missing: Vec<_> = kit_routes.difference(&portal_routes).collect();
    assert!(
        missing.is_empty(),
        "(package, route, kit): a kit.json screen no mfe.json extension declares: {missing:?}"
    );
    let undeclared: Vec<_> = portal_routes.difference(&kit_routes).collect();
    assert!(
        undeclared.is_empty(),
        "(package, route, kit): an mfe.json extension no kit.json screen declares: {undeclared:?}"
    );
}
