use serde_json::json;

use super::{GENESIS, canonical, first_break, link, without_nul};

#[test]
fn canonical_json_sorts_keys_at_every_depth_and_has_no_whitespace() {
    let a = json!({ "b": 1, "a": { "y": [2, { "d": "x", "c": null }], "x": true } });
    assert_eq!(
        canonical(&a),
        r#"{"a":{"x":true,"y":[2,{"c":null,"d":"x"}]},"b":1}"#
    );
}

#[test]
fn the_same_event_built_in_another_order_hashes_the_same() {
    let one = json!({ "seq": 1, "action": "kit.installed", "detail": { "version": "0.1.0" } });
    let mut other = serde_json::Map::new();
    other.insert("detail".into(), json!({ "version": "0.1.0" }));
    other.insert("action".into(), json!("kit.installed"));
    other.insert("seq".into(), json!(1));
    assert_eq!(link(GENESIS, &one), link(GENESIS, &other.into()));
}

#[test]
fn each_hash_follows_the_one_before() {
    let first = json!({ "seq": 1 });
    let second = json!({ "seq": 2 });
    let h1 = link(GENESIS, &first);
    let h2 = link(&h1, &second);
    assert_eq!(h1.len(), 64, "hex SHA-256");
    assert_ne!(
        h2,
        link(GENESIS, &second),
        "the previous hash is part of it"
    );
    assert_eq!(
        first_break(
            GENESIS,
            [(1, h1.as_str(), &first), (2, h2.as_str(), &second)]
        ),
        None
    );
}

#[test]
fn an_edited_event_is_named_where_the_chain_breaks() {
    let first = json!({ "seq": 1, "outcome": "done" });
    let second = json!({ "seq": 2 });
    let h1 = link(GENESIS, &first);
    let h2 = link(&h1, &second);
    let edited = json!({ "seq": 1, "outcome": "refused" });
    assert_eq!(
        first_break(
            GENESIS,
            [(1, h1.as_str(), &edited), (2, h2.as_str(), &second)]
        ),
        Some(1)
    );
}

#[test]
fn nul_characters_are_taken_out_of_strings_and_keys() {
    let v = without_nul(json!({ "a\u{0}b": ["x\u{0}y", 1], "c": "ok" }));
    assert_eq!(v, json!({ "ab": ["xy", 1], "c": "ok" }));
}
