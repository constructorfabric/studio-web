//! The rules: the Python engine's recorded answers, then what differs on
//! purpose.
//!
//! To compare over a whole repository, unpacked at the same commit:
//!
//! ```text
//! python golden/record.py <Python engine> rules <repository> <commit> /tmp/rules.json docs
//! git -C <repository> archive <commit> | tar -x -C /tmp/unpacked
//! RULES=/tmp/rules.json UNPACKED=/tmp/unpacked cargo test --release --test rules -- --ignored
//! ```

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use common::{Files, Unpacked, files};
use serde_json::{Value as Json, json};
use spec_graph_engine::datalog::Budget;
use spec_graph_engine::rules::{
    Check, Decided, Finding, Gate, Label, Outcome, Registry, Scope, Settings, Verdict, calibration,
    check, delta, graphs, problems,
};

fn verdict(v: &Verdict) -> Json {
    let outcome = match v.outcome {
        Outcome::Pass => "PASS",
        Outcome::Fail => "FAIL",
        Outcome::Unknown => "UNKNOWN",
    };
    json!({"rule": v.rule, "subject": v.subject, "verdict": outcome, "place": v.place,
           "reason": v.reason, "judge": v.for_judge})
}

fn finding(f: &Finding) -> Json {
    let gate = if f.gate == Gate::Block {
        "block"
    } else {
        "advise"
    };
    let at = |l: &spec_graph_engine::rules::Location| json!({"path": l.path, "line_start": l.first_line, "line_end": l.last_line, "quote": l.quote});
    let fix = f.suggestion.as_ref().map(|r| {
        json!({"path": r.path, "line_start": r.first_line, "line_end": r.last_line, "text": r.text})
    });
    json!({"fingerprint": f.fingerprint, "rule": f.rule, "gate": gate, "subject": f.subject,
           "message": f.message, "locations": f.locations.iter().map(at).collect::<Vec<_>>(),
           "gear": f.place, "suggestion": fix, "group": f.group})
}

/// By rule and subject; the same twice is counted.
fn keyed(rows: impl Iterator<Item = Json>) -> BTreeMap<String, Json> {
    let mut rows: Vec<Json> = rows.collect();
    rows.sort_by_key(ToString::to_string);
    let mut out = BTreeMap::new();
    for row in rows {
        let text = |k: &str| row[k].as_str().unwrap().to_owned();
        let mut key = format!("{} {}", text("rule"), text("subject"));
        while out.contains_key(&key) {
            key.push('+');
        }
        out.insert(key, row);
    }
    out
}

/// A line for each verdict or finding that differs.
fn differences(root: PathBuf, golden: &Json) -> (Check, Vec<String>) {
    let text = |v: &Json| v.as_str().unwrap().to_owned();
    let texts = |v: &Json| v.as_array().unwrap().iter().map(text).collect::<Vec<_>>();
    let repository = Unpacked {
        root,
        revision: text(&golden["revision"]),
        files: texts(&golden["files"]),
    };
    let scope = match &golden["scope"] {
        s if s.get("gears").is_some() => Scope::Gears(texts(&s["gears"])),
        s => Scope::Documents {
            project: text(&s["project"]),
            folders: vec![text(&s["documents"])],
            gears: Vec::new(),
        },
    };
    let settings = &golden["settings"];
    let rules = settings["rules"].as_array().cloned().unwrap_or_default();
    let settings = Settings {
        rules: &rules,
        trace: settings["trace"].as_str(),
        ..Settings::default()
    };
    let check = check(&repository, &scope, settings).unwrap();
    let mut out = Vec::new();
    for (what, got) in [
        ("verdicts", keyed(check.verdicts.iter().map(verdict))),
        ("findings", keyed(check.findings.iter().map(finding))),
    ] {
        let expected = keyed(golden[what].as_array().unwrap().iter().cloned());
        println!("{} {what}", got.len());
        for key in got
            .keys()
            .chain(expected.keys().filter(|k| !got.contains_key(*k)))
        {
            if got.get(key) != expected.get(key) {
                let shown = |v: Option<&Json>| v.map_or("nothing".to_owned(), ToString::to_string);
                let (expected, got) = (shown(expected.get(key)), shown(got.get(key)));
                out.push(format!(
                    "{what} {key}\n  expected {expected}\n  got      {got}"
                ));
            }
        }
    }
    let t = &check.trace;
    let trace = json!({"mode": t.mode, "asked": t.asked, "share": t.share, "why": t.why});
    if trace != golden["trace"] {
        out.push(format!(
            "trace\n  expected {}\n  got      {trace}",
            golden["trace"]
        ));
    }
    (check, out)
}

