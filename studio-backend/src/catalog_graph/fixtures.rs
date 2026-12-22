//! Types of the stores' tests' own: a vocabulary, a gear that keeps it, the
//! records it keeps apart and how they move, given on a test's thread in
//! place of the linked kits' ([`super::held::testing::hold`]).

use serde_json::{Value, json};
use studio_kit_ports::catalog_graph::{
    Apart, GraphVocabulary, GtsEdge, GtsNode, HeldMoves, HeldNodeTypes, HeldRelations, Kept,
    ModelEntity, ModelRelation, OWNED_NODE_FAMILY, STATIC_EDGE_FAMILY, graph_edge_type_id,
    graph_node_type_id,
};

use super::held::testing::{Held, Reset, hold};

/// The gear the fixtures are kept by. No kit brings it, so it runs.
pub(super) const GEAR: &str = "catalog-graph-fixture";

pub(super) const ITEM_TYPE: &str = "gts.cf.studio.fixture.item.v1~";
pub(super) const PART_TYPE: &str = "gts.cf.studio.fixture.part.v1~";
/// Added after the first move into the model: left in the graph store by it.
pub(super) const LATE_TYPE: &str = "gts.cf.studio.fixture.late.v1~";
/// Records kept by day apart from the nodes ([`DATED`]).
pub(super) const DATED_TYPE: &str = "gts.cf.studio.fixture.dated.v1~";
/// Records kept in the graph store whatever the storage ([`PICTURES`]).
pub(super) const PICTURE_TYPE: &str = "gts.cf.studio.fixture.picture.v1~";
pub(super) const HAS_PART: &str = "gts.cf.studio.fixture.has_part.v1~";

/// The node types a list reads: every one but the records kept apart.
pub(super) const NODE_TYPES: [&str; 3] = [ITEM_TYPE, PART_TYPE, LATE_TYPE];

const ENTITIES: [ModelEntity; 4] = [
    (ITEM_TYPE, "fixture-item", "Item", "An item."),
    (PART_TYPE, "fixture-part", "Part", "A part of an item."),
    (
        LATE_TYPE,
        "fixture-late",
        "Late",
        "Added after the first move.",
    ),
    (
        DATED_TYPE,
        "fixture-dated",
        "Dated",
        "One subject's record of a day.",
    ),
];

const RELATIONS: [ModelRelation; 1] = [(
    HAS_PART,
    "fixture-has-part",
    "fixture-item",
    "fixture-part",
    "has part",
)];

static NODE_TYPES_HELD: HeldNodeTypes = HeldNodeTypes {
    gear: GEAR,
    type_ids: &[ITEM_TYPE, PART_TYPE, LATE_TYPE, DATED_TYPE, PICTURE_TYPE],
    entities: &ENTITIES,
};

static RELATIONS_HELD: HeldRelations = HeldRelations {
    gear: GEAR,
    relations: &RELATIONS,
    searchable: &["fixture-item"],
};

/// The id the first move gave a dated record it carried.
pub(super) fn first_move_id(v: &Value) -> String {
    format!(
        "first:{}:{}",
        v.get("subject").and_then(Value::as_str).unwrap_or_default(),
        v.get("day").and_then(Value::as_i64).unwrap_or_default()
    )
}

fn named(v: &Value) -> String {
    format!(
        "{} @ {}",
        v.get("subject").and_then(Value::as_str).unwrap_or_default(),
        v.get("day").and_then(Value::as_i64).unwrap_or_default()
    )
}

pub(super) static DATED: Apart = Apart {
    type_id: DATED_TYPE,
    subject: "subject",
    kept: Kept::Daily {
        day: "day",
        first_move_id,
    },
    name: named,
};

pub(super) static PICTURES: Apart = Apart {
    type_id: PICTURE_TYPE,
    subject: "subject",
    kept: Kept::InGraph,
    name: named,
};

static MOVES: HeldMoves = HeldMoves {
    gear: GEAR,
    daily: Some(&DATED),
    moved_on_upgrade: &[LATE_TYPE],
};

fn schemas() -> Vec<Value> {
    let node = |t: &str| {
        json!({
            "$id": format!("gts://{}", graph_node_type_id(t)),
            "allOf": [{ "$ref": format!("gts://{OWNED_NODE_FAMILY}") }],
        })
    };
    let edge = json!({
        "$id": format!("gts://{}", graph_edge_type_id(HAS_PART)),
        "allOf": [{ "$ref": format!("gts://{STATIC_EDGE_FAMILY}") }],
    });
    NODE_TYPES
        .into_iter()
        .chain([DATED_TYPE, PICTURE_TYPE])
        .map(node)
        .chain([edge])
        .collect()
}

pub(super) static VOCABULARY: GraphVocabulary = GraphVocabulary {
    node_types: &NODE_TYPES,
    schemas,
};

static ALL_NODE_TYPES_HELD: [&HeldNodeTypes; 1] = [&NODE_TYPES_HELD];
static ALL_RELATIONS_HELD: [&HeldRelations; 1] = [&RELATIONS_HELD];
static ALL_MOVES: [&HeldMoves; 1] = [&MOVES];
static ALL_VOCABULARIES: [&GraphVocabulary; 1] = [&VOCABULARY];

/// The fixtures, in place of the linked registrations on this thread until
/// the answer is dropped.
pub(super) fn held() -> Reset {
    hold(Held {
        node_types: &ALL_NODE_TYPES_HELD,
        relations: &ALL_RELATIONS_HELD,
        moves: &ALL_MOVES,
        vocabularies: &ALL_VOCABULARIES,
    })
}

pub(super) fn item(name: &str) -> GtsNode {
    GtsNode {
        type_id: ITEM_TYPE,
        instance_id: format!("item:{name}"),
        value: json!({ "name": name }),
    }
}

pub(super) fn part(name: &str) -> GtsNode {
    GtsNode {
        type_id: PART_TYPE,
        instance_id: format!("part:{name}"),
        value: json!({ "name": name }),
    }
}

pub(super) fn has_part(item: &GtsNode, part: &GtsNode) -> GtsEdge {
    GtsEdge {
        type_id: HAS_PART,
        from: item.instance_id.clone(),
        to: part.instance_id.clone(),
    }
}

pub(super) fn dated(subject: &str, day: i64) -> GtsNode {
    GtsNode {
        type_id: DATED_TYPE,
        instance_id: format!("dated:{subject}:{day}"),
        value: json!({ "subject": subject, "day": day }),
    }
}

pub(super) fn picture(subject: &str, route: &str) -> GtsNode {
    GtsNode {
        type_id: PICTURE_TYPE,
        instance_id: format!("picture:{subject}:{route}"),
        value: json!({ "subject": subject, "route": route, "image": "data:,x" }),
    }
}
