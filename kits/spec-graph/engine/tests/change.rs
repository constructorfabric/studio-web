//! What a change brings: the Python engine's recorded answers, then what
//! differs on purpose.
//!
//! To compare over a whole repository, unpacked at the same commits:
//!
//! ```text
//! python golden/record.py <Python engine> change <repository> <base>..<head> /tmp/change.json docs
//! git -C <repository> archive <base> | tar -x -C /tmp/base
//! git -C <repository> archive <head> | tar -x -C /tmp/head
//! CHANGE=/tmp/change.json BASE=/tmp/base HEAD=/tmp/head \
//!   cargo test --release --test change -- --ignored
//! ```

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use common::{Files, Unpacked, files};
use serde_json::{Value as Json, json};
use spec_graph_engine::project::Repository;
use spec_graph_engine::rules::{
    Answer, Comparison, Decided, Dismissal, Finding, Gate, Location, Origin, Registry, Replacement,
    Scope, Settings, by_document, calibration, compare, shown_lines, threads,
};

fn texts(v: &Json) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_owned())
        .collect()
}

fn sorted(mut rows: Vec<Json>) -> Vec<Json> {
    rows.sort_by_key(ToString::to_string);
    rows
}

/// The documents with their findings, whatever their order.
fn unordered(documents: &Json) -> Vec<Json> {
    let documents = documents.as_array().unwrap().iter().cloned();
    let each = documents.map(|mut d| {
        d["findings"] = sorted(d["findings"].as_array().unwrap().clone()).into();
        d
    });
    sorted(each.collect())
}

/// Checks a change against its recorded answer; `base` and `head` hold the
/// files.
fn compared(
    base: &dyn Repository,
    head: &dyn Repository,
    own: &Decided,
    golden: &Json,
) -> Comparison {
    let scope = match &golden["scope"] {
        s if s.get("gears").is_some() => Scope::Gears(texts(&s["gears"])),
        s => Scope::Documents {
            project: s["project"].as_str().unwrap().to_owned(),
            folder: s["documents"].as_str().unwrap().to_owned(),
        },
    };
    let settings = Settings {
        decided: Some(own),
        ..Settings::default()
    };
    let change = compare(base, head, &scope, settings).unwrap();
    let marks = |found: &[Finding]| {
        let mut out: Vec<String> = found.iter().map(|f| f.fingerprint.clone()).collect();
        out.sort();
        out
    };
    let recorded = |what: &str| {
        let mut out = texts(&golden[what]);
        out.sort();
        out
    };
    assert_eq!(marks(&change.new), recorded("new"));
    assert_eq!(marks(&change.gone), recorded("gone"));

    let (registry, decided) = (&change.head.registry, &change.head.decided);
    let open = decided.open(&change.new);
    let documents = json!(by_document(&open, registry));
    assert_eq!(unordered(&documents), unordered(&golden["documents"]));

    let patches = golden["patches"].as_object().unwrap().iter();
    let shown: BTreeMap<String, BTreeSet<usize>> = patches
        .map(|(path, patch)| (path.clone(), shown_lines(patch.as_str().unwrap())))
        .collect();
    let review = json!(threads(&open, &shown, registry));
    // a review's words differ where the Python engine spoke of a model
    let plain = |threads: &Json| {
        let threads = threads.as_array().unwrap().iter().cloned().map(|mut t| {
            if t["gate"] == "advise" || t["body"].as_str().unwrap().contains("```suggestion") {
                t["body"] = Json::Null;
            }
            t
        });
        sorted(threads.collect())
    };
    assert_eq!(
        plain(&review["threads"]),
        plain(&golden["review"]["threads"])
    );
    let outside = |review: &Json| sorted(review["outside_diff"].as_array().unwrap().clone());
    assert_eq!(outside(&review), outside(&golden["review"]));
    println!(
        "{} new, {} gone, {} threads, {} outside",
        change.new.len(),
        change.gone.len(),
        review["threads"].as_array().unwrap().len(),
        outside(&review).len()
    );
    change
}

