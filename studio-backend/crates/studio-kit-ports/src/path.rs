//! A project's delivery path as the delivering kit and the core both name it
//! (ADR-0079 §4, "Project status"): each stage is declared by the kit whose
//! tab holds it, with its place on the path (`project::PathStage::number`);
//! a kit says its delivery steps in these words, decides its stages from the
//! facts ([`KitStage`], `status::StatusWords::delivery_stages`), and the core
//! assembles them and answers them on the wire.
//!
//! - [`DeliveryPath`]: the core's, on the ClientHub: stages 5-9 of a project
//!   from the kit's steps, the product record's facts and the project's CI
//!   runs, which the core reads itself.
//! - [`ProjectDeliveryStages`] and [`ProjectDeployments`]: the delivering
//!   kit's, on the ClientHub: what a project's status reads of it.
//!
//! Moved from the core (`project_path`), which re-exports the types.

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::status::{BuildFacts, CheckFacts, ProductFacts};

/// What moves a stage on: the action's kind (`open` a tab, `build`,
/// `deploy`, `save_product`, `open_product`, and path.rs' kinds) and its
/// label in English. The screen words it by the kind where it can.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageAction {
    pub kind: String,
    pub label: String,
    /// The commit a `build` takes: the tip of the branch, for a new release.
    pub commit: Option<String>,
}

impl StageAction {
    /// An action of `kind` labelled `label`, with no commit.
    pub fn new(kind: &str, label: &str) -> Self {
        Self {
            kind: kind.to_owned(),
            label: label.to_owned(),
            commit: None,
        }
    }
}

/// Where a delivery step stands, as the kit that delivers says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryState {
    /// Nothing waits here.
    Done,
    /// Something runs: a build, a deploy.
    Active,
    /// The last attempt failed.
    Failed,
    /// Something is missing before it can go on.
    Blocked,
    /// The step to do now.
    Next,
    /// Waits for an earlier step.
    Later,
    /// Was done, but holds code older than the tip of the project's branch.
    Stale,
}

/// One step of the delivery path, what stages 6-9 are decided from: the
/// delivering kit hands its steps to the core in these words
/// ([`DeliveryPath`]), so the core never names it (ADR-0079).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryStep {
    /// `product`, `build`, `image`, `environment`, `running`.
    pub id: &'static str,
    pub state: DeliveryState,
    pub reason: String,
    pub action: Option<StageAction>,
    pub build_id: Option<String>,
    pub environment_id: Option<Uuid>,
    pub deployment_id: Option<Uuid>,
}

/// Where a stage of the path stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageState {
    Done,
    /// The stage to do now: the focus, with nothing in its way.
    Current,
    /// Something is missing before it can go on; the cause says what.
    Blocked,
    Todo,
    /// A build or a deploy runs.
    Running,
    /// The last attempt failed, or the product does not resolve.
    Failed,
    /// Its read failed: not known, never counted as not done.
    Unknown,
    /// Was done, but holds code older than the tip of the project's branch.
    Stale,
}

impl StageState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Current => "current",
            Self::Blocked => "blocked",
            Self::Todo => "todo",
            Self::Running => "running",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
            Self::Stale => "stale",
        }
    }
}

/// A stage of the delivery path as the kit whose tab holds it decides it
/// (`status::StatusWords::delivery_stages`): the core gives it its number,
/// title, tab and kit from the kit's `project::PathStage`, and marks the
/// focus across the whole path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KitStage {
    /// One of the kit's `project::PathStage` ids (`build`).
    pub id: &'static str,
    pub state: StageState,
    /// Why it is where it is, in one line.
    pub cause: String,
    /// The object on its tab the cause is about: a build id, a deploy or an
    /// environment id.
    pub object: Option<String>,
    /// What moves it on; none for a stage that is done.
    pub action: Option<StageAction>,
}

impl KitStage {
    /// Stage `id` in `state`, for `cause`, with no object and no action.
    pub fn new(id: &'static str, state: StageState, cause: impl Into<String>) -> Self {
        Self {
            id,
            state,
            cause: cause.into(),
            object: None,
            action: None,
        }
    }

    /// The same stage, moved on by an action of `kind` labelled `label`.
    pub fn with_action(mut self, kind: &str, label: &str) -> Self {
        self.action = Some(StageAction::new(kind, label));
        self
    }
}

