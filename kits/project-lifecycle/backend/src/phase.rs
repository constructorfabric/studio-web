//! Project lifecycle's function: a project's phase (ADR-0068 §7, the first
//! built-in kit that brings a model).
//!
//! The kit's overlay adds `phase`, `phase_owner` and `phase_since` to the
//! organization's `project` type and declares the phase lifecycle (the kit's
//! `kit.json`, compiled in here as the core compiles it in). Until kit
//! functions run in Studio's function runtime (ADR-0068 §9), the built-in
//! kit's function is compiled in: it reads the project's object, and moves it
//! only along a declared transition (ADR-0067 §4) -- a write the domain model
//! makes as the caller, so the PDP's `domain.edit` decides as for any object
//! write. What it reads of the kits and the model it reads through the
//! kit-runtime port (`studio_kit_ports::runtime::KitObjects`).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use studio_kit_ports::project::ProjectPhases;
use studio_kit_ports::runtime::{KitObjects, KitScope, Refusal};
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// The kit this is the function of.
pub const SLUG: &str = "project-lifecycle";
/// The `failed_precondition` kind for a move the lifecycle does not declare.
pub const NO_SUCH_TRANSITION: &str = "NO_SUCH_TRANSITION";
/// The `permission_denied` reason when the PDP refuses the project's write.
pub use studio_kit_ports::runtime::DOMAIN_EDIT_REQUIRED;
/// The kit's manifest: the one place its lifecycle is written (its overlay,
/// `model.lifecycles`), compiled in as the core compiles it in.
const KIT_JSON: &str = include_str!("../../kit.json");

/// The field of the project the kit's lifecycle moves.
const FIELD: &str = "phase";

/// The phase lifecycle the kit declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lifecycle {
    pub states: Vec<String>,
    pub initial: Option<String>,
    /// `(name, from, to)`.
    pub transitions: Vec<(String, Vec<String>, String)>,
}

/// A lifecycle as the kit's overlay writes it (`model.lifecycles[]`).
#[derive(Deserialize)]
struct OverlayLifecycle {
    on: String,
    field: String,
    states: Vec<String>,
    #[serde(default)]
    initial: Option<String>,
    #[serde(default)]
    transitions: Vec<OverlayTransition>,
}

#[derive(Deserialize)]
struct OverlayTransition {
    name: String,
    from: Vec<String>,
    to: String,
}

/// The lifecycle of `project.phase` in the compiled-in overlay, read once.
pub fn lifecycle() -> Lifecycle {
    static LIFECYCLE: OnceLock<Lifecycle> = OnceLock::new();
    LIFECYCLE
        .get_or_init(|| {
            let manifest: Value =
                serde_json::from_str(KIT_JSON).expect("project-lifecycle's kit.json reads");
            let lifecycles: Vec<OverlayLifecycle> =
                serde_json::from_value(manifest["model"]["lifecycles"].clone())
                    .expect("project-lifecycle brings a model with lifecycles");
            let l = lifecycles
                .into_iter()
                .find(|l| l.on == "project" && l.field == FIELD)
                .expect("project-lifecycle declares the phase lifecycle");
            Lifecycle {
                states: l.states,
                initial: l.initial,
                transitions: l
                    .transitions
                    .into_iter()
                    .map(|t| (t.name, t.from, t.to))
                    .collect(),
            }
        })
        .clone()
}

impl Lifecycle {
    /// The moves open from `from`: `(transition, to)`. With no phase yet,
    /// any state starts it.
    pub fn next(&self, from: Option<&str>) -> Vec<(String, String)> {
        match from {
            None => self
                .states
                .iter()
                .map(|s| ("start".to_owned(), s.clone()))
                .collect(),
            Some(from) => self
                .transitions
                .iter()
                .filter(|(_, f, _)| f.iter().any(|s| s == from))
                .map(|(n, _, to)| (n.clone(), to.clone()))
                .collect(),
        }
    }

    /// Whether `from` → `to` is a move the lifecycle declares (staying is).
    pub fn allows(&self, from: Option<&str>, to: &str) -> bool {
        self.states.iter().any(|s| s == to)
            && (from == Some(to) || self.next(from).iter().any(|(_, t)| t == to))
    }
}

/// A project's phase, as a screen shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Phase {
    /// Project lifecycle applies to the project.
    pub installed: bool,
    pub phase: Option<String>,
    pub owner: Option<String>,
    pub since: Option<String>,
    pub states: Vec<String>,
    /// `(transition, to)` open from the current phase.
    pub next: Vec<(String, String)>,
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Project lifecycle's function, over the kit-runtime port.
pub struct ProjectLifecycle {
    objects: Arc<dyn KitObjects>,
}

impl ProjectLifecycle {
    pub fn new(objects: Arc<dyn KitObjects>) -> Self {
        Self { objects }
    }

