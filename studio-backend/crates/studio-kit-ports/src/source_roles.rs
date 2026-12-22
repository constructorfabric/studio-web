//! What a project's sources are for besides being cloned (ADR-0060), and the
//! edits of a project's config that move those roles: the rules a gear that
//! writes a project's config applies, so the core and a kit's crate read and
//! write the flags one way. Moved from the core's `project_sources`, which
//! re-exports them; the config itself is read and written through
//! [`crate::sources`].
//!
//! - `gears_here`: "Create a gear" puts new gears here ([`gears_source`]). It
//!   is what the separate project gear repository (`project_gear_repo`) used
//!   to be; [`fold_gear_repo`] moves an old record into the list, and
//!   [`set_gears_here`] moves the flag.
//! - `publish_here`: a product description published to the repository
//!   (ADR-0053 §3) goes here ([`publish_source`]). Without one, Studio keeps
//!   the revisions only.
//!
//! Neither decides what a build clones: a build clones every source its
//! product uses ([`description_home`] for the `path(...)` ones).

use serde_json::Value;

use crate::sources::{ProjectSource, same_repository};

fn flag(entry: &Value, key: &str) -> bool {
    entry.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn text<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The source the product's description travels with: the one marked
/// `publish_here`, else the first read through a connection, else the first.
/// A `path(...)` source of the description resolves inside it, and a build
/// lays the description in its checkout. `None` for a project with no
/// sources.
pub fn description_home(sources: &[ProjectSource]) -> Option<&ProjectSource> {
    sources
        .iter()
        .find(|s| s.publish_here)
        .or_else(|| sources.iter().find(|s| s.connection_id.is_some()))
        .or_else(|| sources.first())
}

/// The source a published description goes to: only the one marked
/// `publish_here`. `None` keeps the revisions in Studio alone.
pub fn publish_source(sources: &[ProjectSource]) -> Option<&ProjectSource> {
    sources.iter().find(|s| s.publish_here)
}

/// The source "Create a gear" writes into: the one marked `gears_here`.
pub fn gears_source(sources: &[ProjectSource]) -> Option<&ProjectSource> {
    sources.iter().find(|s| s.gears_here)
}

/// A project gear repository as it was recorded before it became a source
/// (`project_gear_repo`: `{tenant, connection_id, repo, branch}`), folded
/// into `config`'s `sources[]` as the source marked `gears_here`.
///
/// The source that is that repository already takes the flag; otherwise the
/// repository is appended, with `clone_url` on `host` (GitHub when the
/// connection's host is not known). Idempotent: a config with a `gears_here`
/// source already is left as it is. `true` when `config` changed.
pub fn fold_gear_repo(config: &mut Value, gear_repo: &Value, host: Option<&str>) -> bool {
    let Some(repo) = text(gear_repo, "repo").map(str::to_owned) else {
        return false;
    };
    if !config.is_object() {
        *config = Value::Object(serde_json::Map::new());
    }
    let Some(obj) = config.as_object_mut() else {
        return false;
    };
    let sources = obj
        .entry("sources")
        .or_insert_with(|| Value::Array(Vec::new()));
    if !sources.is_array() {
        *sources = Value::Array(Vec::new());
    }
    let Some(list) = sources.as_array_mut() else {
        return false;
    };
    if list.iter().any(|e| flag(e, "gears_here")) {
        return false;
    }
    let host = host
        .map(|h| h.trim().trim_end_matches('/'))
        .filter(|h| !h.is_empty())
        .unwrap_or("https://github.com");
    let url = format!("{host}/{repo}.git");
    let same = |e: &Value| {
        text(e, "clone_url").is_some_and(|u| same_repository(u, &url))
            || text(e, "full_path").is_some_and(|p| p.eq_ignore_ascii_case(&repo))
    };
    if let Some(entry) = list.iter_mut().find(|e| same(e)) {
        if let Some(e) = entry.as_object_mut() {
            e.insert("gears_here".into(), Value::Bool(true));
        }
        return true;
    }
    let mut entry = serde_json::Map::new();
    if let Some(c) = text(gear_repo, "connection_id") {
        entry.insert("connection_id".into(), Value::String(c.to_owned()));
    }
    entry.insert("full_path".into(), Value::String(repo));
    entry.insert("clone_url".into(), Value::String(url));
    if let Some(b) = text(gear_repo, "branch") {
        entry.insert("branch".into(), Value::String(b.to_owned()));
    }
    entry.insert("gears_here".into(), Value::Bool(true));
    entry.insert(
        "folded_from".into(),
        Value::String("project_gear_repo".into()),
    );
    list.push(Value::Object(entry));
    true
}

/// Make `repo` (`{connection_id, repo, branch}`, cloned from `url`) the
/// source marked `gears_here`: the flag moves to it, and it is added to the
/// sources when it is not one. Always a change.
pub fn set_gears_here(config: &mut Value, repo: &Value, url: &str, host: Option<&str>) -> bool {
    if !mark_only(config, "gears_here", Some(url)) {
        mark_only(config, "gears_here", None);
        fold_gear_repo(config, repo, host);
    }
    true
}

/// Mark the source of `config` that is `url`'s repository with `key`, and
/// clear it on every other: one source carries each flag. `false` when no
/// source is that repository.
pub fn mark_only(config: &mut Value, key: &str, url: Option<&str>) -> bool {
    let Some(list) = config.get_mut("sources").and_then(Value::as_array_mut) else {
        return url.is_none();
    };
    let mut found = url.is_none();
    for entry in list.iter_mut() {
        let this =
            url.is_some_and(|u| text(entry, "clone_url").is_some_and(|c| same_repository(c, u)));
        found |= this;
        if let Some(e) = entry.as_object_mut() {
            if this {
                e.insert(key.into(), Value::Bool(true));
            } else {
                e.remove(key);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sources::parse;

    #[test]
    fn a_description_travels_with_the_published_source_else_a_connected_one() {
        let config = json!({ "sources": [
            { "full_path": "a/plain", "clone_url": "https://h/a/plain.git" },
            { "full_path": "a/conn", "clone_url": "https://h/a/conn.git",
              "connection_id": "00000000-0000-0000-0000-000000000001" },
            { "full_path": "a/pub", "clone_url": "https://h/a/pub.git", "publish_here": true },
        ]});
        let sources = parse(&config);
        assert_eq!(description_home(&sources).unwrap().full_path, "a/pub");
        assert_eq!(publish_source(&sources).unwrap().full_path, "a/pub");
        assert_eq!(description_home(&sources[..2]).unwrap().full_path, "a/conn");
        assert_eq!(publish_source(&sources[..2]), None);
        assert_eq!(gears_source(&sources), None);
    }

    #[test]
    fn an_old_gear_repo_folds_into_the_sources_once() {
        let mut config = json!({ "sources": [] });
        let old = json!({ "repo": "acme/gears", "branch": "dev",
                          "connection_id": "00000000-0000-0000-0000-000000000002" });
        assert!(fold_gear_repo(
            &mut config,
            &old,
            Some("https://git.example/")
        ));
        let sources = parse(&config);
        let g = gears_source(&sources).unwrap();
        assert_eq!(g.full_path, "acme/gears");
        assert_eq!(g.clone_url, "https://git.example/acme/gears.git");
        assert!(
            !fold_gear_repo(&mut config, &old, None),
            "a second fold changes nothing"
        );
    }

    #[test]
    fn the_gears_flag_moves_to_one_source() {
        let mut config = json!({ "sources": [
            { "full_path": "a/x", "clone_url": "https://h/a/x.git", "gears_here": true },
            { "full_path": "a/y", "clone_url": "https://h/a/y.git" },
        ]});
        let repo = json!({ "repo": "a/y" });
        assert!(set_gears_here(
            &mut config,
            &repo,
            "https://h/a/y.git",
            Some("https://h")
        ));
        let sources = parse(&config);
        assert_eq!(gears_source(&sources).unwrap().full_path, "a/y");
        assert_eq!(sources.iter().filter(|s| s.gears_here).count(), 1);
    }
}
