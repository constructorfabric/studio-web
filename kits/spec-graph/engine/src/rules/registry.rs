//! The rules in force: those built in, the repository's own and its changes to
//! them (`rules` in `.spec-quality.json`), then the project's changes.
//!
//! A change can turn a rule off or lower its gate. A gate is raised to block
//! only for a rule built to block, or for one people's labels show is right.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::Gate;
use super::decided::{Answer, Decided};
use super::rule::{needs_model, problems};

const BUILT_IN: &str = include_str!("builtin.json");
pub(super) const CONFIG: &str = ".spec-quality.json";
const OVERRIDABLE: [&str; 5] = ["enabled", "gate", "severity", "fix", "model"];
/// Labels before a rule is judged by them.
const LABELS: usize = 10;
/// The precision a rule must have, at least, to block.
const MAY_BLOCK: f64 = 0.7;
/// The precision a blocking rule must have, at most, to be better as advice.
const TOO_LOW: f64 = 0.5;

/// A rule as data; [`problems`] says what it may hold.
pub type Rule = Map<String, Value>;

#[derive(Debug, Clone, Default)]
pub struct Registry {
    pub rules: BTreeMap<String, Rule>,
    /// What is wrong in the changes; each such change is left out.
    pub errors: Vec<String>,
}

fn field<'r>(rule: &'r Rule, name: &str) -> &'r str {
    rule.get(name).and_then(Value::as_str).unwrap_or("")
}

impl Registry {
    #[must_use]
    pub fn new(repository: Option<&str>, project: &[Value], labels: &Decided) -> Self {
        let rules: Vec<Rule> =
            serde_json::from_str(BUILT_IN).unwrap_or_else(|e| panic!("the built-in rules: {e}"));
        let mut out = Self::default();
        for mut rule in rules {
            rule.insert("source".to_owned(), json!("builtin"));
            out.rules.insert(field(&rule, "rule").to_owned(), rule);
        }
        if let Some(config) = repository.filter(|c| !c.is_empty()) {
            match serde_json::from_str::<Map<String, Value>>(config) {
                Err(e) => out.errors.push(format!("{CONFIG}: not valid JSON ({e})")),
                Ok(config) => {
                    let entries = config.get("rules").and_then(Value::as_array);
                    for (i, entry) in entries.into_iter().flatten().enumerate() {
                        out.entry(entry, &format!("{CONFIG} rules[{i}]"), labels);
                    }
                }
            }
        }
        for (i, entry) in project.iter().enumerate() {
            out.change(entry, &format!("service rules[{i}]"), "service", labels);
        }
        out
    }

    /// What a finding of the rule means, in a line.
    #[must_use]
    pub fn title<'r>(&'r self, rule: &'r str) -> &'r str {
        let title = self.rules.get(rule).map_or("", |r| field(r, "title"));
        if title.is_empty() { rule } else { title }
    }

    /// A rule nobody registered is on.
    #[must_use]
    pub fn enabled(&self, rule: &str) -> bool {
        self.rules.get(rule).is_none_or(on)
    }

    #[must_use]
    pub fn gate(&self, rule: &str, own: Gate) -> Gate {
        let lowered = self
            .rules
            .get(rule)
            .is_some_and(|r| field(r, "gate") == "advise");
        if lowered { Gate::Advise } else { own }
    }

    /// The rules run from their data that need no model.
    pub(super) fn data(&self) -> impl Iterator<Item = &Rule> {
        self.rules
            .values()
            .filter(|r| field(r, "impl").is_empty() && on(r) && !needs_model(r))
    }

    /// The rules run from their data with a model.
    pub(crate) fn asking(&self) -> impl Iterator<Item = &Rule> {
        self.rules
            .values()
            .filter(|r| field(r, "impl").is_empty() && on(r) && needs_model(r))
    }

    /// An entry of the repository's: a new rule, or a change to one.
    fn entry(&mut self, entry: &Value, at: &str, labels: &Decided) {
        let whole = entry
            .as_object()
            .filter(|e| e.contains_key("id") || e.contains_key("kind"));
        let Some(rule) = whole else {
            self.change(entry, at, CONFIG, labels);
            return;
        };
        let Some(name) = rule.get("rule") else {
            self.errors.push(format!("{at}: an entry needs `rule`"));
            return;
        };
        let name = name
            .as_str()
            .map_or_else(|| name.to_string(), str::to_owned);
        let found = problems(rule);
        if !found.is_empty() {
            self.errors
                .push(format!("{at} ({name}): {}", found.join("; ")));
        } else if self
            .rules
            .get(&name)
            .is_some_and(|r| field(r, "source") == "builtin")
        {
            self.errors.push(format!(
                "{at}: `{name}` is built in; change it with an override"
            ));
        } else {
            let mut rule = rule.clone();
            rule.insert("source".to_owned(), json!(CONFIG));
            self.rules.insert(name, rule);
        }
    }

