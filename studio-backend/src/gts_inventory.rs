//! Every GTS document this assembly registers, built offline.
//!
//! # Why this exists
//!
//! A GTS document is validated where it is registered, at boot, and nowhere
//! else. A segment with the wrong token count, a derived type that forgot to
//! compose its family, a type the code names but the deployment profile does
//! not declare — each of those surfaces as `post-init failed for gear …` on a
//! pod (CrashLoopBackOff in a cluster), never as a red check on the pull
//! request that introduced it. That has happened repeatedly: see
//! `docs/upstream/gears-rust-issues.md` §1 (the registry reports a bare "Request
//! validation failed"), `docs/inbox/graph-storage-handover.md` §4 (ten free-form
//! types refused at once by gts 0.12) and `src/connectors/gts.rs`
//! (`cf.studio.connections.v1` — four name tokens where the grammar wants
//! five).
//!
//! This module rebuilds the same documents from the code alone — no registry,
//! no database, no config file, no HTTP listener — so that:
//!
//! * `studio-backend gts-types` can print them, and
//! * the tests below can assert offline what a registry would otherwise
//!   discover at 3am.
//!
//! `docs/gts-types.json` is the committed snapshot. When a type legitimately
//! changes, regenerate it with
//!
//! ```text
//! cargo run --quiet -- gts-types > docs/gts-types.json
//! ```
//!
//! and let the diff be the review. Note that graph-storage treats a registered
//! type's schema as immutable, so a *changed* schema under an unchanged type id
//! is a migration, not an edit — the snapshot diff is where that gets caught.
//!
//! # What is in scope
//!
//! Only what the code itself registers. The core's gears are listed here; a
//! kit's gear contributes its own documents through this port (ADR-0079 §4),
//! in its own module, so this file names no kit:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::gts_inventory::GtsSchemas {
//!         gear: "studio-reports",
//!         schemas: gts::inventory_entries,
//!     }
//! }
//! ```
//! The types a deployment profile declares
//! (`types-registry.config.entities` in `config/*.yaml`) belong to the profile,
//! not here; [`config_declared_types`] lists the ones the code *names* so
//! [`tests`] can prove every profile declares them.

// Only the profile scan and the tests below need it.
#[cfg(test)]
use std::collections::BTreeSet;

use serde_json::{Value, json};

/// The registries a document goes to and what a refusal does to the boot,
/// the contributed sets and an entry's shape: the GTS-inventory port
/// (`studio_kit_ports::gts_inventory`), so a kit's own crate contributes its
/// documents as a core gear does.
///
/// [`TYPES_REGISTRY`] is the catalog every gear registers into at `init`;
/// documents there are deliberately free-form (`type: object`): the
/// `tenant_metadata` / `tenant_type` bases are closed envelopes, and under the
/// GTS inclusion check a derived document that narrows one is refused.
/// [`GRAPH_STORAGE`] documents must derive from one of the graph families: a
/// type deriving straight from a base fixes no `family` and cannot be
/// instantiated. [`BOOT_FAILS`] and [`WARN_AND_CONTINUE`](studio_kit_ports::gts_inventory::WARN_AND_CONTINUE) are not cosmetic:
/// they are the difference between a deployment that fails loudly and one
/// that comes up with a silently missing type, recorded per document so the
/// committed snapshot shows the inconsistency instead of hiding it.
pub use studio_kit_ports::gts_inventory::{BOOT_FAILS, GRAPH_STORAGE, TYPES_REGISTRY, entry};

/// A type a kit's gear names but the deployment profile declares (see
/// [`config_declared_types`]), contributed the same way
/// (`studio_kit_ports::gts_inventory`).
pub use studio_kit_ports::gts_inventory::ProfileDeclaredType;

