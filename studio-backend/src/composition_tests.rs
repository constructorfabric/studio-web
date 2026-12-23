//! The composition switch (ADR-0079 §5): what the setting reads as, and what
//! a switched-off kit no longer brings.
//!
//! The switch's rules run on the fake kits (`kit_registry::testing`): their
//! editions, gears and project types stand in for the built-in kits'. What a
//! switched-off kit's gear and contributions do is checked on the gears this
//! build links, kit by kit, naming none: the assembly's checks, which pass
//! with any kit off or not linked.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Router;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use toolkit::api::OpenApiRegistryImpl;
use toolkit::client_hub::ClientHub;
use toolkit::registry::{DatabaseCap, RestApiCap};
use toolkit::{GearCtx, GearRegistry};
use uuid::Uuid;

use super::{
    Composition, EDITION_GLASSHOUSE, EDITION_STUDIO, EDITIONS, KitGear, edition_from_vendor,
    edition_kits, from_vendor, from_vendor_outside, gear_on, gears_off, kit_available,
    kit_editions, kit_of, kit_on, known_kits, with,
};
use crate::kit_registry::testing::{
    self as fx, BOARD, BOARD_GEAR, DEAL, DOCS, GLASS, GLASS_GEAR, GUARD, GUARD_GEAR, NOTES,
    NOTES_GEAR, SHARED, TOOLS, fake_kits, repository_kits,
};

fn vendor(kits: Value) -> Value {
    json!({ "kits": kits })
}

fn all_but(off: &[&str]) -> Composition {
    Composition::Only(
        known_kits()
            .into_iter()
            .filter(|k| !off.contains(&k.as_str()))
            .collect(),
    )
}

fn no_kits() -> Composition {
    Composition::Only(BTreeSet::new())
}

fn set_of(kits: &[&str]) -> BTreeSet<String> {
    kits.iter().map(|k| (*k).to_owned()).collect()
}

/// The fake Studio edition's kits: every fake kit but Glasshouse's own.
fn studio_kits() -> BTreeSet<String> {
    set_of(&fx::STUDIO_KITS)
}

struct NoConfig;
impl toolkit::config::ConfigProvider for NoConfig {
    fn get_gear_config(&self, _gear: &str) -> Option<&Value> {
        None
    }
}

/// The kit registry's claimed-route check, as a kit's own crate finds it on
/// the ClientHub (studio-kits publishes it at `init`): these tests count the
/// operations a gear mounts, not what the check refuses.
struct PassClaims;
impl studio_kit_ports::claims::RouteClaims for PassClaims {
    fn with_claimed_routes(&self, router: Router, _gear: &'static str) -> Router {
        router
    }
}

fn ctx(gear: &'static str) -> GearCtx {
    let hub = Arc::new(ClientHub::new());
    hub.register::<dyn studio_kit_ports::claims::RouteClaims>(Arc::new(PassClaims));
    GearCtx::new(
        gear,
        Uuid::nil(),
        Arc::new(NoConfig),
        hub,
        CancellationToken::new(),
    )
}

/// The operations gear `gear` registers through its REST capability; `None`
/// when it has none, or cannot register its routes before `init` (a gear
/// that mounts only what it initialised).
fn try_operations_of(registry: &GearRegistry, gear: &'static str) -> Option<usize> {
    let entry = registry.gears().iter().find(|e| e.name() == gear)?;
    let rest = entry.caps().query::<RestApiCap>()?;
    let openapi = OpenApiRegistryImpl::new();
    let _router = rest
        .register_rest(&ctx(gear), Router::new(), &openapi)
        .ok()?;
    Some(openapi.operation_specs.len())
}

/// The operations gear `gear` registers, through its REST capability.
fn operations_of(registry: &GearRegistry, gear: &'static str) -> usize {
    let entry = registry
        .gears()
        .iter()
        .find(|e| e.name() == gear)
        .unwrap_or_else(|| panic!("{gear} is not linked"));
    let rest = entry
        .caps()
        .query::<RestApiCap>()
        .unwrap_or_else(|| panic!("{gear} has no REST capability"));
    let openapi = OpenApiRegistryImpl::new();
    let _router = rest
        .register_rest(&ctx(gear), Router::new(), &openapi)
        .unwrap_or_else(|e| panic!("{gear} register_rest: {e:#}"));
    openapi.operation_specs.len()
}

