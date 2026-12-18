//! The catalogue port: the components a specification is matched against,
//! and the code a project is made of, as the Spec mapping kit's
//! studio-spec-mapping reads them (ADR-0079 §4, #1201).
//!
//! The components catalogue (the Components kit's gear, still the core
//! crate's module) answers [`ComponentCatalog`] and publishes it on the
//! ClientHub; the rules of the matching live in the reader. What is here is
//! the facts, and the one rule both sides apply to them: which of a
//! component's three sources answers a field ([`resolve`]: crates.io < the
//! repository scan < what a person set), moved here from the catalogue
//! (`components_catalog::values`, which re-exports it) so the plan and the
//! catalogue's screens never disagree on it.
//!
//! A reader must tolerate the port's absence: no catalogue runs in the
//! deployment. Studio's spec mapping answers 503 then.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use serde_json::{Map, Value, json};
use toolkit_security::SecurityContext;

/// The tiers a component comes from (ADR-0042): every node
/// [`ComponentCatalog::components`] answers carries one as `tier`.
pub const TIER_PLATFORM: &str = "platform";
pub const TIER_ORGANIZATION: &str = "organization";
pub const TIER_PROJECT: &str = "project";

/// One change the Gearbox engine would make to a set of gears.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineChange {
    /// Crate name.
    pub gear: String,
    pub added: bool,
    pub reason: String,
}

/// The project's gear repository could not be read: its connection's token is
/// not readable from the organization (a personal token, or removed), or the
/// repository is gone. The caller can fix that and the server cannot, so a
/// reader answers it as a refused precondition rather than a server error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeUnreadable {
    /// `owner/name`.
    pub repo: String,
    pub reason: String,
}

impl std::fmt::Display for CodeUnreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the project's gear repository {} could not be read: {}",
            self.repo, self.reason
        )
    }
}

impl std::error::Error for CodeUnreadable {}

/// A registry entry that is not offered to build with: the organization
/// rejected it, or merged it into another (ADR-0041).
pub const STATE_REJECTED: &str = "rejected";
pub const STATE_MERGED: &str = "merged";
/// Still offered, with what replaces it.
pub const STATE_DEPRECATED: &str = "deprecated";

/// Whether the registry still offers an entry to build with. A `rejected`
/// entry is not a gear by the organization's decision, and a `merged` one is
/// another entry under an old name; a `deprecated` one is still offered, with
/// its state, so a screen can say what replaces it.
pub fn offered(state: &str) -> bool {
    state != STATE_REJECTED && state != STATE_MERGED
}

/// What the organization's registry says of each of its entries, by name
/// (case-folded): the state, and for a deprecated one its replacement.
pub type RegistryStates = BTreeMap<String, (String, Option<String>)>;

/// Components in the shape [`ComponentCatalog::components`] answers: the
/// nodes, and the profiles by the gear they describe.
pub type ComponentSet = (Vec<Value>, Map<String, Value>);

/// The organization's registry (ADR-0041) as a project's plan reads it, all
/// from one read of the registry.
#[derive(Clone, Debug, Default)]
pub struct RegistryGears {
    /// The project's own gears the registry has found in its repositories,
    /// in the shape of [`ComponentCatalog::components`] (nodes marked
    /// `origin: "project"` with their repository `path`). Empty when it has
    /// found nothing there yet.
    pub project: ComponentSet,
    /// The state of each entry found in the project.
    pub project_states: RegistryStates,
    /// The organization's gears a project can draw on beyond its own
    /// (ADR-0042 §3): its accepted entries the project does not declare,
    /// marked `origin` and `tier` `organization`, with where each one lives,
    /// by name.
    pub organization: (Vec<Value>, Map<String, Value>, BTreeMap<String, String>),
    /// The state of every entry of the organization.
    pub states: RegistryStates,
}

/// What the catalogue offers the spec-mapping gear: the components a
/// specification is matched against, and the code a project is made of. The
/// rules of the matching live in that gear; the facts here.
#[async_trait]
pub trait ComponentCatalog: Send + Sync {
    /// Every catalogued component's node, and the profiles by the gear they
    /// describe (`gear_name`). In the context's tenant, which the caller has
    /// already scoped to the organization on screen, joined with the
    /// platform's tier: each node marked `tier` (`platform` or
    /// `organization`), an organization node the platform shadows left out.
    async fn components(&self, ctx: &SecurityContext) -> anyhow::Result<ComponentSet>;

