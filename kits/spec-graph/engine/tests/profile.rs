//! Profiles: the Python engine's recorded answers, then what differs on purpose.

use serde_json::{Value as Json, json};
use spec_graph_engine::profile::{Globs, Profile};

fn resolved(case: &Json) -> (Profile, Vec<String>) {
    let text = |key: &str| case.get(key).and_then(Json::as_str);
    Profile::resolve(text("repository"), text("documents"), case.get("project"))
}

fn assert_holds(got: &Json, expected: &Json, at: &str) {
    if let (Some(got), Some(expected)) = (got.as_object(), expected.as_object()) {
        // what no rule reads is not kept
        let read = |key: &String| {
            !(at.ends_with(": documents") && ["layout", "root"].contains(&key.as_str()))
        };
        for (key, value) in expected.iter().filter(|(k, _)| read(k)) {
            assert_holds(&got[key], value, &format!("{at}.{key}"));
        }
    } else {
        assert_eq!(got, expected, "{at}");
    }
}

#[test]
fn resolves_as_the_python_engine_did() {
    let cases: Json = serde_json::from_str(include_str!("../golden/profile_cases.json")).unwrap();
    let golden: Json = serde_json::from_str(include_str!("golden/profile.json")).unwrap();
    for (name, case) in cases.as_object().unwrap() {
        let (profile, problems) = resolved(case);
        assert_eq!(json!(problems), golden[name]["problems"], "{name}");
        let expected: Profile = serde_json::from_value(golden[name]["profile"].clone()).unwrap();
        assert_eq!(format!("{profile:?}"), format!("{expected:?}"), "{name}");
        // shown as it is, but for the lists it leaves empty
        let (Json::Object(shown), Json::Object(says)) = (json!(profile), &golden[name]["profile"])
        else {
            panic!("{name}")
        };
        for (section, said) in says {
            assert_holds(&shown[section], said, &format!("{name}: {section}"));
        }
    }
}

#[test]
fn what_cannot_be_read_is_reported_and_left_out() {
    for (project, problem) in [
        (
            json!({"ids": {"pattern": "("}}),
            "service profile: ids.pattern: not a regular expression (",
        ),
        (
            json!({"records": {"built": ["["]}}),
            "service profile: records.built: `[` is not a regular",
        ),
        (
            json!({"thresholds": {"hub_fanout": "six"}}),
            "service profile: invalid type",
        ),
    ] {
        let (profile, problems) = Profile::resolve(None, None, Some(&project));
        assert!(problems[0].starts_with(problem), "{problems:?}");
        assert_eq!(profile.thresholds.hub_fanout, 6);
        assert!(profile.sources.is_empty());
    }
    let (_, problems) = Profile::resolve(Some("{"), None, None);
    assert!(
        problems[0].starts_with(".spec-quality.json: not valid JSON ("),
        "{problems:?}"
    );
}

#[test]
fn a_pattern_stays_within_a_folder_unless_it_says_otherwise() {
    let matches = |glob: &str, path: &str| Globs::new(&[glob.to_owned()]).matches(path);
    for (glob, path, expected) in [
        ("DESIGN*.md", "DESIGN-2.md", true),
        ("DESIGN*.md", "a/DESIGN.md", false),
        ("**/PRD.md", "PRD.md", true),
        ("**/PRD.md", "a/b/PRD.md", true),
        ("ADR/**/*.md", "ADR/x.md", true),
        ("a/**", "a/b/c.rs", true),
        ("a?.md", "a/.md", false),
        ("a.md", "aXmd", false),
        ("a.md", "a.md\n", false),
    ] {
        assert_eq!(matches(glob, path), expected, "{glob} {path}");
    }
}
