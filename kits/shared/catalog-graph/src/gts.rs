//! GTS identifiers, type schemas and nodes of the catalogue graph.
//!
//! The catalog mirrors the artifact-ingest graph model but for a different
//! domain: published crates ("gears") and their versions, pulled from
//! crates.io. Instance ids are deterministic (uuid5 of a stable key), so a
//! re-sync upserts the same nodes rather than duplicating them.
//!
//! The node and edge shapes and the graph-storage families are the port's
//! (`studio_kit_ports::catalog_graph`), re-exported here; the types, their
//! ids and schemas, and the records kept apart from the nodes
//! ([`SNAPSHOTS`], [`SCREEN_PREVIEWS`]) are this vocabulary's. It registers
//! itself with the graph store ([`GraphVocabulary`]), so the store names
//! none of it.

use serde_json::{Value, json};
use studio_kit_ports::catalog_graph::{
    Apart, GraphVocabulary, Kept, OWNED_NODE_FAMILY, STATIC_EDGE_FAMILY, graph_edge_type_id,
    graph_node_type_id,
};
use uuid::Uuid;

pub use studio_kit_ports::catalog_graph::{GtsEdge, GtsNode, leaf_type_id};

/// Fixed namespace for uuid5 instance ids (studio gears catalog). Distinct from
/// the artifact graph's namespace so the two never collide on a key.
const INSTANCE_NS: Uuid = Uuid::from_u128(0xcf57_0000_0000_4000_8000_0000_0000_0002);

/// A published crate — one of "our gears" on crates.io.
pub const GEAR_TYPE: &str = "gts.cf.studio.catalog.gear.v1~";
/// One published version of a gear crate.
pub const CRATE_VERSION_TYPE: &str = "gts.cf.studio.catalog.crate_version.v1~";
/// Studio-managed, editable catalog metadata for one gear. It is stored
/// independently from crates.io data, so a sync cannot erase it.
pub const GEAR_PROFILE_TYPE: &str = "gts.cf.studio.catalog.gear_profile.v1~";
/// The gear repository connected to one project — where that project's gears
/// live and where scaffolded gears are written. Keyed on the project id.
pub const PROJECT_GEAR_REPO_TYPE: &str = "gts.cf.studio.catalog.project_gear_repo.v1~";
/// The product a project is composing out of gears: the gears picked, the
/// deployment profile, and what the Gearbox engine last said about them. Keyed
/// on the project id, like the gear repo it is written to.
pub const PROJECT_PRODUCT_TYPE: &str = "gts.cf.studio.catalog.project_product.v1~";

/// A kit: a set of files a project installs into its repositories.
///
/// Its own type rather than a `kind` on [`GEAR_TYPE`], because a kit is a
/// different shape and not a different label. A gear is a published crate with
/// versions, download counts and a semver ladder; a kit is a repository, a
/// manifest path and a git ref, installed as desired state and materialized by
/// a runner. Sharing one node type would mean a payload where half the fields
/// are always null and no reader can tell which half.
///
/// This is not in tension with ADR-0014's "a catalogue key is an instance, not
/// a type": that is about entries WITHIN one kind (`prd` is an instance of
/// `document_type`). A gear and a kit are different kinds.
pub const KIT_TYPE: &str = "gts.cf.studio.catalog.kit.v1~";

/// A FrontX micro-frontend: a package in the FrontX monorepo.
///
/// Its own type for the same reason a kit has one. A gear is a crate with a
/// version ladder on crates.io; a micro-frontend is an npm package in a
/// monorepo, with none of that and a shell contract instead. They were one node
/// type separated by a `kind` string, which made the difference a label rather
/// than a shape and left every reader to guess which fields applied.
pub const FRONTX_TYPE: &str = "gts.cf.studio.catalog.frontx.v1~";

/// An own service that is not a gear: its own image from its own Dockerfile,
/// described by a `service.gdl` beside it (ADR-0061).
///
/// Its own type for the reason a kit has one: an image, ports, a health route
/// and the variables it reads are a different shape from a crate's versions.
pub const SERVICE_TYPE: &str = "gts.cf.studio.catalog.service.v1~";

/// The presentation of one component type: which fields a page shows for it,
/// grouped, and where each one is read from.
///
/// A node that describes a TYPE rather than an instance, which is unusual
/// enough to say why. The types-registry is the catalogue of meaning and its
/// studio documents are deliberately free-form, so a field schema cannot
/// become `properties` there (see the Components kit's `field_schema`). Graph-storage is
/// tenant-scoped, which is exactly what makes a schema overridable per tenant
/// without inventing a second overlay mechanism. Keyed on the type it
/// describes: one schema per type per tenant.
pub const FIELD_SCHEMA_TYPE: &str = "gts.cf.studio.catalog.field_schema.v1~";

