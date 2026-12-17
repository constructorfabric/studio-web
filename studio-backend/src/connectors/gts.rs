//! GTS identifiers for the connector subsystem.
//!
//! The provider *driver* is a plugin: it registers a `PluginV1` instance
//! under the connector plugin contract and publishes a scoped
//! [`super::driver::ConnectorDriver`] client under the same GTS id, exactly
//! like the IdP / authn / authz plugin families.
//!
//! The type schemas themselves are declared in the deployment profile
//! (`config/*.yaml`, `types-registry.static_entities`) rather than through
//! `#[gts_type_schema]`, matching how this crate already declares
//! `cf.studio.workspace.settings.v1`. Runtime behaviour is identical — the
//! registry stores the same documents — and the assembly crate stays free of
//! the GTS macro toolchain -- with one exception, [`ConnectorPluginSpecV1`].

use toolkit::gts::PluginV1;
use toolkit_gts::gts_type_schema;

/// The connector plugin spec as a type: what Gearbox checks studio-connector's
/// extension point (`gear.gdl`) and every driver's `implements` against.
/// Declared only; the registry still learns the schema from the profile's
/// `static_entities`, so nothing registers it twice.
#[derive(Default)]
#[gts_type_schema(
    dir_path = "schemas",
    base = PluginV1,
    type_id = gts_id!("cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~"),
    description = "Connector driver plugin specification",
    properties = "",
)]
pub struct ConnectorPluginSpecV1;

/// Plugin contract every connector driver derives from.
pub const CONNECTOR_PLUGIN_TYPE: &str =
    "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~";

/// Driver instance ids. One per provider; the connector gear resolves its
/// scoped client by this string, so a provider whose plugin gear is absent
/// from the assembly simply reports as unavailable.
pub const GITLAB_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.gitlab_connector.v1";
pub const GITHUB_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.github_connector.v1";
pub const BITBUCKET_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.bitbucket_connector.v1";
/// A self-hosted Gitea: the installation's own Git (Glasshouse). Its driver
/// is the Gitea kit's crate (`gitea-kit`), which registers under this id
/// through the Git-host driver port; the core keeps it to look a source host
/// up by (`source_driver_ids`).
pub const GITEA_INSTANCE_ID: &str =
    "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.gitea_connector.v1";
// A kit's driver names its own instance id, beside its driver, and submits it
// as a `sdk::drivers::DriverSlot` (ADR-0079): the model providers' are in
// the assistant kit's crate (`kits/assistant/backend`), a cluster's (Kubernetes) in
// `environments::cluster_driver`.
// Chat platforms. Two ids per platform, because a bot token and an incoming
// webhook are different credentials with different reach — see
// `super::slack`'s module note — and a driver is addressed by exactly one id.
pub const SLACK_INSTANCE_ID: &str =
    "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.slack_connector.v1";
pub const SLACK_WEBHOOK_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.slack_webhook_connector.v1";
pub const ZULIP_INSTANCE_ID: &str =
    "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.zulip_connector.v1";
pub const ZULIP_WEBHOOK_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.zulip_webhook_connector.v1";
pub const DISCORD_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.discord_connector.v1";
pub const DISCORD_WEBHOOK_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.discord_webhook_connector.v1";

/// An OCI registry an organization's products ship through (ADR-0048).
pub const REGISTRY_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.registry_connector.v1";
/// Constructor Research, where a member's products are built and run
/// (ADR-0049).
pub const RESEARCH_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.research_connector.v1";
/// An assembly strategy's service, bound by an organization (ADR-0074,
/// amendment).
pub const ASSEMBLY_SERVICE_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.assembly_service_connector.v1";

/// A repository of gears a tier's corpus is read from (ADR-0046).
pub const GEAR_REPOSITORY_INSTANCE_ID: &str = "gts.cf.toolkit.plugins.plugin.v1~cf.studio.connector.plugin.v1~cf.studio._.gear_repository_connector.v1";