#[test]
fn the_findings_are_those_of_the_python_engine() {
    let golden: Json = serde_json::from_str(include_str!("golden/rules.json")).unwrap();
    let faults = concat!(env!("CARGO_MANIFEST_DIR"), "/golden/faults");
    let mut seen = std::collections::BTreeSet::new();
    let mut known = std::collections::BTreeSet::new();
    for (name, golden) in golden.as_object().unwrap() {
        let (check, wrong) = differences(faults.into(), golden);
        assert!(wrong.is_empty(), "{name}\n{}", wrong.join("\n"));
        assert_eq!(check.problems.len(), 2, "{name}: {:?}", check.problems);
        seen.extend(check.findings.iter().map(|f| f.rule.clone()));
        known.extend(check.verdicts.iter().map(|v| v.rule.to_owned()));
    }
    // the sample must show every rule at work; `encoding.utf8` it turns off
    let silent: Vec<_> = known.iter().filter(|r| !seen.contains(*r)).collect();
    assert_eq!(silent, ["encoding.utf8"]);
}

fn cases() -> (Json, Json) {
    let cases = include_str!("../golden/rule_cases.json");
    let golden = include_str!("golden/registry.json");
    (
        serde_json::from_str(cases).unwrap(),
        serde_json::from_str(golden).unwrap(),
    )
}

#[test]
fn a_rules_problems_are_those_the_python_engine_names() {
    let (cases, golden) = cases();
    for (name, rule) in cases["rules"].as_object().unwrap() {
        let mut got = problems(rule.as_object().unwrap());
        let texts = golden["problems"][name].as_array().unwrap().iter();
        let mut expected: Vec<String> = texts.map(|p| p.as_str().unwrap().to_owned()).collect();
        got.sort();
        expected.sort();
        assert_eq!(got, expected, "{name}");
    }
}

#[test]
fn changes_to_rules_do_what_they_did_in_the_python_engine() {
    let (cases, golden) = cases();
    for (name, case) in cases["changes"].as_object().unwrap() {
        let golden = &golden["changes"][name];
        let labels: Vec<Label> = serde_json::from_value(golden["labels"].clone()).unwrap();
        let labels = labels
            .into_iter()
            .map(|l| (l.fingerprint.clone(), l))
            .collect();
        let labels = Decided {
            labels,
            ..Decided::default()
        };
        let project = case["project"].as_array().cloned().unwrap_or_default();
        let registry = Registry::new(case["repository"].as_str(), &project, &labels);
        // the words for what is not JSON are the parser's own
        let plain = |e: &str| e.split(" (").next().unwrap_or(e).to_owned();
        let errors: Vec<String> = registry.errors.iter().map(|e| plain(e)).collect();
        let expected = golden["errors"].as_array().unwrap().iter();
        let expected: Vec<String> = expected.map(|e| plain(e.as_str().unwrap())).collect();
        assert_eq!(errors, expected, "{name}");
        let rules = registry
            .rules
            .iter()
            .map(|(k, r)| (k.clone(), json!([r["gate"], registry.enabled(k)])));
        assert_eq!(Json::Object(rules.collect()), golden["rules"], "{name}");
        let report = registry.report(&labels);
        for (rule, expected) in golden["report"].as_object().unwrap() {
            for (field, expected) in expected.as_object().unwrap() {
                let got = &report["rules"][rule][field];
                assert_eq!(got, expected, "{name}: {rule} {field}");
            }
        }
        let calibrated = calibration(&labels).into_iter().map(|(rule, c)| {
            let suggested = registry.suggested(&rule, &c).map(|g| match g {
                Gate::Block => "block",
                Gate::Advise => "advise",
            });
            (
                rule,
                json!([c.decided(), c.at_least, c.at_most, c.may_block, suggested]),
            )
        });
        assert_eq!(
            Json::Object(calibrated.collect()),
            golden["calibration"],
            "{name}"
        );
    }
}