/// The sample `golden/faults` with files of `golden/change.json` in their place.
struct Changed {
    faults: Unpacked,
    files: BTreeMap<String, Option<String>>,
}

impl Repository for Changed {
    fn revision(&self) -> &str {
        self.faults.revision()
    }
    fn time(&self) -> &str {
        self.faults.time()
    }
    fn files(&self) -> Vec<String> {
        self.faults.files()
    }
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        match self.files.get(path) {
            Some(Some(text)) => Ok(text.clone().into_bytes()),
            Some(None) => Err(std::io::ErrorKind::NotFound.into()),
            None => self.faults.read(path),
        }
    }
}

fn unpacked(root: &Path, commit: &Json) -> Unpacked {
    Unpacked {
        root: root.to_owned(),
        revision: commit["revision"].as_str().unwrap().to_owned(),
        files: texts(&commit["files"]),
    }
}

#[test]
fn a_change_brings_what_it_did_in_the_python_engine() {
    let golden: Json = serde_json::from_str(include_str!("golden/change.json")).unwrap();
    let case: Json = serde_json::from_str(include_str!("../golden/change.json")).unwrap();
    let faults = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/golden/faults"));
    let head = Changed {
        faults: unpacked(faults, &golden["head"]),
        files: serde_json::from_value(case["files"].clone()).unwrap(),
    };
    let own = Decided {
        labels: serde_json::from_value(case["project"]["labels"].clone()).unwrap(),
        dismissed: serde_json::from_value(case["project"]["dismissed"].clone()).unwrap(),
    };
    let change = compared(&unpacked(faults, &golden["base"]), &head, &own, &golden);
    assert_eq!(json!(change.head.problems.len()), golden["problems"]);

    // the project's decisions are over the repository's, and each says whose it is
    let decided = &change.head.decided;
    for (what, got) in [
        ("labels", json!(decided.labels)),
        ("dismissed", json!(decided.dismissed)),
    ] {
        let (got, recorded) = (
            got.as_object().unwrap(),
            golden["decided"][what].as_object().unwrap(),
        );
        assert_eq!(
            got.keys().collect::<Vec<_>>(),
            recorded.keys().collect::<Vec<_>>()
        );
        for (fingerprint, entry) in recorded {
            for (field, value) in entry.as_object().unwrap() {
                assert_eq!(
                    &got[fingerprint][field], value,
                    "{what} {fingerprint} {field}"
                );
            }
        }
    }
    let calibrated = calibration(decided).into_iter();
    let calibrated = calibrated.map(|(rule, c)| (rule, json!([c.decided(), c.may_block])));
    assert_eq!(Json::Object(calibrated.collect()), golden["calibration"]);
    let outside = &golden["review"]["outside_diff"];
    assert_eq!(outside[0]["path"], "gears/pay/docs/features/take.md");
    assert!(
        change.new.len() > decided.open(&change.new).len(),
        "nothing is dismissed"
    );
}

#[test]
#[ignore = "needs a recorded change in $CHANGE and its files in $BASE and $HEAD"]
fn a_repositorys_change_brings_what_it_did_in_the_python_engine() {
    let at = |name: &str| PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("${name}")));
    let golden: Json =
        serde_json::from_str(&std::fs::read_to_string(at("CHANGE")).unwrap()).unwrap();
    let base = unpacked(&at("BASE"), &golden["base"]);
    let head = unpacked(&at("HEAD"), &golden["head"]);
    compared(&base, &head, &Decided::default(), &golden);
}

fn docs() -> Scope {
    Scope::Documents {
        project: "p".into(),
        folder: "docs".into(),
    }
}