/// Tenant-metadata schema holding the connection catalogue of one tenant.
/// Connections are configuration, not secrets: the token lives in credstore
/// and only its reference is stored here.
///
/// NB the segment shape. A GTS segment is `vendor.package.namespace.type.vN`
/// (gts-spec §"gts-segment"), i.e. five dot-separated parts — the earlier
/// `cf.studio.connections.v1` had four and the registry rejected it at boot
/// with a bare `invalid_argument: Request validation failed`. `catalogue`
/// rather than `connection` because one row holds the whole list; the
/// singular id belongs to the REST error resource type.
pub const CONNECTIONS_METADATA_TYPE: &str =
    "gts.cf.core.am.tenant_metadata.v1~cf.studio.connector.catalogue.v1~";

/// The documents this gear keeps as domain objects, each record of their
/// lists an object (ADR-0066 §8a, `storage.metadata`).
pub(crate) static MODEL_KINDS: &[crate::model_metadata::Kind] = {
    use crate::model_metadata::{Kind, Part};
    &[Kind {
        type_id: CONNECTIONS_METADATA_TYPE,
        gear: "studio-connector",
        parts: &[Part {
            field: "items",
            entity: "connector-connection",
            name: "Connector Connection",
            description: "A connection to a source system an organization or workspace set up; its token stays in credstore.",
            key: &["id"],
        }],
    }]
};

/// Build the `PluginV1` registration document for a driver.
///
/// Hand-built rather than via `PluginV1::build_registration` because that
/// helper needs a `gts::GtsSchema` spec type, which in turn needs the GTS
/// derive macros in this crate. The emitted document is byte-compatible.
pub fn plugin_registration(instance_id: &str, vendor: &str, priority: i16) -> serde_json::Value {
    // The registry would reject a document whose id does not derive from the
    // contract, but only at boot and with a message about GTS chains. Catch a
    // mistyped instance id here instead, where the fix is obvious.
    debug_assert!(
        instance_id.starts_with(CONNECTOR_PLUGIN_TYPE),
        "connector driver instance id must derive from {CONNECTOR_PLUGIN_TYPE}, got {instance_id}"
    );
    serde_json::json!({
        "id": instance_id,
        "vendor": vendor,
        "priority": priority,
        "properties": {},
    })
}

// ── The repository knowledge graph ────────────────────────────────────────
// The types [`super::graph_sync`] writes when it walks a connected repository.
// They live here, with the subsystem's other identifiers, rather than next to
// the walk itself: `graph_sync` is behind the `graph` feature, and the GTS
// inventory (`crate::gts_inventory`) must enumerate every document this
// assembly registers whether that feature is on or off.

/// The graph-storage families this producer's types derive from.
///
/// Derivation is not decoration: `family` is declared required with no default
/// on the two bases, so a type deriving straight from a base resolves no family
/// and cannot be instantiated. Repositories, directories and files are *owned*
/// nodes — the graph is their system of record here — and the relations are
/// *static* edges, replaced wholesale by a re-sync.
pub(crate) const OWNED_NODE: &str = "gts.cf.core.graph.node.v1~cf.core.graph.owned_node.v1~";
pub(crate) const STATIC_EDGE: &str = "gts.cf.core.graph.edge.v1~cf.core.graph.static_edge.v1~";

/// Node types this producer writes.
pub(crate) const T_REPOSITORY: &str = "cf.studio.kg.repository.v1~";
pub(crate) const T_DIRECTORY: &str = "cf.studio.kg.directory.v1~";
pub(crate) const T_FILE: &str = "cf.studio.kg.file.v1~";
pub(crate) const T_PERSON: &str = "cf.studio.kg.person.v1~";
pub(crate) const T_PROJECT: &str = "cf.studio.kg.project.v1~";

/// Edge types this producer writes.
pub(crate) const T_CONTAINS: &str = "cf.studio.kg.contains.v1~";
pub(crate) const T_CONTRIBUTED_TO: &str = "cf.studio.kg.contributed_to.v1~";
pub(crate) const T_INCLUDES: &str = "cf.studio.kg.includes.v1~";

/// The registered identifier of one of this producer's types: the family chain
/// followed by the leaf.
pub(crate) fn graph_type_id(leaf: &str, family: &str) -> String {
    format!("{family}{leaf}")
}