// ── The switch's rules, on the fake kits ────────────────────────────────────

#[test]
fn no_setting_runs_every_studio_kit() {
    let _kits = fake_kits();
    let studio = Composition::Only(studio_kits());
    assert_eq!(from_vendor(None).unwrap(), studio);
    assert_eq!(from_vendor(Some(&json!({}))).unwrap(), studio);
    assert_eq!(
        from_vendor(Some(&vendor(json!({ "enabled": "all", "disabled": "" })))).unwrap(),
        studio
    );
    assert!(!studio.kit_on(GLASS));
    assert_eq!(studio.off(), [GLASS]);
    // A kit loaded at run time is not the switch's: it runs where installed.
    assert!(studio.kit_on("someone-elses-kit"));
    assert!(no_kits().kit_on("someone-elses-kit"));
    // Every kit of the edition, named, is the edition; a kit of another
    // edition cannot be named (#1222).
    let every: Vec<String> = studio_kits().into_iter().collect();
    assert_eq!(
        from_vendor(Some(&vendor(json!({ "enabled": every })))).unwrap(),
        studio
    );
    let known: Vec<String> = known_kits().into_iter().collect();
    assert!(from_vendor(Some(&vendor(json!({ "enabled": known })))).is_err());
    assert!(Composition::All.kit_on(BOARD));
    assert!(Composition::All.off().is_empty());
}

#[test]
fn disabled_takes_kits_out_as_a_list_or_a_string() {
    let _kits = fake_kits();
    for disabled in [json!([DOCS, DEAL]), json!(format!(" {DOCS}, {DEAL} "))] {
        let c = from_vendor(Some(&vendor(json!({ "disabled": disabled })))).unwrap();
        assert!(!c.kit_on(DOCS));
        assert!(!c.kit_on(DEAL));
        assert!(c.kit_on(NOTES));
        // Glasshouse's own kit is not Studio's edition.
        assert_eq!(c.off(), [DEAL, DOCS, GLASS]);
    }
}

#[test]
fn enabled_lists_the_only_kits_that_run() {
    let _kits = fake_kits();
    let c = from_vendor(Some(&vendor(json!({ "enabled": [NOTES] })))).unwrap();
    assert!(c.kit_on(NOTES));
    assert!(!c.kit_on(BOARD));
    let none = from_vendor(Some(&vendor(json!({ "enabled": "none" })))).unwrap();
    assert_eq!(none, no_kits());
    assert_eq!(none.off().len(), known_kits().len());
}

#[test]
fn every_kit_but_glasshouses_own_is_studios_so_no_edition_changes_nothing() {
    let _kits = fake_kits();
    assert_eq!(edition_kits(EDITION_STUDIO), studio_kits());
    assert_eq!(edition_from_vendor(None).unwrap(), EDITION_STUDIO);
    for kits in [
        json!({ "edition": "studio" }),
        json!({ "edition": "" }),
        json!({ "edition": " studio ", "enabled": "all" }),
    ] {
        assert_eq!(
            from_vendor(Some(&vendor(kits.clone()))).unwrap(),
            Composition::Only(studio_kits()),
            "{kits}"
        );
        assert_eq!(
            edition_from_vendor(Some(&vendor(kits))).unwrap(),
            EDITION_STUDIO
        );
    }
}

#[test]
fn an_edition_s_kits_are_its_file_s() {
    let _kits = fake_kits();
    assert_eq!(
        edition_kits(EDITION_GLASSHOUSE),
        set_of(&fx::GLASSHOUSE_KITS)
    );
    assert_eq!(kit_editions(NOTES), [EDITION_STUDIO, EDITION_GLASSHOUSE]);
    assert_eq!(kit_editions(GLASS), [EDITION_GLASSHOUSE]);
    assert_eq!(kit_editions(DEAL), [EDITION_STUDIO]);
}

/// The assembly's check: every kit this build links runs in an edition this
/// binary knows. The kits as the repository has them, since the core's
/// tests link none.
#[test]
fn every_built_in_kit_names_only_known_editions() {
    let _kits = repository_kits();
    for kit in known_kits() {
        let editions = kit_editions(&kit);
        assert!(!editions.is_empty(), "{kit} runs in no edition");
        for e in &editions {
            assert!(EDITIONS.contains(&e.as_str()), "{kit} names edition `{e}`");
        }
    }
}

