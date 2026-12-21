//! The composition switch (ADR-0079 §5): what the setting reads as, and what
//! a switched-off kit no longer brings.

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

fn expected_gears() -> impl Iterator<Item = (&'static str, &'static str)> {
    KIT_GEARS
        .iter()
        .copied()
        .chain(crate::kit_registry::namesake_gears())
}

/// Explicit placements from ADR-0079 §7, including shared gears and plugins.
const KIT_GEARS: &[(&str, &str)] = &[
    ("studio-artifact-ingest", "project-git"),
    ("studio-git", "project-git"),
    ("studio-documents", "project-specs"),
    ("studio-spec-quality", "project-specs"),
    ("studio-spec-mapping", "spec-mapping"),
    // Its capabilities and requirements are Project model's (its tools).
    ("studio-spec-mapping", "project-domain-model"),
    ("studio-spec-graph", "spec-graph"),
    ("studio-vendor-code", "vendor-code"),
    ("studio-dependency-map", "dependency-map"),
    ("studio-environments", "delivery"),
    ("kubernetes-connector-plugin", "delivery"),
    ("gitea-connector-plugin", "gitea"),
    ("research-connector-plugin", "constructor-research"),
    ("studio-product", "project-product"),
    ("studio-components-catalog", "components"),
    ("studio-reports", "org-reports"),
    ("studio-usage", "org-costs"),
    ("studio-quotas", "quotas"),
    ("studio-insight", "insight"),
    ("studio-llm-proxy", "assistant"),
    ("anthropic-connector-plugin", "assistant"),
    ("openai-connector-plugin", "assistant"),
    ("llm-gateway-connector-plugin", "assistant"),
    ("openai-gateway-connector-plugin", "assistant"),
    ("studio-theia", "ide"),
    // The audit's store and the recorder its guarantee needs (ADR-0092).
    ("studio-audit", "audit"),
];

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

#[test]
fn no_setting_runs_every_studio_kit() {
    let studio = Composition::Only(studio_kits());
    assert_eq!(from_vendor(None).unwrap(), studio);
    assert_eq!(from_vendor(Some(&json!({}))).unwrap(), studio);
    assert_eq!(
        from_vendor(Some(&vendor(json!({ "enabled": "all", "disabled": "" })))).unwrap(),
        studio
    );
    assert!(!studio.kit_on("vendor-code"));
    assert_eq!(studio.off(), ["vendor-code"]);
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
    assert!(Composition::All.kit_on("org-reports"));
    assert!(Composition::All.off().is_empty());
}

#[test]
fn disabled_takes_kits_out_as_a_list_or_a_string() {
    for disabled in [
        json!(["org-reports", "org-costs"]),
        json!(" org-reports, org-costs "),
    ] {
        let c = from_vendor(Some(&vendor(json!({ "disabled": disabled })))).unwrap();
        assert!(!c.kit_on("org-reports"));
        assert!(!c.kit_on("org-costs"));
        assert!(c.kit_on("project-specs"));
        assert_eq!(
            c.off(),
            // Glasshouse's own kit is not Studio's edition.
            vec![
                "org-costs".to_owned(),
                "org-reports".to_owned(),
                "vendor-code".to_owned()
            ]
        );
    }
}

#[test]
fn enabled_lists_the_only_kits_that_run() {
    let c = from_vendor(Some(&vendor(json!({ "enabled": ["project-specs"] })))).unwrap();
    assert!(c.kit_on("project-specs"));
    assert!(!c.kit_on("org-reports"));
    let none = from_vendor(Some(&vendor(json!({ "enabled": "none" })))).unwrap();
    assert_eq!(none, no_kits());
    assert_eq!(none.off().len(), known_kits().len());
}