#[test]
fn a_delta_counts_equal_findings() {
    let link = |line: usize| Finding {
        fingerprint: "one".into(),
        rule: "link.resolves".into(),
        gate: Gate::Block,
        subject: format!("a.md:{line} -> b.md"),
        message: String::new(),
        locations: Vec::new(),
        place: None,
        suggestion: None,
        group: String::new(),
        model: None,
    };
    let (new, gone) = (vec![link(1), link(9)], vec![link(3)]);
    let lines = |found: Vec<&Finding>| found.iter().map(|f| f.subject.clone()).collect::<Vec<_>>();
    let (added, removed) = delta(&gone, &new);
    assert_eq!(
        (lines(added), removed.len()),
        (vec!["a.md:9 -> b.md".to_owned()], 0)
    );
    let (added, removed) = delta(&new, &gone);
    assert_eq!(
        (added.len(), lines(removed)),
        (0, vec!["a.md:9 -> b.md".to_owned()])
    );
}

/// The Python engine failed the whole check.
#[test]
fn a_rule_that_does_not_finish_is_a_problem_and_the_others_run() {
    let rule = json!({"rules": [{
        "id": "gts.cf.ns.spec.rule.v1~a.b.c.d.v1", "rule": "a.pairs", "title": "T",
        "kind": "datalog", "gate": "advise",
        "program": "p(A, B, C, D) :- node(A, T), node(B, U), node(C, V), node(D, W).\nfinding(A) :- p(A, B, C, D).\n"
    }]});
    let mut files: BTreeMap<String, String> = (0..20)
        .map(|i| (format!("docs/{i}.md"), "# {Name}\n".to_owned()))
        .collect();
    files.insert(".spec-quality.json".into(), rule.to_string());
    let files = Files(files);
    let scope = Scope::Documents {
        project: "p".into(),
        folders: vec!["docs".into()],
        gears: Vec::new(),
    };
    let budget = Budget {
        derived_facts: 1000,
        ..Budget::default()
    };
    let settings = Settings {
        budget,
        ..Settings::default()
    };
    let check = check(&files, &scope, settings).unwrap();
    assert_eq!(check.problems.len(), 1, "{:?}", check.problems);
    assert!(
        check.problems[0].starts_with("a.pairs: "),
        "{:?}",
        check.problems
    );
    assert!(check.findings.iter().any(|f| f.rule == "template.unfilled"));
}

#[test]
#[ignore = "needs a repository's recorded answers in $RULES and its files in $UNPACKED"]
fn a_repositorys_findings_are_those_of_the_python_engine() {
    let golden = std::fs::read_to_string(std::env::var("RULES").expect("$RULES")).unwrap();
    let golden: Json = serde_json::from_str(&golden).unwrap();
    let (check, wrong) = differences(
        std::env::var("UNPACKED").expect("$UNPACKED").into(),
        &golden,
    );
    println!(
        "problems: {:?}; {} differences",
        check.problems,
        wrong.len()
    );
    assert!(
        wrong.is_empty(),
        "{}",
        wrong[..wrong.len().min(25)].join("\n")
    );
}