#[test]
fn the_glasshouse_edition_runs_its_kits_only() {
    let _kits = fake_kits();
    let c = from_vendor(Some(&vendor(json!({ "edition": "glasshouse" })))).unwrap();
    for kit in fx::GLASSHOUSE_KITS {
        assert!(c.kit_on(kit), "{kit} must run in Glasshouse");
    }
    for kit in [SHARED, TOOLS, DEAL, DOCS] {
        assert!(!c.kit_on(kit), "{kit} is Studio's only");
    }
    // `all` is every kit of the edition; `disabled` still takes one out.
    let c2 = from_vendor(Some(&vendor(
        json!({ "edition": "glasshouse", "enabled": "all", "disabled": [BOARD] }),
    )))
    .unwrap();
    assert!(c2.kit_on(GLASS));
    assert!(!c2.kit_on(BOARD));
    assert!(!c2.kit_on(DOCS));
    // A list narrows the edition to its kits, the kits the edition requires
    // among them; it adds none from outside the edition (#1222,
    // `composition_editions_tests`).
    let c3 = from_vendor(Some(&vendor(
        json!({ "edition": "glasshouse", "enabled": [NOTES, GUARD] }),
    )))
    .unwrap();
    assert!(c3.kit_on(NOTES));
    assert!(!c3.kit_on(BOARD));
    assert!(!c3.kit_on(DOCS));
    // Without a kit the edition requires, it does not start.
    let err = from_vendor(Some(&vendor(
        json!({ "edition": "glasshouse", "enabled": [NOTES] }),
    )))
    .unwrap_err();
    assert!(err.to_string().contains(GUARD), "{err}");
}

#[test]
fn an_edition_no_build_has_fails_naming_it() {
    let _kits = fake_kits();
    let err = from_vendor(Some(&vendor(json!({ "edition": "glashouse" })))).unwrap_err();
    assert!(err.to_string().contains("glashouse"), "{err}");
    assert!(edition_from_vendor(Some(&vendor(json!({ "edition": "x" })))).is_err());
}

#[test]
fn a_slug_no_kit_has_fails_naming_it() {
    let _kits = fake_kits();
    let err = from_vendor(Some(&vendor(json!({ "disabled": ["fx-nots"] })))).unwrap_err();
    assert!(err.to_string().contains("fx-nots"), "{err}");
    let err = from_vendor(Some(&vendor(json!({ "enabeld": "all" })))).unwrap_err();
    assert!(err.to_string().contains("enabeld"), "{err:#}");
}

#[test]
fn a_kit_gear_belongs_to_the_kits_that_bring_it() {
    let _kits = fake_kits();
    assert_eq!(super::kits_of(NOTES_GEAR), [NOTES, SHARED]);
    assert_eq!(kit_of(NOTES_GEAR), Some(NOTES));
    assert_eq!(kit_of(BOARD_GEAR), Some(BOARD));
    assert_eq!(kit_of("studio-organizations"), None);
    // A kit with no gear of its own is known through its kit.json.
    assert!(super::kits_of(BOARD_GEAR).iter().all(|k| *k != TOOLS));
    assert_eq!(known_kits(), set_of(&fx::STANDARD));
}

#[test]
fn only_a_linked_kit_switched_off_is_unavailable() {
    let _kits = fake_kits();
    with(all_but(&[BOARD]), || {
        assert!(!kit_available(BOARD));
        assert!(kit_available(NOTES));
        assert!(kit_available("someone-elses-kit"));
    });
    with(no_kits(), || {
        assert!(known_kits().iter().all(|k| !kit_available(k)));
        assert!(kit_available("someone-elses-kit"));
    });
}

