//! What a repository shows of how it writes its specifications: changes to its
//! profile to propose, and the evidence for a person to read before they
//! accept them.
//!
//! Only what is clear is proposed: languages that hold code markers and folders
//! of decision records that the profile does not read.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use fancy_regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::graph::text;
use crate::profile::{Globs, Profile, merge};
use crate::project::{ProjectError, Repository};
use crate::rules::{Check, Finding, Gate, Scope, Settings, Trace, check};
use crate::text::document::Document;
use crate::text::ids::IdGrammar;
use crate::text::{first_chars, folder};

const MARKER: &[u8] = b"@cpt-";
/// Fewer files than this are evidence and make no proposal.
const ENOUGH: usize = 3;
const DECISION_FOLDERS: [&str; 5] = [
    "adr",
    "adrs",
    "decisions",
    "decision-records",
    "decision_records",
];
/// Words for a document in force, which no vocabulary lists.
const IN_FORCE: [&str; 7] = [
    "accepted",
    "approved",
    "active",
    "implemented",
    "done",
    "final",
    "stable",
];
/// Files that quote markers rather than hold them.
const NOT_CODE: [&str; 6] = ["md", "txt", "json", "yaml", "yml", "toml"];

#[derive(Debug, Clone, Serialize)]
pub struct Evidence {
    /// The part of the profile it is about.
    pub key: &'static str,
    pub says: String,
    /// It is a proposal's reason.
    pub proposed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inferred {
    /// The profile now in force.
    pub profile: Profile,
    /// Changes to it; empty when there is nothing to propose.
    pub proposed: Map<String, Value>,
    /// The project's own changes with the proposed ones over them.
    pub accept: Map<String, Value>,
    pub evidence: Vec<Evidence>,
    pub trace: Trace,
    /// What the project's changes to the profile or the rules get wrong.
    pub errors: Vec<String>,
    /// What accepting the proposal would do to the findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effect: Option<Effect>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Effect {
    pub before: Figures,
    pub after: Figures,
    /// The new findings by the language they are in; `other` for the rest.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub by_language: BTreeMap<String, Counts>,
    /// How many there were and would be, where that differs.
    pub changes: BTreeMap<String, (usize, usize)>,
}

/// By `<rule>|<gate>`.
type Counts = BTreeMap<String, usize>;

#[derive(Debug, Clone, Serialize)]
pub struct Figures {
    pub findings: usize,
    pub blocking: usize,
    pub by_rule: Counts,
}

/// Reads a repository for its conventions. `effect`: also check it as it would
/// be with the proposal accepted.
///
/// How the project asked to trace requirements is left aside: what the
/// repository shows is told instead.
///
/// # Errors
/// A file cannot be read.
pub fn infer(
    repository: &dyn Repository,
    scope: &Scope,
    settings: Settings<'_>,
    effect: bool,
) -> Result<Inferred, ProjectError> {
    let settings = Settings {
        trace: None,
        ..settings
    };
    let now = check(repository, scope, settings)?;
    let mut out = Reader {
        repository,
        now: &now,
        roots: match scope {
            Scope::Documents { folders, gears, .. } => folders
                .iter()
                .map(|f| format!("{}/", f.trim_end_matches('/')))
                .chain(gears.iter().map(|f| format!("{f}/docs/")))
                .collect(),
            Scope::Gears(folders) => folders.iter().map(|f| format!("{f}/docs/")).collect(),
        },
        code: match scope {
            Scope::Documents { .. } => vec![String::new()],
            Scope::Gears(folders) => folders.iter().map(|f| format!("{f}/")).collect(),
        },
        proposed: Map::new(),
        evidence: Vec::new(),
    };
    let languages = out.markers()?;
    out.documents()?;
    out.rest()?;
    let (proposed, evidence) = (out.proposed, out.evidence);

    let own = settings.profile.and_then(Value::as_object).cloned();
    let mut accept = own.unwrap_or_default();
    merge(&mut accept, &proposed);
    let effect = if effect && !proposed.is_empty() {
        let profile = Value::Object(accept.clone());
        let settings = Settings {
            profile: Some(&profile),
            ..settings
        };
        let then = check(repository, scope, settings)?;
        Some(Effect::of(&now.findings, &then.findings, &languages))
    } else {
        None
    };
    Ok(Inferred {
        proposed,
        accept,
        evidence,
        effect,
        trace: now.trace,
        errors: now.problems,
        profile: now.profile,
    })
}

struct Reader<'a> {
    repository: &'a dyn Repository,
    now: &'a Check,
    /// The folders of documents and of code, each with a `/` at its end.
    roots: Vec<String>,
    code: Vec<String>,
    proposed: Map<String, Value>,
    evidence: Vec<Evidence>,
}

