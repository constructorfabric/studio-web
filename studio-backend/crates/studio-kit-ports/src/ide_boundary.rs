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
//! `terminal`, `commandMode` (what guards the protected paths around an
//! agent's command: `restore`, `lock` or `off`), which only the ceiling sets
//! and every policy derived from it carries, and two allow-lists that are
//! absent when they limit nothing (#1303):
//!
//! - `tools`: the agent's tools it may call, as `*` globs over the tool's
//!   name (`read`, `edit`, `shell`), and Studio's own MCP tools as
//!   `mcp:<glob>`, `mcp:@read` (every tool that only reads) or
//!   `mcp:@read:<glob>` ([`mcp_tool_allowed`]); the Glasshouse guard
//!   refuses any other, whatever the agent's configuration says, and
//!   studio-mcp refuses a session agent's call of a Studio tool outside it;
//! - `deployTargets`: the environments, as `*` globs over an environment's
//!   name, an organization's projects may be deployed to; the delivery kit
//!   refuses a deploy to any other with [`DEPLOY_TARGET_NOT_ALLOWED`]
//!   ([`deploy_targets`]).
//!
//! An organization narrows both as it narrows the commands: it keeps entries
//! one of the ceiling's globs covers, and where the ceiling limits nothing
//! it may set a list of its own.

use async_trait::async_trait;
use serde_json::{Map, Value, json};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The longest list a policy may hold, and the longest entry.
pub const MAX_ENTRIES: usize = 200;
pub const MAX_ENTRY_CHARS: usize = 200;

/// The policy's allow-list of the agent's tools (#1303).
pub const TOOLS: &str = "tools";
/// The policy's allow-list of the environments deploys may go to (#1303).
pub const DEPLOY_TARGETS: &str = "deployTargets";

/// A [`TOOLS`] entry's prefix for Studio's own MCP tools: `mcp:<glob>`.
pub const MCP_PREFIX: &str = "mcp:";
/// The [`TOOLS`] entry for every Studio MCP tool that only reads.
pub const MCP_READ: &str = "mcp:@read";

/// The reason a call of a Studio MCP tool outside the session's [`TOOLS`]
/// is refused with.
pub const TOOL_NOT_ALLOWED: &str = "TOOL_NOT_ALLOWED";

/// The reason a deploy to an environment outside the organization's
/// [`DEPLOY_TARGETS`] is refused with: stable, for a client to act on.
pub const DEPLOY_TARGET_NOT_ALLOWED: &str = "DEPLOY_TARGET_NOT_ALLOWED";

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
        return Some(with_allow_lists(
            json!({
                "enabled": true,
                "locked": flag(own, "locked") == Some(true),
                "shellAllow": strings(own.get("shellAllow")).unwrap_or_default(),
                "protectedPaths": strings(own.get("protectedPaths")).unwrap_or_default(),
                "textFiles": strings(own.get("textFiles")).unwrap_or_default(),
                "terminal": flag(own, "terminal") == Some(true),
            }),
            None,
            Some(own),
        ));
    };
    let c_shell = strings(ceiling.get("shellAllow")).unwrap_or_default();
    let c_paths = strings(ceiling.get("protectedPaths")).unwrap_or_default();
    let c_text = strings(ceiling.get("textFiles")).unwrap_or_default();
    let c_enabled = flag(ceiling, "enabled") != Some(false);
    let c_locked = flag(ceiling, "locked") == Some(true);
    let c_terminal = flag(ceiling, "terminal") == Some(true);
    let Some(n) = narrowing else {
        return Some(with_command_mode(
            with_allow_lists(
                json!({
                    "enabled": c_enabled,
                    "locked": c_locked,
                    "shellAllow": c_shell,
                    "protectedPaths": c_paths,
                    "textFiles": c_text,
                    "terminal": c_terminal,
                }),
                Some(ceiling),
                None,
            ),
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
        with_allow_lists(
            json!({
                "enabled": c_enabled || flag(n, "enabled") == Some(true),
                "locked": c_locked || flag(n, "locked") == Some(true),
                "shellAllow": shell,
                "protectedPaths": paths,
                "textFiles": text,
                "terminal": c_terminal && flag(n, "terminal") != Some(false),
            }),
            Some(ceiling),
            Some(n),
        ),
        Some(ceiling),
    ))
}

/// One of the allow-lists ([`TOOLS`], [`DEPLOY_TARGETS`]) as the ceiling
/// and a narrowing give it: `None` when it limits nothing.
///
/// The ceiling's list is the most there is; a narrowing keeps the entries one
/// of its globs covers. Where the ceiling limits nothing, the narrowing's
/// own list applies as written.
pub fn allow_list(
    ceiling: Option<&Value>,
    narrowing: Option<&Value>,
    key: &str,
) -> Option<Vec<String>> {
    let most = ceiling
        .filter(|c| c.is_object())
        .and_then(|c| strings(c.get(key)));
    let asked = narrowing
        .filter(|n| n.is_object())
        .and_then(|n| strings(n.get(key)));
    match (most, asked) {
        (most, None) => most,
        (None, asked) => asked,
        (Some(most), Some(asked)) => Some(
            asked
                .into_iter()
                .filter_map(|a| {
                    if most.iter().any(|c| glob_matches(c, &a)) {
                        return Some(a);
                    }
                    // Under a ceiling that gives Studio's read-only MCP tools only,
                    // a narrowing's MCP entry keeps its read-only tools.
                    let glob = a.strip_prefix(MCP_PREFIX)?;
                    let read = format!("{MCP_READ}:{glob}");
                    most.iter()
                        .any(|c| c == MCP_READ || glob_matches(c, &read))
                        .then_some(read)
                })
                .collect(),
        ),
    }
}