    fn change(&mut self, entry: &Value, at: &str, from: &str, labels: &Decided) {
        let Some((entry, name)) = entry.as_object().and_then(|e| Some((e, e.get("rule")?))) else {
            self.errors.push(format!("{at}: an entry needs `rule`"));
            return;
        };
        let name = name.as_str().unwrap_or("");
        let Some(rule) = self.rules.get_mut(name) else {
            self.errors
                .push(format!("{at}: no rule `{name}` to override"));
            return;
        };
        let keys = entry.keys().map(String::as_str);
        let bad: BTreeSet<&str> = keys
            .filter(|k| *k != "rule" && !OVERRIDABLE.contains(k))
            .collect();
        if !bad.is_empty() {
            let bad = bad.into_iter().collect::<Vec<_>>().join(", ");
            self.errors.push(format!("{at}: cannot override {bad}"));
            return;
        }
        let built = rule
            .get("built_gate")
            .or_else(|| rule.get("gate"))
            .cloned()
            .unwrap_or_default();
        if field(entry, "gate") == "block" && built == "advise" {
            let now = calibration(labels).remove(name);
            if !now.as_ref().is_some_and(|c| c.may_block) {
                let now = now.map_or("no labels".to_owned(), |c| {
                    format!(
                        "{} decided labels, precision lower bound {:?}",
                        c.decided(),
                        c.at_least
                    )
                });
                self.errors.push(format!(
                    "{at}: `{name}` rests on a model; it may block after calibration (>= {LABELS} labels, \
                     lower bound >= {MAY_BLOCK}); now: {now}"
                ));
                return;
            }
        }
        for (key, value) in entry {
            rule.insert(key.clone(), value.clone());
        }
        rule.insert("overridden_by".to_owned(), json!(from));
        rule.insert("built_gate".to_owned(), built);
    }

    /// What a project's labels say of each rule, beside the gate it has.
    #[must_use]
    pub fn report(&self, labels: &Decided) -> Value {
        let percent = |share: f64| format!("{:.0}%", share * 100.0);
        let rules = calibration(labels).into_iter().map(|(name, c)| {
            #[allow(clippy::cast_precision_loss)]
            let precision = (c.decided() > 0).then(|| c.real as f64 / c.decided() as f64);
            let mut says = json!({
                "real": c.real, "not": c.not_real, "unsure": c.unsure, "decided": c.decided(),
                "precision": precision.map(two_places), "precision_lower_95": c.at_least,
                "precision_upper_95": c.at_most, "may_block": c.may_block,
            });
            if let Some(rule) = self.rules.get(&name) {
                says["gate"] = json!(field(rule, "gate"));
                says["overridden_by"] = json!(rule.get("overridden_by"));
            }
            if let Some(gate) = self.suggested(&name, &c) {
                let (labelled, word, bound, share) = match gate {
                    Gate::Advise => (c.not_real, "not real", "at most", c.at_most),
                    Gate::Block => (c.real, "real", "at least", c.at_least),
                };
                let why = format!(
                    "{labelled} of {} findings labelled {word}: precision {bound} {}",
                    c.decided(),
                    percent(share)
                );
                says["suggest"] = json!({"gate": gate, "why": why});
            }
            (name, says)
        });
        json!({
            "rules": Value::Object(rules.collect()),
            "threshold": {
                "min_labels": LABELS, "min_precision_lower": MAY_BLOCK, "max_precision_upper": TOO_LOW,
            },
        })
    }

    /// The gate a rule's labels speak for, when it is not the one it has.
    #[must_use]
    pub fn suggested(&self, name: &str, labels: &Calibration) -> Option<Gate> {
        let rule = self
            .rules
            .get(name)
            .filter(|_| labels.decided() >= LABELS)?;
        let lowered = field(rule, "overridden_by") == "service";
        match field(rule, "gate") {
            "block" if labels.at_most < TOO_LOW => Some(Gate::Advise),
            "advise" if lowered && labels.may_block => Some(Gate::Block),
            _ => None,
        }
    }
}

fn on(rule: &Rule) -> bool {
    rule.get("enabled").and_then(Value::as_bool).unwrap_or(true)
}

/// How often a rule is right, by people's labels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Calibration {
    pub real: usize,
    pub not_real: usize,
    pub unsure: usize,
    /// Its precision, at 95 % confidence, to two places.
    pub at_least: f64,
    pub at_most: f64,
    pub may_block: bool,
}

impl Calibration {
    #[must_use]
    pub fn decided(&self) -> usize {
        self.real + self.not_real
    }
}

/// By rule.
#[must_use]
pub fn calibration(labels: &Decided) -> BTreeMap<String, Calibration> {
    let mut out: BTreeMap<String, Calibration> = BTreeMap::new();
    for l in labels.labels.values() {
        let c = out.entry(l.rule.clone()).or_default();
        match l.verdict {
            Answer::Real => c.real += 1,
            Answer::Not => c.not_real += 1,
            Answer::Unsure => c.unsure += 1,
        }
    }
    for c in out.values_mut() {
        c.at_least = two_places(wilson(c.real, c.decided()));
        c.at_most = two_places(1.0 - wilson(c.not_real, c.decided()));
        c.may_block = c.decided() >= LABELS && c.at_least >= MAY_BLOCK;
    }
    out
}

fn two_places(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// The lower bound of a share seen `part` times in `all` (Wilson's, at 95 %).
#[allow(clippy::cast_precision_loss)]
fn wilson(part: usize, all: usize) -> f64 {
    const Z: f64 = 1.96;
    if all == 0 {
        return 0.0;
    }
    let n = all as f64;
    let p = part as f64 / n;
    let spread = Z * (p * (1.0 - p) / n + Z * Z / (4.0 * n * n)).sqrt();
    (p + Z * Z / (2.0 * n) - spread) / (1.0 + Z * Z / n)
}