/// The gears a portal is told run nowhere here (`GET .../types` `gears_off`):
/// every kit gear with no kit, only the stopped kit's with one off, none with
/// every kit on.
#[test]
fn gears_off_names_the_stopped_kits_gears() {
    let _kits = fake_kits();
    let none = with(no_kits(), gears_off);
    assert_eq!(none, [BOARD_GEAR, GLASS_GEAR, GUARD_GEAR, NOTES_GEAR]);
    let one = with(all_but(&[BOARD]), gears_off);
    assert_eq!(one, [BOARD_GEAR]);
    assert!(with(all_but(&[]), gears_off).is_empty());
    // A gear two kits bring is off only with both off.
    assert!(with(all_but(&[SHARED]), gears_off).is_empty());
    assert_eq!(with(all_but(&[SHARED, NOTES]), gears_off), [NOTES_GEAR]);
    // A kit without a gear takes none with it.
    assert!(with(all_but(&[TOOLS]), gears_off).is_empty());
}

/// A switched-off kit's status steps and signals are hidden even where every
/// kit applies.
#[test]
fn a_switched_off_kit_shows_in_no_status() {
    use crate::organizations::status::Kits;
    let _kits = fake_kits();
    assert!(Kits::All.has(Some(NOTES)));
    with(all_but(&[NOTES]), || {
        assert!(!Kits::All.has(Some(NOTES)));
        assert!(Kits::All.has(Some(BOARD)));
        assert!(Kits::All.has(None));
    });
}

/// A project type is offered only where its kit runs: Glasshouse offers its
/// own kit's types and not Studio's, Studio the other way round.
#[test]
fn each_edition_offers_its_own_project_types() {
    let _kits = fake_kits();
    let types = || -> Vec<String> {
        crate::kit_registry::port::project_type_kits()
            .map(|k| k.slug)
            .collect()
    };
    let glasshouse = from_vendor(Some(&vendor(json!({ "edition": "glasshouse" })))).unwrap();
    assert_eq!(with(glasshouse.clone(), types), [GLASS]);
    // New project's list in Glasshouse: each type of the kit, in the
    // model's order.
    let names = || -> Vec<String> {
        crate::kit_registry::port::project_type_kits()
            .flat_map(|k| crate::kit_registry::port::types_of(&k, None, "builtin"))
            .map(|t| t.subtype.name)
            .collect()
    };
    assert_eq!(with(glasshouse, names), ["Work on glass", "Existing glass"]);
    let studio = from_vendor(None).unwrap();
    assert_eq!(with(studio, types), [DEAL]);
    // A type's next steps, as its kit.json says.
    let kit = crate::kit_registry::port::project_type_kit(GLASS).unwrap();
    let routes: Vec<&str> = kit
        .project_creation
        .as_ref()
        .unwrap()
        .next_steps
        .iter()
        .map(|n| n.route.as_str())
        .collect();
    assert_eq!(routes, ["/projects/sources", "/fx-notes"]);
    // Its second type (ADR-0073 Amendment 4): its own creation, with no
    // repository step.
    let existing = kit
        .project_subtypes()
        .into_iter()
        .find(|t| t.key == "fx-glass-existing")
        .expect("the second type");
    assert_eq!(existing.name, "Existing glass");
    assert_eq!(existing.creation_mode(), "modernize");
    for step in ["repository", "sources", "scaffold"] {
        assert!(!existing.creation_takes(step), "{step}");
    }
    let routes: Vec<&str> = existing
        .next_steps()
        .iter()
        .map(|n| n.route.as_str())
        .collect();
    assert_eq!(routes, ["/projects/sources"]);
    assert_eq!(existing.next_steps()[0].done_when.as_deref(), Some("repos"));
    // A kit's gear that claims no route refuses no project for lacking it.
    let claims = crate::kit_registry::port::builtin_gear_claims(GLASS_GEAR);
    assert!(!claims.is_empty(), "the gear stays its kit's");
    assert!(claims.iter().all(|c| c.routes.is_empty()), "{claims:?}");
}

/// A gear two kits bring runs where one of them is on, and is not marked as
/// written nowhere; what the off kit claims of it is its own.
#[test]
fn a_gear_an_on_kit_shares_with_an_off_kit_runs() {
    let _kits = fake_kits();
    let glasshouse = from_vendor(Some(&vendor(json!({ "edition": "glasshouse" })))).unwrap();
    assert!(!glasshouse.kit_on(SHARED));
    assert!(glasshouse.kit_on(NOTES));
    with(glasshouse, || {
        assert!(gear_on(NOTES_GEAR));
        assert!(!super::stands_down(NOTES_GEAR));
        assert!(!gears_off().contains(&NOTES_GEAR), "{:?}", gears_off());
        let claims = crate::kit_registry::port::Claims::builtin();
        let kit_of_tool = |tool: &str| claims.tool_claim(tool).map(|c| c.kit.clone());
        assert_eq!(kit_of_tool("fx_notes_plan").as_deref(), Some(SHARED));
        assert!(!kit_on(SHARED));
        assert_eq!(kit_of_tool("fx_notes_list").as_deref(), Some(NOTES));
        assert!(kit_on(NOTES));
    });
}

