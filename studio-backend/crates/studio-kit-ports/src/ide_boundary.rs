//! The IDE boundary policy (#1146): what the Glasshouse boundary lets a
//! session's agent and IDE do, decided by the server and only applied by the
//! IDE.
//!
//! Two layers, and the second may only narrow the first:
//!
//! - **the ceiling**: the installation's policy, from its edition's values
//!   (Helm `backend.sessions.boundary`, studio-session's `ide_boundary`).
//!   The core reads it and publishes it as [`BoundaryCeiling`];
//! - **the organization's narrowing**: what an organization's administrator
//!   keeps of it, kept by the IDE kit and read through
//!   [`OrganizationBoundary`].
//!
//! The core joins them with [`narrow`] when it launches a session and hands
//! the result to the session as `STUDIO_IDE_BOUNDARY`. The narrowing can take
//! commands, file kinds and the terminal away and can add protected paths,
//! switch the boundary on and lock it; it can never add a command, a file
//! kind or the terminal the ceiling does not give (the share models list's
//! rule, #1307). Where a policy is owed and cannot be read, the session gets
//! the strictest one ([`strictest`]).
//!
//! The policy's fields are those the IDE reads
//! (`kits/ide/theia/studio/src/common/glasshouse-boundary.ts`):
//! `enabled`, `locked`, `shellAllow`, `protectedPaths`, `textFiles`,
//! `terminal`, and `commandMode` (what guards the protected paths around an
//! agent's command: `restore`, `lock` or `off`), which only the ceiling sets
//! and every policy derived from it carries.

use async_trait::async_trait;
use serde_json::{Map, Value, json};
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The longest list a policy may hold, and the longest entry.
pub const MAX_ENTRIES: usize = 200;
pub const MAX_ENTRY_CHARS: usize = 200;

/// The installation's policy, as the core configured it: `None` when the
/// installation has no boundary. Published on the ClientHub by the core's
/// studio-session.
pub trait BoundaryCeiling: Send + Sync {
    fn ceiling(&self) -> Option<Value>;
}

