//! The catalogue's node types and relations, as the model keeps them
//! (ADR-0066 §8a), and how they move there: registered here, so the core's
//! store names none of them
//! (`studio_kit_ports::catalog_graph::{HeldNodeTypes, HeldRelations, HeldMoves}`).

use studio_kit_ports::catalog_graph::gts as cgts;
use studio_kit_ports::catalog_graph::{
    HeldMoves, HeldNodeTypes, HeldRelations, ModelEntity, ModelRelation,
};

pub(super) const GEAR: &str = "studio-components-catalog";

/// Each catalogue node type this gear writes, the model type it becomes, and
/// how it is named.
const ENTITIES: [ModelEntity; 15] = [
    (
        cgts::GEAR_TYPE,
        "gear",
        "Gear",
        "A gear: a published crate or one found in a repository.",
    ),
    (
        cgts::CRATE_VERSION_TYPE,
        "gear-version",
        "Gear Version",
        "One published version of a gear.",
    ),
    (
        cgts::GEAR_PROFILE_TYPE,
        "gear-profile",
        "Gear Profile",
        "What an organization says about a gear, kept apart from its source.",
    ),
    (
        cgts::KIT_TYPE,
        "catalog-kit",
        "Catalog Kit",
        "A set of files a project installs into its repositories.",
    ),
    (
        cgts::FRONTX_TYPE,
        "frontx-package",
        "FrontX Package",
        "A FrontX micro-frontend package.",
    ),
    (
        cgts::SERVICE_TYPE,
        "catalog-service",
        "Catalog Service",
        "A service image and its service.gdl declaration, distinct from a gear crate.",
    ),
    (
        cgts::FIELD_SCHEMA_TYPE,
        "component-field-schema",
        "Component Field Schema",
        "Which fields a page shows for one component type, and where each is read.",
    ),
    (
        cgts::COMPONENT_SNAPSHOT_TYPE,
        "component-snapshot",
        "Component Snapshot",
        "What one component's fields said on one day.",
    ),
    (
        cgts::ROADMAP_ITEM_TYPE,
        "roadmap-item",
        "Roadmap Item",
        "A gear on a roadmap board, planned whether or not it exists yet.",
    ),
    (
        cgts::SOURCE_TYPE,
        "catalog-source",
        "Catalog Source",
        "A repository an organization's catalogue reads, its ref and mode.",
    ),
    (
        cgts::REGISTRY_ENTRY_TYPE,
        "registry-entry",
        "Registry Entry",
        "A component of an organization's registry and where it is in its lifecycle.",
    ),
    (
        cgts::OCCURRENCE_TYPE,
        "registry-occurrence",
        "Registry Occurrence",
        "Where a registry entry was found: project, repository, ref, path.",
    ),
    (
        cgts::REGISTRY_READ_TYPE,
        "registry-read",
        "Registry Read",
        "One repository the registry walk read, and what it found unchanged.",
    ),
    (
        cgts::REGISTRY_SETTINGS_TYPE,
        "registry-settings",
        "Registry Settings",
        "An organization's registry settings: the projects its walk skips.",
    ),
    (
        cgts::REGISTRY_DECISION_TYPE,
        "registry-decision",
        "Registry Decision",
        "A decision a person made about a registry entry, and why.",
    ),
];

/// The node types of [`ENTITIES`].
const TYPE_IDS: [&str; 15] = [
    cgts::GEAR_TYPE,
    cgts::CRATE_VERSION_TYPE,
    cgts::GEAR_PROFILE_TYPE,
    cgts::KIT_TYPE,
    cgts::FRONTX_TYPE,
    cgts::SERVICE_TYPE,
    cgts::FIELD_SCHEMA_TYPE,
    cgts::COMPONENT_SNAPSHOT_TYPE,
    cgts::ROADMAP_ITEM_TYPE,
    cgts::SOURCE_TYPE,
    cgts::REGISTRY_ENTRY_TYPE,
    cgts::OCCURRENCE_TYPE,
    cgts::REGISTRY_READ_TYPE,
    cgts::REGISTRY_SETTINGS_TYPE,
    cgts::REGISTRY_DECISION_TYPE,
];

/// Each catalogue relation: its type, the model relation, source, target, verb.
const RELATIONS: [ModelRelation; 3] = [
    (
        cgts::REL_HAS_VERSION,
        "has_version",
        "gear",
        "gear-version",
        "has",
    ),
    (
        cgts::REL_FOUND_IN,
        "found_in",
        "registry-entry",
        "registry-occurrence",
        "found in",
    ),
    (
        cgts::REL_DECIDED,
        "decided",
        "registry-entry",
        "registry-decision",
        "decided",
    ),
];

/// The model types a domain search reads.
const SEARCHABLE: [&str; 6] = [
    "gear",
    "catalog-kit",
    "frontx-package",
    "catalog-service",
    "registry-entry",
    "roadmap-item",
];

inventory::submit! {
    HeldNodeTypes {
        gear: GEAR,
        type_ids: &TYPE_IDS,
        entities: &ENTITIES,
    }
}

inventory::submit! {
    HeldRelations {
        gear: GEAR,
        relations: &RELATIONS,
        searchable: &SEARCHABLE,
    }
}

/// The node types the first move into the model did not map: services were
/// added to the catalogue after it, so a tenant it finished still has them in
/// the graph store.
const MOVED_ON_UPGRADE: [&str; 1] = [cgts::SERVICE_TYPE];

inventory::submit! {
    HeldMoves {
        gear: GEAR,
        // A component's daily field values go through the store's snapshot
        // calls, read by component and day, not listed with the catalogue.
        snapshot_type: Some(cgts::COMPONENT_SNAPSHOT_TYPE),
        moved_on_upgrade: &MOVED_ON_UPGRADE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entity_is_one_of_the_type_ids_in_order() {
        let ids: Vec<&str> = ENTITIES.iter().map(|e| e.0).collect();
        assert_eq!(ids, TYPE_IDS);
        for r in RELATIONS {
            assert!(ENTITIES.iter().any(|e| e.1 == r.2), "{} source", r.1);
            assert!(ENTITIES.iter().any(|e| e.1 == r.3), "{} target", r.1);
        }
        for s in SEARCHABLE {
            assert!(ENTITIES.iter().any(|e| e.1 == s), "{s}");
        }
        for t in MOVED_ON_UPGRADE
            .into_iter()
            .chain([cgts::COMPONENT_SNAPSHOT_TYPE])
        {
            assert!(TYPE_IDS.contains(&t), "{t} is moved, so it is held here");
        }
    }
}
