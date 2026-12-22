//! What the catalogue graph's stores read and write, named by no gear: a node
//! and an edge to persist, and the ids graph-storage keeps a type under.
//!
//! The vocabulary the nodes are written in (their type ids, instance ids and
//! schemas) is not here: it is the crate that defines it, shared by the kits
//! that write it (`kits/shared/catalog-graph`).

use serde_json::Value;

/// A GTS node to persist: type id, deterministic instance id, and payload.
#[derive(Debug, Clone)]
pub struct GtsNode {
    pub type_id: &'static str,
    pub instance_id: String,
    pub value: Value,
}

/// A GTS edge to persist: type id and endpoint instance ids.
#[derive(Debug, Clone)]
pub struct GtsEdge {
    pub type_id: &'static str,
    pub from: String,
    pub to: String,
}

/// The graph-storage family a catalogue node type derives from: catalogue rows
/// are *owned* nodes (the graph is where they live).
pub const OWNED_NODE_FAMILY: &str = "gts.cf.core.graph.node.v1~cf.core.graph.owned_node.v1~";

/// The graph-storage family a catalogue edge type derives from: *static*
/// edges, replaced wholesale by a re-sync.
pub const STATIC_EDGE_FAMILY: &str = "gts.cf.core.graph.edge.v1~cf.core.graph.static_edge.v1~";

/// The type id graph-storage stores a node type under.
///
/// Graph-storage requires every producer type to derive from one of its
/// families, and a derived type carries its ancestry in the identifier:
/// `gts.cf.studio.x.item.v1~` becomes
/// `gts.cf.core.graph.node.v1~cf.core.graph.owned_node.v1~cf.studio.x.item.v1~`.
#[must_use]
pub fn graph_node_type_id(our_type: &str) -> String {
    let leaf = our_type.strip_prefix("gts.").unwrap_or(our_type);
    format!("{OWNED_NODE_FAMILY}{leaf}")
}

/// The type id graph-storage stores an edge type under, as
/// [`graph_node_type_id`] for a node type.
#[must_use]
pub fn graph_edge_type_id(our_type: &str) -> String {
    let leaf = our_type.strip_prefix("gts.").unwrap_or(our_type);
    format!("{STATIC_EDGE_FAMILY}{leaf}")
}

/// The leaf of a graph-storage type id: the last `~`-segment, back in `gts.`
/// form.
///
/// A derived id carries its ancestry --
/// `gts.cf.core.graph.node.v1~cf.core.graph.owned_node.v1~cf.studio.x.item.v1~`
/// -- and the leaf is the type itself, `gts.cf.studio.x.item.v1~`. That is the
/// id everything outside graph-storage names a type by, and the id the
/// studio's per-type records are keyed on, so a type listed from the graph and
/// a schema written for it meet on the same string. It works for any type,
/// including the ones other gears (or another deployment) registered.
#[must_use]
pub fn leaf_type_id(graph_type: &str) -> String {
    let body = graph_type.strip_prefix("gts.").unwrap_or(graph_type);
    let leaf = body
        .split('~')
        .rfind(|segment| !segment.is_empty())
        .unwrap_or(body);
    format!("gts.{leaf}~")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEM: &str = "gts.cf.studio.example.item.v1~";
    const LINK: &str = "gts.cf.studio.example.links.v1~";

    #[test]
    fn a_graph_type_id_derives_from_its_family_and_reduces_to_its_leaf() {
        let node = graph_node_type_id(ITEM);
        assert_eq!(
            node,
            "gts.cf.core.graph.node.v1~cf.core.graph.owned_node.v1~cf.studio.example.item.v1~"
        );
        let edge = graph_edge_type_id(LINK);
        assert!(edge.starts_with(STATIC_EDGE_FAMILY), "{edge}");
        assert_eq!(leaf_type_id(&node), ITEM);
        assert_eq!(leaf_type_id(&edge), LINK);
        // An id that is already a leaf is its own leaf.
        assert_eq!(leaf_type_id(ITEM), ITEM);
        // And a type no catalogue registered reduces the same way.
        assert_eq!(
            leaf_type_id(
                "gts.cf.core.graph.node.v1~cf.core.graph.owned_node.v1~cf.studio.artifact.file.v1~"
            ),
            "gts.cf.studio.artifact.file.v1~"
        );
    }
}
