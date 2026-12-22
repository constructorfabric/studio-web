//! What the move of the catalogue into the model reads of its first version
//! (ADR-0066 §8a): the ids that version wrote stay readable, and what it left
//! behind moves on a tenant's next touch.
//!
//! The core's model store keeps two markers per gear and tenant,
//! `catalog-moved-v1` and `catalog-moved-v2`. A tenant the first version
//! finished has its snapshots in the model under the ids
//! [`first_move_snapshot_id`] makes, and its services ([`MOVED_ON_UPGRADE`])
//! still in the graph store; the second version moves those, and only those.
//! The components catalogue says so through its registration
//! (`studio_kit_ports::catalog_graph::HeldMoves`), with these.

use serde_json::Value;

use crate::gts;

/// The node types the first move into the model did not map: services were
/// added to the catalogue after it, so a tenant it finished still has them in
/// the graph store.
pub const MOVED_ON_UPGRADE: [&str; 1] = [gts::SERVICE_TYPE];

/// The id the first move gave a snapshot it carried into the model, made from
/// the snapshot's payload: `snapshot:<component>:<day>`. A snapshot written
/// since keeps its own id ([`gts::component_snapshot_instance_id`]).
#[must_use]
pub fn first_move_snapshot_id(payload: &Value) -> String {
    format!(
        "snapshot:{}:{}",
        payload
            .get("component")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        payload
            .get("day")
            .and_then(Value::as_i64)
            .unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use studio_kit_ports::catalog_graph::Kept;

    /// The ids the first move wrote are data: a snapshot it carried is kept
    /// under this id, and a later move must name it the same way.
    #[test]
    fn the_first_moves_snapshot_ids_stay_what_it_wrote() {
        assert_eq!(
            first_move_snapshot_id(&json!({"component": "cf-gears-toolkit", "day": 20716})),
            "snapshot:cf-gears-toolkit:20716"
        );
        assert_eq!(first_move_snapshot_id(&json!({})), "snapshot::0");
        let Kept::Daily { first_move_id, day } = gts::SNAPSHOTS.kept else {
            panic!("snapshots are kept by day");
        };
        assert_eq!(day, "day");
        assert_eq!(
            first_move_id(&json!({"component": "a", "day": 3})),
            "snapshot:a:3"
        );
    }
}