/// The documents did not change, so turning a rule on or off brings nothing.
#[test]
fn a_changed_rule_is_not_a_changed_document() {
    let page = ("docs/README.md", "# {Name}\n");
    let off = r#"{"rules": [{"rule": "template.unfilled", "enabled": false}]}"#;
    let (on, off) = (files(&[page]), files(&[page, (".spec-quality.json", off)]));
    for (base, head) in [(&on, &off), (&off, &on)] {
        let change = compare(base, head, &docs(), Settings::default()).unwrap();
        assert_eq!((change.new.len(), change.gone.len()), (0, 0));
    }
}

/// The Python engine stopped on the first two, and read the third as no decisions.
#[test]
fn a_decision_that_cannot_be_read_is_left_out() {
    let page = ("docs/README.md", "# {Name}\n");
    let good = r#"{"fingerprint": "f", "rule": "id.unique", "verdict": "not"}"#;
    for (labels, kept) in [
        (format!(r#"[{{"fingerprint": "a"}}, {good}]"#), 1),
        (
            format!(r#"[{good}, 7, {{"fingerprint": "b", "rule": "x.y", "verdict": "maybe"}}]"#),
            1,
        ),
        ("{".to_owned(), 0),
    ] {
        let head: Files = files(&[page, (".spec-quality/labels.json", &labels)]);
        let change = compare(&head, &head, &docs(), Settings::default()).unwrap();
        let labels = &change.head.decided.labels;
        assert_eq!(labels.len(), kept);
        assert!(
            labels
                .values()
                .all(|l| l.verdict == Answer::Not && l.from == Origin::Repository)
        );
    }
}

/// The Python engine said of any advice that it was a model's judgment.
#[test]
fn a_thread_gives_the_message_the_other_places_and_the_fix() {
    let at = |path: &str, line| Location {
        path: path.into(),
        first_line: line,
        last_line: line + 2,
        quote: Some("two\n  words".into()),
    };
    let fix = Replacement {
        path: "a.md".into(),
        first_line: 3,
        last_line: 3,
        text: "[a](b.md#c)".into(),
    };
    let finding = Finding {
        fingerprint: "0123456789abcdef".into(),
        rule: "anchor.resolves".into(),
        gate: Gate::Advise,
        subject: String::new(),
        message: "no heading".into(),
        locations: vec![at("a.md", 3), at("b.md", 9)],
        place: None,
        suggestion: Some(fix),
        group: String::new(),
    };
    let registry = Registry::new(None, &[], &Decided::default());
    let shown =
        shown_lines("@@ -1,2 +2,3 @@\n one\n-two\n+three\n+four\n\\ No newline at end of file");
    assert_eq!(shown, [2, 3, 4].into());
    let review = threads(&[&finding], &[("a.md".to_owned(), shown)].into(), &registry);
    let thread = &review.threads[0];
    assert_eq!((thread.start_line, thread.line), (Some(3), 4));
    assert_eq!(
        thread.body,
        "**Advisory** · does not block · **A link points at a heading that does not exist** \
         (`anchor.resolves`)\n\nno heading\n- `b.md:9` — two words\n\nThis would fix it:\n\n\
         ```suggestion\n[a](b.md#c)\n```\n\n<sub>specq · deterministic · `0123456789abcdef`</sub>\n\
         <!-- specq:0123456789abcdef -->"
    );
}

#[test]
fn a_dismissed_finding_is_not_open() {
    let head = files(&[("docs/README.md", "# {Name}\n")]);
    let empty = files(&[("docs/README.md", "# Name\n")]);
    let brought = |own: &Decided| {
        let settings = Settings {
            decided: Some(own),
            ..Settings::default()
        };
        compare(&empty, &head, &docs(), settings).unwrap()
    };
    let mut own = Decided::default();
    let change = brought(&own);
    let fingerprint = change.new[0].fingerprint.clone();
    let dismissal = Dismissal {
        fingerprint: fingerprint.clone(),
        reason: "a template".into(),
        by: None,
        at: None,
        from: Origin::Service,
    };
    own.dismissed.insert(fingerprint, dismissal);
    let change = brought(&own);
    assert_eq!(
        (
            change.new.len(),
            change.head.decided.open(&change.new).len()
        ),
        (1, 0)
    );
}