/// What one component's fields said on one day: the history the catalogue
/// otherwise overwrites on every sync.
///
/// Kept out of [`ALL_NODE_TYPES`] on purpose. Everything that enumerates those
/// reads the catalogue -- the component listings, the pruning after a sync --
/// and a snapshot is not a component; listing a year of them alongside the
/// gears would be a hundred and fifty times the rows for none of the answers.
/// Read only through the history queries, which filter on its indexed
/// `component` and `day`.
pub const COMPONENT_SNAPSHOT_TYPE: &str = "gts.cf.studio.catalog.component_snapshot.v1~";

/// What one screen of a micro-frontend looked like in one build: a small
/// picture a build took of the screen running in the built shell, with the
/// route it was taken at and the commit it was built from.
///
/// Kept out of [`ALL_NODE_TYPES`] for the reason a component snapshot is: it
/// is not a component, and nothing that lists the catalogue may see one. Read
/// only through the preview queries, which filter on its indexed `component`.
pub const SCREEN_PREVIEW_TYPE: &str = "gts.cf.studio.catalog.screen_preview.v1~";

/// A gear on a roadmap board: planned, whether or not its code exists yet.
///
/// One per gear the board plans, keyed on the board and the issue. Its
/// `components` name the catalogued components whose plan it is; while that
/// list is empty it is a component in its own right -- a gear the catalogue
/// knows about from the plan alone -- and once code for it is catalogued the
/// component carries the plan and this node stops being listed as one.
pub const ROADMAP_ITEM_TYPE: &str = "gts.cf.studio.catalog.roadmap_item.v1~";

/// One catalogue source of an organization, kept on the server (ADR-0041):
/// a repository, its ref and the mode it is scanned in. Keyed on the
/// organization, the repository, the ref and the mode.
pub const SOURCE_TYPE: &str = "gts.cf.studio.catalog.source.v1~";

/// One component of the organization's registry (ADR-0041), keyed on the
/// organization and the component's name. Its `state` is the lifecycle; a
/// discovery creates an entry `declared` and never moves it.
pub const REGISTRY_ENTRY_TYPE: &str = "gts.cf.studio.catalog.registry_entry.v1~";

/// Where a registry entry was found: a project, a repository, a ref and a
/// path. Keyed on the entry, the project, the repository and the path.
pub const OCCURRENCE_TYPE: &str = "gts.cf.studio.catalog.occurrence.v1~";

/// One repository the registry walk read for one project: the fingerprint of
/// the files discovery reads, so an unchanged repository is not read again
/// after a restart either.
pub const REGISTRY_READ_TYPE: &str = "gts.cf.studio.catalog.registry_read.v1~";

/// The organization's registry settings: the projects the walk skips. One
/// per organization.
pub const REGISTRY_SETTINGS_TYPE: &str = "gts.cf.studio.catalog.registry_settings.v1~";

/// One decision a person made about a registry entry (ADR-0041 P2): the
/// action, the state it moved the entry from and to, who, when and why.
/// Joined to its entry by [`REL_DECIDED`].
pub const REGISTRY_DECISION_TYPE: &str = "gts.cf.studio.catalog.registry_decision.v1~";

/// Every catalog node type, for registering and enumerating.
pub const ALL_NODE_TYPES: [&str; 16] = [
    GEAR_TYPE,
    CRATE_VERSION_TYPE,
    GEAR_PROFILE_TYPE,
    PROJECT_GEAR_REPO_TYPE,
    PROJECT_PRODUCT_TYPE,
    KIT_TYPE,
    FRONTX_TYPE,
    SERVICE_TYPE,
    FIELD_SCHEMA_TYPE,
    ROADMAP_ITEM_TYPE,
    SOURCE_TYPE,
    REGISTRY_ENTRY_TYPE,
    OCCURRENCE_TYPE,
    REGISTRY_READ_TYPE,
    REGISTRY_SETTINGS_TYPE,
    REGISTRY_DECISION_TYPE,
];

/// gear → crate_version — a version published under this crate.
///
/// Four name tokens (`vendor.package.namespace.type`), not five: the v1 gear
/// interned any string as a type, the v2 gear parses identifiers with the
/// platform's GTS grammar and refused `cf.studio.catalog.rel.has_version`.
pub const REL_HAS_VERSION: &str = "gts.cf.studio.catalog.has_version.v1~";

