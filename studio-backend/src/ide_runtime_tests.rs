use std::collections::BTreeSet;

use super::*;

fn protocol() -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("kits/ide/bridge")
        .join("protocol.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{} is the bridge's one source of names: {e}",
            path.display()
        )
    });
    serde_json::from_str(&text).expect("protocol.json is JSON")
}

fn control_of(protocol: &serde_json::Value, version: &str) -> IdeControl {
    let c = &protocol["control"][version];
    let s = |k: &str| -> &'static str {
        Box::leak(c[k].as_str().expect(k).to_owned().into_boxed_str())
    };
    IdeControl {
        path: s("path"),
        header: s("header"),
        token_env: s("tokenEnv"),
    }
}

#[test]
fn the_control_endpoints_are_the_protocols() {
    let protocol = protocol();
    assert_eq!(CONTROL_V2, control_of(&protocol, "v2"));
    assert_eq!(CONTROL_V1, control_of(&protocol, "v1"));
}

#[test]
fn the_capabilities_are_the_protocols() {
    let protocol = protocol();
    let listed: Vec<&str> = protocol["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let ours: Vec<&str> = Capability::ALL.into_iter().map(Capability::name).collect();
    assert_eq!(ours, listed);
}

#[test]
fn every_method_needs_the_capability_the_protocol_names() {
    let protocol = protocol();
    let methods = protocol["control"]["methods"].as_object().unwrap();
    assert!(!methods.is_empty());
    for (method, capability) in methods {
        assert_eq!(
            method_capability(method).map(Capability::name),
            capability.as_str(),
            "{method}"
        );
    }
}

#[test]
fn ids_are_unique_and_exactly_one_runtime_is_the_default() {
    let ids: Vec<&str> = all().map(|r| r.id).collect();
    let unique: BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len(), "{ids:?}");
    let defaults: Vec<&str> = all().filter(|r| r.default).map(|r| r.id).collect();
    assert_eq!(defaults, [testing::DEFAULT]);
}

/// What this build links beside the tests' own: at most one runtime may be
/// the default, and no two share an id. With no IDE kit linked, none.
#[test]
fn the_linked_runtimes_have_one_default_at_most() {
    let linked: Vec<&IdeRuntime> = inventory::iter::<IdeRuntime>
        .into_iter()
        .filter(|r| !testing::is_fake(r))
        .collect();
    let unique: BTreeSet<&str> = linked.iter().map(|r| r.id).collect();
    assert_eq!(linked.len(), unique.len(), "{unique:?}");
    assert!(linked.iter().filter(|r| r.default).count() <= 1);
}

/// The core sees only the tests' runtimes, whichever IDE kit is linked.
#[test]
fn the_core_tests_see_only_their_own_runtimes() {
    assert!(all().all(testing::is_fake));
    assert!(by_id(testing::DEFAULT).is_some());
}

#[test]
fn a_call_the_runtime_cannot_answer_is_a_sentence() {
    let minimal = by_id(testing::MINIMAL).unwrap();
    assert!(!minimal.can(Capability::InstallKit));
    assert_eq!(
        minimal.cannot(Capability::InstallKit),
        "this IDE (Fake minimal IDE) cannot install a kit"
    );
}

#[test]
fn a_session_without_a_label_is_the_default_runtimes() {
    assert_eq!(of_label(None).unwrap().id, testing::DEFAULT);
    assert_eq!(of_label(Some("  ")).unwrap().id, testing::DEFAULT);
    assert_eq!(
        of_label(Some(testing::MINIMAL)).unwrap().id,
        testing::MINIMAL
    );
    assert!(of_label(Some("emacs")).is_none());
}

#[test]
fn a_deployment_names_its_ide_or_takes_the_default() {
    assert_eq!(resolve(None).unwrap().id, testing::DEFAULT);
    assert_eq!(resolve(Some("")).unwrap().id, testing::DEFAULT);
    assert_eq!(
        resolve(Some(testing::MINIMAL)).unwrap().id,
        testing::MINIMAL
    );
    let err = resolve(Some("emacs")).unwrap_err().to_string();
    assert!(err.contains("no IDE called `emacs`"), "{err}");
    assert!(
        err.contains(testing::DEFAULT) && err.contains(testing::MINIMAL),
        "{err}"
    );
}
