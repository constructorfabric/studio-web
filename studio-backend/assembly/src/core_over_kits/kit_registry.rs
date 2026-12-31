//! The kit registry's checks of what the kits' crates register, over the
//! kits this binary links: the core's tests run them on fake kits.

use std::collections::BTreeSet;

use cf_studio_backend::assembly_tests::declared::CORE_API_DOMAINS;
use cf_studio_backend::assembly_tests::requires_reads;
use studio_kit_ports::composition::{KitGear, linked_kits};

/// The linked kits' `kit.json`, read.
fn linked() -> Vec<serde_json::Value> {
    linked_kits()
        .map(|json| serde_json::from_str(json).expect("a kit.json"))
        .collect()
}

/// Every source of Studio's own a gear of this build registers is declared,
/// as a `studio` source, by the built-in kit that turns it on (ADR-0070 §7).
#[test]
fn every_registered_studio_source_is_a_built_in_kit_s() {
    let declared: BTreeSet<String> = linked()
        .iter()
        .flat_map(|kit| kit["inbox"].as_array().cloned().unwrap_or_default())
        .filter(|source| source["kind"] == "studio")
        .filter_map(|source| source["id"].as_str().map(str::to_owned))
        .collect();
    let registered: Vec<_> = studio_kit_ports::inbox::sources().collect();
    assert!(
        !registered.is_empty(),
        "no linked gear registers an Inbox source"
    );
    for source in registered {
        assert!(
            declared.contains(source.id),
            "{} (registered by {}) is no built-in kit's `studio` source",
            source.id,
            source.gear
        );
    }
}

/// Each kit gear is a built-in kit's, and none is a domain of the core's.
#[test]
fn every_kit_gear_is_a_built_in_kit_s_and_none_is_the_core_s() {
    let kits: BTreeSet<String> = linked()
        .iter()
        .filter_map(|kit| kit["slug"].as_str().map(str::to_owned))
        .collect();
    let gears: Vec<&KitGear> = inventory::iter::<KitGear>.into_iter().collect();
    assert!(!gears.is_empty(), "no linked kit registers a gear");
    for g in gears {
        assert!(
            kits.contains(g.kit),
            "`{}`'s kit `{}` is no built-in kit",
            g.gear,
            g.kit
        );
        assert!(
            !CORE_API_DOMAINS.contains(&g.gear),
            "`{}` is both the core's and `{}`'s",
            g.gear,
            g.kit
        );
    }
}

/// The reviewed exceptions to "a kit requires every kit whose gear it reads
/// or claims" (ADR-0071 §5) over the kits of this repository.
const REQUIRES_ALLOWLIST: &str = include_str!("requires_allowlist.txt");

#[test]
fn a_kit_requires_every_kit_whose_gear_it_reads_or_claims() {
    let new = requires_reads::unlisted(REQUIRES_ALLOWLIST);
    assert!(
        new.is_empty(),
        "kits read or claim another kit's gear without requiring that kit: {new:#?}. \
         Add the kit to `requires` (ADR-0071 §5), or read it through the model's `/query`."
    );
}

#[test]
fn the_requires_allowlist_only_lists_pairs_still_undeclared() {
    let gone = requires_reads::stale(REQUIRES_ALLOWLIST);
    assert!(
        gone.is_empty(),
        "requires_allowlist.txt lists pairs that are declared or no longer read: {gone:?}. \
         Remove those lines."
    );
}

/// Guard against a scan that sees no linked kit passing both checks above.
#[test]
fn the_requires_check_judges_the_linked_kits() {
    assert!(
        requires_reads::judged_count(REQUIRES_ALLOWLIST) > 0,
        "the assembly links the kits the allowlist names, so it judges their pairs"
    );
}

#[test]
fn the_linked_kits_requires_have_no_cycle() {
    let cycles = requires_reads::cycles();
    assert!(cycles.is_empty(), "requires closes a cycle: {cycles:?}");
}