    /// The project's code: the repository read, and the crate names every
    /// `Cargo.toml` in it depends on. `None` when there is no code to read;
    /// a [`CodeUnreadable`] error when the project's gear repository cannot
    /// be read.
    async fn project_dependencies(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<(String, BTreeSet<String>)>>;

    /// The gears the project's own code declares -- a `gear.toml` or
    /// `gear.gdl` directory, or `#[toolkit::gear(name = ...)]` in its Rust
    /// source -- read from the same repositories as
    /// [`Self::project_dependencies`], in the shape of [`Self::components`]:
    /// nodes marked `origin: "project"` with their repository `path`, and
    /// profiles by gear name. Empty when the project has no code to read.
    async fn project_gears(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<ComponentSet>;

    /// The commit of the server's clone of each project source the code is
    /// read from, as `(owner/repo, commit)`: what a comparison of the code
    /// was made at. Empty when no source has a clone on the server (the code
    /// is then read through the provider).
    async fn project_code_commits(
        &self,
        _ctx: &SecurityContext,
        _project_id: &str,
    ) -> Vec<(String, String)> {
        Vec::new()
    }

    /// What the Gearbox engine would add to `gears` for them to resolve, and
    /// what it says cannot run. `None` when no engine is configured.
    async fn engine_completion(
        &self,
        gears: &[String],
    ) -> Option<anyhow::Result<Vec<EngineChange>>>;

    /// The organization's registry as it bears on `project_id`, read in the
    /// context's tenant (the organization the caller was scoped to). `None`
    /// when the catalogue keeps no registry: a plan stands without it, the
    /// project's gears are then read from its repositories
    /// ([`Self::project_gears`]) and no organization gear is offered.
    async fn registry_gears(
        &self,
        _ctx: &SecurityContext,
        _project_id: uuid::Uuid,
    ) -> anyhow::Result<Option<RegistryGears>> {
        Ok(None)
    }
}

// ── What a component's fields say ────────────────────────────────────────────
//
// A catalogued component has three sources, and they disagree on purpose:
// crates.io (what the registry published), the repository scan
// (`profile.auto`, refreshed on every sync), and the profile's `values` (what
// a PERSON set, the only decision of the three). Later wins: a person's
// correction must survive the next sync, and a sync must still be able to fill
// in what nobody has corrected.

/// Every field that has an answer, keyed by schema field id.
///
/// An answer is the shape the catalogue has always stored: `v` the full value,
/// `b` the badge a table shows, `n` a number to sort on, `s` a grade, `l` a
/// link, `u` a date. Every part optional, because a source that knows the
/// value but not its grade should say so rather than invent one.
pub type Values = Map<String, Value>;

/// Flat profile keys the old editor wrote, and the schema field each means.
///
/// These fill ONLY where nothing is set yet — they are the oldest source and
/// the least trustworthy, and a component edited since has better answers.
pub const LEGACY_KEYS: [(&str, &str); 16] = [
    ("category", "category"),
    ("domain", "category"),
    ("lifecycle_status", "lifecycle"),
    ("maintainers", "maintainer"),
    ("repository", "path"),
    ("code_coverage", "coverage"),
    ("code_loc", "codeloc"),
    ("spec_loc", "specloc"),
    ("unit_test_loc", "unitloc"),
    ("e2e_test_loc", "e2eloc"),
    ("supported_databases", "dbs"),
    ("plugins", "plugins"),
    ("dependencies", "deps"),
    ("events_published", "events"),
    ("feature_flags", "flags"),
    ("api_spec_link", "openapi"),
];

/// `https://github.com/owner/name/` → `github.com/owner/name`.
fn short_repo(url: &str) -> String {
    let url = url.trim_end_matches('/');
    let url = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    url.strip_prefix("www.").unwrap_or(url).to_owned()
}

fn field(pairs: &[(&str, Value)]) -> Value {
    let mut out = Map::new();
    for (key, value) in pairs {
        if !value.is_null() {
            out.insert((*key).to_owned(), value.clone());
        }
    }
    Value::Object(out)
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|s| !s.is_empty())
}

fn list(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Everything the crates.io payload can answer.
///
/// The version falls back `max_stable_version` → `newest_version` →
/// `max_version`: the first is what a consumer should depend on, the last is
/// whatever exists including pre-releases, and offering the last when the
/// first is known would advertise a version nobody should take.
#[must_use]
pub fn from_crate(node: &Value) -> Values {
    let mut out = Values::new();
    let name = text(node, "name").unwrap_or_default();
    let crate_url = (!name.is_empty())
        .then(|| format!("https://crates.io/crates/{}", urlencoding_component(&name)));

    if let Some(description) = text(node, "description") {
        out.insert(
            "description".to_owned(),
            field(&[("v", json!(description)), ("b", json!(description))]),
        );
    }
    if let Some(repository) = text(node, "repository") {
        out.insert(
            "path".to_owned(),
            field(&[
                ("v", json!(repository)),
                ("b", json!(short_repo(&repository))),
                ("l", json!(repository)),
            ]),
        );
    }
    let latest = text(node, "max_stable_version")
        .or_else(|| text(node, "newest_version"))
        .or_else(|| text(node, "max_version"));
    if let Some(latest) = latest {
        let link = crate_url.clone().map(Value::from).unwrap_or(Value::Null);
        let version = field(&[
            ("v", json!(latest)),
            ("b", json!(latest)),
            ("l", link.clone()),
        ]);
        out.insert("version".to_owned(), version.clone());
        out.insert("lastrelease".to_owned(), version);
        out.insert(
            "published".to_owned(),
            field(&[
                ("v", json!(format!("On crates.io — {name} {latest}"))),
                ("b", json!("crates.io")),
                ("s", json!("good")),
                ("l", link),
            ]),
        );
    }
    if let Some(updated) = text(node, "updated_at") {
        let day: String = updated.chars().take(10).collect();
        out.insert(
            "lastchange".to_owned(),
            field(&[("v", json!(day)), ("b", json!(day)), ("u", json!(day))]),
        );
    }
    // Categories first, keywords only when there are none: a category is what
    // the publisher filed it under, a keyword is what they hoped it is found by.
    let categories = list(node, "categories");
    let keywords = list(node, "keywords");
    let (all, first) = if !categories.is_empty() {
        (categories.join(", "), categories[0].clone())
    } else if !keywords.is_empty() {
        (keywords.join(", "), keywords[0].clone())
    } else {
        (String::new(), String::new())
    };
    if !all.is_empty() {
        out.insert(
            "category".to_owned(),
            field(&[("v", json!(all)), ("b", json!(first))]),
        );
    }
    if let Some(license) = text(node, "license") {
        out.insert(
            "licence".to_owned(),
            field(&[("v", json!(license)), ("b", json!(license))]),
        );
    }
    out
}

/// Percent-encode the parts of a crate name a URL path cannot carry.
///
/// Crate names are `[A-Za-z0-9_-]`, so this encodes nothing in practice — it
/// is here so a name that somehow is not cannot build a URL that points
/// somewhere else.
fn urlencoding_component(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
                c.to_string()
            } else {
                c.to_string()
                    .bytes()
                    .map(|b| format!("%{b:02X}"))
                    .collect::<String>()
            }
        })
        .collect()
}