/// #1200: a linked kit whose `kit.json` `studio` range does not admit this
/// Studio (a kit crate taken at a tag built for another) does not run, even
/// where the setting names it; the others run as the setting says.
#[test]
fn a_linked_kit_built_for_another_studio_does_not_run() {
    let _kits = fake_kits();
    let outside = vec![DEAL.to_owned()];
    for section in [None, Some(json!({ "kits": { "enabled": [DEAL, NOTES] } }))] {
        let composition = from_vendor_outside(section.as_ref(), &outside).unwrap();
        assert!(!composition.kit_on(DEAL), "{section:?}");
        assert!(composition.off().contains(&DEAL.to_owned()));
        assert!(composition.kit_on(NOTES), "{section:?}");
    }
    // The fake kits are built for this Studio.
    assert!(crate::kit_registry::builtin_outside_studio_range().is_empty());
}

// ── The assembly's checks, on the kits this build links ─────────────────────

/// In this build every linked kit is built for this Studio.
#[test]
fn every_linked_kit_is_built_for_this_studio() {
    assert!(crate::kit_registry::builtin_outside_studio_range().is_empty());
}

/// Every kit gear registered names a kit this build knows, and a kit's
/// namesake gear (`studio-<slug>` in its `gears`) is registered for it.
#[test]
fn every_kit_gear_names_its_kit_and_the_kit_is_known() {
    let known = known_kits();
    for g in inventory::iter::<KitGear> {
        assert!(super::kits_of(g.gear).contains(&g.kit), "{}", g.gear);
        assert!(kit_of(g.gear).is_some(), "{}", g.gear);
        assert!(known.contains(g.kit), "{} is not a known kit", g.kit);
    }
    for (gear, kit) in crate::kit_registry::namesake_gears() {
        assert!(
            super::kits_of(gear).contains(&kit),
            "{kit} declares its gear {gear}, which does not register for it"
        );
    }
}

#[test]
fn every_registered_kit_gear_is_a_linked_gear() {
    let registry = GearRegistry::discover_and_build().unwrap();
    let linked: BTreeSet<&str> = registry.gears().iter().map(|e| e.name()).collect();
    for g in inventory::iter::<KitGear> {
        // The IDE kit's bridge gear is compiled only under its kit's own
        // feature (`studio_kit_ports::ide::IdeBridgeGear`); its registration
        // always is. With the feature (CI's), every gear is held to it.
        if !linked.contains(g.gear) && !crate::ide_bridge::compiled_in() {
            continue;
        }
        assert!(
            linked.contains(g.gear),
            "{} is registered for {} but not linked",
            g.gear,
            g.kit
        );
    }
}

#[test]
fn no_core_gear_depends_on_a_kit_gear() {
    let registry = GearRegistry::discover_and_build().unwrap();
    // `deps` name crates (`types_registry`), so compare in one spelling.
    let kit_crates: BTreeSet<String> = inventory::iter::<KitGear>
        .into_iter()
        .map(|g| g.gear.replace('-', "_"))
        .collect();
    for entry in registry.gears() {
        if kit_of(entry.name()).is_some() {
            continue;
        }
        for dep in entry.deps() {
            assert!(
                !kit_crates.contains(&dep.replace('-', "_")),
                "core gear {} depends on kit gear {dep}: with its kit off the core would not start",
                entry.name()
            );
        }
    }
}