/// registry_entry → occurrence — a place the entry was found.
pub const REL_FOUND_IN: &str = "gts.cf.studio.catalog.found_in.v1~";

/// registry_entry → registry_decision — a decision made about the entry.
pub const REL_DECIDED: &str = "gts.cf.studio.catalog.decided.v1~";

/// Every catalog relation type, for registering in the graph.
pub const ALL_EDGE_TYPES: [&str; 3] = [REL_HAS_VERSION, REL_FOUND_IN, REL_DECIDED];

/// The type id the graph-storage gear stores this type under.
///
/// Graph-storage requires every producer type to derive from one of its
/// families, and a derived type carries its ancestry in the identifier: our
/// `gts.cf.studio.catalog.gear.v1~` becomes
/// `gts.cf.core.graph.node.v1~cf.core.graph.owned_node.v1~cf.studio.catalog.gear.v1~`.
/// Catalog rows are *owned* nodes (the graph is where they live) joined by
/// *static* edges (replaced wholesale by a re-sync).
pub fn graph_type_id(our_type: &str) -> String {
    if ALL_EDGE_TYPES.contains(&our_type) {
        graph_edge_type_id(our_type)
    } else {
        graph_node_type_id(our_type)
    }
}

/// Reverse of [`graph_type_id`]: map a graph-storage type id back to our
/// `&'static` constant so a node read back keeps its typed identity. Unlike
/// [`leaf_type_id`], only for this vocabulary's node types.
pub fn our_type_from_graph(graph_type: &str) -> Option<&'static str> {
    ALL_NODE_TYPES
        .into_iter()
        .find(|t| graph_type_id(t) == graph_type)
}

/// The node types, with a title and a description each.
const NODE_TYPE_DOCS: [(&str, &str, &str); 16] = [
    (
        GEAR_TYPE,
        "Gear",
        "A published crate — one of our gears on crates.io.",
    ),
    (
        CRATE_VERSION_TYPE,
        "CrateVersion",
        "One published version of a gear crate.",
    ),
    (
        GEAR_PROFILE_TYPE,
        "GearProfile",
        "Editable Studio metadata for one gear, kept separately from crates.io sync data.",
    ),
    (
        PROJECT_GEAR_REPO_TYPE,
        "ProjectGearRepo",
        "The gear repository connected to a project (connector, repo, branch).",
    ),
    (
        PROJECT_PRODUCT_TYPE,
        "ProjectProduct",
        "The gears a project composes into a product, and what the Gearbox engine last said about them.",
    ),
    (
        KIT_TYPE,
        "Kit",
        "A set of files a project installs into its repositories, discovered from a source repository.",
    ),
    (
        SERVICE_TYPE,
        "Service",
        "An own service that is not a gear: an image built from its own Dockerfile, described by its service.gdl.",
    ),
    (
        FRONTX_TYPE,
        "Micro-frontend",
        "A FrontX package: a micro-frontend or a scaffolding template from the FrontX monorepo.",
    ),
    (
        FIELD_SCHEMA_TYPE,
        "Field schema",
        "The fields a component page shows for one component type, grouped, with the source of each.",
    ),
    (
        ROADMAP_ITEM_TYPE,
        "Planned gear",
        "A gear a roadmap board plans: its stage, milestone, progress and demand, and the catalogued components that implement it, if any yet.",
    ),
    (
        SOURCE_TYPE,
        "Catalogue source",
        "One repository the organization's catalogue reads: its ref and the mode it is scanned in.",
    ),
    (
        REGISTRY_ENTRY_TYPE,
        "Registry entry",
        "One component of the organization's registry: its name, kind, lifecycle state, owner and capabilities.",
    ),
    (
        OCCURRENCE_TYPE,
        "Registry occurrence",
        "Where a registry entry was found: the project, repository, ref, path and commit.",
    ),
    (
        REGISTRY_READ_TYPE,
        "Registry read",
        "One repository the registry walk read for a project, with the fingerprint of the files it read.",
    ),
    (
        REGISTRY_SETTINGS_TYPE,
        "Registry settings",
        "The organization's registry settings: the projects its walk skips.",
    ),
    (
        REGISTRY_DECISION_TYPE,
        "Registry decision",
        "One decision a person made about a registry entry: the action, the states it moved between, who, when and why.",
    ),
];