/// What the stages from the product to running are decided from, handed to
/// every kit that decides one (`status::StatusWords::delivery_stages`).
/// `None` on any of them: that read failed (or, for `path`, the delivering
/// kit's steps were not read at all).
#[derive(Clone, Copy, Debug, Default)]
pub struct DeliveryFacts<'a> {
    /// The product record: gears picked, the last preview, saved or not.
    pub product: Option<&'a ProductFacts>,
    /// The saved description's revision Studio keeps; `Some(0)` for one in
    /// the repository only.
    pub revision: Option<i64>,
    /// The engine's last verdict kept on the product record.
    pub check: Option<&'a CheckFacts>,
    /// The newest finished CI run on the main branch.
    pub ci: Option<&'a BuildFacts>,
    /// The delivering kit's steps: its builds, images, environments and
    /// deploys.
    pub path: Option<&'a [DeliveryStep]>,
}

/// What moves a stage on.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectStageActionDto {
    /// `open` (the stage's tab), `open_product`, `save_product`, `build`,
    /// `deploy`, and the delivery path's own kinds (`open_build`,
    /// `bind_profile`, `provide_secret`, `sign_in`, `open_deployment`,
    /// `open_app`, `ask_admin`, `open_gear`, `choose_hardware`,
    /// `ask_organization`, `check_environment`, `open_log`).
    pub kind: String,
    /// The button in English; a screen words it by `kind` where it can.
    pub label: String,
    /// The commit a `build` takes: the tip of the project's branch, when the
    /// build starts a new release.
    pub commit: Option<String>,
}

/// One stage of a project's path from its sources to its running product:
/// the same stage, number and words on Overview, Product and Releases.
#[derive(Debug, Clone)]
#[toolkit_macros::api_dto(response)]
pub struct ProjectStageDto {
    /// `sources`, `documents`, `model`, `findings`, `product`, `build`,
    /// `images`, `environment`, `deploy`.
    pub id: String,
    /// Its place on the whole path, from 1: Product is 5 on every tab.
    pub number: u32,
    /// "Sources", "Documents", ... in English.
    pub title: String,
    /// `done`, `current`, `blocked`, `todo`, `running`, `failed`, `stale`
    /// (done, but older than the tip of the project's branch), or `unknown`
    /// when its read failed.
    pub state: String,
    /// Why it is where it is, in one line.
    pub cause: String,
    /// The project tab that holds the evidence: `sources`, `specs`, `model`,
    /// `issues`, `product`, `releases`.
    pub tab: String,
    /// The object there the cause is about: a build id, a deploy or an
    /// environment id.
    pub object: Option<String>,
    pub action: Option<ProjectStageActionDto>,
    /// The kit whose tab that is; null for Sources, the shell's own.
    pub kit: Option<String>,
    /// The stage to look at now: the first that is neither done nor unknown.
    pub focus: bool,
}

/// Stages 5-9 of a project's path, as the core assembles them from the kits
/// that decide them (`status::StatusWords::delivery_stages`): published on
/// the ClientHub by the core's studio-organizations.
#[async_trait]
pub trait DeliveryPath: Send + Sync + 'static {
    /// Stages 5-9 of `project`, the focus among them marked: the product
    /// stage from the product record and `revision` (the saved description's,
    /// `Some(0)` for one in the repository only), the build stage from
    /// `steps`' `build` else the project's CI runs, and the rest from
    /// `steps`. The product record and the runs are read as `ctx`.
    async fn delivery_stages(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
        revision: Option<i64>,
        steps: &[DeliveryStep],
    ) -> anyhow::Result<Vec<ProjectStageDto>>;
}

/// A project's stages from its product to running (stages 5-9), as the
/// delivering kit's `GET /project-path` answers them in `stages`, read in
/// process as whoever asks: what a project's status draws its whole path
/// with, so Overview and Releases say the same. Registered on the ClientHub
/// by the delivering kit.
#[async_trait]
pub trait ProjectDeliveryStages: Send + Sync + 'static {
    async fn delivery_stages(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> anyhow::Result<Vec<ProjectStageDto>>;
}

/// A project's deployments, as the delivering kit's `GET /deployments?project=`
/// answers them (the same JSON page), read in process as whoever asks: what
/// a project's status reads when it computes it. Registered on the ClientHub
/// by the delivering kit.
#[async_trait]
pub trait ProjectDeployments: Send + Sync + 'static {
    async fn deployments_page(
        &self,
        ctx: &SecurityContext,
        project: Uuid,
    ) -> anyhow::Result<serde_json::Value>;
}