/// The core with no kit at all: every kit gear stands down, mounts no route
/// and keeps no table, and every port answers with the core's contributions
/// alone — the core's MCP tools are still there.
#[test]
fn the_core_starts_with_no_kit() {
    let registry = GearRegistry::discover_and_build().unwrap();
    with(no_kits(), || {
        for entry in registry.gears() {
            let gear = entry.name();
            if kit_of(gear).is_none() {
                assert!(gear_on(gear), "core gear {gear} must start");
                continue;
            }
            assert!(super::stands_down(gear), "{gear} must not start");
            if entry.caps().has::<RestApiCap>() {
                assert_eq!(operations_of(&registry, gear), 0, "{gear} mounted routes");
            }
            if let Some(db) = entry.caps().query::<DatabaseCap>() {
                assert!(db.migrations().is_empty(), "{gear} keeps tables");
            }
        }

        let tools = crate::mcp::tools_by_gear();
        assert!(!tools.is_empty(), "the core's own MCP tools are gone");
        let claims = crate::kit_registry::port::Claims::builtin();
        for (gear, tool) in &tools {
            assert!(kit_of(gear).is_none(), "{gear} still offers {}", tool.name);
            assert!(
                claims.tool_claim(tool.name).is_none(),
                "{} is a kit's tool",
                tool.name
            );
        }
        for level in [
            crate::organizations::blocks::Level::Organization,
            crate::organizations::blocks::Level::Project,
        ] {
            for b in crate::organizations::blocks::registered(level) {
                // A kit this binary does not link (the blocks tests' own)
                // is not the switch's to govern.
                if !known_kits().contains(b.kit) {
                    continue;
                }
                assert!(
                    kit_of(b.gear).is_none() && !kit_on(b.kit),
                    "block {} stays",
                    b.id
                );
            }
        }
        for c in crate::organizations::status_port::registered() {
            assert!(kit_of(c.gear).is_none(), "status part of {} stays", c.gear);
        }
        for m in crate::organizations::metering_port::registered() {
            assert!(kit_of(m.gear).is_none(), "cost meter of {} stays", m.gear);
        }
        for s in crate::user_profile::port::sources() {
            assert!(kit_of(s.gear).is_none(), "inbox source {} stays", s.id);
        }
        for s in crate::user_profile::port::tool_sources() {
            assert!(kit_of(s.gear).is_none(), "inbox kind {} stays", s.kind);
        }
        assert!(crate::organizations::repository_metrics_port::registered().is_none());
    });
}

/// What every port holds from a gear, `(port, gear, name)`: MCP tools,
/// Overview blocks, cost meters, status parts, inbox sources and kinds.
fn contributions() -> BTreeSet<(&'static str, &'static str, String)> {
    let mut out = BTreeSet::new();
    for (gear, tool) in crate::mcp::tools_by_gear() {
        out.insert(("tool", gear, tool.name.to_owned()));
    }
    for level in [
        crate::organizations::blocks::Level::Organization,
        crate::organizations::blocks::Level::Project,
    ] {
        for b in crate::organizations::blocks::registered(level) {
            out.insert(("block", b.gear, format!("{}/{}", b.kit, b.id)));
        }
    }
    for m in crate::organizations::metering_port::registered() {
        out.insert(("meter", m.gear, String::new()));
    }
    for c in crate::organizations::status_port::registered() {
        out.insert(("status", c.gear, String::new()));
    }
    for s in crate::user_profile::port::sources() {
        out.insert(("inbox", s.gear, s.id.to_owned()));
    }
    for s in crate::user_profile::port::tool_sources() {
        out.insert(("inbox kind", s.gear, s.kind.to_owned()));
    }
    out
}