/// One producer type: a schema deriving from its family, with the searchable
/// payload paths declared as a trait so the gear composes the search text
/// itself rather than taking a producer-supplied string.
///
/// An edge type carries no traits at all: the edge base declares no
/// `full_text_search`, and the gear validates a type's resolved traits against
/// what its base declares, so even an empty list refuses the whole batch.
fn schema_of(leaf: &str, family: &str, search_paths: &[&str]) -> serde_json::Value {
    let mut schema = serde_json::json!({
        "$id": format!("gts://{}", graph_type_id(leaf, family)),
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "allOf": [{ "$ref": format!("gts://{family}") }],
    });
    if family != STATIC_EDGE {
        schema["x-gts-traits"] = serde_json::json!({ "full_text_search": search_paths });
    }
    schema
}

/// The same types as **platform types-registry** catalog entries.
///
/// Free-form (`type: object`), like every other studio catalog document, so
/// registration never trips the closed-envelope narrowing check. Registered so
/// the platform registry catalogs everything this gear puts in the graph —
/// without these the repository knowledge graph existed only in graph-storage
/// and the two registries disagreed (`crate::gts_inventory` now asserts they
/// do not).
pub(crate) fn catalog_type_schemas() -> Vec<serde_json::Value> {
    [
        (
            T_REPOSITORY,
            "Repository",
            "A source repository walked into the knowledge graph.",
        ),
        (
            T_DIRECTORY,
            "Directory",
            "A directory in a repository tree.",
        ),
        (T_FILE, "File", "A file in a repository tree."),
        (
            T_PERSON,
            "Person",
            "A contributor account, keyed per provider until its owner proves control of it.",
        ),
        (
            T_PROJECT,
            "Project",
            "The Studio project a repository was walked for.",
        ),
        (
            T_CONTAINS,
            "Contains",
            "A repository or directory and what it contains.",
        ),
        (
            T_CONTRIBUTED_TO,
            "ContributedTo",
            "A person and a repository they contributed to.",
        ),
        (
            T_INCLUDES,
            "Includes",
            "A project and a repository attached to it.",
        ),
    ]
    .into_iter()
    .map(|(leaf, title, description)| {
        serde_json::json!({
            // `leaf` already carries its trailing `~`, so the catalog id is the
            // leaf under the `gts.` prefix every registered id starts with.
            "$id": format!("gts://gts.{leaf}"),
            "$schema": "http://json-schema.org/draft-07/schema#",
            "title": title,
            "description": description,
            "type": "object",
        })
    })
    .collect()
}

/// Every type the repository walk registers, in the order it registers them.
///
/// The graph gear rejects an ingest naming an unregistered type, and rejects it
/// wholesale, so nothing the walk writes may be missing from this list.
pub(crate) fn graph_type_schemas() -> Vec<serde_json::Value> {
    [
        (T_REPOSITORY, OWNED_NODE, &["/payload/full_path"][..]),
        (T_DIRECTORY, OWNED_NODE, &["/payload/path"][..]),
        (
            T_FILE,
            OWNED_NODE,
            &["/payload/path", "/payload/extension"][..],
        ),
        (T_PERSON, OWNED_NODE, &["/payload/login"][..]),
        (T_PROJECT, OWNED_NODE, &[][..]),
        (T_CONTAINS, STATIC_EDGE, &[][..]),
        (T_CONTRIBUTED_TO, STATIC_EDGE, &[][..]),
        (T_INCLUDES, STATIC_EDGE, &[][..]),
    ]
    .into_iter()
    .map(|(leaf, family, search)| schema_of(leaf, family, search))
    .collect()
}

#[cfg(test)]
mod gitea_kit_id_tests {
    /// The Gitea kit's driver registers under the id the core looks a source
    /// host up by: one string, said in two crates.
    #[test]
    fn the_gitea_kit_registers_under_the_core_s_id() {
        assert_eq!(gitea_kit::INSTANCE_ID, super::GITEA_INSTANCE_ID);
    }
}