const SNAPSHOT_DOC: (&str, &str, &str) = (
    COMPONENT_SNAPSHOT_TYPE,
    "Component snapshot",
    "What one component's fields said on one day, kept so a later sync can be compared with it.",
);

const SCREEN_PREVIEW_DOC: (&str, &str, &str) = (
    SCREEN_PREVIEW_TYPE,
    "Screen preview",
    "A picture of one micro-frontend screen as a build of the shell rendered it, at one commit.",
);

/// The relation types as catalog entries. Registered alongside the nodes so
/// the platform registry catalogs everything this gear puts in the graph (see
/// the core's `gts_inventory`).
const EDGE_TYPE_DOCS: [(&str, &str, &str); 3] = [
    (
        REL_HAS_VERSION,
        "HasVersion",
        "A version published under a gear crate.",
    ),
    (
        REL_FOUND_IN,
        "FoundIn",
        "A place a registry entry was found.",
    ),
    (
        REL_DECIDED,
        "Decided",
        "A decision a person made about a registry entry.",
    ),
];

/// The node types `studio-product` owns: a project's product and the gear
/// repository it is written to. Their ids keep the `catalog` namespace they
/// were born in, so records written before the gear existed still read.
pub const PRODUCT_NODE_TYPES: [&str; 2] = [PROJECT_GEAR_REPO_TYPE, PROJECT_PRODUCT_TYPE];

/// One types-registry document (free-form `type: object`, same shape the
/// studio types use, so registration never trips the narrowing check).
fn registry_schema((id, title, description): (&str, &str, &str)) -> Value {
    json!({
        "$id": format!("gts://{id}"),
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": title,
        "description": description,
        "type": "object",
    })
}

/// GTS type schemas `studio-components-catalog` registers with the
/// **platform types-registry** at gear init: every catalogue type but the
/// product's ([`product_type_schemas`]).
pub fn type_schemas() -> Vec<Value> {
    NODE_TYPE_DOCS
        .into_iter()
        .filter(|(id, _, _)| !PRODUCT_NODE_TYPES.contains(id))
        .chain([SNAPSHOT_DOC, SCREEN_PREVIEW_DOC])
        .chain(EDGE_TYPE_DOCS)
        .map(registry_schema)
        .collect()
}

/// GTS type schemas `studio-product` registers with the types-registry.
pub fn product_type_schemas() -> Vec<Value> {
    NODE_TYPE_DOCS
        .into_iter()
        .filter(|(id, _, _)| PRODUCT_NODE_TYPES.contains(id))
        .map(registry_schema)
        .collect()
}

/// The payload paths that make a catalog node findable, declared once on the
/// type: the gear composes the lexical search text and the embedding input
/// from these, so a producer no longer hands over a `search_text` string.
const SEARCHABLE_PATHS: [&str; 8] = [
    "/payload/name",
    "/payload/description",
    "/payload/kind",
    "/payload/keywords",
    "/payload/categories",
    "/payload/crate",
    "/payload/num",
    "/payload/license",
];

/// The same types as **graph-storage** ontology entries: each derives from a
/// graph-storage family and declares which payload paths are searched. The
/// snapshot type comes last, with its indexes instead of search traits.
pub fn graph_node_type_schemas() -> Vec<Value> {
    NODE_TYPE_DOCS
        .into_iter()
        .map(|(id, title, description)| {
            json!({
                "$id": format!("gts://{}", graph_type_id(id)),
                "$schema": "http://json-schema.org/draft-07/schema#",
                "title": title,
                "description": description,
                "type": "object",
                "x-gts-traits": {
                    "full_text_search": SEARCHABLE_PATHS,
                    "vector_search": ["/payload/name", "/payload/description", "/payload/keywords", "/payload/categories"],
                },
                "allOf": [{ "$ref": format!("gts://{OWNED_NODE_FAMILY}") }],
            })
        })
        .chain([
            graph_snapshot_type_schema(),
            graph_screen_preview_type_schema(),
        ])
        .collect()
}