impl Reader<'_> {
    fn say(&mut self, key: &'static str, says: String) {
        let proposed = false;
        self.evidence.push(Evidence {
            key,
            says,
            proposed,
        });
    }

    fn propose(&mut self, key: &'static str, says: String) {
        let proposed = true;
        self.evidence.push(Evidence {
            key,
            says,
            proposed,
        });
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, ProjectError> {
        self.repository
            .read(path)
            .map_err(|error| ProjectError::Read {
                path: path.to_owned(),
                error,
            })
    }

    /// The languages code markers are written in; those to be read from now on.
    fn markers(&mut self) -> Result<Vec<String>, ProjectError> {
        let code = &self.now.profile.code;
        let grammar = IdGrammar::new(&self.now.profile.ids.pattern)?;
        let comments: Vec<&str> = code.comments.iter().map(String::as_str).collect();
        let mut files = self.repository.files();
        files.sort();
        files.retain(|f| {
            self.code.iter().any(|c| f.starts_with(c.as_str()))
                && !self.roots.iter().any(|r| f.starts_with(r.as_str()))
                && !hidden(f)
                && !NOT_CODE.contains(&extension(f).as_str())
        });
        let mut readable: HashMap<String, usize> = HashMap::new();
        let mut unreadable: Vec<(String, usize, String)> = Vec::new();
        for path in files {
            let bytes = self.read(&path)?;
            if !bytes.windows(MARKER.len()).any(|w| w == MARKER) {
                continue;
            }
            let ids = grammar.read_code(&String::from_utf8_lossy(&bytes), &comments);
            if !ids.markers.is_empty() {
                *readable.entry(extension(&path)).or_default() += 1;
            }
            let lines = ids.malformed.into_iter();
            unreadable.extend(lines.map(|(line, text)| (path.clone(), line, text)));
        }

        let (globs, exclude) = (code.markers.clone(), code.exclude.clone());
        let file = |language: &str| format!("x/y.{language}");
        let (read, left_out) = (Globs::new(&globs), Globs::new(&exclude));
        let mut new: Vec<String> = readable
            .iter()
            .filter(|(l, n)| {
                **n >= ENOUGH && (!read.matches(&file(l)) || left_out.matches(&file(l)))
            })
            .map(|(l, _)| l.clone())
            .collect();
        new.sort();
        if !readable.is_empty() {
            let found = most(&readable).map(|(l, n)| format!("{n} .{l}"));
            let but = match exclude.len() {
                0 => String::new(),
                n => format!(" except {n} documentation and data types"),
            };
            self.say(
                "code.markers",
                format!(
                    "files with markers the scanner reads: {}; the profile reads {}{but}",
                    joined(found),
                    globs.join(", ")
                ),
            );
        }
        if !new.is_empty() {
            let more = new.iter().map(|l| format!("**/*.{l}"));
            let markers: Vec<String> = globs.into_iter().chain(more).collect();
            let mut code = json!({"markers": markers});
            if new.iter().any(|l| left_out.matches(&file(l))) {
                let hides = |glob: &String| {
                    let glob = Globs::new(std::slice::from_ref(glob));
                    new.iter().any(|l| glob.matches(&file(l)))
                };
                let kept: Vec<&String> = exclude.iter().filter(|g| !hides(g)).collect();
                code["exclude"] = json!(kept);
            }
            self.proposed.insert("code".to_owned(), code);
            let files: usize = new.iter().map(|l| readable[l]).sum();
            self.propose(
                "code.markers",
                format!(
                    "read the markers in {} files too ({files} files the profile does not read now)",
                    joined(new.iter().map(|l| format!(".{l}")))
                ),
            );
        }
        if let Some((path, line, text)) = unreadable.first() {
            let files: BTreeSet<&String> = unreadable.iter().map(|(p, ..)| p).collect();
            let says = format!(
                "{} marker lines in {} files the scanner cannot read, e.g. {path}:{line} `{}`; \
                 marker.malformed reports them in the files the profile reads",
                unreadable.len(),
                files.len(),
                first_chars(text, 90)
            );
            self.say("code.markers", says);
        }
        Ok(new)
    }

    /// The kinds documents got, and decision records that got none.
    fn documents(&mut self) -> Result<(), ProjectError> {
        const HOW: [&str; 4] = [
            "by file or folder name",
            "by front matter `type:`",
            "by their first folder",
            "with no kind",
        ];
        let docs = &self.now.profile.documents;
        let named: Vec<Globs> = docs.kinds.iter().map(|k| Globs::new(&k.globs)).collect();
        let types: HashSet<String> = docs
            .front_matter_types
            .keys()
            .map(|t| t.to_lowercase())
            .collect();
        let mut kinds: HashMap<String, usize> = HashMap::new();
        let mut folders: HashMap<String, usize> = HashMap::new();
        let (mut how, mut all) = ([0; 4], 0);
        for node in self.now.graph.nodes.values() {
            let path = text(&node.payload, "path");
            let root = self.roots.iter().find(|r| path.starts_with(r.as_str()));
            let Some(root) = root.filter(|_| node.node_type == "document" && !hidden(path)) else {
                continue;
            };
            let kind = match text(&node.payload, "doc_kind") {
                "" => "OTHER",
                kind => kind,
            };
            all += 1;
            *kinds.entry(kind.to_owned()).or_default() += 1;
            let below = &path[root.len()..];
            let by = if named.iter().any(|g| g.matches(below)) {
                0
            } else {
                let document = Document::read(&String::from_utf8_lossy(&self.read(path)?));
                let declared = document.front_matter.get("type").map(|t| t.to_lowercase());
                if declared.is_some_and(|t| types.contains(&t)) {
                    1
                } else if kind == "OTHER" {
                    3
                } else {
                    2
                }
            };
            how[by] += 1;
            let parent = folder(path).rsplit('/').next().unwrap_or("");
            if kind != "ADR" && DECISION_FOLDERS.contains(&parent.to_lowercase().as_str()) {
                *folders.entry(parent.to_owned()).or_default() += 1;
            }
        }
        let found = joined(most(&kinds).map(|(k, n)| format!("{n} {k}")));
        let by = joined(HOW.iter().zip(how).map(|(h, n)| format!("{n} {h}")));
        self.say(
            "documents.kinds",
            format!("{all} documents: {found} ({by})"),
        );

        let many = most(&folders).filter(|(_, n)| *n >= ENOUGH);
        let many: Vec<&str> = many.map(|(f, _)| f).collect();
        if many.is_empty() {
            return Ok(());
        }
        let mut kinds = json!(docs.kinds);
        let more = many
            .iter()
            .map(|f| json!({"kind": "ADR", "match": [format!("**/{f}/*.md")]}));
        kinds.as_array_mut().into_iter().for_each(|k| {
            k.extend(more.clone());
        });
        // where the rules on decisions look for the records
        let mut records = self.now.profile.records.folders.clone();
        let known: HashSet<String> = records.iter().map(|f| f.to_lowercase()).collect();
        let new = many.iter().filter(|f| !known.contains(&f.to_lowercase()));
        records.extend(new.map(ToString::to_string));
        self.proposed
            .insert("documents".to_owned(), json!({"kinds": kinds}));
        if records.len() > known.len() {
            self.proposed
                .insert("records".to_owned(), json!({"folders": records}));
        }
        let found = joined(most(&folders).map(|(f, n)| format!("{f}/ ({n})")));
        self.propose(
            "documents.kinds",
            format!(
                "read the records in {found} as decision records (ADR): nothing gives them a kind now"
            ),
        );
        Ok(())
    }

    /// Ids, statuses, specifications, anchors and tracing: nothing to propose.
    fn rest(&mut self) -> Result<(), ProjectError> {
        let nodes = &self.now.graph.nodes;
        let profile = &self.now.profile;
        let mut items: HashMap<String, usize> = HashMap::new();
        for n in nodes.values().filter(|n| n.payload.contains_key("cpt_id")) {
            *items.entry(n.node_type.clone()).or_default() += 1;
        }
        let ids = if items.is_empty() {
            "no CPT ids defined: the CPT rules do not apply (trace mode none)".to_owned()
        } else {
            let found = most(&items).map(|(t, n)| format!("{n} {t}"));
            format!("CPT items: {}", joined(found))
        };

        let documents = || nodes.iter().filter(|(_, n)| n.node_type == "document");
        let mut statuses: HashMap<String, usize> = HashMap::new();
        for (_, n) in documents() {
            let word = text(&n.payload, "status").split_whitespace().next();
            let word = word
                .unwrap_or("")
                .trim_matches(&['*', '"', '\'', '.', ','][..]);
            if !word.is_empty() {
                *statuses.entry(word.to_lowercase()).or_default() += 1;
            }
        }
        let ended: Vec<_> = profile
            .words("out_of_force")
            .iter()
            .map(|w| fancy_regex::escape(w).into_owned())
            .collect();
        let ended = if ended.is_empty() {
            "(?!x)x".to_owned()
        } else {
            ended.join("|")
        };
        let ended = Regex::new(&format!("(?i){ended}")).map_err(Box::new)?;
        let known = |s: &str| {
            IN_FORCE.contains(&s)
                || profile.words("draft").iter().any(|w| w == s)
                || ended.is_match(s).unwrap_or(false)
        };
        let odd: BTreeSet<&str> = statuses
            .keys()
            .map(String::as_str)
            .filter(|s| !known(s))
            .collect();

        let units = |key: &str| -> BTreeSet<&str> {
            let of = nodes.get(key).and_then(|n| n.payload.get("unit"));
            let of = of.and_then(Value::as_array).into_iter().flatten();
            of.filter_map(Value::as_str).collect()
        };
        let of_kind = |kind: &str| -> Vec<BTreeSet<&str>> {
            documents()
                .filter(|(_, n)| text(&n.payload, "doc_kind") == kind)
                .map(|(key, _)| units(key))
                .collect()
        };
        let designed: BTreeSet<&str> = of_kind("DESIGN").into_iter().flatten().collect();
        let required = of_kind("PRD");
        let alone = required.iter().filter(|u| u.is_disjoint(&designed)).count();
        let specifications: BTreeSet<&&str> = required.iter().flatten().collect();
        let specifications = format!(
            "{} PRDs in {} specifications by {}; {alone} without a DESIGN",
            required.len(),
            specifications.len(),
            profile.documents.units.by
        );

        let dropped = self.now.findings.iter();
        let dropped = dropped
            .filter(|f| f.rule == "anchor.resolves" && f.message.contains("drops `_`"))
            .count();
        let trace = format!("{} ({})", self.now.trace.mode, self.now.trace.why);
        let statuses = (!statuses.is_empty()).then(|| {
            let found = joined(most(&statuses).take(8).map(|(s, n)| format!("{n} {s}")));
            let odd = odd.into_iter().collect::<Vec<_>>().join(", ");
            let odd = if odd.is_empty() {
                odd
            } else {
                format!("; not in the vocabulary: {odd}")
            };
            format!("front-matter statuses: {found}{odd}")
        });

        self.say("ids", ids);
        if let Some(statuses) = statuses {
            self.say("vocabulary", statuses);
        }
        if !required.is_empty() {
            self.say("documents.units", specifications);
        }
        if dropped > 0 {
            let says = format!(
                "{dropped} links build anchors without `_` (GitHub keeps it). If the documents are read \
                 with a renderer that drops it, set anchors: no-underscore"
            );
            self.say("anchors", says);
        }
        self.say("trace", trace);
        Ok(())
    }
}