/// The built-in kits that run in Glasshouse (`docs/glasshouse-plan.md`,
/// "Editions"): the demo's -- a company's project on its vendor's code,
/// its specs, domain model and spec graph, the IDE, builds and deploys.
const GLASSHOUSE_KITS: [&str; 13] = [
    "assistant",
    // The audit trail Glasshouse guarantees (ADR-0092).
    "audit",
    "delivery",
    // A project's map from its own repositories (#1220): an existing
    // product's repositories, and the vendor's code a company works on.
    "dependency-map",
    // The installation's own Git, where a vendor's snapshots land (ADR-0090).
    "gitea",
    "ide",
    "org-costs",
    "project-domain-model",
    "project-git",
    "project-specs",
    "project-tests",
    "spec-graph",
    "vendor-code",
];

/// The built-in kits only Glasshouse runs.
const GLASSHOUSE_ONLY: [&str; 1] = ["vendor-code"];

/// Every kit but Glasshouse's own: what Studio runs.
fn studio_kits() -> BTreeSet<String> {
    known_kits()
        .into_iter()
        .filter(|k| !GLASSHOUSE_ONLY.contains(&k.as_str()))
        .collect()
}

#[test]
fn every_kit_but_glasshouses_own_is_studios_so_no_edition_changes_nothing() {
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
fn every_built_in_kit_names_only_known_editions() {
    for kit in known_kits() {
        let editions = kit_editions(&kit);
        assert!(!editions.is_empty(), "{kit} runs in no edition");
        for e in &editions {
            assert!(EDITIONS.contains(&e.as_str()), "{kit} names edition `{e}`");
        }
    }
    let glasshouse = edition_kits(EDITION_GLASSHOUSE);
    let expected: BTreeSet<String> = GLASSHOUSE_KITS.iter().map(|k| (*k).to_owned()).collect();
    assert_eq!(glasshouse, expected);
}

#[test]
fn the_glasshouse_edition_runs_its_kits_only() {
    let c = from_vendor(Some(&vendor(json!({ "edition": "glasshouse" })))).unwrap();
    for kit in GLASSHOUSE_KITS {
        assert!(c.kit_on(kit), "{kit} must run in Glasshouse");
    }
    for kit in [
        "org-reports",
        "spec-mapping",
        "gears-matcher",
        "project-product",
    ] {
        assert!(!c.kit_on(kit), "{kit} is Studio's only");
    }
    // `all` is every kit of the edition; `disabled` still takes one out.
    let c2 = from_vendor(Some(&vendor(
        json!({ "edition": "glasshouse", "enabled": "all", "disabled": ["org-costs"] }),
    )))
    .unwrap();
    assert!(c2.kit_on("ide"));
    assert!(!c2.kit_on("org-costs"));
    assert!(!c2.kit_on("org-reports"));
    // A list narrows the edition to its kits, the kits the edition requires
    // among them; it adds none from outside the edition (#1222,
    // `composition_editions_tests`).
    let c3 = from_vendor(Some(&vendor(
        json!({ "edition": "glasshouse", "enabled": ["ide", "assistant", "audit"] }),
    )))
    .unwrap();
    assert!(c3.kit_on("ide"));
    assert!(!c3.kit_on("delivery"));
    assert!(!c3.kit_on("org-reports"));
}

#[test]
fn an_edition_no_build_has_fails_naming_it() {
    let err = from_vendor(Some(&vendor(json!({ "edition": "glashouse" })))).unwrap_err();
    assert!(err.to_string().contains("glashouse"), "{err}");
    assert!(edition_from_vendor(Some(&vendor(json!({ "edition": "x" })))).is_err());
}

#[test]
fn a_slug_no_kit_has_fails_naming_it() {
    let err = from_vendor(Some(&vendor(json!({ "disabled": ["org-reprots"] })))).unwrap_err();
    assert!(err.to_string().contains("org-reprots"), "{err}");
    let err = from_vendor(Some(&vendor(json!({ "enabeld": "all" })))).unwrap_err();
    assert!(err.to_string().contains("enabeld"), "{err:#}");
}

#[test]
fn every_kit_gear_names_its_kit_and_the_kit_is_known() {
    let known = known_kits();
    for (gear, kit) in expected_gears() {
        assert!(super::kits_of(gear).contains(&kit), "{gear}");
        assert!(kit_of(gear).is_some(), "{gear}");
        assert!(known.contains(kit), "{kit} is not a known kit");
    }
    let registered: BTreeSet<&str> = inventory::iter::<KitGear>
        .into_iter()
        .map(|g| g.gear)
        .collect();
    let listed: BTreeSet<&str> = expected_gears().map(|(g, _)| g).collect();
    assert_eq!(
        registered, listed,
        "registered kit gears differ from the expected placements"
    );
}

#[test]
fn every_registered_kit_gear_is_a_linked_gear() {
    let registry = GearRegistry::discover_and_build().unwrap();
    let linked: BTreeSet<&str> = registry.gears().iter().map(|e| e.name()).collect();
    for g in inventory::iter::<KitGear> {
        // The IDE kit's bridge gear is compiled only under its kit's own
        // feature; its registration always is.
        if g.gear == "studio-theia" && !crate::ide_bridge::compiled_in() {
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
    let kit_crates: BTreeSet<String> = expected_gears().map(|(g, _)| g.replace('-', "_")).collect();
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

/// One kit off: its gear mounts nothing while the same gear with the kit on
/// does, and its tools, block and meter leave the ports.
#[test]
fn one_kit_off_takes_its_routes_and_contributions_out() {
    let registry = GearRegistry::discover_and_build().unwrap();
    let on = operations_of(&registry, "studio-spec-mapping");
    assert!(
        on > 0,
        "studio-spec-mapping registers routes with its kit on"
    );
    // Spec mapping and Project model both bring it: off with both.
    assert!(with(all_but(&["spec-mapping"]), || gear_on(
        "studio-spec-mapping"
    )));
    let off = with(all_but(&["spec-mapping", "project-domain-model"]), || {
        assert!(!gear_on("studio-spec-mapping"));
        assert!(
            gear_on("studio-documents"),
            "another kit's gear keeps running"
        );
        operations_of(&registry, "studio-spec-mapping")
    });
    assert_eq!(
        off, 0,
        "studio-spec-mapping mounted routes with its kit off"
    );

    let has_usage = || {
        let tools = crate::mcp::tools_by_gear()
            .iter()
            .any(|(g, _)| *g == "studio-usage");
        let block = crate::organizations::blocks::registered(
            crate::organizations::blocks::Level::Organization,
        )
        .iter()
        .any(|b| b.gear == "studio-usage");
        let meter = crate::organizations::metering_port::registered()
            .iter()
            .any(|m| m.gear == "studio-usage");
        (tools, block, meter)
    };
    let (_, block, meter) = has_usage();
    assert!(
        block && meter,
        "org-costs contributes a block and a meter when on"
    );
    assert_eq!(
        with(all_but(&["org-costs"]), has_usage),
        (false, false, false)
    );
    let migrations = with(all_but(&["org-costs"]), || {
        registry
            .gears()
            .iter()
            .filter(|e| e.name() == "studio-environments")
            .filter_map(|e| e.caps().query::<DatabaseCap>())
            .map(|db| db.migrations().len())
            .sum::<usize>()
    });
    assert!(
        migrations > 0,
        "turning org-costs off leaves delivery's tables alone"
    );
}

/// A kit with no gear of its own (Gears matcher, in studio-product) loses
/// the tools it claims, and what it claims is refused.
#[test]
fn a_kit_without_a_gear_loses_its_claimed_tools() {
    let claims = crate::kit_registry::port::Claims::builtin();
    let claimed = |name: &str| {
        claims
            .tool_claim(name)
            .is_some_and(|c| c.kit == "gears-matcher")
    };
    assert!(crate::mcp::tools().iter().any(|t| claimed(t.name)));
    with(all_but(&["gears-matcher"]), || {
        assert!(gear_on("studio-product"), "the product gear keeps running");
        assert!(!crate::mcp::tools().iter().any(|t| claimed(t.name)));
        let detail = crate::kit_registry::port::KitRefusal::NotInstalled {
            kit: "gears-matcher".into(),
        }
        .detail();
        assert!(detail.contains("vendor.studio.kits"), "{detail}");
    });
}

/// A switched-off kit's status steps and signals are hidden even where every
/// kit applies, and a signal another kit's tab opens falls back.
#[test]
fn a_switched_off_kit_shows_in_no_status() {
    use crate::organizations::status::Kits;
    assert!(Kits::All.has(Some("project-product")));
    assert_eq!(
        crate::organizations::kit_parts::opens("kind"),
        Some("components")
    );
    with(all_but(&["project-product", "ide"]), || {
        assert!(!Kits::All.has(Some("project-product")));
        assert!(Kits::All.has(None));
        assert_eq!(crate::organizations::kit_parts::opens("kind"), None);
        assert_eq!(crate::organizations::kit_parts::opens("threads-me"), None);
    });
}

#[test]
fn only_a_linked_kit_switched_off_is_unavailable() {
    with(all_but(&["org-reports"]), || {
        assert!(!kit_available("org-reports"));
        assert!(kit_available("org-costs"));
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
    let none = with(no_kits(), gears_off);
    assert!(none.contains(&"studio-artifact-ingest"), "{none:?}");
    assert!(none.contains(&"studio-spec-mapping"), "{none:?}");
    let one = with(all_but(&["org-reports"]), gears_off);
    assert_eq!(one, ["studio-reports"]);
    assert!(with(all_but(&[]), gears_off).is_empty());
    // A gear two kits bring is off only with both off.
    assert!(with(all_but(&["spec-mapping"]), gears_off).is_empty());
    assert_eq!(
        with(
            all_but(&["spec-mapping", "project-domain-model"]),
            gears_off
        ),
        ["studio-spec-mapping"]
    );
}

/// A project type is offered only where its kit runs: Glasshouse offers its
/// Vendor code types (Work on vendor code, Existing product) and no Gears,
/// Research or M&A one; Studio the other way round.
#[test]
fn each_edition_offers_its_own_project_types() {
    let types = || -> Vec<String> {
        crate::kit_registry::port::project_type_kits()
            .map(|k| k.slug)
            .collect()
    };
    let glasshouse = from_vendor(Some(&vendor(json!({ "edition": "glasshouse" })))).unwrap();
    assert_eq!(with(glasshouse.clone(), types), ["vendor-code"]);
    // New project's list in Glasshouse: each type of the kit, in the
    // model's order.
    let names = || -> Vec<String> {
        crate::kit_registry::port::project_type_kits()
            .flat_map(|k| crate::kit_registry::port::types_of(&k, None, "builtin"))
            .map(|t| t.subtype.name)
            .collect()
    };
    assert_eq!(
        with(glasshouse, names),
        ["Work on vendor code", "Existing product"]
    );
    let studio = from_vendor(None).unwrap();
    assert_eq!(
        with(studio, types),
        ["gears-project", "constructor-research", "mna"]
    );
    // What a Vendor code project's next steps open runs in Glasshouse.
    let kit = crate::kit_registry::port::project_type_kit("vendor-code").unwrap();
    let routes: Vec<&str> = kit
        .project_creation
        .as_ref()
        .unwrap()
        .next_steps
        .iter()
        .map(|n| n.route.as_str())
        .collect();
    assert_eq!(
        routes,
        [
            "/projects/sources",
            "/projects/specs",
            "/domain-model",
            "/space",
            "/releases"
        ]
    );
    // Its second type, Existing product (ADR-0073 Amendment 4): a plain
    // create with no repository step; connecting the product's repositories
    // is its first next step, then specs, the domain model and the IDE.
    let product = kit
        .project_subtypes()
        .into_iter()
        .find(|t| t.key == "existing-product")
        .expect("Existing product");
    assert_eq!(product.name, "Existing product");
    assert_eq!(product.creation_mode(), "modernize");
    for step in ["repository", "sources", "scaffold"] {
        assert!(!product.creation_takes(step), "{step}");
    }
    let routes: Vec<&str> = product
        .next_steps()
        .iter()
        .map(|n| n.route.as_str())
        .collect();
    assert_eq!(
        routes,
        [
            "/projects/sources",
            "/projects/specs",
            "/domain-model",
            "/space"
        ]
    );
    assert_eq!(product.next_steps()[0].done_when.as_deref(), Some("repos"));
    // Sharing is the vendor organization's, not the kit's (ADR-0073
    // Amendment 4): the snapshot route is claimed by no kit, so no project
    // is refused `KIT_NOT_INSTALLED` for lacking Vendor code (a Gears or any
    // other project of a vendor shares too); only the vendor flag decides.
    let claims = crate::kit_registry::port::builtin_gear_claims("studio-vendor-code");
    assert!(!claims.is_empty(), "the gear stays Vendor code's");
    assert!(claims.iter().all(|c| c.routes.is_empty()), "{claims:?}");
}

/// The Glasshouse edition runs Project model without Spec mapping: the gear
/// both bring (studio-spec-mapping) starts, mounts its routes and serves
/// Project model's tools; what Spec mapping claims of it (the plan's tools)
/// is gone, and nothing it holds is marked as written nowhere.
#[test]
fn glasshouse_runs_a_gear_project_model_shares_with_spec_mapping() {
    let registry = GearRegistry::discover_and_build().unwrap();
    let glasshouse = from_vendor(Some(&vendor(json!({ "edition": "glasshouse" })))).unwrap();
    assert!(!glasshouse.kit_on("spec-mapping"));
    assert!(glasshouse.kit_on("project-domain-model"));
    assert_eq!(
        super::kits_of("studio-spec-mapping"),
        ["project-domain-model", "spec-mapping"]
    );
    with(glasshouse, || {
        assert!(gear_on("studio-spec-mapping"));
        assert!(!super::stands_down("studio-spec-mapping"));
        assert!(
            !gears_off().contains(&"studio-spec-mapping"),
            "a gear an on kit shares is not off: {:?}",
            gears_off()
        );
        assert!(
            operations_of(&registry, "studio-spec-mapping") > 0,
            "studio-spec-mapping mounted no route in Glasshouse"
        );
        let tools: Vec<&str> = crate::mcp::tools().iter().map(|t| t.name).collect();
        for kept in ["project_capabilities", "project_requirements"] {
            assert!(
                tools.contains(&kept),
                "{kept} is Project model's: {tools:?}"
            );
        }
        for gone in ["project_plan", "project_findings"] {
            assert!(!tools.contains(&gone), "{gone} is Spec mapping's");
        }
        // Spec mapping's own gears stay off with its kit where nothing
        // else brings them; the spec graph's runs.
        assert!(gear_on("studio-spec-graph"));
        assert!(gear_on("studio-documents") && gear_on("studio-artifact-ingest"));
        // studio-product is off with Project product: Vendor code no longer
        // brings it (#1199). The components catalogue stays off too.
        assert!(!gear_on("studio-product"));
        assert!(!gear_on("studio-components-catalog"));
    });
}

/// Vendor code is self-contained (#1199): no core gear starts for it, and a
/// deployment with `vendor-code` on and `project-product` off still builds a
/// vendor-code project -- the delivery gear and the core gear that answers
/// the project's repository (`project_sources::ProjectRepository`) run, while
/// studio-product does not.
#[test]
fn vendor_code_builds_without_project_product() {
    for (gear, kits) in [
        ("studio-product", super::kits_of("studio-product")),
        ("studio-environments", super::kits_of("studio-environments")),
        ("studio-theia", super::kits_of("studio-theia")),
    ] {
        assert!(
            !kits.contains(&"vendor-code"),
            "{gear} registers for the vendor-code kit: {kits:?}"
        );
    }
    // Vendor code is Glasshouse's; the edition requires `assistant` (#1222)
    // and `audit` (ADR-0092).
    let only = from_vendor(Some(&vendor(json!({
        "edition": "glasshouse",
        "enabled": ["assistant", "audit", "vendor-code", "delivery", "project-git"]
    }))))
    .unwrap();
    assert!(only.kit_on("vendor-code") && !only.kit_on("project-product"));
    with(only, || {
        assert!(gear_on("studio-vendor-code"));
        assert!(
            gear_on("studio-environments"),
            "the build is the delivery kit's"
        );
        assert!(!gear_on("studio-product"), "Project product is off");
        // The repository port's publisher is the core's: no kit claims it.
        assert!(super::kits_of("studio-organizations").is_empty());
        assert!(gear_on("studio-organizations"));
    });
}

/// #1200: a linked kit whose `kit.json` `studio` range does not admit this
/// Studio (a kit crate taken at a tag built for another) does not run, even
/// where the setting names it; the others run as the setting says.
#[test]
fn a_linked_kit_built_for_another_studio_does_not_run() {
    let outside = vec!["mna".to_owned()];
    for section in [
        None,
        Some(json!({ "kits": { "enabled": ["mna", "project-git"] } })),
    ] {
        let composition = from_vendor_outside(section.as_ref(), &outside).unwrap();
        assert!(!composition.kit_on("mna"), "{section:?}");
        assert!(composition.off().contains(&"mna".to_owned()));
        assert!(composition.kit_on("project-git"), "{section:?}");
    }
    // In this build every linked kit is built for this Studio.
    assert!(crate::kit_registry::builtin_outside_studio_range().is_empty());
}

/// Glasshouse (a vendor's code never leaves): Claude Code gets the specs, the
/// findings, the domain model and the ship tools; no tool that answers a file
/// of the repository (the product description, a gear's GDL) is served.
#[test]
fn glasshouse_serves_specs_domain_model_and_shipping_but_no_repository_file() {
    let glasshouse = from_vendor(Some(&json!({ "kits": { "edition": "glasshouse" } }))).unwrap();
    let names: Vec<&str> = with(glasshouse, || {
        crate::mcp::tools().iter().map(|t| t.name).collect()
    });
    for kept in [
        // The Studio domain model (the shell's).
        "domain_model_types",
        "domain_type",
        "domain_model_query",
        // Project model (project-domain-model).
        "project_capabilities",
        "project_requirements",
        "project_domain_model_issues",
        "project_domain_model_readiness",
        "project_domain_model_facts",
        "project_domain_model_build",
        "project_domain_model_build_status",
        "project_domain_model_coverage",
        "project_domain_model_doc_quality",
        "project_domain_model_fact_review",
        "project_domain_model_finding_decide",
        // Specs (project-specs) and the spec graph (spec-graph).
        "spec_check",
        "spec_check_result",
        "review_requests",
        "review_verdict",
        "spec_graph_check",
        "spec_graph_findings",
        "spec_graph_search",
        // Shipping (delivery).
        "project_build_start",
        "project_build_status",
        "project_deploy",
        "project_deployment_status",
        "deploy_targets",
    ] {
        assert!(names.contains(&kept), "{kept} is not served in Glasshouse");
    }
    for gone in [
        "gdl_file",
        "product_description",
        "product_description_revision",
        "product_description_revisions",
        "product_description_outline",
        "project_findings",
        "project_plan",
    ] {
        assert!(!names.contains(&gone), "{gone} is served in Glasshouse");
    }
}