#[test]
fn an_id_of_the_projects_own_system_is_defined_somewhere() {
    let prd = "# PRD\n\n#### Pay\n\n- [ ] `p1` - **ID**: `cpt-shop-fr-pay`\n\nPay at once.\n";
    let design = "# DESIGN\n\nAnswers `cpt-shop-fr-pay` and `cpt-shop-fr-refund`, as \
                  `cpt-bank-fr-refund` and `cpt-cf-till-fr-refund` do.\n";
    let repository = common::files(&[("docs/PRD.md", prd), ("docs/DESIGN.md", design)]);
    let scope = Scope::Documents {
        project: "shop".to_owned(),
        folders: vec!["docs".to_owned()],
        gears: Vec::new(),
    };
    let check = check(&repository, &scope, Settings::default()).unwrap();
    let found: Vec<_> = check
        .findings
        .iter()
        .filter(|f| f.rule == "reference.defined")
        .map(|f| (f.subject.as_str(), f.gate))
        .collect();
    // another system's, and a gear's outside the graph, are not this project's to define
    assert_eq!(
        found,
        [("docs/DESIGN.md->cpt-shop-fr-refund", Gate::Advise)]
    );
}

/// General documents, and those of a part of the repository beside its code.
#[test]
fn documents_in_several_folders_are_one_graph() {
    let repository = files(&[
        (
            "docs/README.md",
            "# Docs\n\n[Design](../architecture/DESIGN.md), [pay](../gears/pay/docs/PRD.md), [gone](gone.md)\n",
        ),
        (
            "architecture/DESIGN.md",
            "# Design\n\n- [ ] `p1` - **ID**: `cpt-cf-pay-component-core`\n\nRealizes `cpt-cf-pay-fr-a`.\n",
        ),
        (
            "gears/pay/docs/PRD.md",
            "# Pay\n\n- [ ] `p1` - **ID**: `cpt-cf-pay-fr-a`\n",
        ),
        (
            "gears/pay/src/lib.rs",
            "// @cpt-dod:cpt-cf-pay-dod-gone:p1\n",
        ),
        ("web/main.rs", "// @cpt-dod:cpt-cf-web-dod-gone:p1\n"),
        ("web/docs/README.md", "# Not chosen\n"),
    ]);
    let scope = Scope::Documents {
        project: "shop".into(),
        folders: vec!["docs".into(), "architecture".into()],
        gears: vec!["gears/pay".into()],
    };
    let found = check(&repository, &scope, Settings::default()).unwrap();
    let documents: Vec<&str> = found
        .graph
        .nodes
        .iter()
        .filter(|(_, n)| n.node_type == "document")
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(
        documents,
        [
            "doc:architecture/DESIGN.md",
            "doc:docs/README.md",
            "doc:gears/pay/docs/PRD.md"
        ]
    );
    let of = |rule: &str| found.findings.iter().filter(|f| f.rule == rule).count();
    // each once, though the code of `gears/pay` is within the repository's
    assert_eq!((of("link.resolves"), of("orphan.code-marker")), (1, 2));
    assert_eq!(of("reference.defined"), 0);
    let realized = found
        .graph
        .edges
        .iter()
        .any(|e| (e.edge_type.as_str(), e.dst.as_str()) == ("realizes", "cpt-cf-pay-fr-a"));
    assert!(realized);

    let places = graphs(&repository, &scope, Settings::default()).unwrap();
    let of = |i: usize| {
        let code = |k: &&String| k.starts_with("code:");
        let (name, graph) = &places[i];
        let code: Vec<&String> = graph.nodes.keys().filter(code).collect();
        (name.as_str(), code)
    };
    assert_eq!(of(0), ("shop", vec![&"code:web/main.rs".to_owned()]));
    assert_eq!(
        of(1),
        ("pay", vec![&"code:gears/pay/src/lib.rs".to_owned()])
    );
}
