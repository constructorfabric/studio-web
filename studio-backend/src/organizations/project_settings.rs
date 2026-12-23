//! A project's own settings: its name, what it is for and the icon it is
//! drawn with, as Project › Settings and the `project_settings` MCP tools
//! read and change them.
//!
//! The description and the icon are fields of the project's configuration
//! (`project.config`, account-management metadata on the project's tenant):
//! `brief` and `icon` (`{"glyph", "color"}`), the fields the portfolio's rows
//! already carry (`rollups`, `RollupDto.brief`, `icon_glyph`, `icon_color`).
//! The name is the tenant's. Both are read and written as the caller, so
//! account-management and the PDP decide who may, exactly as they do for the
//! portal's own writes of the configuration; the configuration's other fields
//! are kept as they are.
//!
//! Which glyphs and colours exist is said here once ([`GLYPHS`], [`COLORS`]),
//! and the portal draws them (projects-mfe `model/projectIcon.ts`).

use std::sync::Arc;

use account_management_sdk::{AccountManagementClient, UpdateTenantRequest, UpsertMetadataRequest};
use anyhow::anyhow;
use gts::GtsTypeId;
use serde_json::{Value, json};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::sdk::PROJECT_TENANT_TYPE;
use crate::project_sources::PROJECT_CONFIG_TYPE;

/// The glyphs a project's icon may take: lucide icon names the portal bundles.
pub const GLYPHS: [&str; 12] = [
    "folder",
    "box",
    "rocket",
    "code",
    "database",
    "globe",
    "layers",
    "flask",
    "book",
    "shield",
    "cpu",
    "briefcase",
];

/// The colours a project's icon may take: names of the portal's theme
/// colours, never values.
pub const COLORS: [&str; 6] = ["neutral", "primary", "blue", "green", "amber", "red"];

/// The longest description kept, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 2000;

/// The longest name kept, in characters (as `PUT /name` takes one).
pub const MAX_NAME_CHARS: usize = 200;

/// A project's settings as they read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectSettings {
    pub name: String,
    pub description: Option<String>,
    /// `(glyph, colour)`; `None` when none was chosen.
    pub icon: Option<(String, String)>,
}

/// What a change asks for. A field left `None` stays as it is; an empty
/// description, or an icon of `("", "")`, clears it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsChange {
    pub name: Option<String>,
    pub description: Option<String>,
    pub icon: Option<(String, String)>,
}

/// `change` checked: the name trimmed and not empty, the description within
/// [`MAX_DESCRIPTION_CHARS`], the icon one of [`GLYPHS`] in one of
/// [`COLORS`] (or both empty, to clear it). The refusal says which.
pub fn checked(change: SettingsChange) -> Result<SettingsChange, String> {
    let name = match change.name {
        Some(name) => {
            let name = name.trim().to_owned();
            if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
                return Err(format!("name is 1..={MAX_NAME_CHARS} characters"));
            }
            Some(name)
        }
        None => None,
    };
    let description = match change.description {
        Some(text) => {
            let text = text.trim().to_owned();
            if text.chars().count() > MAX_DESCRIPTION_CHARS {
                return Err(format!(
                    "description is at most {MAX_DESCRIPTION_CHARS} characters"
                ));
            }
            Some(text)
        }
        None => None,
    };
    let icon = match change.icon {
        Some((glyph, color)) => {
            let (glyph, color) = (glyph.trim().to_owned(), color.trim().to_owned());
            if glyph.is_empty() && color.is_empty() {
                Some((glyph, color))
            } else if !GLYPHS.contains(&glyph.as_str()) {
                return Err(format!("icon_glyph is one of {}", GLYPHS.join(", ")));
            } else if !COLORS.contains(&color.as_str()) {
                return Err(format!("icon_color is one of {}", COLORS.join(", ")));
            } else {
                Some((glyph, color))
            }
        }
        None => None,
    };
    Ok(SettingsChange {
        name,
        description,
        icon,
    })
}