/// Every type schema the assembly registers, sorted by
/// `(registry, gear, type_id)` so the snapshot is stable across runs.
///
/// Feature-independent on purpose: the graph-storage documents are built by
/// plain functions in each gear's `gts` module, not by the feature-gated
/// backends that send them, so `--no-default-features` and a full build emit
/// the same inventory.
pub fn schemas() -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();

    // The kits' gears' documents, as each contributed them.
    for set in studio_kit_ports::gts_inventory::sets() {
        out.extend((set.schemas)());
    }

    // ── studio-domain-model ───────────────────────────────────────────────
    // Derived from the embedded ontology (`ontology.core.json`), so a model
    // edit that adds an entity shows up in the snapshot diff as a new type.
    let gear = "studio-domain-model";
    let ontology = crate::domain_model::ontology::Ontology::load();
    for nt in ontology.node_types() {
        out.push(entry(
            TYPES_REGISTRY,
            gear,
            BOOT_FAILS,
            crate::domain_model::gts::catalog_schema(&nt.type_id, &nt.title, &nt.description),
        ));
        out.push(entry(
            GRAPH_STORAGE,
            gear,
            BOOT_FAILS,
            crate::domain_model::gts::derived_node_schema(&nt.type_id),
        ));
    }
    for et in ontology.edge_types() {
        out.push(entry(
            TYPES_REGISTRY,
            gear,
            BOOT_FAILS,
            crate::domain_model::gts::catalog_schema(
                &et.type_id,
                &et.relation_kind,
                crate::domain_model::gts::EDGE_CATALOG_DESCRIPTION,
            ),
        ));
        out.push(entry(
            GRAPH_STORAGE,
            gear,
            BOOT_FAILS,
            crate::domain_model::gts::derived_schema(&et.type_id),
        ));
    }
    // The meta layer: the model's own structure as a graph (object_type nodes
    // joined by inherits / declares), cataloged on both sides like every other
    // type.
    for (id, title, description) in crate::domain_model::gts::META_CATALOG_DOCS {
        out.push(entry(
            TYPES_REGISTRY,
            gear,
            BOOT_FAILS,
            crate::domain_model::gts::catalog_schema(id, title, description),
        ));
    }
    for (_, schema) in crate::domain_model::gts::meta_type_registrations() {
        out.push(entry(GRAPH_STORAGE, gear, BOOT_FAILS, schema));
    }

    // ── studio-connector: the repository knowledge graph ──────────────────
    let gear = "studio-connector";
    for s in crate::connectors::gts::catalog_type_schemas() {
        out.push(entry(TYPES_REGISTRY, gear, BOOT_FAILS, s));
    }
    // The driver contract is not here: it is declared with #[gts_type_schema]
    // and registered from the toolkit's inventory, like the platform SDKs'
    // plugin specs (`no_profile_declares_a_type_the_code_registers`).
    for s in crate::connectors::gts::graph_type_schemas() {
        out.push(entry(GRAPH_STORAGE, gear, BOOT_FAILS, s));
    }

    out.sort_by_key(sort_key);
    out
}

