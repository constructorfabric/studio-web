//! The Application model kit's backend: its `kit.json`, which Studio reads as a built-in kit's
//! once it links this crate (`studio_kit_ports::composition::LinkedKit`).

inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}