impl Effect {
    fn of(before: &[Finding], after: &[Finding], languages: &[String]) -> Self {
        let had: HashSet<&str> = before.iter().map(|f| f.fingerprint.as_str()).collect();
        let mut by_language: BTreeMap<String, Counts> = languages
            .iter()
            .map(|l| (l.clone(), Counts::new()))
            .collect();
        if !languages.is_empty() {
            for f in after
                .iter()
                .filter(|f| !had.contains(f.fingerprint.as_str()))
            {
                // a subject without a place ends with it: `… @ <path>:<line>`
                let subject = f.subject.rsplit('@').next().unwrap_or("");
                let subject = subject.split(':').next().unwrap_or("");
                let path = f.locations.first().map_or(subject, |l| l.path.as_str());
                let language = extension(path);
                let language = if languages.contains(&language) {
                    language
                } else {
                    "other".to_owned()
                };
                let counts = by_language.entry(language).or_default();
                *counts.entry(rule_and_gate(f)).or_default() += 1;
            }
        }
        let (before, after) = (Figures::of(before), Figures::of(after));
        let rules: BTreeSet<&String> = before.by_rule.keys().chain(after.by_rule.keys()).collect();
        let count = |f: &Figures, rule: &String| f.by_rule.get(rule).copied().unwrap_or(0);
        let changes = rules
            .into_iter()
            .map(|r| (r.clone(), (count(&before, r), count(&after, r))))
            .filter(|(_, (was, is))| was != is)
            .collect();
        Self {
            by_language,
            changes,
            before,
            after,
        }
    }
}

impl Figures {
    fn of(findings: &[Finding]) -> Self {
        let mut by_rule = Counts::new();
        for f in findings {
            *by_rule.entry(rule_and_gate(f)).or_default() += 1;
        }
        Self {
            findings: findings.len(),
            blocking: findings.iter().filter(|f| f.gate == Gate::Block).count(),
            by_rule,
        }
    }
}

fn rule_and_gate(f: &Finding) -> String {
    let gate = match f.gate {
        Gate::Block => "block",
        Gate::Advise => "advise",
    };
    format!("{}|{gate}", f.rule)
}

/// In lower case; empty for a name without one.
fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.')
        .map_or_else(String::new, |(_, e)| e.to_lowercase())
}

fn hidden(path: &str) -> bool {
    folder(path).split('/').any(|part| part.starts_with('.'))
}

/// The most frequent first, then by name.
fn most(counts: &HashMap<String, usize>) -> impl Iterator<Item = (&str, usize)> {
    let mut all: Vec<_> = counts.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    all.sort_by_key(|(k, n)| (std::cmp::Reverse(*n), *k));
    all.into_iter()
}

fn joined(parts: impl Iterator<Item = String>) -> String {
    parts.collect::<Vec<_>>().join(", ")
}