/// `(registry, gear, type_id)` — the snapshot's total order.
fn sort_key(e: &Value) -> (String, String, String) {
    let s = |k: &str| {
        e.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    (s("registry"), s("gear"), s("type_id"))
}

/// Plugin instances the assembly publishes, as full GTS ids.
///
/// A driver plugin is addressed by this string: the gear resolves its scoped
/// client from the client hub by the same id it registered, so a typo here is
/// not a validation error but a provider that silently reports as unavailable.
pub fn plugin_instances() -> Vec<Value> {
    use crate::connectors::gts as connectors;
    [
        ("studio-connector", connectors::GITLAB_INSTANCE_ID),
        ("studio-connector", connectors::GITHUB_INSTANCE_ID),
        ("studio-connector", connectors::BITBUCKET_INSTANCE_ID),
        ("studio-connector", connectors::SLACK_INSTANCE_ID),
        ("studio-connector", connectors::SLACK_WEBHOOK_INSTANCE_ID),
        ("studio-connector", connectors::ZULIP_INSTANCE_ID),
        ("studio-connector", connectors::ZULIP_WEBHOOK_INSTANCE_ID),
        ("studio-connector", connectors::DISCORD_INSTANCE_ID),
        ("studio-connector", connectors::DISCORD_WEBHOOK_INSTANCE_ID),
        ("studio-connector", connectors::REGISTRY_INSTANCE_ID),
        ("studio-connector", connectors::ASSEMBLY_SERVICE_INSTANCE_ID),
    ]
    .into_iter()
    // Kits' drivers, as each submitted its slot (ADR-0079).
    .chain(
        crate::connectors::sdk::drivers::slots()
            .into_iter()
            .map(|id| ("studio-connector", id)),
    )
    .map(|(gear, instance_id)| json!({ "gear": gear, "instance_id": instance_id }))
    .collect()
}

/// Plugin instances whose id the toolkit composes at runtime from a segment
/// plus the contract it derives from (`PluginV1::build_registration`), so only
/// the segment is a constant in this crate.
pub fn plugin_instance_segments() -> Vec<Value> {
    [
        (
            "studio-authz-plugin",
            crate::studio_authz_plugin::INSTANCE_ID,
        ),
        ("studio-credstore-pg", crate::credstore_pg::INSTANCE_SEGMENT),
    ]
    .into_iter()
    .map(|(gear, segment)| json!({ "gear": gear, "segment": segment }))
    .collect()
}

/// Types the code names but the **deployment profile** declares
/// (`types-registry.config.entities`).
///
/// The code cannot register these — account-management owns the envelope they
/// derive from — so a profile that omits one produces no validation error at
/// all: the gear that reads the metadata just finds nothing, and behaves as if
/// the tenant had never been configured. `config/postgres.yaml` was missing
/// `cf.studio.access.config.v1~` exactly that way. Listed here so the tests
/// below can prove every shipped profile declares every one of them.
pub fn config_declared_types() -> Vec<(&'static str, &'static str)> {
    let mut out = vec![
        // Not the connector driver contract (CONNECTOR_PLUGIN_TYPE): the code
        // declares it (ConnectorPluginSpecV1), and a profile declaring it too
        // stops the boot -- see `no_profile_declares_a_type_the_code_registers`.
        (
            "studio-connector",
            crate::connectors::gts::CONNECTIONS_METADATA_TYPE,
        ),
        // The same id is also spelled out in `identity_directory` and
        // `user_profile`; one constant per gear is a leftover, not a design.
        (
            "studio-authz-plugin",
            crate::studio_authz_plugin::ACCESS_METADATA_TYPE,
        ),
        (
            "studio-kits",
            crate::kit_registry::service::INSTALLATIONS_METADATA_TYPE,
        ),
        (
            "studio-kits",
            crate::kit_registry::KITS_INSTALLED_METADATA_TYPE,
        ),
    ];
    // The kits' gears' types, as each contributed them.
    let mut kits: Vec<(&'static str, &'static str)> = inventory::iter::<ProfileDeclaredType>
        .into_iter()
        .map(|t| (t.gear, t.type_id))
        .collect();
    kits.sort_unstable();
    out.extend(kits);
    out.extend([
        // Declared by the profile and consumed by account-management and the
        // portal rather than by a constant in this crate: the three tenant types
        // below the platform root that shape the org / workspace / project
        // hierarchy, and the three metadata envelopes the portal writes. Listed so
        // the per-profile guard covers the whole set a deployment needs, not
        // only the part the code happens to name. The platform-root type is not
        // here: account-management 0.10 registers it itself from
        // `bootstrap.root_tenant_type`, and a profile declaring it too stops the
        // boot.
        (
            "account-management",
            "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.organization.v1~",
        ),
        (
            "account-management",
            "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.workspace.v1~",
        ),
        (
            "account-management",
            "gts.cf.core.am.tenant_type.v1~cf.studio.tenant.project.v1~",
        ),
        // The sandbox tenant studio-organizations seeds (`organizations::sandbox`).
        (
            "studio-organizations",
            crate::organizations::sandbox::SANDBOX_TENANT_TYPE,
        ),
        (
            "studio-workspace-settings",
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.workspace.settings.v1~",
        ),
        (
            "studio-projects",
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.project.config.v1~",
        ),
        (
            "studio-projects",
            "gts.cf.core.am.tenant_metadata.v1~cf.studio.project.types.v1~",
        ),
    ]);
    out
}

/// The whole inventory as one document.
pub fn inventory() -> Value {
    json!({
        "schemas": schemas(),
        "plugin_instances": plugin_instances(),
        "plugin_instance_segments": plugin_instance_segments(),
        "config_declared_types": config_declared_types()
            .into_iter()
            .map(|(gear, type_id)| json!({ "gear": gear, "type_id": type_id }))
            .collect::<Vec<_>>(),
    })
}

/// The inventory in its canonical on-disk form: pretty JSON with a trailing
/// newline, byte-identical to `docs/gts-types.json`.
///
/// # Errors
///
/// Returns an error only if the document cannot be serialized, which would
/// mean a non-string map key somewhere in a schema.
pub fn to_pretty_json() -> anyhow::Result<String> {
    Ok(format!("{}\n", serde_json::to_string_pretty(&inventory())?))
}

/// The GTS ids a deployment profile declares under
/// `types-registry.config.entities`.
///
/// Textual rather than parsed: the profiles carry `${VAR}` placeholders that
/// are expanded at boot (see `main::load_config`), and every declaration in
/// every profile is written in the one `"$id": "gts://…"` form this scan
/// matches. A profile rewritten in another style would read as zero ids, so
/// [`tests::every_profile_declares_the_types_the_code_expects`] pins that the
/// scan finds something in each.
#[cfg(test)]
fn declared_ids(profile_text: &str) -> BTreeSet<String> {
    const MARKER: &str = "\"$id\": \"gts://";
    let mut out = BTreeSet::new();
    for (_, tail) in profile_text
        .match_indices(MARKER)
        .map(|(i, m)| (i, &profile_text[i + m.len()..]))
    {
        if let Some(id) = tail.split('"').next() {
            out.insert(id.to_owned());
        }
    }
    out
}

/// The gears a deployment profile gives a database of their own.
///
/// Line-based rather than a YAML parse, for the same reason [`declared_ids`] is:
/// the profiles are the input to a gear runtime this module deliberately does
/// not start, and a dependency on a YAML crate to read two indentation levels
/// would buy nothing. Only the `gears:` block is considered -- the profiles also
/// carry a top-level `database:` for the server itself.
#[cfg(test)]
fn gears_with_a_database(profile_text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut in_gears = false;
    let mut gear: Option<&str> = None;

    for line in profile_text.lines() {
        if !line.starts_with(char::is_whitespace) && !line.trim().is_empty() {
            in_gears = line.trim_end() == "gears:";
            gear = None;
            continue;
        }
        if !in_gears {
            continue;
        }
        // `  gear-name:` opens a gear; `    database:` inside one claims a
        // database. Anything deeper belongs to whatever was opened last.
        if let Some(name) = line
            .strip_prefix("  ")
            .filter(|rest| !rest.starts_with(' '))
            .and_then(|rest| rest.strip_suffix(':'))
        {
            gear = Some(name.trim());
        } else if line.trim_end() == "    database:"
            && let Some(name) = gear
        {
            out.insert(name.to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    //! What these guard, in one line each: every profile declares what the
    //! code expects and the same set as its siblings; graph-storage
    //! documents derive from a family and types-registry documents do not
    //! narrow their base; every id is a legal GTS segment; and no two
    //! documents in one registry claim the same id. That the snapshot is
    //! current is the assembly's to check (`assembly/src/core_over_kits/`):
    //! the kits' gears register types too, and the core's tests link no kit.

    use super::*;

    /// The shipped deployment profiles, embedded so the test needs no cwd.
    const PROFILES: [(&str, &str); 5] = [
        ("dev.yaml", include_str!("../config/dev.yaml")),
        ("docker.yaml", include_str!("../config/docker.yaml")),
        ("oidc.yaml", include_str!("../config/oidc.yaml")),
        ("postgres.yaml", include_str!("../config/postgres.yaml")),
        ("k8s.yaml", include_str!("../config/k8s.yaml")),
    ];

    /// A type the code declares with `#[gts_type_schema]` is registered from
    /// the toolkit's inventory at boot; a profile that lists it under
    /// `static_entities` as well makes types-registry refuse the second copy
    /// with `already_exists`, and the backend does not start. Found by
    /// booting once (the connector driver contract moved into code); this
    /// makes it a red test instead.
    #[test]
    fn no_profile_declares_a_type_the_code_registers() {
        let from_code: BTreeSet<String> = toolkit_gts::all_inventory_type_schemas()
            .expect("the inventory's schemas")
            .iter()
            .filter_map(|s| s["$id"].as_str())
            .map(|id| id.trim_start_matches("gts://").to_owned())
            .collect();
        assert!(
            from_code.contains(crate::connectors::gts::CONNECTOR_PLUGIN_TYPE),
            "the connector driver contract is not in the toolkit's inventory: {from_code:?}"
        );
        for (name, text) in PROFILES {
            let declared = effective_ids(name, text);
            let twice: Vec<&String> = declared.intersection(&from_code).collect();
            assert!(
                twice.is_empty(),
                "{name} declares types the code already registers, which stops the boot: {twice:?}"
            );
        }
    }

    /// graph-storage validates a type's traits against what its base
    /// declares, and the edge base declares none -- so an edge type carrying
    /// any `x-gts-traits`, even an empty `full_text_search`, is refused, and
    /// the refusal takes the whole registration batch with it. The compiler
    /// cannot see this; connectors' edges broke every repository sync exactly
    /// that way when the gear became strict (#512, S-12).
    #[test]
    fn no_edge_type_declares_traits() {
        let offenders: Vec<String> = schemas()
            .into_iter()
            .filter(|e| e["registry"] == GRAPH_STORAGE)
            .filter(|e| {
                e["type_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("gts.cf.core.graph.edge.v1~"))
            })
            .filter(|e| e["schema"].get("x-gts-traits").is_some())
            .map(|e| format!("{} ({})", e["type_id"], e["gear"]))
            .collect();
        assert!(
            offenders.is_empty(),
            "edge types with traits: {offenders:?}"
        );
        // And the check is not vacuous: there are edge types to look at.
        assert!(
            schemas().iter().any(|e| e["type_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("gts.cf.core.graph.edge.v1~"))),
            "no edge types in the inventory -- the prefix above is stale"
        );
    }

    /// Gears a profile deliberately gives no database, and why.
    ///
    /// A gear without a `database:` section STANDS DOWN: it registers no routes
    /// and logs a warning nobody reads. That is not a boot error, so an
    /// omission looks exactly like a decision — `studio-documents` was missing
    /// from `postgres.yaml` for precisely that reason, and the whole document
    /// and catalogue surface was absent from that profile without anyone
    /// noticing.
    ///
    /// Every entry here is a claim somebody wrote down. An unlisted omission
    /// fails the test, and so does a listed one that no longer applies -- which
    /// is how the fourth entry left: `studio-user` was recorded here as an open
    /// question, the question was answered, and the test demanded the entry go
    /// with it.
    ///
    /// The core's gears only. A kit's gear's section is the kit's
    /// (`kits/<slug>/config/<profile>.yaml`), and so is its omission, beside
    /// it: `without_database:`, gear to reason ([`kit_omissions`]).
    const DATABASE_OMISSIONS: [(&str, &str, &str); 7] = [
        (
            "dev.yaml",
            "studio-domain-model",
            "the read model compiles queries to jsonb operators and orders by \
             `COLLATE \"C\"`, both PostgreSQL only; without it every query reads \
             the graph as it did before (ADR-0066)",
        ),
        (
            "dev.yaml",
            "studio-credstore-pg",
            "on purpose, and the profile says so: the seeds there are real values \
             read from the file, and the persistent store would win vendor \
             selection and orphan them",
        ),
        (
            "postgres.yaml",
            "studio-credstore-pg",
            "same reason as dev.yaml, and stated in the same words there",
        ),
        (
            "dev.yaml",
            "studio-tasks",
            "background work runs on the PostgreSQL outbox (see \
             docs/background-work.md); this profile is for poking at the API \
             without a database to hand, and the three routes that enqueue a \
             run answer 503 there with that reason",
        ),
        (
            "dev.yaml",
            "studio-scheduler",
            "nothing to schedule where studio-tasks stands down, and it keeps \
             its own state in the same PostgreSQL outbox family",
        ),
        (
            "dev.yaml",
            "studio-events",
            "its sequence is an `ON CONFLICT DO UPDATE` taking a row lock and \
             its window is pruned by range, neither of which SQLite has an \
             answer for; the channel stands down here and both endpoints say \
             so, which is the same trade studio-tasks makes in this profile",
        ),
        (
            "dev.yaml",
            "postgres-usage-collector-plugin",
            "its schema is PostgreSQL only and it keeps its own sqlx pool; \
             without a database the plugin stands down and usage is simply \
             not recorded, which loses nothing a developer poking at the API \
             needs",
        ),
    ];

    /// The kits' files for profile `name` (`dev.yaml`): every kit in the
    /// tree, since these tests link none ([`crate::kit_config::kits_on_disk`]).
    fn kit_files(name: &str) -> Vec<(&'static str, &'static str)> {
        let profile = name.trim_end_matches(".yaml");
        crate::kit_config::files_for(profile, &crate::kit_config::kits_on_disk())
    }

    /// The ids profile `name` seeds in types-registry once loaded: its own
    /// and the kits' `types:` (`kit_config.rs`, wave 10).
    fn effective_ids(name: &str, text: &str) -> BTreeSet<String> {
        let mut out = declared_ids(text);
        for (_, kit_text) in kit_files(name) {
            out.extend(declared_ids(kit_text));
        }
        out
    }

    /// The gears profile `name` gives a database, with its kits' sections.
    fn effective_gears_with_a_database(name: &str, text: &str) -> BTreeSet<String> {
        let mut out = gears_with_a_database(text);
        for (_, kit_text) in kit_files(name) {
            out.extend(gears_with_a_database(kit_text));
        }
        out
    }

    /// The kits' omissions in profile `name`: each kit's `without_database:`.
    fn kit_omissions(name: &str) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        for (kit, text) in kit_files(name) {
            let read = crate::kit_config::parse(&crate::kit_config::with_placeholders(text))
                .unwrap_or_else(|e| panic!("kits/{kit}/config/{name}: {e:#}"));
            out.extend(read.without_database.into_keys().map(|gear| (kit, gear)));
        }
        out
    }

    #[test]
    fn every_profile_gives_the_same_gears_a_database_or_records_why_not() {
        // The reference is the union rather than one chosen profile: a gear
        // added to a single profile is as much a discrepancy as one missing
        // from a single profile, and picking a "complete" profile would hide
        // the first case entirely.
        let everywhere: BTreeSet<String> = PROFILES
            .iter()
            .flat_map(|(name, text)| effective_gears_with_a_database(name, text))
            .collect();
        assert!(
            everywhere.len() > 5,
            "parsed {} gears with a database across every profile, which cannot \
             be right — teach `gears_with_a_database` about the shape the \
             profiles now use",
            everywhere.len()
        );

        for (name, text) in PROFILES {
            let present = effective_gears_with_a_database(name, text);
            let missing: BTreeSet<&String> = everywhere.difference(&present).collect();
            let kits_omit = kit_omissions(name);

            for gear in &missing {
                assert!(
                    DATABASE_OMISSIONS
                        .iter()
                        .any(|(profile, omitted, _)| *profile == name && *omitted == gear.as_str())
                        || kits_omit.iter().any(|(_, omitted)| omitted == *gear),
                    "{name} gives no database to `{gear}`, which every other \
                     profile does. The gear will stand down there and serve \
                     nothing. Add the section, or record the reason: in \
                     DATABASE_OMISSIONS for a core gear, under the kit's \
                     `without_database:` for a kit's"
                );
            }

            let omissions = DATABASE_OMISSIONS
                .iter()
                .filter(|(profile, _, _)| *profile == name)
                .map(|(_, omitted, _)| ("DATABASE_OMISSIONS", *omitted))
                .chain(
                    kits_omit
                        .iter()
                        .map(|(kit, omitted)| (*kit, omitted.as_str())),
                );
            for (said_by, omitted) in omissions {
                assert!(
                    !present.contains(omitted),
                    "{name} now gives `{omitted}` a database, but {said_by} \
                     still claims it deliberately does not. Drop that entry"
                );
                assert!(
                    everywhere.contains(omitted),
                    "{said_by} records `{omitted}` as omitted from {name}, but \
                     no profile configures it at all — the entry is stale"
                );
            }
        }
    }

    /// pgvector filters after the approximate HNSW scan, and every
    /// graph-storage query is filtered, so without iterative scanning a small
    /// tenant sharing the index with a large one gets an empty search page
    /// while its vectors are in the table. The gear cannot set it per query
    /// (gears-rust #4871), so each profile sets it per connection -- and a
    /// profile that loses it degrades search silently, with nothing at boot to
    /// say so.
    #[test]
    fn every_profile_lets_graph_storage_filter_vector_search() {
        for (name, text) in PROFILES {
            let profile: serde_yaml::Value =
                serde_yaml::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            let params = &profile["gears"]["graph-storage"]["database"]["params"];
            let iterative = params["hnsw.iterative_scan"].as_str();
            assert!(
                matches!(iterative, Some("relaxed_order" | "strict_order")),
                "{name}: graph-storage database params set hnsw.iterative_scan to \
                 {iterative:?}; without it filtered vector search returns empty pages"
            );
            let ef_search = params["hnsw.ef_search"]
                .as_str()
                .and_then(|v| v.parse::<u32>().ok());
            assert!(
                ef_search.is_some_and(|v| v >= 100),
                "{name}: graph-storage hnsw.ef_search is {ef_search:?}; the gear's \
                 README asks for well above the default 40 (200 is the shipped value)"
            );
        }
    }

    #[test]
    fn every_profile_declares_the_types_the_code_expects() {
        // The tenant types the kits' code reads: a kit seeds them, and every
        // profile still has each one once its kits are laid (wave 10).
        let kits_own = crate::kit_config::kits_own_tenant_types();
        for (name, text) in PROFILES {
            let declared = effective_ids(name, text);
            assert!(
                !declared.is_empty(),
                "{name}: no `\"$id\": \"gts://…\"` declaration found at all — if the \
                 profile now declares its entities in another form, teach \
                 `declared_ids` about it"
            );
            for (gear, type_id) in config_declared_types() {
                assert!(
                    declared.contains(type_id),
                    "{name} does not declare {type_id}, which {gear} reads at runtime; \
                     a missing tenant-metadata type is not a boot error — the gear \
                     just finds nothing"
                );
            }
            for (type_id, kits) in &kits_own {
                assert!(
                    declared.contains(type_id),
                    "{name} with its kits' files does not seed {type_id}, which the {kits:?} \
                     kit reads; list it under `types:` in its kits/<slug>/config/{name}"
                );
            }
        }
    }

    #[test]
    fn every_profile_declares_the_same_type_set() {
        let (base_name, base_text) = PROFILES[0];
        let base = effective_ids(base_name, base_text);
        for (name, text) in PROFILES.iter().skip(1) {
            let other = effective_ids(name, text);
            let missing: Vec<&String> = base.difference(&other).collect();
            let extra: Vec<&String> = other.difference(&base).collect();
            assert!(
                missing.is_empty() && extra.is_empty(),
                "{name} declares a different type set than {base_name}: \
                 missing {missing:?}, extra {extra:?}. The profiles are copies of \
                 one list; a difference is drift until a comment says otherwise"
            );
        }
    }

    #[test]
    fn graph_storage_documents_derive_from_a_family() {
        for e in schemas() {
            if e["registry"] != GRAPH_STORAGE {
                continue;
            }
            let type_id = e["type_id"].as_str().unwrap_or_default();
            let refs: Vec<&str> = e["schema"]["allOf"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|r| r["$ref"].as_str())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            assert_eq!(
                refs.len(),
                1,
                "{type_id}: a graph-storage type must compose exactly one family \
                 (`allOf: [{{$ref: gts://<family>}}]`); a free-form type has no \
                 chain to validate against and is refused"
            );
            let family = refs[0].trim_start_matches("gts://");
            assert!(
                type_id.starts_with(family),
                "{type_id}: derives from {family} but its id does not carry that \
                 ancestry — graph-storage stores a derived type under the family \
                 chain plus the leaf"
            );
        }
    }

    #[test]
    fn types_registry_documents_stay_free_form() {
        for e in schemas() {
            if e["registry"] != TYPES_REGISTRY {
                continue;
            }
            assert!(
                e["schema"].get("allOf").is_none(),
                "{}: a types-registry document must stay free-form — narrowing a \
                 closed envelope trips the GTS inclusion check and the whole ready \
                 commit fails",
                e["type_id"]
            );
        }
    }

    /// Assert the segment grammar over one id. A GTS segment is
    /// `vendor.package.namespace.type.vN` — five dot-separated tokens.
    /// `cf.studio.connections.v1` had four and the registry rejected the whole
    /// boot with a bare "Request validation failed" (see `connectors/gts.rs`).
    fn assert_studio_segments(id: &str, what: &str) {
        for segment in id.trim_end_matches('~').split('~') {
            if !segment.starts_with("cf.studio") && !segment.starts_with("gts.cf.studio") {
                continue; // platform-owned segment: not ours to police
            }
            let tokens: Vec<&str> = segment.trim_start_matches("gts.").split('.').collect();
            assert!(
                tokens.len() == 5 && tokens[4].starts_with('v'),
                "{what} {id}: segment `{segment}` is not \
                 vendor.package.namespace.type.vN — got {tokens:?}"
            );
        }
    }

    #[test]
    fn every_studio_segment_is_a_valid_gts_segment() {
        for e in schemas() {
            assert_studio_segments(e["type_id"].as_str().unwrap_or_default(), "type");
        }
    }

    /// The same grammar over the ids of *plugin instances*, which the schema
    /// scan above does not reach.
    ///
    /// These are the riskier half. A plugin instance id is never written in a
    /// profile and never checked by a test that reads one: it is a constant in
    /// this crate that the gear registers at boot and then resolves its own
    /// ClientHub client by. Get the grammar wrong and the registration is
    /// refused; get the *contract prefix* wrong and registration succeeds
    /// against nothing, leaving a provider that silently reports as
    /// unavailable — which is the failure a person notices weeks later, from
    /// the UI, with no log line to point at.
    #[test]
    fn every_plugin_instance_id_is_a_valid_derived_gts_id() {
        let instances = plugin_instances();
        assert!(
            !instances.is_empty(),
            "no plugin instances at all — the list is the point of this test"
        );
        for e in instances {
            let id = e["instance_id"].as_str().unwrap_or_default();
            assert_studio_segments(id, "plugin instance");
            // The contract prefix belongs to a family, so it is asserted per
            // gear rather than over the whole list: another gear's plugins
            // would derive from their own contract, and this test must not
            // stand in the way of adding one.
            if e["gear"] == "studio-connector" {
                assert!(
                    id.starts_with(crate::connectors::gts::CONNECTOR_PLUGIN_TYPE),
                    "plugin instance {id} does not derive from the connector plugin \
                     contract {} — the registry would refuse it, and a scoped client \
                     registered under it would resolve for nobody",
                    crate::connectors::gts::CONNECTOR_PLUGIN_TYPE
                );
            }
        }
    }

    /// Types that live in the platform catalog and nowhere else, with the
    /// reason. Documents and the catalogues that describe them are stored in
    /// the gear's own PostgreSQL tables, not in the graph, so they have no
    /// graph-storage counterpart today.
    ///
    /// `process.` joined `doc.` with the journey-stage catalogue (ADR-0014
    /// section 5). ADR-0014 section 6 does intend a per-tenant graph projection
    /// for both, and the day it lands these prefixes shrink rather than grow --
    /// which is exactly why this list is a decision written down and not a
    /// filter that quietly widens.
    const CATALOG_ONLY_PREFIXES: [&str; 2] = ["gts.cf.studio.doc.", "gts.cf.studio.process."];

    #[test]
    fn every_graph_type_is_also_in_the_platform_catalog() {
        // The direction that matters: graph-storage holds a subset of what the
        // platform registry catalogs. A graph type with no catalog entry is a
        // type that exists in the data but not in the registry the rest of the
        // platform reads — the two disagree, and nothing at boot notices.
        let cataloged: BTreeSet<String> = schemas()
            .into_iter()
            .filter(|e| e["registry"] == TYPES_REGISTRY)
            .map(|e| e["type_id"].as_str().unwrap_or_default().to_owned())
            .collect();
        for e in schemas() {
            if e["registry"] != GRAPH_STORAGE {
                continue;
            }
            let graph_id = e["type_id"].as_str().unwrap_or_default();
            // A derived id carries its family chain; the logical id is the leaf
            // segment under the `gts.` prefix every registered id starts with.
            let logical = graph_id
                .rsplit('~')
                .find(|s| !s.is_empty())
                .map(|leaf| format!("gts.{leaf}~"))
                .unwrap_or_default();
            assert!(
                cataloged.contains(&logical),
                "{graph_id} lives in graph-storage but {logical} is not in the platform catalog: register it in that gear's `type_schemas()` so the two registries agree"
            );
        }
    }

    #[test]
    fn catalog_only_types_are_the_documented_exceptions() {
        // The other direction is deliberately not equality: some types are
        // cataloged without living in the graph. Pin which, so a new one is a
        // decision somebody wrote down rather than an accident.
        let graph_logical: BTreeSet<String> = schemas()
            .into_iter()
            .filter(|e| e["registry"] == GRAPH_STORAGE)
            .filter_map(|e| {
                e["type_id"]
                    .as_str()?
                    .rsplit('~')
                    .find(|s| !s.is_empty())
                    .map(|leaf| format!("gts.{leaf}~"))
            })
            .collect();
        for e in schemas() {
            if e["registry"] != TYPES_REGISTRY {
                continue;
            }
            let id = e["type_id"].as_str().unwrap_or_default();
            if graph_logical.contains(id) {
                continue;
            }
            assert!(
                CATALOG_ONLY_PREFIXES.iter().any(|p| id.starts_with(p)),
                "{id} is cataloged but has no graph-storage type. If that is intended, add its prefix to CATALOG_ONLY_PREFIXES with the reason; otherwise register it with graph-storage too"
            );
        }
    }

    #[test]
    fn no_two_documents_in_one_registry_claim_the_same_id() {
        let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
        for e in schemas() {
            let key = (
                e["registry"].as_str().unwrap_or_default().to_owned(),
                e["type_id"].as_str().unwrap_or_default().to_owned(),
            );
            assert!(
                seen.insert(key.clone()),
                "{} is registered twice in {} — two gears would race to define \
                 the same type",
                key.1,
                key.0
            );
        }
    }
}