/// An organization's narrowing of the ceiling, for a session on
/// `workspace_id`, read on `ctx`'s proof that it reaches the workspace.
/// Published on the ClientHub by the IDE kit's gear; absent, no organization
/// narrows anything.
#[async_trait]
pub trait OrganizationBoundary: Send + Sync {
    /// `None`: the organization narrows nothing. An error: it could not be
    /// read, and the session gets the strictest policy.
    async fn settings(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> anyhow::Result<Option<Value>>;
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    let items = value?.as_array()?;
    Some(
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

fn flag(policy: &Value, key: &str) -> Option<bool> {
    policy.get(key).and_then(Value::as_bool)
}

/// The values of `commandMode` the IDE's guard knows.
pub const COMMAND_MODES: &[&str] = &["restore", "lock", "off"];

/// `policy` with the ceiling's `commandMode`, when the ceiling names one the
/// guard knows; the guard's default (`restore`) otherwise. An organization
/// does not choose it.
fn with_command_mode(mut policy: Value, ceiling: Option<&Value>) -> Value {
    let mode = ceiling
        .and_then(|c| c.get("commandMode"))
        .and_then(Value::as_str)
        .filter(|m| COMMAND_MODES.contains(m));
    if let (Some(mode), Some(out)) = (mode, policy.as_object_mut()) {
        out.insert("commandMode".to_owned(), Value::String(mode.to_owned()));
    }
    policy
}

/// Whether `pattern` (a `*` glob) matches `text` whole. A `*` in `text` is
/// only a character, so `npm run *` matches the narrower `npm run test*`.
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && p[pi] != '*' && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// The policy the installation's `ceiling` and an organization's `narrowing`
/// give a session: `None` for no boundary.
///
/// With no ceiling, the installation has no boundary, and an organization
/// may still switch one on: its own policy then applies as it is written,
/// read strictly (a field it leaves out is the strict choice).
pub fn narrow(ceiling: Option<&Value>, narrowing: Option<&Value>) -> Option<Value> {
    let narrowing = narrowing.filter(|n| n.is_object());
    let Some(ceiling) = ceiling.filter(|c| c.is_object()) else {
        let own = narrowing?;
        if flag(own, "enabled") != Some(true) {
            return None;
        }
        return Some(json!({
            "enabled": true,
            "locked": flag(own, "locked") == Some(true),
            "shellAllow": strings(own.get("shellAllow")).unwrap_or_default(),
            "protectedPaths": strings(own.get("protectedPaths")).unwrap_or_default(),
            "textFiles": strings(own.get("textFiles")).unwrap_or_default(),
            "terminal": flag(own, "terminal") == Some(true),
        }));
    };
    let c_shell = strings(ceiling.get("shellAllow")).unwrap_or_default();
    let c_paths = strings(ceiling.get("protectedPaths")).unwrap_or_default();
    let c_text = strings(ceiling.get("textFiles")).unwrap_or_default();
    let c_enabled = flag(ceiling, "enabled") != Some(false);
    let c_locked = flag(ceiling, "locked") == Some(true);
    let c_terminal = flag(ceiling, "terminal") == Some(true);
    let Some(n) = narrowing else {
        return Some(with_command_mode(
            json!({
                "enabled": c_enabled,
                "locked": c_locked,
                "shellAllow": c_shell,
                "protectedPaths": c_paths,
                "textFiles": c_text,
                "terminal": c_terminal,
            }),
            Some(ceiling),
        ));
    };
    let shell = match strings(n.get("shellAllow")) {
        Some(asked) => asked
            .into_iter()
            .filter(|a| c_shell.iter().any(|c| glob_matches(c, a)))
            .collect(),
        None => c_shell,
    };
    let mut paths = c_paths;
    for extra in strings(n.get("protectedPaths")).unwrap_or_default() {
        if !paths.contains(&extra) {
            paths.push(extra);
        }
    }
    let text = match strings(n.get("textFiles")) {
        Some(asked) => asked
            .into_iter()
            .filter(|a| c_text.iter().any(|c| c.eq_ignore_ascii_case(a)))
            .collect(),
        None => c_text,
    };
    Some(with_command_mode(
        json!({
            "enabled": c_enabled || flag(n, "enabled") == Some(true),
            "locked": c_locked || flag(n, "locked") == Some(true),
            "shellAllow": shell,
            "protectedPaths": paths,
            "textFiles": text,
            "terminal": c_terminal && flag(n, "terminal") != Some(false),
        }),
        Some(ceiling),
    ))
}

/// The policy for a session whose policy is owed and cannot be read: on and
/// locked, no command, no visible file kind, no terminal, and the ceiling's
/// protected paths where it has them.
pub fn strictest(ceiling: Option<&Value>) -> Value {
    let paths = ceiling
        .and_then(|c| strings(c.get("protectedPaths")))
        .unwrap_or_default();
    with_command_mode(
        json!({
            "enabled": true,
            "locked": true,
            "shellAllow": [],
            "protectedPaths": paths,
            "textFiles": [],
            "terminal": false,
        }),
        ceiling,
    )
}

/// An organization's narrowing as an administrator wrote it, checked: only
/// the policy's fields, of their types, lists bounded. The error says which
/// field is wrong.
pub fn checked_narrowing(value: &Value) -> Result<Value, String> {
    let Some(given) = value.as_object() else {
        return Err("the policy is not an object".to_owned());
    };
    let mut out = Map::new();
    for (key, field) in given {
        match key.as_str() {
            "enabled" | "locked" | "terminal" => {
                let Some(b) = field.as_bool() else {
                    return Err(format!("`{key}` is not true or false"));
                };
                out.insert(key.clone(), Value::Bool(b));
            }
            "shellAllow" | "protectedPaths" | "textFiles" => {
                let Some(items) = field.as_array() else {
                    return Err(format!("`{key}` is not a list"));
                };
                if items.len() > MAX_ENTRIES {
                    return Err(format!("`{key}` holds more than {MAX_ENTRIES} entries"));
                }
                let mut list = Vec::with_capacity(items.len());
                for item in items {
                    let Some(s) = item.as_str().map(str::trim) else {
                        return Err(format!("`{key}` holds something other than text"));
                    };
                    if s.is_empty() || s.chars().count() > MAX_ENTRY_CHARS {
                        return Err(format!(
                            "`{key}` holds an empty entry or one over {MAX_ENTRY_CHARS} characters"
                        ));
                    }
                    if key == "textFiles"
                        && !s
                            .trim_start_matches('.')
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || "_+-".contains(c))
                    {
                        return Err(format!("`textFiles` entry `{s}` is not a file extension"));
                    }
                    let s = if key == "textFiles" {
                        s.trim_start_matches('.')
                    } else {
                        s
                    };
                    list.push(Value::String(s.to_owned()));
                }
                out.insert(key.clone(), Value::Array(list));
            }
            other => return Err(format!("`{other}` is not a field of the boundary policy")),
        }
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
#[path = "ide_boundary_tests.rs"]
mod tests;