/// Turn a bare stored value into a field answer, if it can be one.
///
/// A profile may hold the rich shape already, or a bare string, number or
/// list from an older editor. `None` means "this says nothing" — an empty
/// string is not an answer, and storing it as one would hide the source below.
#[must_use]
pub fn to_field_val(raw: &Value) -> Option<Value> {
    match raw {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(field(&[("v", json!(s)), ("b", json!(s))])),
        Value::Number(n) => {
            // `n` is the number itself, for sorting and for whoever draws it.
            // The badge is the plain digits: thousands separators are a LOCALE
            // decision, and this side does not hold one — the portal that does
            // formats `n` when it is there. The same reason the access
            // catalogue serves privilege ids and not their English names.
            let shown = n.to_string();
            Some(field(&[
                ("v", json!(shown)),
                ("b", json!(shown)),
                ("n", raw.clone()),
            ]))
        }
        Value::Bool(b) => {
            let shown = b.to_string();
            Some(field(&[("v", json!(shown)), ("b", json!(shown))]))
        }
        Value::Array(items) => {
            let joined: Vec<String> = items
                .iter()
                .map(|item| match item {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect();
            let joined = joined.join(", ");
            (!joined.is_empty()).then(|| {
                field(&[
                    ("v", json!(joined)),
                    ("b", json!(joined)),
                    ("n", json!(items.len())),
                ])
            })
        }
        Value::Object(object) => {
            // Already the rich shape when it carries any of its keys.
            if ["v", "b", "n", "s", "l", "u"]
                .iter()
                .any(|k| object.contains_key(*k))
            {
                return Some(raw.clone());
            }
            // An object nobody recognises: shown compactly rather than dropped,
            // because a value that exists and cannot be read is still a fact.
            let shown = raw.to_string();
            Some(field(&[("v", json!(shown)), ("b", json!(shown))]))
        }
    }
}

/// Merge the three sources in precedence order: crates.io < scan < profile.
#[must_use]
pub fn resolve(node: &Value, profile: Option<&Value>) -> Values {
    let mut out = from_crate(node);

    // A planned gear -- one a roadmap board plans and no repository has yet --
    // carries its plan on the node itself, where a gear's profile would: the
    // board is its only source, and it is layered like a scan.
    if node.get("kind").and_then(Value::as_str) == Some("planned")
        && let Some(auto) = node.get("auto").and_then(Value::as_object)
    {
        for (key, raw) in auto {
            if let Some(value) = to_field_val(raw) {
                out.insert(key.clone(), value);
            }
        }
    }

    let Some(profile) = profile else {
        return out;
    };

    // What reading the checkout found, refreshed on every sync.
    if let Some(auto) = profile.get("auto").and_then(Value::as_object) {
        for (key, raw) in auto {
            if let Some(value) = to_field_val(raw) {
                out.insert(key.clone(), value);
            }
        }
    }

    // What a person set. The only decision of the three, so it wins — and it
    // is inserted even when it says nothing, because clearing a field is also
    // a decision and must not fall back to what the scan found.
    if let Some(values) = profile.get("values").and_then(Value::as_object) {
        for (key, raw) in values {
            match to_field_val(raw) {
                Some(value) => out.insert(key.clone(), value),
                None => out.insert(key.clone(), Value::Null),
            };
        }
    }

    // The oldest source, filling only what is still unanswered.
    for (flat, key) in LEGACY_KEYS {
        if out.contains_key(key) {
            continue;
        }
        if let Some(raw) = profile.get(flat)
            && let Some(value) = to_field_val(raw)
        {
            out.insert(key.to_owned(), value);
        }
    }
    out
}