/// The snapshot type as a graph-storage ontology entry.
///
/// Declares `component` and `day` as index paths, which is what lets a history
/// read ask the graph for one component, or for one week of days, instead of
/// paging every snapshot ever taken. A path added here later reaches a
/// stored type through the sink's `on_existing: Update` registration, as long
/// as the change is compatible.
/// No search traits -- a snapshot is nothing a person looks for by text.
pub fn graph_snapshot_type_schema() -> Value {
    json!({
        "$id": format!("gts://{}", graph_type_id(COMPONENT_SNAPSHOT_TYPE)),
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": SNAPSHOT_DOC.1,
        "description": SNAPSHOT_DOC.2,
        "type": "object",
        "x-gts-traits": {
            "index": ["/payload/component", "/payload/day"],
        },
        "allOf": [
            { "$ref": format!("gts://{OWNED_NODE_FAMILY}") },
            { "type": "object", "properties": { "payload": {
                "type": "object",
                "properties": {
                    "component": { "type": "string" },
                    "day": { "type": "integer" },
                    "date": { "type": "string" },
                    "fields": { "type": "object" },
                },
            } } },
        ],
    })
}

/// The screen preview type as a graph-storage ontology entry, indexed on the
/// component a map asks about and the commit a build wrote it at.
pub fn graph_screen_preview_type_schema() -> Value {
    json!({
        "$id": format!("gts://{}", graph_type_id(SCREEN_PREVIEW_TYPE)),
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": SCREEN_PREVIEW_DOC.1,
        "description": SCREEN_PREVIEW_DOC.2,
        "type": "object",
        "x-gts-traits": {
            "index": ["/payload/component", "/payload/commit"],
        },
        "allOf": [
            { "$ref": format!("gts://{OWNED_NODE_FAMILY}") },
            { "type": "object", "properties": { "payload": {
                "type": "object",
                "properties": {
                    "component": { "type": "string" },
                    "commit": { "type": "string" },
                    "version": { "type": "string" },
                    "route": { "type": "string" },
                    "image": { "type": "string" },
                },
            } } },
        ],
    })
}

/// Every type of this vocabulary as graph-storage ontology entries: the node
/// types, then the edge types. What the graph store registers in one batch
/// before a write ([`GraphVocabulary`]).
pub fn graph_schemas() -> Vec<Value> {
    graph_node_type_schemas()
        .into_iter()
        .chain(graph_edge_type_schemas())
        .collect()
}

inventory::submit! {
    GraphVocabulary {
        node_types: &ALL_NODE_TYPES,
        schemas: graph_schemas,
    }
}

/// A snapshot's node name: which component, which day.
fn snapshot_name(value: &Value) -> String {
    let part = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!("{} @ {}", part("component"), part("date"))
}

/// A screen preview's node name: which component, which screen, which commit.
fn preview_name(value: &Value) -> String {
    let part = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    format!(
        "{} {} @ {}",
        part("component"),
        part("route"),
        part("commit")
    )
}

/// The components' snapshots ([`COMPONENT_SNAPSHOT_TYPE`]), kept apart from
/// the catalogue's nodes: one component's of one day, read by the component
/// and a range of days, and kept where the catalogue is (the graph store or
/// the model), moving with it. The first move into the model gave one it
/// carried the id [`crate::moves::first_move_snapshot_id`] makes.
pub static SNAPSHOTS: Apart = Apart {
    type_id: COMPONENT_SNAPSHOT_TYPE,
    subject: "component",
    kept: Kept::Daily {
        day: "day",
        first_move_id: crate::moves::first_move_snapshot_id,
    },
    name: snapshot_name,
};

/// The screens' previews ([`SCREEN_PREVIEW_TYPE`]), kept apart from the
/// catalogue's nodes and in the graph store whatever the catalogue's storage:
/// a picture is not a catalogue object (nothing reads it through the model,
/// and it carries its image). Read by the component.
pub static SCREEN_PREVIEWS: Apart = Apart {
    type_id: SCREEN_PREVIEW_TYPE,
    subject: "component",
    kept: Kept::InGraph,
    name: preview_name,
};

/// The relation types as graph-storage ontology entries.
pub fn graph_edge_type_schemas() -> Vec<Value> {
    EDGE_TYPE_DOCS
        .into_iter()
        .map(|(id, title, description)| {
            json!({
                "$id": format!("gts://{}", graph_type_id(id)),
                "$schema": "http://json-schema.org/draft-07/schema#",
                "title": title,
                "description": description,
                "type": "object",
                "allOf": [{ "$ref": format!("gts://{STATIC_EDGE_FAMILY}") }],
            })
        })
        .collect()
}

/// Deterministic instance id from a stable composite key.
fn anon_id(parts: &[&str]) -> String {
    Uuid::new_v5(&INSTANCE_NS, parts.join("|").as_bytes()).to_string()
}

/// The instance id of a gear node (keyed on crate name).
pub fn gear_instance_id(name: &str) -> String {
    anon_id(&["gear", name])
}

