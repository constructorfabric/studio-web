//! One decision for every Studio merge, based on fresh host evidence.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use studio_kit_ports::merge_policy::{MergeCondition, MergeFacts, PrincipalKind};

inventory::submit!(PrincipalKind("person"));
inventory::submit!(PrincipalKind("studio-agent"));
inventory::submit!(PrincipalKind("service"));
inventory::submit!(MergeCondition {
    name: "min_approvals",
    matches: approvals
});
inventory::submit!(MergeCondition {
    name: "checks_green",
    matches: green
});
inventory::submit!(MergeCondition {
    name: "target_branches",
    matches: branches
});
inventory::submit!(MergeCondition {
    name: "author_is_not_merger",
    matches: independent
});

fn approvals(arg: &Value, f: &MergeFacts<'_>) -> Option<bool> {
    let mut latest = BTreeMap::new();
    for review in f.pull["discussion"]["reviews"].as_array()? {
        let state = review["state"].as_str()?;
        if state.eq_ignore_ascii_case("commented") {
            continue;
        }
        let current = review["sha"] == f.pull["sha"]
            || (f.pull["provider"] == "gitlab" && review["sha"].is_null());
        latest.insert(
            review["author"].as_str()?.to_lowercase(),
            current && state.eq_ignore_ascii_case("approved"),
        );
    }
    Some(latest.values().filter(|v| **v).count() as u64 >= arg.as_u64()?)
}
fn green(arg: &Value, f: &MergeFacts<'_>) -> Option<bool> {
    if arg != true {
        return None;
    }
    let checks = f.pull["checks"].as_array()?;
    if checks.is_empty() {
        return None;
    }
    for check in checks {
        if !matches!(check["state"].as_str()?, "success" | "passed") {
            return Some(false);
        }
    }
    Some(true)
}
fn independent(arg: &Value, f: &MergeFacts<'_>) -> Option<bool> {
    if arg != true {
        return None;
    }
    let author = f.pull["author"].as_str()?.trim();
    let user = f.merger?.trim();
    if user.is_empty() || author.is_empty() {
        return None;
    }
    Some(!author.eq_ignore_ascii_case(user))
}
// Anchored wildcard matching. A star may span slashes in a ref.
fn glob(pattern: &str, name: &str) -> bool {
    let chars: Vec<_> = name.chars().collect();
    let mut dp = vec![false; chars.len() + 1];
    dp[0] = true;
    for c in pattern.chars() {
        if c == '*' {
            for i in 1..dp.len() {
                dp[i] |= dp[i - 1]
            }
        } else {
            for i in (1..dp.len()).rev() {
                dp[i] = dp[i - 1] && (c == '?' || c == chars[i - 1])
            }
            dp[0] = false
        }
    }
    dp[chars.len()]
}
fn branches(arg: &Value, f: &MergeFacts<'_>) -> Option<bool> {
    let patterns = arg.as_array()?;
    if patterns.is_empty() {
        return None;
    }
    let mut hit = false;
    for p in patterns {
        hit |= glob(p.as_str()?, f.pull["base"].as_str()?)
    }
    Some(hit)
}
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Rule {
    pub principal: String,
    pub effect: String,
    #[serde(default)]
    pub conditions: BTreeMap<String, Value>,
}
pub(super) fn read(v: Value) -> serde_json::Result<Vec<Rule>> {
    if v.is_array() {
        return serde_json::from_value(v);
    }
    #[derive(Deserialize, Default)]
    #[serde(default, deny_unknown_fields)]
    struct Flags {
        merge_through_studio: bool,
        agents_may_merge: bool,
    }
    let flags = if let Some(b) = v.as_bool() {
        Flags {
            merge_through_studio: b,
            ..Default::default()
        }
    } else {
        serde_json::from_value(v)?
    };
    Ok([
        ("person", flags.merge_through_studio),
        ("studio-agent", flags.agents_may_merge),
    ]
    .into_iter()
    .filter(|(_, on)| *on)
    .map(|(p, _)| Rule {
        principal: p.into(),
        effect: "allow".into(),
        conditions: BTreeMap::new(),
    })
    .collect())
}
pub(super) fn preset(rules: &mut Vec<Rule>, kind: &str, on: bool) {
    rules.retain(|r| !(r.principal == kind && r.effect == "allow" && r.conditions.is_empty()));
    if on {
        rules.push(Rule {
            principal: kind.into(),
            effect: "allow".into(),
            conditions: BTreeMap::new(),
        })
    }
}
pub(super) type Policy = Vec<(&'static str, Vec<Rule>)>;
pub(super) fn evaluate(policy: &Policy, kind: &str, f: &MergeFacts<'_>) -> Result<(), String> {
    let mut allowed = false;
    let mut reason = "No matching allow rule".to_owned();
    for (scope, rules) in policy {
        for (i, r) in rules.iter().enumerate() {
            let id = format!("{scope} #{} {}", i + 1, r.effect);
            if inventory::iter::<PrincipalKind>
                .into_iter()
                .filter(|p| p.0 == r.principal)
                .count()
                != 1
                || !matches!(r.effect.as_str(), "allow" | "deny")
            {
                return Err(id);
            }
            if r.principal != kind {
                continue;
            }
            let mut matches = true;
            for (name, arg) in &r.conditions {
                let mut found = inventory::iter::<MergeCondition>
                    .into_iter()
                    .filter(|c| c.name == name);
                let why = format!("{id}: {name}");
                let Some(c) = found.next() else {
                    return Err(why);
                };
                if found.next().is_some() {
                    return Err(why);
                }
                match (c.matches)(arg, f) {
                    None => return Err(why),
                    Some(false) => {
                        matches = false;
                        if r.effect == "allow" {
                            reason = why
                        }
                    }
                    Some(true) => {}
                }
            }
            if matches {
                if r.effect == "deny" {
                    return Err(id);
                }
                allowed = true;
            }
        }
    }
    allowed.then_some(()).ok_or(reason)
}
pub(super) fn describe(policy: &Policy) -> Value {
    Value::Array(
        policy
            .iter()
            .map(|(scope, rules)| json!({"scope":scope,"rules":rules}))
            .collect(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    inventory::submit!(MergeCondition {
        name: "test.kit/ready",
        matches: |arg, _| arg.as_bool()
    });
    fn decision(conditions: Value) -> Result<(), String> {
        let pull = json!({"sha":"abc","base":"release/v1","author":"alice","checks":[{"state":"success"}],"discussion":{"reviews":[{"author":"a","sha":"abc","state":"APPROVED"},{"author":"a","sha":"abc","state":"APPROVED"}]}});
        evaluate(
            &vec![(
                "project",
                read(json!([{"principal":"person","effect":"allow","conditions":conditions}]))
                    .unwrap(),
            )],
            "person",
            &MergeFacts {
                pull: &pull,
                merger: Some("bob"),
            },
        )
    }
    #[test]
    fn conditions_and_kit() {
        assert!(decision(json!({"min_approvals":1,"checks_green":true,"author_is_not_merger":true,"target_branches":["release/*"],"test.kit/ready":true})).is_ok());
        for bad in [
            json!({"min_approvals":2}),
            json!({"target_branches":["main"]}),
            json!({"test.kit/ready":false}),
            json!({"unknown":true}),
        ] {
            assert!(decision(bad).is_err())
        }
        let pull = json!({"author":"Bob","checks":[{"state":"pending"}]});
        let f = MergeFacts {
            pull: &pull,
            merger: Some("bob"),
        };
        assert_eq!(green(&json!(true), &f), Some(false));
        assert_eq!(independent(&json!(true), &f), Some(false));
    }
    #[test]
    fn migration_and_precedence() {
        let f = MergeFacts {
            pull: &Value::Null,
            merger: None,
        };
        let mut p = vec![
            (
                "organization",
                read(json!([{"principal":"person","effect":"deny"}])).unwrap(),
            ),
            ("project", read(json!(true)).unwrap()),
        ];
        assert!(
            evaluate(&p, "person", &f)
                .unwrap_err()
                .contains("organization")
        );
        p.remove(0);
        assert!(evaluate(&p, "person", &f).is_ok());
        assert!(evaluate(&p, "studio-agent", &f).is_err());
        assert_eq!(
            read(json!({"agents_may_merge":true,"merge_through_studio":true}))
                .unwrap()
                .len(),
            2
        );
        assert!(evaluate(&vec![], "person", &f).is_err());
    }
}