/// Whether Studio's MCP tool `tool`, which only reads when `reads`, is on a
/// [`TOOLS`] list (#1303). An entry `mcp:<glob>` gives the tools its glob
/// matches; `mcp:@read` every tool that only reads; `mcp:@read:<glob>` the
/// tools its glob matches that only read. Every other entry names the
/// agent's own tools, never Studio's.
pub fn mcp_tool_allowed(list: &[String], tool: &str, reads: bool) -> bool {
    list.iter().any(|entry| {
        if entry == MCP_READ {
            return reads;
        }
        if let Some(glob) = entry
            .strip_prefix(MCP_READ)
            .and_then(|rest| rest.strip_prefix(':'))
        {
            return reads && glob_matches(glob, tool);
        }
        entry
            .strip_prefix(MCP_PREFIX)
            .is_some_and(|glob| !glob.starts_with('@') && glob_matches(glob, tool))
    })
}

/// `policy` with the allow-lists that limit something.
fn with_allow_lists(
    mut policy: Value,
    ceiling: Option<&Value>,
    narrowing: Option<&Value>,
) -> Value {
    for key in [TOOLS, DEPLOY_TARGETS] {
        if let Some(list) = allow_list(ceiling, narrowing, key) {
            policy[key] = json!(list);
        }
    }
    policy
}

/// Whether `name` is on an allow-list: `None` allows everything.
pub fn allowed(list: Option<&[String]>, name: &str) -> bool {
    list.is_none_or(|list| list.iter().any(|pattern| glob_matches(pattern, name)))
}

/// Where an organization's deploys may go, as [`deploy_targets`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployTargets {
    /// No list limits them.
    Any,
    /// Only to environments whose name one of these globs matches; empty,
    /// nowhere.
    Only(Vec<String>),
}

impl DeployTargets {
    /// Whether a deploy may go to the environment named `name`.
    pub fn allows(&self, name: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Only(list) => allowed(Some(list), name),
        }
    }
}

/// The environments the organization `scope` (a project, a workspace, an
/// organization) is or hangs under lets its deploys go to (#1303): the
/// installation's [`DEPLOY_TARGETS`] narrowed by the organization's, read on
/// `ctx`'s proof that it reaches `scope`. For a server-side check at the time
/// of a deploy, whoever asks for it: a person, or an agent through MCP.
///
/// Fails closed: where the narrowing cannot be read and a list is owed (the
/// ceiling has one, or `guaranteed`, the edition's `ide-boundary`), only the
/// ceiling's list applies, and none at all where the ceiling has none.
pub async fn deploy_targets(
    hub: &ClientHub,
    ctx: &SecurityContext,
    scope: Uuid,
    guaranteed: bool,
) -> DeployTargets {
    organization_allow_list(hub, ctx, scope, DEPLOY_TARGETS, guaranteed)
        .await
        .map_or(DeployTargets::Any, DeployTargets::Only)
}

/// One of the allow-lists ([`TOOLS`], [`DEPLOY_TARGETS`]) the organization
/// `scope` is or hangs under has (#1303): the installation's narrowed by the
/// organization's, read on `ctx`'s proof that it reaches `scope`; `None`
/// when no list limits anything. Fails closed as [`deploy_targets`] does.
pub async fn organization_allow_list(
    hub: &ClientHub,
    ctx: &SecurityContext,
    scope: Uuid,
    key: &str,
    guaranteed: bool,
) -> Option<Vec<String>> {
    let ceiling = hub
        .get::<dyn BoundaryCeiling>()
        .ok()
        .and_then(|c| c.ceiling())
        .filter(Value::is_object);
    let narrowing = match hub.get::<dyn OrganizationBoundary>() {
        Err(_) => Ok(None),
        Ok(boundary) => boundary.settings(ctx, scope).await,
    };
    match narrowing {
        Ok(narrowing) => allow_list(ceiling.as_ref(), narrowing.as_ref(), key),
        Err(e) => {
            let owed = allow_list(ceiling.as_ref(), None, key);
            if owed.is_none() && !guaranteed {
                tracing::warn!(%scope, key, error = %format!("{e:#}"), "ide_boundary: the organization's allow-list could not be read; the installation limits nothing");
                None
            } else {
                tracing::warn!(%scope, key, error = %format!("{e:#}"), "ide_boundary: the organization's allow-list could not be read; only the installation's applies");
                Some(owed.unwrap_or_default())
            }
        }
    }
}

/// The policy for a session whose policy is owed and cannot be read: on and
/// locked, no command, no visible file kind, no terminal, no tool, no deploy
/// target, and the ceiling's protected paths where it has them.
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
            "tools": [],
            "deployTargets": [],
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
            "shellAllow" | "protectedPaths" | "textFiles" | TOOLS | DEPLOY_TARGETS => {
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
