//! A profile read from a repository: the Python engine's recorded answers.

mod common;

use common::{Changed, faults, scope, unpacked};
use serde_json::{Value as Json, json};
use spec_graph_engine::infer::infer;
use spec_graph_engine::rules::Settings;

#[test]
fn infers_what_the_python_engine_did() {
    let cases: Json = serde_json::from_str(include_str!("../golden/infer_cases.json")).unwrap();
    let golden: Json = serde_json::from_str(include_str!("golden/infer.json")).unwrap();
    for (name, case) in cases.as_object().unwrap() {
        let golden = &golden[name];
        let repository = Changed {
            faults: unpacked(&faults(), golden),
            files: serde_json::from_value(case["files"].clone()).unwrap(),
        };
        let settings = Settings {
            profile: case.get("project"),
            ..Settings::default()
        };
        let got = infer(&repository, &scope(&golden["scope"]), settings, true).unwrap();
        let got = json!(got);
        let mut expected = golden["answer"].clone();
        if let Some(effect) = expected.get_mut("effect") {
            // it says so when no language is proposed too
            let none = effect["by_language"]
                .as_object()
                .is_none_or(|l| l.is_empty());
            if none {
                effect.as_object_mut().unwrap().remove("by_language");
            }
        }
        for (field, expected) in expected.as_object().unwrap() {
            assert_eq!(&got[field], expected, "{name}: {field}");
        }
        assert_eq!(
            got.get("effect").is_some(),
            expected.get("effect").is_some()
        );
    }
}