/// The instance id of a version node (keyed on crate name + version number).
pub fn version_instance_id(name: &str, num: &str) -> String {
    anon_id(&["crate_version", name, num])
}

/// The instance id of a custom profile node (keyed on the gear crate name).
pub fn gear_profile_instance_id(name: &str) -> String {
    anon_id(&["gear_profile", name])
}

/// A gear node. `value` is the curated crate payload built by the service.
pub fn gear_node(name: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: GEAR_TYPE,
        instance_id: gear_instance_id(name),
        value,
    }
}

/// Instance id of a kit, keyed on its slug — the identity the kit registry uses,
/// so a kit discovered here and a kit installed in a project are the same thing.
pub fn kit_instance_id(slug: &str) -> String {
    anon_id(&["kit", slug])
}

/// A kit node. `value` is the payload built from its manifest.
pub fn kit_node(slug: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: KIT_TYPE,
        instance_id: kit_instance_id(slug),
        value,
    }
}

/// Instance id of an own service, keyed on its name.
pub fn service_instance_id(name: &str) -> String {
    anon_id(&["service", name])
}

/// An own service node. `value` is the payload built from its `service.gdl`.
pub fn service_node(name: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: SERVICE_TYPE,
        instance_id: service_instance_id(name),
        value,
    }
}

/// Instance id of a micro-frontend, keyed on its package name.
pub fn frontx_instance_id(name: &str) -> String {
    anon_id(&["frontx", name])
}

/// A micro-frontend node. `value` is the payload built from its package.
pub fn frontx_node(name: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: FRONTX_TYPE,
        instance_id: frontx_instance_id(name),
        value,
    }
}

/// Instance id of a field schema, keyed on the GTS type it describes — so a
/// tenant has at most one schema per type and saving one twice replaces it.
pub fn field_schema_instance_id(describes: &str) -> String {
    anon_id(&["field_schema", describes])
}

/// The presentation of one component type. `value` is the schema payload.
pub fn field_schema_node(describes: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: FIELD_SCHEMA_TYPE,
        instance_id: field_schema_instance_id(describes),
        value,
    }
}

/// A crate-version node. `value` is the curated version payload.
pub fn crate_version_node(name: &str, num: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: CRATE_VERSION_TYPE,
        instance_id: version_instance_id(name, num),
        value,
    }
}

/// An editable profile for a gear. The caller owns the profile payload; the
/// service injects its stable `gear_name` identity before persisting it.
pub fn gear_profile_node(name: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: GEAR_PROFILE_TYPE,
        instance_id: gear_profile_instance_id(name),
        value,
    }
}

/// The instance id of a project's gear-repo node (keyed on the project id).
pub fn project_gear_repo_instance_id(project_id: &str) -> String {
    anon_id(&["project_gear_repo", project_id])
}

/// The gear repository connected to one project. `value` carries `project_id`
/// plus `{connection_id, repo, branch}`.
pub fn project_gear_repo_node(project_id: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: PROJECT_GEAR_REPO_TYPE,
        instance_id: project_gear_repo_instance_id(project_id),
        value,
    }
}

/// The instance id of a project's product node (keyed on the project id).
pub fn project_product_instance_id(project_id: &str) -> String {
    anon_id(&["project_product", project_id])
}

/// The product one project is composing. `value` carries `project_id` plus
/// `{product_id, name, gears, profile?, checks?, last_preview?, written?}`:
/// `checks` the engine's verdict per profile (ADR-0057), `last_preview` the
/// latest of them.
pub fn project_product_node(project_id: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: PROJECT_PRODUCT_TYPE,
        instance_id: project_product_instance_id(project_id),
        value,
    }
}

/// Instance id of a component's snapshot for one day: a second sync on the
/// same day replaces that day's snapshot rather than adding one.
pub fn component_snapshot_instance_id(component: &str, date: &str) -> String {
    anon_id(&["component_snapshot", component, date])
}

/// Instance id of one screen's preview in one build: the same screen of the
/// same commit taken again replaces the picture.
pub fn screen_preview_instance_id(component: &str, commit: &str, route: &str) -> String {
    anon_id(&["screen_preview", component, commit, route])
}

/// One screen's preview.
pub fn screen_preview_node(component: &str, commit: &str, route: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: SCREEN_PREVIEW_TYPE,
        instance_id: screen_preview_instance_id(component, commit, route),
        value,
    }
}

