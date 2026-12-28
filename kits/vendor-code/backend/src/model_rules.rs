//! Which models a share's code may be sent to (#1307, ADR-0086 Amendment 5):
//! the vendor's list on the share, which the company may only narrow.
//!
//! A list is a set of entries, each a model or a channel and a model:
//!
//! - `claude-sonnet-4-5`: that model, through any provider;
//! - `claude-*`: any model whose id starts with `claude-`;
//! - `anthropic/claude-*`: those models, through the `anthropic` provider
//!   (the proxy's path segment: a provider or a gateway's name) only;
//! - `token-factory/*`: any model through that gateway.
//!
//! Ids compare without case; a `*` may only end an entry.
//!
//! A request may go when its model is on the vendor's list and, where the
//! company narrowed it, on the company's too: the company's list can take
//! models away, never add one the vendor left out. A share whose vendor set
//! no list takes the installation's default ([`DEFAULT_ENV`]); with none set
//! there, no model may receive the code. That is the safe default: protected
//! code goes to a model only once somebody named it.

/// The installation's default list, for a share whose vendor set none: comma
/// or whitespace separated entries.
pub const DEFAULT_ENV: &str = "STUDIO_VENDOR_CODE_MODELS";

/// At most this many entries in a list.
pub const MAX_ENTRIES: usize = 64;
/// At most this long, an entry.
pub const MAX_ENTRY: usize = 128;

/// Why a list was refused: the entry, and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadList(pub String);

/// The list as kept: trimmed, lower-cased, without repeats, in the order
/// given; or why not.
pub fn checked(entries: Vec<String>) -> Result<Vec<String>, BadList> {
    if entries.len() > MAX_ENTRIES {
        return Err(BadList(format!("at most {MAX_ENTRIES} entries")));
    }
    let mut kept: Vec<String> = Vec::with_capacity(entries.len());
    for raw in entries {
        let e = raw.trim().to_lowercase();
        if e.is_empty() {
            return Err(BadList("an entry is empty".into()));
        }
        if e.len() > MAX_ENTRY {
            return Err(BadList(format!(
                "`{e}` is longer than {MAX_ENTRY} characters"
            )));
        }
        if !e
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:-@/*".contains(c))
        {
            return Err(BadList(format!(
                "`{e}` may hold letters, digits and . _ : - @ / * only"
            )));
        }
        if e.matches('/').count() > 1 {
            return Err(BadList(format!("`{e}` names at most one provider")));
        }
        let model = e.split_once('/').map_or(e.as_str(), |(_, m)| m);
        if e.split_once('/')
            .is_some_and(|(p, _)| p.is_empty() || p.contains('*'))
        {
            return Err(BadList(format!(
                "`{e}`: the provider is a name, without `*`"
            )));
        }
        if model.is_empty() {
            return Err(BadList(format!("`{e}` names no model; `*` is any")));
        }
        if model.trim_end_matches('*').contains('*') || model.matches('*').count() > 1 {
            return Err(BadList(format!("`{e}`: a `*` may only end it")));
        }
        if !kept.contains(&e) {
            kept.push(e);
        }
    }
    Ok(kept)
}

/// Whether `entry` lets `model` through `provider`.
pub fn matches(entry: &str, provider: &str, model: &str) -> bool {
    let (wanted_provider, pattern) = match entry.split_once('/') {
        Some((p, m)) => (Some(p), m),
        None => (None, entry),
    };
    if wanted_provider.is_some_and(|p| !p.eq_ignore_ascii_case(provider)) {
        return false;
    }
    let model = model.to_lowercase();
    match pattern.strip_suffix('*') {
        Some(prefix) => model.starts_with(prefix),
        None => model == pattern,
    }
}

/// Whether one of `list` lets `model` through `provider`.
pub fn listed(list: &[String], provider: &str, model: &str) -> bool {
    list.iter().any(|e| matches(e, provider, model))
}

/// One share's rule: the vendor's list (the default where it set none) and
/// the company's narrowing, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareRule {
    pub vendor: Vec<String>,
    pub company: Option<Vec<String>>,
}

impl ShareRule {
    /// The rule of a share: `vendor` its own list, `None` for the default.
    pub fn of(
        vendor: Option<&Vec<String>>,
        company: Option<&Vec<String>>,
        default: &[String],
    ) -> Self {
        Self {
            vendor: vendor.cloned().unwrap_or_else(|| default.to_vec()),
            company: company.cloned(),
        }
    }

    /// Whether `model` through `provider` may receive this share's code.
    pub fn allows(&self, provider: &str, model: &str) -> bool {
        listed(&self.vendor, provider, model)
            && self
                .company
                .as_ref()
                .is_none_or(|c| listed(c, provider, model))
    }
}

/// The installation's default list, as `value` (the [`DEFAULT_ENV`]
/// variable's) gives it: entries that do not pass [`checked`] are left out,
/// so a typo narrows, never widens.
pub fn default_from(value: Option<&str>) -> Vec<String> {
    value
        .unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| checked(vec![s.to_owned()]).ok())
        .flatten()
        .collect()
}

/// The installation's default list, read once.
pub fn installation_default() -> &'static [String] {
    static DEFAULT: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    DEFAULT.get_or_init(|| default_from(std::env::var(DEFAULT_ENV).ok().as_deref()))
}

#[cfg(test)]
#[path = "model_rules_tests.rs"]
mod tests;

/// The vendor's runtime paths (#1306): `*` globs on repository paths
/// (`public/*`, `*/static/*`), each relative, without `..`, of the
/// characters a path holds. Kept in the order given, each once.
pub fn checked_paths(entries: Vec<String>) -> Result<Vec<String>, BadList> {
    if entries.len() > MAX_ENTRIES {
        return Err(BadList(format!("at most {MAX_ENTRIES} entries")));
    }
    let mut kept: Vec<String> = Vec::with_capacity(entries.len());
    for raw in entries {
        let e = raw.trim().trim_start_matches("./").to_owned();
        if e.is_empty() {
            return Err(BadList("an entry is empty".into()));
        }
        if e.len() > MAX_ENTRY {
            return Err(BadList(format!(
                "`{e}` is longer than {MAX_ENTRY} characters"
            )));
        }
        if e.starts_with('/') || e.split('/').any(|seg| seg == "..") {
            return Err(BadList(format!(
                "`{e}` must be a path inside the repository"
            )));
        }
        if !e
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-@/*+ ".contains(c))
        {
            return Err(BadList(format!(
                "`{e}` may hold letters, digits, spaces and . _ - @ / * + only"
            )));
        }
        if !kept.contains(&e) {
            kept.push(e);
        }
    }
    Ok(kept)
}