/// Each kit off, one at a time: a gear only that kit brings stops, mounts
/// nothing and leaves every port, while every other gear runs, keeps its
/// tables and its contributions; a gear the kit shares with an on kit keeps
/// running.
#[test]
fn each_kit_off_takes_its_gears_routes_and_contributions_out() {
    let registry = GearRegistry::discover_and_build().unwrap();
    let migrations = |gear: &str| -> usize {
        registry
            .gears()
            .iter()
            .filter(|e| e.name() == gear)
            .filter_map(|e| e.caps().query::<DatabaseCap>())
            .map(|db| db.migrations().len())
            .sum()
    };
    let every = with(all_but(&[]), || {
        let tables: Vec<(&'static str, usize)> = registry
            .gears()
            .iter()
            .map(|e| (e.name(), migrations(e.name())))
            .collect();
        (tables, contributions())
    });
    for kit in known_kits() {
        let only_this = |gear: &str| super::kits_of(gear) == [kit.as_str()];
        with(all_but(&[kit.as_str()]), || {
            for (gear, tables) in &every.0 {
                if only_this(gear) {
                    assert!(!gear_on(gear), "{gear} runs with {kit} off");
                    assert_eq!(
                        try_operations_of(&registry, gear).unwrap_or(0),
                        0,
                        "{gear} mounted routes with {kit} off"
                    );
                    assert_eq!(migrations(gear), 0, "{gear} keeps tables with {kit} off");
                } else {
                    assert!(gear_on(gear), "{gear} stops with {kit} off");
                    assert_eq!(
                        migrations(gear),
                        *tables,
                        "turning {kit} off changes {gear}'s tables"
                    );
                }
            }
            let left = contributions();
            for c in &every.1 {
                let claimed_by_kit = c.0 == "tool"
                    && crate::kit_registry::port::Claims::builtin()
                        .tool_claim(&c.2)
                        .is_some_and(|claim| claim.kit == kit);
                let block_of_kit = c.0 == "block" && c.2.starts_with(&format!("{kit}/"));
                let gone = only_this(c.1) || claimed_by_kit || block_of_kit;
                assert_eq!(
                    !left.contains(c),
                    gone,
                    "{c:?} with {kit} off: {}",
                    if gone { "stays" } else { "is gone" }
                );
            }
        });
    }
}

/// A kit gear that mounts routes with every kit on mounts none with its kit
/// off, unless another kit that brings it still runs (a gear two kits bring).
#[test]
fn a_kit_gear_mounts_its_routes_while_a_kit_that_brings_it_runs() {
    let registry = GearRegistry::discover_and_build().unwrap();
    for g in inventory::iter::<KitGear> {
        let on = with(all_but(&[]), || try_operations_of(&registry, g.gear)).unwrap_or(0);
        if on == 0 {
            continue;
        }
        let shared = super::kits_of(g.gear).len() > 1;
        let without = with(all_but(&[g.kit]), || {
            try_operations_of(&registry, g.gear).unwrap_or(0)
        });
        assert_eq!(
            without > 0,
            shared,
            "{} with {} off: {without} routes",
            g.gear,
            g.kit
        );
    }
}

/// A switched-off kit's step and signal no longer open its tab, unless a
/// running kit declares the same.
#[test]
fn a_switched_off_kit_s_parts_open_no_tab() {
    use crate::organizations::kit_parts::{ProjectKitParts, opens};
    let known = known_kits();
    for p in inventory::iter::<ProjectKitParts> {
        // A kit this binary does not link is not the switch's to govern.
        if !known.contains(p.kit) {
            continue;
        }
        for (id, _) in p.opens {
            let elsewhere = inventory::iter::<ProjectKitParts>
                .into_iter()
                .any(|q| q.kit != p.kit && q.opens.iter().any(|(i, _)| i == id));
            assert!(with(all_but(&[]), || opens(id)).is_some(), "{id}");
            if !elsewhere {
                assert_eq!(with(all_but(&[p.kit]), || opens(id)), None, "{id}");
            }
        }
    }
}

/// A kit's claimed tools leave MCP with it, whichever gear serves them; the
/// refusal says how to switch it on.
#[test]
fn a_switched_off_kit_loses_its_claimed_tools() {
    let claims = crate::kit_registry::port::Claims::builtin();
    let served: Vec<&'static str> = with(all_but(&[]), crate::mcp::tools)
        .iter()
        .map(|t| t.name)
        .collect();
    for kit in known_kits() {
        let names: Vec<&str> = with(all_but(&[kit.as_str()]), || {
            crate::mcp::tools().iter().map(|t| t.name).collect()
        });
        for tool in &served {
            let of_kit = claims.tool_claim(tool).is_some_and(|c| c.kit == kit);
            if of_kit {
                assert!(!names.contains(tool), "{tool} is {kit}'s");
            }
        }
    }
}

/// What a call that needs a switched-off kit is refused with says how to
/// switch it on.
#[test]
fn a_switched_off_kit_s_refusal_names_the_setting() {
    let _kits = fake_kits();
    let detail = with(all_but(&[TOOLS]), || {
        crate::kit_registry::port::KitRefusal::NotInstalled { kit: TOOLS.into() }.detail()
    });
    assert!(detail.contains("vendor.studio.kits"), "{detail}");
}