/// The kit gears each kit crate registers (ADR-0079 §7): the gears the core's
/// composition switch starts and stops with a kit, crate by crate. Each crate
/// held its own copy of this check beside its registrations; this binary
/// links them all, so one table holds every crate's list, and a row a crate
/// adds, drops or moves to another kit fails here.
const KIT_GEARS_BY_CRATE: &[(&str, &[(&str, &str)])] = &[
    (
        "assistant-kit",
        &[
            ("anthropic-connector-plugin", "assistant"),
            ("llm-gateway-connector-plugin", "assistant"),
            ("openai-connector-plugin", "assistant"),
            ("openai-gateway-connector-plugin", "assistant"),
            ("studio-llm-proxy", "assistant"),
        ],
    ),
    (
        "audit-kit",
        &[
            ("siem-connector-plugin", "audit"),
            (audit_kit::GEAR, "audit"),
        ],
    ),
    (
        "components-kit",
        &[("studio-components-catalog", "components")],
    ),
    (
        "constructor-research-kit",
        &[("research-connector-plugin", constructor_research_kit::KIT)],
    ),
    (
        "delivery-kit",
        &[
            ("kubernetes-connector-plugin", "delivery"),
            ("registry-connector-plugin", "delivery"),
            ("studio-environments", "delivery"),
        ],
    ),
    (
        "dependency-map-kit",
        &[("studio-dependency-map", "dependency-map")],
    ),
    (
        "gitea-kit",
        &[
            ("gitea-connector-plugin", gitea_kit::KIT),
            ("studio-gitea", gitea_kit::KIT),
        ],
    ),
    ("ide-kit", &[("studio-theia", "ide")]),
    ("insight-kit", &[("studio-insight", "insight")]),
    ("org-costs-kit", &[("studio-usage", "org-costs")]),
    ("org-reports-kit", &[("studio-reports", "org-reports")]),
    (
        "project-git-kit",
        &[
            ("studio-artifact-ingest", "project-git"),
            ("studio-git", "project-git"),
        ],
    ),
    (
        "project-product-kit",
        &[
            ("assembly-service-connector-plugin", "project-product"),
            ("studio-product", "project-product"),
        ],
    ),
    (
        "project-specs-kit",
        &[
            ("studio-documents", "project-specs"),
            ("studio-spec-quality", "project-specs"),
        ],
    ),
    ("quotas-kit", &[(quotas_kit::GEAR, quotas_kit::QUOTAS_KIT)]),
    ("spec-graph-kit", &[("studio-spec-graph", "spec-graph")]),
    (
        "spec-mapping-kit",
        &[
            ("studio-spec-mapping", "project-domain-model"),
            ("studio-spec-mapping", "spec-mapping"),
        ],
    ),
    ("vendor-code-kit", &[("studio-vendor-code", "vendor-code")]),
];

#[test]
fn the_kit_crates_register_exactly_their_kit_gears() {
    let mut registered: Vec<(&str, &str)> = inventory::iter::<KitGear>
        .into_iter()
        .map(|g| (g.gear, g.kit))
        .collect();
    registered.sort_unstable();
    let mut expected: Vec<(&str, &str)> = KIT_GEARS_BY_CRATE
        .iter()
        .flat_map(|(_, rows)| rows.iter().copied())
        .collect();
    expected.sort_unstable();
    assert_eq!(
        registered, expected,
        "the kit gears this binary's kit crates register are not KIT_GEARS_BY_CRATE's: \
         a crate that adds, drops or moves a registration updates its line here"
    );
}

/// What ADR-0071 §6 gives each kit, held to its own `kit.json`: the types
/// and MCP tools its gears' claims must name. `(kit directory, types, tools)`.
const ADR_CLAIMS: &[(&str, &[&str], &[&str])] = &[
    ("components", &["gear"], &[]),
    ("constructor-research", &[], &["research_projects"]),
    (
        "delivery",
        &["deployment-environment", "deployment", "product-build"],
        &["deploy_request"],
    ),
    ("org-costs", &["budget", "model-price"], &[]),
    ("org-reports", &["report-source"], &[]),
    ("project-git", &["work-item", "comment"], &[]),
    (
        "project-lifecycle",
        &["delivery-scope", "project-type"],
        &["project_phases"],
    ),
    ("project-product", &["project-product"], &[]),
    ("project-specs", &["studio-document"], &[]),
    ("spec-mapping", &["mapping-decision"], &[]),
];

#[test]
fn each_kit_json_claims_what_the_adr_gives_its_kit() {
    let kits = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kits");
    for (dir, types, tools) in ADR_CLAIMS {
        let path = kits.join(dir).join("kit.json");
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let kit: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let claimed = |key: &str| -> Vec<String> {
            kit["gears"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g[key].as_array().into_iter().flatten())
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let claimed_types = claimed("types");
        for t in *types {
            assert!(
                claimed_types.iter().any(|x| x == t),
                "{dir}: the type `{t}`: {claimed_types:?}"
            );
        }
        let claimed_tools = claimed("mcp_tools");
        for t in *tools {
            assert!(
                claimed_tools.iter().any(|x| x == t),
                "{dir}: the tool `{t}`: {claimed_tools:?}"
            );
        }
    }
}