/// Instance id of a board's gear, keyed on the board and the issue (or, for
/// a draft, its title).
pub fn roadmap_item_instance_id(board: &str, key: &str) -> String {
    anon_id(&["roadmap_item", board, key])
}

/// A gear on a roadmap board.
pub fn roadmap_item_node(board: &str, key: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: ROADMAP_ITEM_TYPE,
        instance_id: roadmap_item_instance_id(board, key),
        value,
    }
}

/// One component's snapshot for one day.
pub fn component_snapshot_node(component: &str, date: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: COMPONENT_SNAPSHOT_TYPE,
        instance_id: component_snapshot_instance_id(component, date),
        value,
    }
}

/// gear → crate_version.
pub fn has_version_edge(gear_id: &str, version_id: &str) -> GtsEdge {
    GtsEdge {
        type_id: REL_HAS_VERSION,
        from: gear_id.to_string(),
        to: version_id.to_string(),
    }
}

/// Instance id of one catalogue source: the organization, the repository
/// (case-folded, as GitHub folds it), the ref and the mode. Saving the same
/// source twice is one source.
pub fn source_instance_id(org: &str, repo: &str, git_ref: &str, mode: &str) -> String {
    anon_id(&[
        "source",
        org,
        &repo.trim().to_ascii_lowercase(),
        git_ref.trim(),
        mode.trim(),
    ])
}

/// A catalogue source node.
pub fn source_node(instance_id: String, value: Value) -> GtsNode {
    GtsNode {
        type_id: SOURCE_TYPE,
        instance_id,
        value,
    }
}

/// Instance id of a registry entry: the organization and the component's
/// name, case-folded, so `Studio-Tasks` and `studio-tasks` are one entry.
pub fn registry_entry_instance_id(org: &str, name: &str) -> String {
    anon_id(&["registry_entry", org, &name.trim().to_ascii_lowercase()])
}

/// A registry entry node.
pub fn registry_entry_node(org: &str, name: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: REGISTRY_ENTRY_TYPE,
        instance_id: registry_entry_instance_id(org, name),
        value,
    }
}

/// Instance id of an occurrence: the entry it belongs to, the project, the
/// repository and the path in it.
pub fn occurrence_instance_id(entry_id: &str, project: &str, repo: &str, path: &str) -> String {
    anon_id(&[
        "occurrence",
        entry_id,
        project,
        &repo.trim().to_ascii_lowercase(),
        path,
    ])
}

/// An occurrence node.
pub fn occurrence_node(instance_id: String, value: Value) -> GtsNode {
    GtsNode {
        type_id: OCCURRENCE_TYPE,
        instance_id,
        value,
    }
}

/// Instance id of a registry read: one repository of one project, through
/// one connection, at one ref.
pub fn registry_read_instance_id(org: &str, project: &str, repo_key: &str) -> String {
    anon_id(&["registry_read", org, project, repo_key])
}

/// A registry read node.
pub fn registry_read_node(instance_id: String, value: Value) -> GtsNode {
    GtsNode {
        type_id: REGISTRY_READ_TYPE,
        instance_id,
        value,
    }
}

/// Instance id of an organization's registry settings.
pub fn registry_settings_instance_id(org: &str) -> String {
    anon_id(&["registry_settings", org])
}

/// The organization's registry settings node.
pub fn registry_settings_node(org: &str, value: Value) -> GtsNode {
    GtsNode {
        type_id: REGISTRY_SETTINGS_TYPE,
        instance_id: registry_settings_instance_id(org),
        value,
    }
}

/// A registry decision node. Its id is drawn fresh: every decision is its own.
pub fn registry_decision_node(instance_id: String, value: Value) -> GtsNode {
    GtsNode {
        type_id: REGISTRY_DECISION_TYPE,
        instance_id,
        value,
    }
}

/// registry_entry → registry_decision.
pub fn decided_edge(entry_id: &str, decision_id: &str) -> GtsEdge {
    GtsEdge {
        type_id: REL_DECIDED,
        from: entry_id.to_string(),
        to: decision_id.to_string(),
    }
}