/// `config` with the description and the icon of `change` written, every
/// other field kept. `None` when nothing in it changes.
pub fn with_change(config: &Value, change: &SettingsChange) -> Option<Value> {
    let mut next = if config.is_object() {
        config.clone()
    } else {
        json!({})
    };
    let object = next.as_object_mut()?;
    if let Some(text) = &change.description {
        if text.is_empty() {
            object.remove("brief");
        } else {
            object.insert("brief".into(), Value::String(text.clone()));
        }
    }
    if let Some((glyph, color)) = &change.icon {
        if glyph.is_empty() {
            object.remove("icon");
        } else {
            object.insert("icon".into(), json!({ "glyph": glyph, "color": color }));
        }
    }
    (&next != config || !config.is_object()).then_some(next)
}

/// The description and the icon a configuration records.
pub fn from_config(config: Option<&Value>) -> (Option<String>, Option<(String, String)>) {
    let description = config
        .and_then(|c| c.get("brief"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let icon = config.and_then(|c| c.get("icon")).and_then(|icon| {
        let part = |key: &str| {
            icon.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        Some((part("glyph")?, part("color")?))
    });
    (description, icon)
}

/// Why a read or a change did not happen.
#[derive(Debug)]
pub enum SettingsError {
    /// No project of that id for this caller.
    NotFound,
    /// Account-management refused or failed.
    Failed(anyhow::Error),
}

/// The configuration and its version; `None` when it was never written.
pub(crate) async fn config(
    am: &Arc<dyn AccountManagementClient>,
    ctx: &SecurityContext,
    project: Uuid,
) -> anyhow::Result<Option<(Value, i64)>> {
    match am
        .get_metadata(ctx, project, GtsTypeId::new(PROJECT_CONFIG_TYPE))
        .await
    {
        Ok(entry) => Ok(Some((entry.value, entry.version))),
        Err(CanonicalError::NotFound { .. }) => Ok(None),
        Err(e) => Err(anyhow!("cannot read the project's configuration: {e}")),
    }
}

/// The project's name, as the caller reaches it; `None` when the caller
/// reaches no project of that id.
async fn project_name(
    am: &Arc<dyn AccountManagementClient>,
    ctx: &SecurityContext,
    project: Uuid,
) -> Option<String> {
    match am.get_tenant(ctx, project).await {
        Ok(t) if t.tenant_type.as_deref() == Some(PROJECT_TENANT_TYPE) => Some(t.name),
        _ => None,
    }
}

/// The project's settings, read as the caller.
pub async fn read(
    am: &Arc<dyn AccountManagementClient>,
    ctx: &SecurityContext,
    project: Uuid,
) -> Result<ProjectSettings, SettingsError> {
    let name = project_name(am, ctx, project)
        .await
        .ok_or(SettingsError::NotFound)?;
    let config = config(am, ctx, project)
        .await
        .map_err(SettingsError::Failed)?;
    let (description, icon) = from_config(config.as_ref().map(|(value, _)| value));
    Ok(ProjectSettings {
        name,
        description,
        icon,
    })
}

/// Apply a checked `change` as the caller: the name on the tenant, the rest
/// in the configuration (written only when it changes). Answers the settings
/// as they now read.
pub async fn write(
    am: &Arc<dyn AccountManagementClient>,
    ctx: &SecurityContext,
    project: Uuid,
    change: &SettingsChange,
) -> Result<ProjectSettings, SettingsError> {
    let current = project_name(am, ctx, project)
        .await
        .ok_or(SettingsError::NotFound)?;
    if let Some(name) = change.name.as_deref().filter(|name| *name != current) {
        am.update_tenant(ctx, project, UpdateTenantRequest::new().with_name(name))
            .await
            .map_err(|e| SettingsError::Failed(anyhow!("cannot rename the project: {e}")))?;
    }
    if change.description.is_some() || change.icon.is_some() {
        let stored = config(am, ctx, project)
            .await
            .map_err(SettingsError::Failed)?;
        let (value, version) = match &stored {
            Some((value, version)) => (value.clone(), Some(*version)),
            None => (json!({}), None),
        };
        if let Some(next) = with_change(&value, change) {
            let mut request = UpsertMetadataRequest::new(GtsTypeId::new(PROJECT_CONFIG_TYPE), next);
            if let Some(version) = version {
                request = request.with_expected_version(version);
            }
            am.upsert_metadata(ctx, project, request)
                .await
                .map_err(|e| {
                    SettingsError::Failed(anyhow!("cannot keep the project's settings: {e}"))
                })?;
        }
    }
    read(am, ctx, project).await
}

#[cfg(test)]
#[path = "project_settings_tests.rs"]
mod tests;
