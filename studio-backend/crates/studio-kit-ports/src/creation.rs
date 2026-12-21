//! The creation-step port (ADR-0079 §4, Amendment 4 "Creation steps"): what a
//! kit's gear does when a project is created, without the core naming it.
//!
//! The core's studio-organizations creates a project as one durable run
//! (`organizations.project_create`): the tenant, its configuration, the
//! repository its gears go to, its sources, a starter gear, a first document,
//! the kits it asked for. Which steps a plan takes and in what order is the
//! core's, because the step keys are the run's recorded progress; a kit says
//! how its step is done. Two things a kit's gear registers in its own module:
//!
//! - a [`CreationStep`]: the work behind one step (`repository`, `scaffold`,
//!   `prd`). Its failure is the run's: [`StepError::Retry`] tries the run
//!   again, [`StepError::Fail`] stops it for a person.
//! - a [`CreationField`]: a field the project's configuration starts with,
//!   read as the caller when the creation is asked for (the stages the
//!   workspace's catalogue marks required).
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::creation::CreationStep {
//!         gear: "studio-documents",
//!         key: "prd",
//!         step: &PrdStep,
//!     }
//! }
//! ```
//!
//! A step acts in the organization the project is created in, on the core's
//! proof of it ([`Reached`], ADR-0079 Amendment 3): the run has no request
//! behind it, so the core reaches the organization as its own service, the
//! scope everything a step reads and writes is made in ([`Reached::acting`]).
//! A step never builds a context of its own from the plan's ids.
//!
//! The plan ([`Plan`]) is the run's payload, approved as the caller when the
//! run was asked for; its shapes moved here from the core's
//! `organizations::project_create`, which re-exports them.

use async_trait::async_trait;
use axum::http::HeaderValue;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use toolkit::client_hub::ClientHub;
use uuid::Uuid;

use crate::reach::Reached;

/// One repository picked as a source, with the tenant holding its connection
/// (checked at enqueue: the organization's own, not personal).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePick {
    pub connection_id: Uuid,
    pub holder: Uuid,
    /// `owner/name`.
    pub full_path: String,
    pub clone_url: String,
    #[serde(default)]
    pub branch: Option<String>,
}

/// The repository the project's gears go to: made, or one that exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryPlan {
    pub connection_id: Uuid,
    pub holder: Uuid,
    /// `new` or `existing`.
    pub mode: String,
    /// For `new`: its name, the account it goes under, whether that is an
    /// organization, and whether it is private.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub is_org: bool,
    #[serde(default)]
    pub private: bool,
    /// For `existing`.
    #[serde(default)]
    pub full_path: Option<String>,
    #[serde(default)]
    pub clone_url: Option<String>,
    #[serde(default)]
    pub default_branch: Option<String>,
}

/// A starter gear written into the repository (`POST /projects/{id}/scaffold`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaffoldPlan {
    pub slug: String,
    #[serde(default)]
    pub app_title: Option<String>,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub parent_dir: Option<String>,
    #[serde(default)]
    pub gear_kind: Option<String>,
    #[serde(default)]
    pub plugin_host: Option<String>,
    #[serde(default)]
    pub plugin_spec: Option<String>,
    #[serde(default)]
    pub open_pr: bool,
}

/// The PRD written from the brief: the answer to its first question.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrdPlan {
    pub title: String,
    pub answer: String,
}

/// A kit the project asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KitPick {
    pub slug: String,
    #[serde(default)]
    pub version: Option<String>,
}

/// What was approved when the run was asked for: the run's payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Who asked. Recorded as the PRD's author; the steps act as the service.
    pub asked_by: Uuid,
    pub organization_id: Uuid,
    pub workspace_id: Uuid,
    /// Chosen when the run was asked for, so a repeated step finds the tenant.
    pub project_id: Uuid,
    pub name: String,
    /// The fields `project.config` starts with (`mode`, `brief`, `owner_id`,
    /// `stages`, `status`, `type`).
    pub config: Map<String, Value>,
    #[serde(default)]
    pub sources: Vec<SourcePick>,
    #[serde(default)]
    pub repository: Option<RepositoryPlan>,
    #[serde(default)]
    pub scaffold: Option<ScaffoldPlan>,
    #[serde(default)]
    pub prd: Option<PrdPlan>,
    #[serde(default)]
    pub kits: Vec<KitPick>,
}

impl Plan {
    /// The kit whose type the project is, as `project.config`
    /// `project_type_kit` records it.
    pub fn project_type_kit(&self) -> Option<&str> {
        self.config.get("project_type_kit").and_then(Value::as_str)
    }

    /// The type the project is (ADR-0073): its type kit's subtype of
    /// Project, as `project.config` `project_type_id` records it.
    pub fn project_type_id(&self) -> Option<&str> {
        self.config.get("project_type_id").and_then(Value::as_str)
    }
}

/// The repository the repository step made or attached, for the steps after it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MadeRepo {
    pub full_name: String,
    pub clone_url: String,
    pub default_branch: String,
    pub connection_id: Uuid,
    pub holder: Uuid,
}

/// Why a step stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepError {
    /// Might work on the next attempt: a provider or a gear that is down.
    Retry(String),
    /// Will not work without a person: the plan cannot be carried out.
    Fail(String),
}

impl StepError {
    /// What the run records for it.
    pub fn text(&self) -> &str {
        match self {
            StepError::Retry(t) | StepError::Fail(t) => t,
        }
    }
}

/// A step that might work on the next attempt: `what` failed with `e`.
pub fn retry(what: &str, e: impl std::fmt::Display) -> StepError {
    StepError::Retry(format!("{what}: {e}"))
}

/// What a step ended with.
pub enum StepDone {
    /// The line the run records for it.
    Line(String),
    /// The repository the project's gears go to, for the steps after it.
    Repository(MadeRepo),
}

impl StepDone {
    /// The line the run records for it.
    pub fn line(self) -> String {
        match self {
            StepDone::Line(line) => line,
            StepDone::Repository(made) => format!("{} on {}", made.full_name, made.default_branch),
        }
    }
}

/// A step of a project's creation, done by a kit's gear.
pub struct CreationStep {
    /// The gear that does it, for logs and readers.
    pub gear: &'static str,
    /// The step it does (`repository`, `scaffold`, `prd`): one gear per key.
    pub key: &'static str,
    pub step: &'static dyn CreationStepRun,
}

inventory::collect!(CreationStep);

#[async_trait]
pub trait CreationStepRun: Send + Sync {
    /// Do the step for `plan` in `org`, the core's proof that the run reaches
    /// the organization the project is created in (its `acting` is the
    /// service there), after checking what is there already: a step runs
    /// again on a retry. `repo` is what the repository step made, when the
    /// plan has one.
    async fn run(
        &self,
        hub: &ClientHub,
        plan: &Plan,
        org: &Reached,
        repo: Option<&MadeRepo>,
    ) -> Result<StepDone, StepError>;
}

/// A field of a new project's configuration, filled by a kit's gear.
pub struct CreationField {
    pub gear: &'static str,
    /// The configuration field (`stages`): one gear per field.
    pub field: &'static str,
    pub source: &'static dyn CreationFieldSource,
}

inventory::collect!(CreationField);

#[async_trait]
pub trait CreationFieldSource: Send + Sync {
    /// The field's value for a project created in `workspace`, read as the
    /// caller (`authorization`, their bearer). Creation never fails on it:
    /// what cannot be read is the field's empty value.
    async fn value(&self, authorization: Option<HeaderValue>, workspace: Uuid) -> Value;
}