/// registry_entry → occurrence.
pub fn found_in_edge(entry_id: &str, occurrence_id: &str) -> GtsEdge {
    GtsEdge {
        type_id: REL_FOUND_IN,
        from: entry_id.to_string(),
        to: occurrence_id.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registry's keys are deterministic and case-blind where GitHub is.
    #[test]
    fn registry_keys_are_stable_and_fold_case() {
        assert_eq!(
            registry_entry_instance_id("o", "Studio-Tasks"),
            registry_entry_instance_id("o", "studio-tasks")
        );
        assert_ne!(
            registry_entry_instance_id("o1", "a"),
            registry_entry_instance_id("o2", "a")
        );
        assert_eq!(
            source_instance_id("o", "Acme/Gears", "main", "gears"),
            source_instance_id("o", "acme/gears", "main", "gears")
        );
        assert_ne!(
            source_instance_id("o", "acme/gears", "main", "gears"),
            source_instance_id("o", "acme/gears", "main", "frontx")
        );
        assert_eq!(graph_edge_type_schemas().len(), ALL_EDGE_TYPES.len());
        assert_eq!(graph_edge_type_schemas()[1]["title"], "FoundIn");
    }

    /// The GTS grammar allows exactly four name tokens before the version in
    /// each `~`-segment; the v2 gear enforces it where the v1 gear did not.
    #[test]
    fn every_type_leaf_is_a_valid_gts_segment() {
        for id in ALL_NODE_TYPES
            .into_iter()
            .chain([COMPONENT_SNAPSHOT_TYPE, SCREEN_PREVIEW_TYPE])
            .chain(ALL_EDGE_TYPES)
        {
            let leaf = id.strip_prefix("gts.").unwrap_or(id).trim_end_matches('~');
            let tokens: Vec<&str> = leaf.split('.').collect();
            assert!(
                tokens.len() == 5 && tokens[4].starts_with('v'),
                "{id}: expected vendor.package.namespace.type.vN, got {tokens:?}"
            );
        }
    }

    /// The id every other surface names a type by, taken off the end of the
    /// ancestry graph-storage stores it under.
    #[test]
    fn a_derived_type_id_reduces_to_its_leaf() {
        assert_eq!(leaf_type_id(&graph_type_id(GEAR_TYPE)), GEAR_TYPE);
        assert_eq!(leaf_type_id(&graph_type_id(KIT_TYPE)), KIT_TYPE);
        // An id that is already a leaf is its own leaf.
        assert_eq!(leaf_type_id(GEAR_TYPE), GEAR_TYPE);
        // And a type this gear never registered reduces the same way, which is
        // the point: the Objects page lists other gears' types too.
        assert_eq!(
            leaf_type_id(
                "gts.cf.core.graph.node.v1~cf.core.graph.owned_node.v1~cf.studio.artifact.file.v1~"
            ),
            "gts.cf.studio.artifact.file.v1~"
        );
    }

    /// The history reads filter on these two; graph-storage refuses a filter
    /// on a path the type did not declare, and a declaration without a typed
    /// property is refused at registration.
    #[test]
    fn the_snapshot_type_indexes_what_history_filters_on() {
        let schema = graph_snapshot_type_schema();
        assert_eq!(
            schema["x-gts-traits"]["index"],
            json!(["/payload/component", "/payload/day"])
        );
        let props = &schema["allOf"][1]["properties"]["payload"]["properties"];
        assert_eq!(props["component"]["type"], "string");
        assert_eq!(props["day"]["type"], "integer");
        assert!(!ALL_NODE_TYPES.contains(&COMPONENT_SNAPSHOT_TYPE));
    }

    /// The preview reads filter on the component; a picture is no component.
    #[test]
    fn the_screen_preview_type_indexes_what_a_map_asks_for() {
        let schema = graph_screen_preview_type_schema();
        assert_eq!(
            schema["x-gts-traits"]["index"],
            json!(["/payload/component", "/payload/commit"])
        );
        let props = &schema["allOf"][1]["properties"]["payload"]["properties"];
        assert_eq!(props["component"]["type"], "string");
        assert_eq!(props["commit"]["type"], "string");
        assert!(!ALL_NODE_TYPES.contains(&SCREEN_PREVIEW_TYPE));
        assert!(
            type_schemas()
                .iter()
                .any(|s| s["$id"] == format!("gts://{SCREEN_PREVIEW_TYPE}"))
        );
    }

    #[test]
    fn graph_type_ids_derive_from_a_family_and_round_trip() {
        let id = graph_type_id(GEAR_TYPE);
        assert!(id.starts_with(OWNED_NODE_FAMILY), "{id}");
        assert!(id.ends_with("cf.studio.catalog.gear.v1~"), "{id}");
        assert_eq!(our_type_from_graph(&id), Some(GEAR_TYPE));
        assert!(graph_type_id(REL_HAS_VERSION).starts_with(STATIC_EDGE_FAMILY));
    }
}