    /// `project`'s phase, and where the kit applies to it. The caller has
    /// been shown to reach it.
    async fn phase_at(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Result<(Option<KitScope>, Option<Value>, Phase), Refusal> {
        let lifecycle = lifecycle();
        // The port brings the model in step with the kit first (a base kit
        // is applied when an organization is first read).
        let Some(scope) = self.objects.applies(ctx, project, SLUG).await? else {
            return Ok((
                None,
                None,
                Phase {
                    states: lifecycle.states,
                    ..Phase::default()
                },
            ));
        };
        let object = self.objects.project_object(&scope).await?;
        let payload = object.clone().unwrap_or(Value::Null);
        let phase = text(&payload, FIELD);
        let current = Phase {
            installed: true,
            next: lifecycle.next(phase.as_deref()),
            owner: text(&payload, "phase_owner"),
            since: text(&payload, "phase_since"),
            phase,
            states: lifecycle.states,
        };
        Ok((Some(scope), object, current))
    }

    /// `project`'s phase. The caller has been shown to reach it.
    pub async fn project_phase(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> Result<Phase, Refusal> {
        Ok(self.phase_at(ctx, project).await?.2)
    }

    /// Move `project` to `phase`, along a declared transition, its owner
    /// `owner` (the caller when absent and the project had none).
    pub async fn set_project_phase(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        phase: &str,
        owner: Option<&str>,
    ) -> Result<Phase, Refusal> {
        let lifecycle = lifecycle();
        let phase = phase.trim();
        if !lifecycle.states.iter().any(|s| s == phase) {
            return Err(Refusal::Invalid(format!(
                "`{phase}` is not a phase: {}",
                lifecycle.states.join(", ")
            )));
        }
        let (scope, object, current) = self.phase_at(ctx, project).await?;
        let Some(scope) = scope else {
            return Err(Refusal::KitNotInstalled(SLUG.to_owned()));
        };
        if !lifecycle.allows(current.phase.as_deref(), phase) {
            return Err(Refusal::Precondition(
                "phase",
                format!(
                    "a project moves from {} to {}, not to {phase}",
                    current.phase.as_deref().unwrap_or("no phase"),
                    current
                        .next
                        .iter()
                        .map(|(_, to)| to.as_str())
                        .collect::<Vec<_>>()
                        .join(" or ")
                ),
                NO_SUCH_TRANSITION,
            ));
        }
        let mut payload = object
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({ "tenant_id": project.to_string() }));
        let obj = payload.as_object_mut().expect("an object, checked above");
        let moved = current.phase.as_deref() != Some(phase);
        obj.insert(FIELD.into(), json!(phase));
        let owner = owner
            .map(str::trim)
            .filter(|o| !o.is_empty())
            .map(str::to_owned)
            .or(current.owner.clone())
            .unwrap_or_else(|| ctx.subject_id().to_string());
        obj.insert("phase_owner".into(), json!(owner));
        if moved || current.since.is_none() {
            obj.insert("phase_since".into(), json!(now_rfc3339()?));
        }
        for key in ["_scope", "id"] {
            obj.remove(key);
        }
        // A PDP refusal is the port's 403 with DOMAIN_EDIT_REQUIRED.
        self.objects.put_project_object(&scope, payload).await?;
        self.project_phase(ctx, project).await
    }

    /// Every project of the organization `org` with a phase:
    /// `(project id, phase, owner, since)`. Empty where Project lifecycle
    /// does not apply. The caller has been shown to reach `org`.
    pub async fn project_phases(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> Result<(bool, Vec<(String, String, Option<String>, Option<String>)>), Refusal> {
        let Some(rows) = self
            .objects
            .projects_where(ctx, org, SLUG, FIELD, &lifecycle().states)
            .await?
        else {
            return Ok((false, Vec::new()));
        };
        let mut out: Vec<_> = rows
            .into_iter()
            .filter_map(|r| {
                Some((
                    text(&r, "tenant_id")?,
                    text(&r, FIELD)?,
                    text(&r, "phase_owner"),
                    text(&r, "phase_since"),
                ))
            })
            .collect();
        out.sort();
        Ok((true, out))
    }
}

/// Now, RFC 3339: what a move stamps `phase_since` with.
fn now_rfc3339() -> anyhow::Result<String> {
    Ok(time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?)
}

/// Every project's phase, for the rows of studio-organizations' rollups.
#[async_trait]
impl ProjectPhases for ProjectLifecycle {
    async fn phases_in(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> anyhow::Result<Option<HashMap<Uuid, String>>> {
        let (installed, rows) = self
            .project_phases(ctx, org)
            .await
            .map_err(|refusal| anyhow::anyhow!("the phases could not be read: {refusal:?}"))?;
        Ok(installed.then(|| {
            rows.into_iter()
                .filter_map(|(project, phase, _, _)| Some((project.parse().ok()?, phase)))
                .collect()
        }))
    }
}

#[cfg(test)]
#[path = "phase_tests.rs"]
mod tests;
