//! A kit's manifest as Studio reads it from a repository, until `kit.gdl`
//! exists (ADR-0068 §3).
//!
//! Two files are read, in this order, in the kit's directory:
//!
//! - **`kit.json`**: Studio's interim manifest. It declares the same sections
//!   a kit brings ([`super::contents::KitContents`]) — `screens`, `model` (its
//!   types and the overlay on the organization's model), `rules`,
//!   `functions`, `services`, `inbox`, `mcp_tools`, `permissions`,
//!   `material`, `kinds`, `docs` — beside who the kit is (`slug`, `name`,
//!   `levels`, ...) and the built micro-frontends it carries (`mfe`, as
//!   `kit.gdl`'s `mfe = [path("mfe/<package>")]`). Unknown keys are refused, so a typo is a diagnostic
//!   before anything is added rather than a section quietly missing. When
//!   `kit.gdl` lands, its `kit(...)` call takes the same names.
//! - **`.cf-studio-kit.toml`**: the installer's manifest `cfs` reads. A kit
//!   described only by it brings working material: its resources'
//!   `install_path`s and its artifact kinds, read line by line as the
//!   official kits' copies are ([`super::contents`]).
//!
//! Nothing here fetches; the shelf reads the file through a connection and
//! hands its text over.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::contents::{
    KitContents, KitField, KitFunction, KitInboxSource, KitMaterial, KitModel, KitModelTab,
    KitNamed, KitPermissions, KitRelation, KitScreen, KitType, ORIGIN_CORE, ORIGIN_KIT,
};
use super::service::normalize_slug;
use crate::domain_model::port::{KitOverlay, OverlayType, PROJECT_ENTITY, validate_kit_overlay};

/// Studio's interim manifest.
pub const KIT_JSON: &str = "kit.json";
/// The installer's manifest.
pub const CF_STUDIO_KIT_TOML: &str = ".cf-studio-kit.toml";
/// The files a kit's directory is read for, in order.
pub const MANIFEST_FILES: [&str; 2] = [KIT_JSON, CF_STUDIO_KIT_TOML];

/// The levels an organization's own kit may name: not `platform`, which is
/// the base kits' and installed for everybody.
pub const ORGANIZATION_LEVELS: [&str; 3] = ["organization", "workspace", "project"];

/// The most a manifest file may weigh: a description, not a payload.
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;

/// The kit API this Studio offers a kit loaded at run time (#1155): the
/// shell's contract with a kit's bundles (the shared modules the shell
/// provides, the shared properties and slots it passes) and the manifest
/// sections it reads. A kit names the version it was built for
/// (`kit_api`); one built for a newer API than this is refused, since its
/// bundle may import what this shell does not provide. Raise it when that
/// contract changes in a way an older kit still works with; a change an
/// older kit would break on needs a new major of the shell's packages.
pub const KIT_API: u32 = 1;

/// This Studio's version, which a kit's `studio` range is held against
/// (#1155, #1200): the backend's own (`cf-studio-backend`), the one
/// `studio-backend --version` prints and the built-in kits carry.
pub const STUDIO_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Whether a kit's `studio` range admits Studio `version`: a kit that names
/// none runs in every Studio. A range that does not read admits nothing
/// ([`check`] refuses such a manifest before it is asked).
pub fn studio_range_admits(range: Option<&str>, version: &str) -> bool {
    let Some(range) = range else {
        return true;
    };
    match (
        semver::VersionReq::parse(range.trim()),
        semver::Version::parse(version),
    ) {
        (Ok(req), Ok(version)) => req.matches(&version),
        _ => false,
    }
}

/// Whether a kit's `studio` range admits this Studio ([`STUDIO_VERSION`]).
pub fn studio_admits(range: Option<&str>) -> bool {
    studio_range_admits(range, STUDIO_VERSION)
}

/// What a `kit.json` says, as written. Also what an organization's shelf
/// keeps of a kit: the manifest at the pinned commit, so describing the kit
/// later reads nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitManifest {
    /// `"1"`; absent reads as 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_version: Option<String>,
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub publisher: String,
    /// The kit's own version, for people; the pin is the commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default)]
    pub levels: Vec<String>,
    /// The editions of Studio a **shelf** kit runs in (`studio`,
    /// `glasshouse`): one whose editions do not include the deployment's is
    /// not added, listed or loaded (`KIT_NOT_IN_EDITION`); none named runs in
    /// every edition. Deprecated for a built-in kit (#1222): the edition's
    /// file (`studio-backend/editions/<edition>.json`) owns its kit set, so a
    /// built-in kit's `editions` is read, not heeded, and warned about at
    /// start (`composition::legacy_kit_fields`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub editions: Vec<String>,
    /// The kit API it was built for ([`KIT_API`]); absent reads as 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit_api: Option<u32>,
    /// The Studio versions the kit was built for, a semver range in Cargo's
    /// syntax (`">=0.1.0, <0.3.0"`, `"^0.1"`), held against
    /// [`STUDIO_VERSION`]: a kit outside it is not added to a shelf, not
    /// installed and shows no screens (`KIT_STUDIO_INCOMPATIBLE`). Absent
    /// runs in every Studio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studio: Option<String>,
    /// Says the kit is a project type. Only a cache: a kit is a project type
    /// when its `model` derives a type of its own from the core Project type
    /// (ADR-0073, [`KitManifest::project_subtype`]), and a manifest that says
    /// so without one is refused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub project_type: bool,
    /// The kit's icon (#1081): `lucide:<name>`, as a screen's `mfe.json`
    /// names one, or an SVG inside one of its bundles,
    /// `mfe/<package>/<file>.svg`, served through the kit bundle route
    /// ([`kit_icon`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Deprecated (#1222): whether a built-in kit is a base kit by default
    /// is its level in the edition's file (`optional`: installed only where
    /// someone asks for it, ADR-0068 §7). Read, not heeded, and warned about
    /// at start (`composition::legacy_kit_fields`); any other kit applies
    /// only where it is installed anyway.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opt_in: bool,
    /// A built-in base kit an organization administrator may uninstall for
    /// that organization alone (ADR-0074): the uninstall is recorded in the
    /// organization's own document (`removed_base`), and installing the kit
    /// again for the organization takes it back. Every other base kit is the
    /// platform's to remove. Read only for a built-in kit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub organization_removable: bool,
    /// The kit's built micro-frontends, each a directory beside the manifest,
    /// `mfe/<package>` (as `kit.gdl`'s `mfe = [path(...)]`): served to the
    /// shell from the repository at the pinned commit
    /// ([`super::shelf_bundles`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mfe: Vec<String>,
    #[serde(default)]
    pub screens: Vec<ManifestScreen>,
    /// The model overlay (ADR-0067 §6): types, fields, relations, tabs and
    /// lifecycles. Kept as written here; the domain model reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Value>,
    #[serde(default)]
    pub rules: Vec<ManifestNamed>,
    #[serde(default)]
    pub functions: Vec<ManifestFunction>,
    #[serde(default)]
    pub services: Vec<ManifestNamed>,
    #[serde(default)]
    pub inbox: Vec<ManifestInboxSource>,
    #[serde(default)]
    pub mcp_tools: Vec<ManifestNamed>,
    #[serde(default)]
    pub permissions: ManifestPermissions,
    #[serde(default)]
    pub material: Vec<ManifestMaterial>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub docs: Vec<String>,
    /// What the kit claims of each gear it stands for (ADR-0071 §1, §2):
    /// the gear's types whose state and `meta.kit` the kit decides, the
    /// gear's MCP tools and its write routes, which answer
    /// `KIT_NOT_INSTALLED` where the kit does not apply. A claim declares
    /// nothing: the type still comes from the gear's `TypeNeed`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gears: Vec<ManifestGearClaim>,
    /// The gears the kit runs beside Studio (ADR-0077 §3, Amendment 2): each
    /// built by the kit's CI, pulled by its image digest, registered in
    /// Studio's directory under its own name. Distinct from `gears` (claims
    /// on Studio's own gears) and `services`. Only a platform shelf kit or a
    /// built-in kit carries it (ADR-0077 Amendment 1): an organization's
    /// shelf refuses it (`KIT_RUN_GEARS_NOT_ALLOWED`, [`own_code`]). Read and
    /// checked here ([`check_run_gears`]); nothing deploys it yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub run_gears: Vec<ManifestRunGear>,
    /// The slugs of the kits this kit cannot work without (ADR-0071 §5,
    /// answering ADR-0068 open question 2): the installer refuses an install
    /// where one of them does not apply, and an uninstall that would leave a
    /// kit that applies without one (`KIT_REQUIRES_KIT`, `KIT_REQUIRED_BY`).
    /// A relation to another kit's type needs no such declaration: it is
    /// unresolved while that kit is absent (ADR-0070 §2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    /// A project type's creation (`project_type` only): which of the
    /// optional creation steps a project of this type takes, the `mode` it
    /// starts with, and the next steps the person is shown once it exists
    /// ([`ManifestProjectCreation`]). Absent: every optional step a request
    /// asks for, `greenfield`, and no next steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_creation: Option<ManifestProjectCreation>,
    /// What differs per project type in a kit that declares several
    /// (ADR-0073 Amendment 3): one entry per type of the kit's `model`
    /// that extends `project`, by its name, with that type's own
    /// `project_creation` (else the kit's).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_types: Vec<ManifestProjectType>,
    /// The way of assembling a product this kit provides (ADR-0074): a
    /// project's product is assembled by one of the strategies the kits that
    /// apply to it provide, and by hand where none does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assembly_strategy: Option<ManifestAssemblyStrategy>,
    /// What of a built-in kit reaches every organization while the
    /// deployment runs the kit, whether the organization installed it or
    /// not: its answer to what another organization sent it (a vendor's
    /// invitation, ADR-0086 Amendment 4). Absent: nothing; the kit applies
    /// only where it is installed. Checked by [`check_every_organization`].
    #[serde(default, skip_serializing_if = "EveryOrganization::is_empty")]
    pub every_organization: EveryOrganization,
}

/// A built-in kit's parts that reach every organization of the deployment
/// ([`KitManifest::every_organization`]). Its micro-frontend's slot
/// contributions say the same in their own `presentation`
/// (`everyOrganization`, `studio-frontend/src-app/app/mfe/slots.ts`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EveryOrganization {
    /// Ids of the kit's `inbox` sources, each an `endpoint` one: listed for
    /// every organization (`GET /studio-kits/v1/inbox-sources`). Its route
    /// answers only what is the person's to answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inbox: Vec<String>,
    /// Names of MCP tools the kit's `gears` claim: called in an
    /// organization that did not install the kit, they answer instead of
    /// `KIT_NOT_INSTALLED` (`gate::tool_refusal`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_tools: Vec<String>,
}

impl EveryOrganization {
    pub fn is_empty(&self) -> bool {
        self.inbox.is_empty() && self.mcp_tools.is_empty()
    }
}

/// `every_organization` as written: only a built-in kit's (an
/// organization's own kit reaches no other organization), each Inbox id one
/// of its `endpoint` sources (a `query` source reads the kit's model, which
/// an organization without the kit does not have; a `studio` one is turned
/// on where the kit applies), each tool one its `gears` claim, each once.
fn check_every_organization(m: &KitManifest, shelf: Shelf) -> Result<(), String> {
    let every = &m.every_organization;
    if every.is_empty() {
        return Ok(());
    }
    if shelf != Shelf::Builtin {
        return Err(format!(
            "{KIT_JSON}: every_organization: only a kit built into Studio reaches organizations \
             that did not install it"
        ));
    }
    for id in &every.inbox {
        match m.inbox.iter().find(|s| &s.id == id) {
            Some(s) if s.kind() == INBOX_KIND_ENDPOINT => {}
            Some(s) => {
                return Err(format!(
                    "{KIT_JSON}: every_organization: inbox source `{id}` is a `{}`; only an \
                     `{INBOX_KIND_ENDPOINT}` source reaches an organization without the kit",
                    s.kind()
                ));
            }
            None => {
                return Err(format!(
                    "{KIT_JSON}: every_organization: `{id}` is none of the kit's inbox sources"
                ));
            }
        }
    }
    for tool in &every.mcp_tools {
        if !m.gears.iter().any(|g| g.mcp_tools.contains(tool)) {
            return Err(format!(
                "{KIT_JSON}: every_organization: `{tool}` is no MCP tool the kit's `gears` claim"
            ));
        }
    }
    for (what, list) in [("inbox source", &every.inbox), ("tool", &every.mcp_tools)] {
        let mut sorted: Vec<&str> = list.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        if let Some(w) = sorted.windows(2).find(|w| w[0] == w[1]) {
            return Err(format!(
                "{KIT_JSON}: every_organization: the {what} `{}` is named twice",
                w[0]
            ));
        }
    }
    Ok(())
}

/// The optional steps of a project's creation, beyond the tenant, its
/// configuration and its kits, which every creation takes
/// (`organizations/project_create.rs`): the repository the project's gears
/// go to, repositories taken as sources, a starter gear, a PRD from the brief.
pub const PROJECT_CREATION_STEPS: [&str; 4] = ["repository", "sources", "scaffold", "prd"];

/// The `mode` a project's configuration may start with.
pub const PROJECT_MODES: [&str; 2] = ["greenfield", "modernize"];

/// What a next step may be done by: a step of the project's path as
/// `GET /studio-organizations/v1/project-status` answers it (`path[].step`):
/// the shell's own `repos`, and every step a kit linked into this build
/// declares (`studio_kit_ports::project::ProjectKitParts::steps`,
/// `organizations/kit_parts.rs`).
pub fn next_step_done_when() -> Vec<&'static str> {
    std::iter::once("repos")
        .chain(crate::organizations::port::path_steps())
        .collect()
}

/// The other form of a next step's `done_when`: `field:<name>`, a field of
/// the kit's project type, done once the project's object in the model has
/// it set (the portal reads the object; the path knows nothing of a kit's
/// fields).
pub const DONE_WHEN_FIELD: &str = "field:";

/// The fields the kit's project type `name` declares of its own; with no
/// name, those of every project type the kit declares.
fn subtype_fields(m: &KitManifest, name: Option<&str>) -> Vec<String> {
    overlay_of(m)
        .ok()
        .flatten()
        .map(|o| {
            o.project_subtypes()
                .into_iter()
                .filter(|t| name.is_none_or(|n| t.name == n))
                .flat_map(|t| t.fields.iter().map(|f| f.name.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// The most next steps a project type names: a short list, not a plan.
pub const MAX_NEXT_STEPS: usize = 8;

/// What a project type decides about a project's creation and what follows
/// it. The New project wizard asks for a name, the type, a goal and the
/// owner; the rest is the type's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestProjectCreation {
    /// The `mode` a project of this type starts with in `project.config`
    /// ([`PROJECT_MODES`]); `greenfield` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// The optional creation steps ([`PROJECT_CREATION_STEPS`]) a project of
    /// this type takes. A request that asks for one not named is refused;
    /// `prd` is written from the brief whenever there is one.
    #[serde(default)]
    pub steps: Vec<String>,
    /// What the person does next, in order, shown on the project's Overview
    /// until each is done or dismissed.
    #[serde(default)]
    pub next_steps: Vec<ManifestNextStep>,
}

/// What one of a kit's project types decides for itself (`project_types`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestProjectType {
    /// The name of the type in the kit's `model` that extends `project`.
    #[serde(rename = "type")]
    pub type_name: String,
    /// The type's creation; the kit's `project_creation` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_creation: Option<ManifestProjectCreation>,
    /// Legacy: `granted`, a type offered only where a platform administrator
    /// granted it (ADR-0073 Amendment 3), removed by Amendment 4. Accepted
    /// and ignored, so an organization's installed-kits document that stored
    /// a shelf kit with it stays readable; never written back.
    #[serde(default, rename = "granted", skip_serializing)]
    pub legacy_granted: Option<bool>,
}

/// One next step after a project's creation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestNextStep {
    /// Unique within the kit: lowercase letters, digits and `-`. A dismissed
    /// step is remembered by it (`project.config` `next_steps_dismissed`).
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    /// The shell route of the screen where it is done, a screen's
    /// `presentation.route` (`/projects/sources`, `/product`, `/releases`).
    pub route: String,
    /// The project path step ([`next_step_done_when`]) whose being done
    /// makes this one done; absent, the step is done when it is dismissed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_when: Option<String>,
}

/// A type a project-type kit derives from the core Project type
/// (ADR-0073): what a project of that type is in the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSubtype {
    /// Its name in the kit's model (`project`, `product`).
    pub key: String,
    /// The model entity, `<slug>-<name>` (`gears-project-project`).
    pub entity: String,
    /// Its GTS id, derived from Project's
    /// (`gts.cf.studio.domain.project.v1~cf.studio.kit_gears_project.project.v1~`).
    pub gts: String,
    /// Its label, else the kit's name.
    pub name: String,
    /// Its description, else the kit's.
    pub description: String,
    /// Its creation: its own (`project_types`), else the kit's.
    pub creation: Option<ManifestProjectCreation>,
}

impl ProjectSubtype {
    /// Whether a creation of this type takes the optional `step`: every
    /// step when the type says nothing about its creation.
    pub fn creation_takes(&self, step: &str) -> bool {
        self.creation
            .as_ref()
            .is_none_or(|c| c.steps.iter().any(|s| s == step))
    }

    /// The `mode` a project of this type starts with.
    pub fn creation_mode(&self) -> &str {
        self.creation
            .as_ref()
            .and_then(|c| c.mode.as_deref())
            .unwrap_or("greenfield")
    }

    /// What the person does next once a project of this type exists.
    pub fn next_steps(&self) -> &[ManifestNextStep] {
        self.creation
            .as_ref()
            .map_or(&[], |c| c.next_steps.as_slice())
    }
}

impl KitManifest {
    /// The kit's first project type, when it is a project-type kit: its
    /// overlay declares a type of its own that `extends` `project`. A kit is
    /// a project type by its model, not by a flag.
    pub fn project_subtype(&self) -> Option<ProjectSubtype> {
        self.project_subtypes().into_iter().next()
    }

    /// Every project type the kit declares, in its model's order (ADR-0073
    /// Amendment 3: a kit may declare several, as Vendor code declares the
    /// company's side and the vendor's).
    pub fn project_subtypes(&self) -> Vec<ProjectSubtype> {
        let Some(overlay) = overlay_of(self).ok().flatten() else {
            return Vec::new();
        };
        overlay
            .project_subtypes()
            .into_iter()
            .map(|t| {
                let own = self.project_types.iter().find(|p| p.type_name == t.name);
                ProjectSubtype {
                    key: t.name.clone(),
                    entity: t.entity_id(&self.slug),
                    gts: t.gts_in(&self.slug, &overlay.types),
                    name: t
                        .label
                        .clone()
                        .filter(|l| !l.trim().is_empty())
                        .unwrap_or_else(|| self.name.clone()),
                    description: t
                        .description
                        .clone()
                        .filter(|d| !d.trim().is_empty())
                        .unwrap_or_else(|| self.description.clone()),
                    creation: own
                        .and_then(|p| p.project_creation.clone())
                        .or_else(|| self.project_creation.clone()),
                }
            })
            .collect()
    }
}

fn check_project_creation(m: &KitManifest, project_type: bool) -> Result<(), String> {
    check_creation(
        m,
        m.project_creation.as_ref(),
        None,
        project_type,
        "project_creation",
    )
}

/// `creation`, of the kit's project type `name` (any of them, with none).
fn check_creation(
    m: &KitManifest,
    creation: Option<&ManifestProjectCreation>,
    name: Option<&str>,
    project_type: bool,
    place: &str,
) -> Result<(), String> {
    let Some(c) = creation else {
        return Ok(());
    };
    let at = |why: String| format!("{KIT_JSON}: {place}: {why}");
    if !project_type {
        return Err(at(format!(
            "only a project type -- a kit whose `model` derives a type from `{PROJECT_ENTITY}` -- says how a project is created"
        )));
    }
    if let Some(mode) = c.mode.as_deref()
        && !PROJECT_MODES.contains(&mode)
    {
        return Err(at(format!(
            "mode `{mode}` is none of {}",
            PROJECT_MODES.join(", ")
        )));
    }
    let mut seen: Vec<&str> = Vec::new();
    for s in &c.steps {
        if !PROJECT_CREATION_STEPS.contains(&s.as_str()) {
            return Err(at(format!(
                "step `{s}` is none of {}",
                PROJECT_CREATION_STEPS.join(", ")
            )));
        }
        if seen.contains(&s.as_str()) {
            return Err(at(format!("step `{s}` is named twice")));
        }
        seen.push(s);
    }
    if seen.contains(&"scaffold") && !seen.contains(&"repository") {
        return Err(at(
            "a starter gear (`scaffold`) needs the `repository` step to go into".into(),
        ));
    }
    if c.next_steps.len() > MAX_NEXT_STEPS {
        return Err(at(format!("at most {MAX_NEXT_STEPS} next steps")));
    }
    let mut ids: Vec<&str> = Vec::new();
    for n in &c.next_steps {
        let id_ok = !n.id.is_empty()
            && n.id.len() <= 64
            && n.id
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-');
        if !id_ok {
            return Err(at(format!(
                "next step `{}`: an id is 1..=64 lowercase letters, digits and `-`",
                n.id
            )));
        }
        if ids.contains(&n.id.as_str()) {
            return Err(at(format!("next step `{}` is named twice", n.id)));
        }
        ids.push(&n.id);
        let label = n.label.trim();
        if label.is_empty() || label.chars().count() > 120 {
            return Err(at(format!(
                "next step `{}`: `label` is 1..=120 characters",
                n.id
            )));
        }
        if n.description.chars().count() > 400 {
            return Err(at(format!(
                "next step `{}`: `description` is at most 400 characters",
                n.id
            )));
        }
        let route_ok = n.route.starts_with('/')
            && n.route.len() <= 200
            && !n.route.contains(['?', '#'])
            && !n.route.chars().any(char::is_whitespace);
        if !route_ok {
            return Err(at(format!(
                "next step `{}`: `route` is a screen's route, `/<path>`, without a query",
                n.id
            )));
        }
        if let Some(done) = n.done_when.as_deref() {
            if let Some(field) = done.strip_prefix(DONE_WHEN_FIELD) {
                if !subtype_fields(m, name).iter().any(|f| f == field) {
                    return Err(at(format!(
                        "next step `{}`: `done_when` `{done}` names no field of the kit's project type",
                        n.id
                    )));
                }
            } else if !next_step_done_when().contains(&done) {
                return Err(at(format!(
                    "next step `{}`: `done_when` `{done}` is none of the project path's steps ({}), \
                     nor `{DONE_WHEN_FIELD}<a field of the kit's project type>`",
                    n.id,
                    next_step_done_when().join(", ")
                )));
            }
        }
    }
    Ok(())
}

/// `assembly_strategy`: the strategy's id (the value studio-product keeps
/// and answers, `snake_case`), its name and what it does, for the person
/// choosing; and, for a strategy a service runs, the contract it speaks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestAssemblyStrategy {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// A plug-in service runs it (ADR-0074, amendment): studio-product calls
    /// the service the organization connected for this strategy (an
    /// `assembly-service` connection), through the gear-match pipeline. The
    /// address and the secret are the connection's, never the manifest's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<ManifestStrategyService>,
}

/// `assembly_strategy.service`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestStrategyService {
    /// The API the service speaks: one of [`STRATEGY_CONTRACTS`].
    pub contract: String,
}

/// The service contracts a strategy may speak: `gears-matcher/v1` is the
/// gears-matcher's API (`gears-matcher/schemas/service/matcher-service.openapi.yaml`:
/// `GET /v1/info`, `POST /v1/runs`, `GET /v1/runs/{id}`, `GET
/// /v1/runs/{id}/report`, `POST /v1/runs/{id}/cancel`, a bearer). The
/// assembly port's (`studio_kit_ports::assembly`), which the assembling kit
/// reads too.
pub use studio_kit_ports::assembly::STRATEGY_CONTRACTS;

/// A strategy a built-in kit brings (ADR-0074), as its `kit.json` says:
/// the strategy's id, the kit's slug, and whether a service runs it. A
/// strategy without a service is one studio-product runs itself; a built-in
/// kit's service strategy is the one Studio ships, and that kit's routes,
/// screens and Inbox run and read every service strategy. Read without the
/// manifest's checks, which call this.
fn builtin_strategies() -> &'static [(String, String, bool)] {
    fn read(index: &[(String, &'static str)]) -> Vec<(String, String, bool)> {
        index
            .iter()
            .filter_map(|(_, body)| {
                let raw: KitManifest =
                    serde_json::from_str(body).expect("a built-in kit.json reads");
                let s = raw.assembly_strategy?;
                Some((s.id, raw.slug, s.service.is_some()))
            })
            .collect()
    }
    // A test's fake kits (`kit_registry::testing::fake_kits`).
    #[cfg(test)]
    if let Some(set) = super::testing::kit_set() {
        return set.strategies.get_or_init(|| read(&set.index));
    }
    static STRATEGIES: std::sync::OnceLock<Vec<(String, String, bool)>> =
        std::sync::OnceLock::new();
    STRATEGIES.get_or_init(|| read(builtin_index()))
}

/// `assembly_strategy` as written: a `snake_case` id of at most 40
/// characters, a name, a description of at most 400. A built-in kit's
/// strategy id is that kit's alone ([`builtin_strategies`]); only a built-in
/// kit brings a strategy without a service. A service strategy speaks a
/// known contract, and its kit requires the built-in kit whose service
/// strategy Studio ships, whose pipeline runs it.
fn check_assembly_strategy(m: &KitManifest) -> Result<(), String> {
    let Some(s) = &m.assembly_strategy else {
        return Ok(());
    };
    let id_ok = !s.id.is_empty()
        && s.id.len() <= 40
        && s.id.starts_with(|c: char| c.is_ascii_lowercase())
        && s.id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !id_ok {
        return Err(format!(
            "{KIT_JSON}: assembly_strategy.id: `{}` must be snake_case, at most 40 characters",
            s.id
        ));
    }
    if s.name.trim().is_empty() || s.name.len() > 80 {
        return Err(format!(
            "{KIT_JSON}: assembly_strategy.name: 1 to 80 characters"
        ));
    }
    if s.description.len() > 400 {
        return Err(format!(
            "{KIT_JSON}: assembly_strategy.description: at most 400 characters"
        ));
    }
    let builtin = builtin_strategies();
    for (id, slug, _) in builtin {
        if s.id == *id && m.slug != *slug {
            return Err(format!(
                "{KIT_JSON}: assembly_strategy.id: `{id}` is the `{slug}` kit's; name your \
                 strategy otherwise"
            ));
        }
    }
    let Some(service) = &s.service else {
        if !builtin
            .iter()
            .any(|(id, _, service)| !service && *id == s.id)
        {
            return Err(format!(
                "{KIT_JSON}: assembly_strategy.service: a kit's strategy is run by a service; \
                 declare `service: {{\"contract\": \"{}\"}}`",
                STRATEGY_CONTRACTS[0]
            ));
        }
        return Ok(());
    };
    if !STRATEGY_CONTRACTS.contains(&service.contract.as_str()) {
        return Err(format!(
            "{KIT_JSON}: assembly_strategy.service.contract: `{}` is not one Studio speaks: {}",
            service.contract,
            STRATEGY_CONTRACTS.join(", ")
        ));
    }
    let Some((_, pipeline, _)) = builtin.iter().find(|(_, _, service)| *service) else {
        return Ok(());
    };
    if m.slug != *pipeline && !m.requires.iter().any(|r| r == pipeline) {
        return Err(format!(
            "{KIT_JSON}: assembly_strategy.service: a service strategy runs through the \
             `{pipeline}` kit's gear matches; add `{pipeline}` to `requires`"
        ));
    }
    Ok(())
}

/// The GTS id a screen's `needs` names a domain type by (ADR-0071 §5):
/// `gts.cf.studio.domain.<type>.v1~`, the type's id with `-` as `_`, or a
/// kit's own type, `gts.cf.studio.kit.<slug>.<type>.v1~`.
pub fn needs_id_ok(id: &str) -> bool {
    let Some(rest) = id
        .strip_prefix("gts.cf.studio.")
        .and_then(|r| r.strip_suffix(".v1~"))
    else {
        return false;
    };
    let tokens: Vec<&str> = rest.split('.').collect();
    let well_formed = |t: &str| {
        !t.is_empty()
            && t.starts_with(|c: char| c.is_ascii_lowercase())
            && t.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    match tokens.as_slice() {
        ["domain", leaf] => well_formed(leaf),
        ["kit", slug, leaf] => well_formed(slug) && well_formed(leaf),
        _ => false,
    }
}

/// What a kit claims of one gear (ADR-0071 §2). One type, tool or write
/// route belongs to one kit: two kits claiming the same is
/// `KIT_MODEL_CONFLICT`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestGearClaim {
    /// The gear's name, `studio-<name>`.
    pub gear: String,
    /// Ids of types the gear declares through its `TypeNeed`, held or open.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<String>,
    /// Names of tools the gear's MCP serves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_tools: Vec<String>,
    /// The gear's **write** routes, `METHOD /path` as `permissions.writes`
    /// names them (and each is also there). Reads are never claimed: shell
    /// summaries and other kits' screens keep reading them (ADR-0071 §4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<String>,
    /// The gear may skip its expensive sync of these types where the kit does
    /// not apply (ADR-0071 §4). Off by default: with it, a reinstall finds
    /// data only from the next sync on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sync_only_with_kit: bool,
}

/// `requires` as written: kit slugs, each once, never the kit's own.
fn check_requires(m: &KitManifest) -> Result<(), String> {
    let mut seen: Vec<&str> = Vec::new();
    for r in &m.requires {
        let slug = normalize_slug(r).map_err(|e| format!("{KIT_JSON}: requires: {e}"))?;
        if slug != *r {
            return Err(format!(
                "{KIT_JSON}: requires: `{r}` must be a lowercase slug"
            ));
        }
        if *r == m.slug {
            return Err(format!(
                "{KIT_JSON}: requires: a kit does not require itself"
            ));
        }
        if seen.contains(&r.as_str()) {
            return Err(format!("{KIT_JSON}: requires: `{r}` is named twice"));
        }
        seen.push(r);
    }
    if m.requires.len() > 16 {
        return Err(format!("{KIT_JSON}: requires: at most 16 kits"));
    }
    Ok(())
}

/// The methods of a write route a kit may claim.
pub const WRITE_METHODS: [&str; 4] = ["POST", "PUT", "PATCH", "DELETE"];

/// `(method, path)` of a claimed route, `METHOD /path`, when it is a write
/// route of `gear`'s own (`/<gear>/v1/…`); the error says why not.
pub fn claimed_route<'a>(route: &'a str, gear: &str) -> Result<(&'a str, &'a str), String> {
    let Some((method, path)) = route.split_once(' ') else {
        return Err(format!("`{route}` is not `METHOD /path`"));
    };
    if !WRITE_METHODS.contains(&method) {
        return Err(format!(
            "`{route}` is not a write route ({}): reads are not claimed",
            WRITE_METHODS.join(", ")
        ));
    }
    let prefix = format!("/{gear}/v1/");
    if !path.starts_with(&prefix) || path.contains(['?', '#', ' ']) || path.contains("//") {
        return Err(format!("`{route}` is not a route of `{gear}` ({prefix}…)"));
    }
    Ok((method, path))
}

/// The `gears` section's own rules: gear names, ids and write routes as
/// written, each claimed route also in `permissions.writes`, and nothing
/// claimed twice. Whether two kits claim the same thing is checked where
/// both are known (the built-in kits' test, the shelf).
fn check_claims(m: &KitManifest) -> Result<(), String> {
    let name_ok = |s: &str, sep: char| {
        !s.is_empty()
            && s.len() <= 80
            && s.starts_with(|c: char| c.is_ascii_lowercase())
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == sep)
    };
    let mut gears: Vec<&str> = Vec::new();
    let mut types: Vec<&str> = Vec::new();
    let mut tools: Vec<&str> = Vec::new();
    let mut routes: Vec<&str> = Vec::new();
    for claim in &m.gears {
        if !claim.gear.starts_with("studio-") || !name_ok(&claim.gear, '-') {
            return Err(format!(
                "{KIT_JSON}: gears: `{}` is not a gear's name (`studio-<name>`)",
                claim.gear
            ));
        }
        if gears.contains(&claim.gear.as_str()) {
            return Err(format!(
                "{KIT_JSON}: gears: `{}` is named twice; one entry per gear",
                claim.gear
            ));
        }
        gears.push(&claim.gear);
        if let Some(t) = claim.types.iter().find(|t| !name_ok(t, '-')) {
            return Err(format!(
                "{KIT_JSON}: gears: `{t}` is not a type id (lowercase letters, digits, `-`)"
            ));
        }
        if let Some(t) = claim.mcp_tools.iter().find(|t| !name_ok(t, '_')) {
            return Err(format!(
                "{KIT_JSON}: gears: `{t}` is not a tool name (lowercase letters, digits, `_`)"
            ));
        }
        for r in &claim.routes {
            claimed_route(r, &claim.gear).map_err(|why| format!("{KIT_JSON}: gears: {why}"))?;
            if !m.permissions.writes.contains(r) {
                return Err(format!(
                    "{KIT_JSON}: gears: `{r}` is claimed and `permissions.writes` does not name \
                     it; a claimed route is one the kit writes"
                ));
            }
        }
        types.extend(claim.types.iter().map(String::as_str));
        tools.extend(claim.mcp_tools.iter().map(String::as_str));
        routes.extend(claim.routes.iter().map(String::as_str));
    }
    for (what, list) in [
        ("type", &mut types),
        ("tool", &mut tools),
        ("route", &mut routes),
    ] {
        list.sort_unstable();
        if let Some(w) = list.windows(2).find(|w| w[0] == w[1]) {
            return Err(format!(
                "{KIT_JSON}: gears: the {what} `{}` is claimed twice",
                w[0]
            ));
        }
    }
    Ok(())
}

/// One gear a kit runs beside Studio (ADR-0077 §3, Amendment 2): the kit's
/// CI builds its image, Studio pulls it by digest, and the gear registers in
/// Studio's directory under its own name, its routes served at
/// `/cf/<gear>/v1/…`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestRunGear {
    /// The gear's name: `kit-<slug>` for the kit's only gear, else
    /// `kit-<slug>-<name>` ([`run_gear_id_problem`]). Its service account,
    /// release and database take the same name.
    pub gear: String,
    /// The published package it is built from (ADR-0078).
    pub package: ManifestGearPackage,
    /// The image the kit's CI built, by its digest: `sha256:` and 64
    /// lowercase hex digits. Studio only pulls it (Amendment 2, decision 3).
    pub image: String,
    /// Its routes, `METHOD /<gear>/v1/…`, each once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<String>,
    /// The MCP tools Studio serves for it, each calling one of `routes`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_tools: Vec<ManifestGearTool>,
    /// What one instance may use.
    pub resources: ManifestGearResources,
    /// It needs a database and a role of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub database: bool,
}

/// The package a kit's gear is built from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestGearPackage {
    /// Its name (`cf-kit-project-lifecycle`): lowercase letters, digits,
    /// `-` and `_`.
    pub name: String,
    /// Its version, semver (`0.1.0`).
    pub version: String,
}

/// An MCP tool of a kit's gear: a name, and the gear's route it calls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestGearTool {
    /// Lowercase letters, digits and `_`.
    pub name: String,
    /// One of the gear's `routes`, `METHOD /<gear>/v1/…`.
    pub route: String,
}

/// What one instance of a kit's gear may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestGearResources {
    /// Its memory limit in MiB, within [`RUN_GEAR_MEMORY_MB`].
    pub memory_mb: u32,
    /// Its CPU limit in millicores, within [`RUN_GEAR_CPU_M`].
    pub cpu_m: u32,
}

/// The most gears one kit runs.
pub const MAX_RUN_GEARS: usize = 8;
/// The most routes, and the most MCP tools, one kit gear declares.
pub const MAX_RUN_GEAR_ROUTES: usize = 64;
/// The longest gear id: it names the gear's Helm release, at most 53
/// characters, and with it the service account and the database.
pub const MAX_RUN_GEAR_ID: usize = 53;
/// The memory a kit gear may ask for, MiB: a small service, at least what a
/// gear's process needs (ADR-0077 §4).
pub const RUN_GEAR_MEMORY_MB: std::ops::RangeInclusive<u32> = 64..=4096;
/// The CPU a kit gear may ask for, millicores.
pub const RUN_GEAR_CPU_M: std::ops::RangeInclusive<u32> = 10..=4000;
/// The methods a kit gear's route takes.
pub const RUN_GEAR_METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];

/// Why `id` is not a gear id kit `slug` may run (ADR-0077 Amendment 2,
/// decision 1), `None` when it is: `kit-<slug>` for the kit's only gear,
/// `kit-<slug>-<name>` for any gear, and nothing else. `several`: the kit
/// runs more than one gear, so each names itself. The id is a DNS label of
/// at most [`MAX_RUN_GEAR_ID`] characters.
pub fn run_gear_id_problem(id: &str, slug: &str, several: bool) -> Option<String> {
    let own = format!("kit-{slug}");
    let lone = id == own;
    let named = id
        .strip_prefix(own.as_str())
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        });
    if !lone && !named {
        return Some(format!(
            "`{id}` is not `{own}` or `{own}-<name>` (a name of lowercase letters, digits and `-`)"
        ));
    }
    if lone && several {
        return Some(format!(
            "`{id}` names a kit's only gear; a kit that runs several names each `{own}-<name>`"
        ));
    }
    if id.len() > MAX_RUN_GEAR_ID || id.ends_with('-') {
        return Some(format!(
            "`{id}` is not a name of at most {MAX_RUN_GEAR_ID} characters ending in a letter \
             or a digit: it names the gear's release, service account and database"
        ));
    }
    None
}

/// `(method, path)` of a route of kit gear `gear`, `METHOD /<gear>/v1/…`;
/// the error says why not. A segment is literal (letters, digits, `-`, `_`,
/// `.`, `~`) or a parameter, `{name}`.
pub fn run_gear_route<'a>(route: &'a str, gear: &str) -> Result<(&'a str, &'a str), String> {
    let Some((method, path)) = route.split_once(' ') else {
        return Err(format!("`{route}` is not `METHOD /path`"));
    };
    if !RUN_GEAR_METHODS.contains(&method) {
        return Err(format!(
            "`{route}`: a gear's route is one of {}",
            RUN_GEAR_METHODS.join(", ")
        ));
    }
    let prefix = format!("/{gear}/v1/");
    let Some(rest) = path.strip_prefix(prefix.as_str()) else {
        return Err(format!("`{route}` is not under the gear's own {prefix}"));
    };
    let segment_ok = |s: &str| match s.strip_prefix('{').and_then(|p| p.strip_suffix('}')) {
        Some(param) => {
            param.starts_with(|c: char| c.is_ascii_lowercase())
                && param
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        }
        None => {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
        }
    };
    if path.len() > 200 || !rest.split('/').all(segment_ok) {
        return Err(format!(
            "`{route}` is not a path under {prefix} of literal segments or `{{name}}` \
             parameters, at most 200 characters: no query string, empty segment or `..`"
        ));
    }
    Ok((method, path))
}

/// The `run_gears` section's own rules (ADR-0077 §3, Amendment 2): the id
/// rule, each gear once; the package's name and semver version; the image a
/// `sha256:` digest; each route under `/<gear>/v1/` and once; each MCP tool
/// well named, once across the kit (and not a tool its `gears` claim), and
/// calling one of its gear's routes; the resources within bounds. Whether
/// the kit may run a gear at all is its shelf's to say ([`own_code`]).
pub fn check_run_gears(m: &KitManifest) -> Result<(), String> {
    if m.run_gears.len() > MAX_RUN_GEARS {
        return Err(format!(
            "{KIT_JSON}: run_gears: at most {MAX_RUN_GEARS} gears"
        ));
    }
    let several = m.run_gears.len() > 1;
    let mut ids: Vec<&str> = Vec::new();
    let mut tools: Vec<&str> = m
        .gears
        .iter()
        .flat_map(|g| g.mcp_tools.iter().map(String::as_str))
        .collect();
    for (i, g) in m.run_gears.iter().enumerate() {
        let at = format!("{KIT_JSON}: run_gears[{i}]");
        if let Some(why) = run_gear_id_problem(&g.gear, &m.slug, several) {
            return Err(format!("{at}: {why}"));
        }
        if ids.contains(&g.gear.as_str()) {
            return Err(format!(
                "{at}: `{}` is named twice; one entry per gear",
                g.gear
            ));
        }
        ids.push(&g.gear);
        let name = &g.package.name;
        if name.is_empty()
            || name.len() > 120
            || !name.starts_with(|c: char| c.is_ascii_lowercase())
            || !name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
        {
            return Err(format!(
                "{at}: package `{name}` is not a package's name (lowercase letters, digits, \
                 `-`, `_`)"
            ));
        }
        if let Err(e) = semver::Version::parse(&g.package.version) {
            return Err(format!(
                "{at}: package version `{}` is not semver (`0.1.0`): {e}",
                g.package.version
            ));
        }
        let digest_ok = g.image.strip_prefix("sha256:").is_some_and(|hex| {
            hex.len() == 64
                && hex
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f'))
        });
        if !digest_ok {
            return Err(format!(
                "{at}: image `{}` is not a digest, `sha256:` and 64 lowercase hex digits: \
                 Studio pulls the image the kit's CI built by its digest",
                g.image
            ));
        }
        if g.routes.len() > MAX_RUN_GEAR_ROUTES || g.mcp_tools.len() > MAX_RUN_GEAR_ROUTES {
            return Err(format!(
                "{at}: at most {MAX_RUN_GEAR_ROUTES} routes and {MAX_RUN_GEAR_ROUTES} MCP tools"
            ));
        }
        let mut routes: Vec<&str> = Vec::new();
        for r in &g.routes {
            run_gear_route(r, &g.gear).map_err(|why| format!("{at}: {why}"))?;
            if routes.contains(&r.as_str()) {
                return Err(format!("{at}: the route `{r}` is named twice"));
            }
            routes.push(r);
        }
        for t in &g.mcp_tools {
            let well_named = !t.name.is_empty()
                && t.name.len() <= 80
                && t.name.starts_with(|c: char| c.is_ascii_lowercase())
                && t.name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !well_named {
                return Err(format!(
                    "{at}: `{}` is not a tool name (lowercase letters, digits, `_`)",
                    t.name
                ));
            }
            if tools.contains(&t.name.as_str()) {
                return Err(format!(
                    "{at}: the tool `{}` is named twice in the kit; one tool, one route",
                    t.name
                ));
            }
            tools.push(&t.name);
            if !routes.contains(&t.route.as_str()) {
                return Err(format!(
                    "{at}: the tool `{}` calls `{}`, which is none of the gear's `routes`",
                    t.name, t.route
                ));
            }
        }
        let r = g.resources;
        if !RUN_GEAR_MEMORY_MB.contains(&r.memory_mb) || !RUN_GEAR_CPU_M.contains(&r.cpu_m) {
            return Err(format!(
                "{at}: resources: `memory_mb` is {}..={} and `cpu_m` {}..={}",
                RUN_GEAR_MEMORY_MB.start(),
                RUN_GEAR_MEMORY_MB.end(),
                RUN_GEAR_CPU_M.start(),
                RUN_GEAR_CPU_M.end()
            ));
        }
    }
    Ok(())
}

/// The code of its own a kit brings to run, as a refusal names it: each gear
/// of `run_gears`, each `wasm` function and each of `services`. Empty for a
/// kit that runs none (an `agent` function runs as an agent, through
/// Studio's tools). Only a platform shelf kit or a built-in kit may bring
/// any (ADR-0077 Amendment 1): an organization's shelf refuses the rest
/// (`KIT_RUN_GEARS_NOT_ALLOWED`, `shelf.rs`).
pub fn own_code(m: &KitManifest) -> Vec<String> {
    let gears = m
        .run_gears
        .iter()
        .map(|g| format!("the gear `{}` (`run_gears`)", g.gear));
    let wasm = m
        .functions
        .iter()
        .filter(|f| f.runtime == "wasm")
        .map(|f| format!("the `wasm` function `{}`", f.name));
    let services = m
        .services
        .iter()
        .map(|s| format!("the service `{}` (`services`)", s.name));
    gears.chain(wasm).chain(services).collect()
}

/// A gear of `m`'s `run_gears` that another kit of `others` already runs,
/// with that kit's slug: a gear's name is its identity in Studio's
/// directory, and one identity is one kit. `kit-a-b` is both kit `a`'s gear
/// `b` and kit `a-b`'s only gear, so the id rule alone does not keep two
/// kits apart.
pub fn run_gear_taken<'a>(
    m: &KitManifest,
    others: impl IntoIterator<Item = &'a KitManifest>,
) -> Option<(String, String)> {
    let others: Vec<&KitManifest> = others.into_iter().filter(|o| o.slug != m.slug).collect();
    m.run_gears.iter().find_map(|g| {
        others
            .iter()
            .find(|o| o.run_gears.iter().any(|x| x.gear == g.gear))
            .map(|o| (g.gear.clone(), o.slug.clone()))
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestScreen {
    /// `tab` or `section`.
    pub kind: String,
    pub level: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    /// The domain types the screen shows that another kit brings (`milestone`
    /// for a timeline): where one is not installed, the shell hides it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// The micro-frontend package that draws the screen (`activity-mfe`):
    /// for a built-in kit, the portal's `mfe_packages/<package>`, whose
    /// `mfe.json` names this kit as the screen's `presentation.kit`. One
    /// package may draw several kits' screens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mfe: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestNamed {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFunction {
    pub name: String,
    /// `wasm` or `agent`.
    pub runtime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// An Inbox source (ADR-0068 §6): a query over the kit's objects that says
/// what waits on whom.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestInboxSource {
    pub id: String,
    pub label: String,
    /// How its items are read: [`INBOX_KIND_QUERY`] (the default),
    /// [`INBOX_KIND_ENDPOINT`] or [`INBOX_KIND_STUDIO`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// For a `query` source: the body `POST /studio-domain-model/v1/query`
    /// takes; the string `"$me"` anywhere in it is the person whose Inbox is
    /// read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<Value>,
    /// For an `endpoint` source: a gear's route, `GET` without a query
    /// string, that answers `{items: [{id, title?, …}]}` for the person who
    /// calls it. The kit's `permissions.reads` names it (`GET <path>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The item's title: `{field}` is the field of the object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The object's field naming the workspace an item is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_field: Option<String>,
    /// Which tool answers an item (ADR-0068 §6): the kit's screen it opens
    /// and the kit's MCP tool that acts on it. Without one an item opens the
    /// kit's workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<ManifestInboxDestination>,
}

/// Where an Inbox item is answered.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestInboxDestination {
    /// The portal route of the kit's screen that answers it, one of its
    /// `screens[].route` (`/projects/issues`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    /// One of the kit's `mcp_tools`, for an agent working the Inbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_tool: Option<String>,
}

/// An Inbox source whose items are a domain query's rows over the kit's
/// objects (ADR-0068 §6).
pub const INBOX_KIND_QUERY: &str = "query";
/// An Inbox source whose items a gear's route answers for the person, from
/// records that are not domain objects (a deploy, a sign-in).
pub const INBOX_KIND_ENDPOINT: &str = "endpoint";
/// An Inbox source Studio's Inbox reads itself, known by its id (one a kit's
/// gear registers through the Inbox port, `studio_kit_ports::inbox::
/// InboxSource`), that a built-in kit brings: the kit says whether it
/// applies, the Inbox how it is read (ADR-0070 §7). A kit of an
/// organization's shelf that declares one brings nothing.
pub const INBOX_KIND_STUDIO: &str = "studio";

impl ManifestInboxSource {
    /// The source's kind; a source that names none is a `query`.
    pub fn kind(&self) -> &str {
        self.kind.as_deref().unwrap_or(INBOX_KIND_QUERY)
    }
}

/// Why `path` cannot be an endpoint source's route: a gear's own route
/// (`/studio-<gear>/v1/…`), literal, with no query string, no `..` and no
/// parameter. `None` when it can.
pub fn endpoint_path_problem(path: &str) -> Option<&'static str> {
    if !path.starts_with("/studio-") || !path.contains("/v1/") {
        return Some("a gear's own route, /studio-<gear>/v1/…");
    }
    if path.contains(['?', '#', '{', '}', '\\', ' ']) || path.contains("..") || path.contains("//")
    {
        return Some("a literal path: no query string, parameter, `..` or empty segment");
    }
    if path.len() > 200 {
        return Some("at most 200 characters");
    }
    None
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestPermissions {
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub writes: Vec<String>,
    #[serde(default)]
    pub listens: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestMaterial {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The GTS id a kit's type is catalogued under (ADR-0068 §8):
/// `gts.cf.studio.kit.<slug>.<type>.v1~`, each token with `-` as `_`.
pub use crate::domain_model::port::kit_type_gts;

/// The `kit.json` of every built-in kit, compiled in and read like any
/// other: the one source of what the library says of a built-in kit (its
/// name, description, levels, icon, whether it is opt-in), what it brings,
/// and what it claims. In the order the library lists them; the project
/// types among them in the order the New project wizard offers them
/// (`project_type_kits`). A kit's slug is in its `kit.json` alone: the
/// registry names no built-in kit (`assembly::core_kit_tests`).
const BUILTIN_MANIFESTS: &[&str] = &[
    // Phases, milestones, risks and the project's Timeline. Its folder is
    // `kits/project-lifecycle/`; its function is the crate in `backend/`
    // there (project-lifecycle-kit), on the kit-runtime port.
    include_str!("../../../kits/project-lifecycle/kit.json"),
    // The Tests tab (ADR-0091). Its folder is `kits/project-tests/` (its
    // screen); its claims are on studio-artifact-ingest, a core gear.
    include_str!("../../../kits/project-tests/kit.json"),
    // What an organization's model calls and IDE sessions cost: its gear,
    // studio-usage, is the crate in `kits/org-costs/backend/`.
    include_str!("../../../kits/org-costs/kit.json"),
    // `report` and the organization's Reports tab, moved out of the core
    // (ADR-0070 phase 5): declared with their existing ids. Its folder is
    // `kits/org-reports/`: its screen, and its gear, studio-reports, the
    // crate in `backend/` (org-reports-kit).
    include_str!("../../../kits/org-reports/kit.json"),
    // Its gears, studio-spec-quality and studio-documents, are the crate in
    // `kits/project-specs/backend/` (project-specs-kit).
    include_str!("../../../kits/project-specs/kit.json"),
    // The API reference: a screen and the route it reads. Its folder is
    // `kits/studio-api-docs/` (its screen; the route is the gateway's).
    include_str!("../../../kits/studio-api-docs/kit.json"),
    // A project's IDE (`space-mfe`) and the desktop hand-off (studio-theia),
    // out of the shell (ADR-0079); a base kit by default. Its folder is
    // `kits/ide/` (the studio-theia gear, the crate ide-kit).
    include_str!("../../../kits/ide/kit.json"),
    // The catalogue of our gears and the component registry. Its folder is
    // `kits/components/`; its gear is studio-components-catalog.
    include_str!("../../../kits/components/kit.json"),
    // From a build to a running environment (ADR-0071 §6): org-infrastructure
    // and product-releases' Releases, merged. Its folder is `kits/delivery/`.
    include_str!("../../../kits/delivery/kit.json"),
    // A project's dependency map, read from its own repositories and
    // documents (#1220): out of project-product; in both editions, a base
    // kit. Its folder is `kits/dependency-map/`.
    include_str!("../../../kits/dependency-map/kit.json"),
    // What the product is made of (ADR-0071 §6): product-releases' Product
    // and the project's Components. Its folder is `kits/project-product/`,
    // its gear the crate `project-product-kit` there.
    include_str!("../../../kits/project-product/kit.json"),
    // What a project's documents say (ADR-0071 §6). Its folder is
    // `kits/project-domain-model/` (its two screens); its claims are on
    // studio-documents (kits/project-specs), studio-artifact-ingest
    // (kits/project-git) and studio-spec-mapping (kits/spec-mapping).
    include_str!("../../../kits/project-domain-model/kit.json"),
    // The project types come in the wizard's order: Gears, Constructor
    // Research, M&A due diligence, Vendor code. The Gears project type has
    // no gear and no screen of its own: its folder is `kits/gears-project/`.
    include_str!("../../../kits/gears-project/kit.json"),
    // Its folder is `kits/constructor-research/` (the Research emulator).
    include_str!("../../../kits/constructor-research/kit.json"),
    // An organization within the platform's limits (ADR-0085): fills the
    // core's admission port; opt-in, extends Costs. Its folder is
    // `kits/quotas/`; its gear, studio-quotas, is the crate in `backend/`
    // there (quotas-kit).
    include_str!("../../../kits/quotas/kit.json"),
    // What the gears-matcher service reads in a project's specifications
    // (ADR-0072): the gear-match screens, routes, tools and Inbox source,
    // out of project-product; opt-in. Its folder is `kits/gears-matcher/`.
    include_str!("../../../kits/gears-matcher/kit.json"),
    // studio-spec-mapping's plan and the `spec_mapping` assembly strategy
    // (ADR-0074), out of project-domain-model (tools) and project-product
    // (the decision route); a base kit by default, which an organization
    // may uninstall for itself. Its folder is `kits/spec-mapping/` (the
    // gear is spec-mapping-kit, #1201).
    include_str!("../../../kits/spec-mapping/kit.json"),
    // A project's spec graph through the external spec-graph service
    // (studio-spec-graph): its tools and write routes; opt-in, extends
    // Project model. Its folder is `kits/spec-graph/` (the kit/core
    // boundary in the tree).
    include_str!("../../../kits/spec-graph/kit.json"),
    // Technical due diligence of an acquisition target (studio-web#1024):
    // a deal is a project of this type; its function is the crate in
    // `kits/mna/backend/` (mna-kit), on the kit-runtime port.
    include_str!("../../../kits/mna/kit.json"),
    // The installation's own Git (ADR-0090 §1): the Gitea driver and the
    // organizations' Git spaces; a base kit in both editions, which an
    // organization may remove for itself. Vendor code requires it. Its folder
    // is `kits/gitea/`, its gear the crate in `backend/` (gitea-kit).
    include_str!("../../../kits/gitea/kit.json"),
    // Glasshouse's project types (`docs/glasshouse-plan.md`): a company's
    // work on its vendor's code, and the vendor's product shared with
    // companies (ADR-0073 Amendment 3: two types in one kit; the vendor's is
    // `granted`, offered where a platform administrator granted it).
    include_str!("../../../kits/vendor-code/kit.json"),
    // Its folder is `kits/assistant/` (studio-llm-proxy and the model
    // providers' drivers).
    include_str!("../../../kits/assistant/kit.json"),
    // What moved in an organization's repositories, from Constructor
    // Insight (ADR-0079 §7): studio-insight, the crate in
    // `kits/insight/backend/` (insight-kit).
    include_str!("../../../kits/insight/kit.json"),
    // Its folder is `kits/project-git/` (the studio-git gear).
    include_str!("../../../kits/project-git/kit.json"),
    // The audit trail (ADR-0092): its gear, studio-audit, is the crate in
    // `kits/audit/backend/` (audit-kit), the recorder the core's guarantee
    // needs. Required in Glasshouse, a base kit in Studio.
    include_str!("../../../kits/audit/kit.json"),
];

/// Each built-in `kit.json` with its slug, in [`BUILTIN_MANIFESTS`]' order,
/// then each kit crate's own (`studio_kit_ports::composition::LinkedKit`)
/// that the list does not have ([`with_linked`]). The slug is read without
/// the manifest's checks, which themselves read the built-in kits
/// ([`builtin_strategies`]).
fn builtin_index() -> &'static [(String, &'static str)] {
    // A test's fake kits (`kit_registry::testing::fake_kits`).
    #[cfg(test)]
    if let Some(set) = super::testing::kit_set() {
        return &set.index;
    }
    static INDEX: std::sync::OnceLock<Vec<(String, &'static str)>> = std::sync::OnceLock::new();
    INDEX.get_or_init(|| {
        with_linked(
            BUILTIN_MANIFESTS,
            studio_kit_ports::composition::linked_kits(),
        )
    })
}

/// `listed` with each slug, then every `linked` manifest whose slug is not
/// listed, by slug (#1200). A kit crate linked as a git dependency pinned to
/// a tag brings its `kit.json` this way, and is a built-in kit from then on:
/// `vendor.studio.kits` switches it like any other (`crate::composition`).
/// A linked manifest of a listed slug is the same kit, compiled in twice.
pub(crate) fn with_linked(
    listed: &[&'static str],
    linked: impl IntoIterator<Item = &'static str>,
) -> Vec<(String, &'static str)> {
    let slug_of = |body: &str| -> String {
        let raw: KitManifest = serde_json::from_str(body).expect("a built-in kit.json reads");
        raw.slug
    };
    let mut out: Vec<(String, &'static str)> =
        listed.iter().map(|body| (slug_of(body), *body)).collect();
    let mut extra: Vec<(String, &'static str)> = linked
        .into_iter()
        .map(|body| (slug_of(body), body))
        .filter(|(slug, _)| !out.iter().any(|(s, _)| s == slug))
        .collect();
    extra.sort_by(|a, b| a.0.cmp(&b.0));
    extra.dedup_by(|a, b| a.0 == b.0);
    out.extend(extra);
    out
}

/// Every built-in kit's `kit.json`, read and checked once, in the order the
/// library lists them.
fn builtin_read() -> &'static [KitManifest] {
    fn read(index: &[(String, &'static str)]) -> Vec<KitManifest> {
        index
            .iter()
            .map(|(_, body)| {
                read_manifest(body, Shelf::Builtin).expect("a built-in kit.json reads")
            })
            .collect()
    }
    // A test's fake kits (`kit_registry::testing::fake_kits`).
    #[cfg(test)]
    if let Some(set) = super::testing::kit_set() {
        return set.read.get_or_init(|| read(&set.index));
    }
    static READ: std::sync::OnceLock<Vec<KitManifest>> = std::sync::OnceLock::new();
    READ.get_or_init(|| read(builtin_index()))
}

/// Built-in kit `slug`'s `kit.json`, when it has one.
pub fn builtin_manifest(slug: &str) -> Option<KitManifest> {
    builtin_manifest_ref(slug).cloned()
}

/// Built-in kit `slug`'s `kit.json` as read once, for a caller that only
/// looks at it.
pub(crate) fn builtin_manifest_ref(slug: &str) -> Option<&'static KitManifest> {
    builtin_read().iter().find(|m| m.slug == slug)
}

/// Every built-in kit's `kit.json` as read once, in the library's order, for
/// a caller that only looks at them.
pub(crate) fn builtin_manifests_ref() -> &'static [KitManifest] {
    builtin_read()
}

/// A kit can declare its own namesake gear without a second copy of
/// the pair in the core's composition and dependency tests.
#[cfg(test)]
pub(crate) fn namesake_gears() -> impl Iterator<Item = (&'static str, &'static str)> {
    builtin_manifests_ref().iter().flat_map(|kit| {
        kit.gears.iter().filter_map(move |claim| {
            (claim.gear.strip_prefix("studio-") == Some(kit.slug.as_str()))
                .then_some((claim.gear.as_str(), kit.slug.as_str()))
        })
    })
}

/// The built-in kits whose `studio` range does not admit this Studio, sorted.
/// Only a kit crate taken at a tag built for another Studio can be one (#1200):
/// the kits in this repository are built with it
/// (`every_builtin_kit_runs_in_this_studio`).
pub(crate) fn builtin_outside_studio_range() -> Vec<String> {
    let mut out: Vec<String> = builtin_read()
        .iter()
        .filter(|m| !studio_admits(m.studio.as_deref()))
        .map(|m| m.slug.clone())
        .collect();
    out.sort();
    out
}

pub(crate) fn project_type_kit(slug: &str) -> Option<KitManifest> {
    builtin_manifest(slug).filter(|kit| kit.project_subtype().is_some())
}

/// The built-in project types this deployment offers: those whose kit runs
/// here (`crate::composition`), so Studio offers no Vendor code project and
/// Glasshouse no Gears one.
pub(crate) fn project_type_kits() -> impl Iterator<Item = KitManifest> {
    every_project_type_kit().filter(|kit| crate::composition::kit_on(&kit.slug))
}

/// Every built-in project type, whether its kit runs here or not: the model
/// a type brings stays an organization's either way.
pub(crate) fn every_project_type_kit() -> impl Iterator<Item = KitManifest> {
    builtin_index()
        .iter()
        .filter_map(|(slug, _)| project_type_kit(slug))
}

/// Built-in kit `slug`'s compiled-in `kit.json` as written, for a kit's
/// page and its archive.
pub fn builtin_manifest_text(slug: &str) -> Option<&'static str> {
    builtin_index()
        .iter()
        .find(|(s, _)| s == slug)
        .map(|(_, body)| *body)
}

/// A manifest's model overlay, read and checked; `None` when it brings no
/// model.
pub fn overlay_of(m: &KitManifest) -> Result<Option<KitOverlay>, String> {
    let Some(model) = &m.model else {
        return Ok(None);
    };
    let overlay: KitOverlay = serde_json::from_value(model.clone())
        .map_err(|e| format!("{KIT_JSON}: `model` does not read: {e}"))?;
    validate_kit_overlay(&m.slug, &overlay).map_err(|e| format!("{KIT_JSON}: `model`: {e}"))?;
    let empty = overlay.types.is_empty()
        && overlay.fields.is_empty()
        && overlay.relations.is_empty()
        && overlay.tabs.is_empty()
        && overlay.lifecycles.is_empty()
        && overlay.properties.is_empty();
    Ok((!empty).then_some(overlay))
}

/// Read a `kit.json`, and check what can be checked without the model:
/// the slug, the name, the levels, the screens and the functions.
pub fn read_kit_json(body: &str) -> Result<KitManifest, String> {
    read_manifest(body, Shelf::Organization)
}

/// Whose `kit.json` is read: a built-in kit's may also put a screen on the
/// platform level (the platform's catalogue, the product menu), which every
/// organization has and no organization's kit may name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shelf {
    Builtin,
    Organization,
}

fn read_manifest(body: &str, shelf: Shelf) -> Result<KitManifest, String> {
    if body.len() > MAX_MANIFEST_BYTES {
        return Err(format!(
            "{KIT_JSON} is {} bytes; a manifest is at most {MAX_MANIFEST_BYTES}",
            body.len()
        ));
    }
    let manifest: KitManifest =
        serde_json::from_str(body).map_err(|e| format!("{KIT_JSON} does not read: {e}"))?;
    check(&manifest, shelf)?;
    Ok(manifest)
}

fn check(m: &KitManifest, shelf: Shelf) -> Result<(), String> {
    if let Some(v) = m.manifest_version.as_deref()
        && v.trim() != "1"
    {
        return Err(format!(
            "{KIT_JSON}: manifest_version {v} is not one this Studio reads (1)"
        ));
    }
    if let Some(api) = m.kit_api
        && (api == 0 || api > KIT_API)
    {
        return Err(format!(
            "{KIT_JSON}: kit_api {api} is not one this Studio offers (1..={KIT_API}): the kit \
             was built for a newer Studio"
        ));
    }
    if let Some(range) = m.studio.as_deref()
        && let Err(e) = semver::VersionReq::parse(range.trim())
    {
        return Err(format!(
            "{KIT_JSON}: `studio` `{range}` is not a semver range (`>=0.1.0, <0.3.0`, `^0.1`): {e}"
        ));
    }
    let slug = normalize_slug(&m.slug).map_err(|e| format!("{KIT_JSON}: {e}"))?;
    if slug != m.slug {
        return Err(format!(
            "{KIT_JSON}: the slug `{}` must be lowercase",
            m.slug
        ));
    }
    let name = m.name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(format!("{KIT_JSON}: `name` is 1..=120 characters"));
    }
    for level in &m.levels {
        if !ORGANIZATION_LEVELS.contains(&level.as_str()) {
            return Err(format!(
                "{KIT_JSON}: level `{level}` is not one an organization's kit may name ({})",
                ORGANIZATION_LEVELS.join(", ")
            ));
        }
    }
    for s in &m.screens {
        if !matches!(s.kind.as_str(), "tab" | "section") {
            return Err(format!(
                "{KIT_JSON}: screen `{}` is a `{}`; a screen is a `tab` or a `section`",
                s.label, s.kind
            ));
        }
        let platform = shelf == Shelf::Builtin && s.level == "platform";
        if !platform && !m.levels.contains(&s.level) {
            return Err(format!(
                "{KIT_JSON}: screen `{}` is on the {} level, which `levels` does not name",
                s.label, s.level
            ));
        }
    }
    for s in &m.screens {
        if let Some(package) = s.mfe.as_deref()
            && super::bundles::package_name(&format!("mfe/{package}")).is_none()
        {
            return Err(format!(
                "{KIT_JSON}: screen `{}`: mfe \"{package}\" is not a package name                  (lowercase letters, digits, `-`, `_`)",
                s.label
            ));
        }
    }
    for path in &m.mfe {
        if super::bundles::package_name(path).is_none() {
            return Err(format!(
                "{KIT_JSON}: mfe \"{path}\" is not `mfe/<package>` (lowercase letters, digits, `-`, `_`)"
            ));
        }
    }
    if m.mfe.len() > 16 {
        return Err(format!("{KIT_JSON}: at most 16 `mfe` packages"));
    }
    if let Some(icon) = m.icon.as_deref() {
        kit_icon(icon, &m.mfe)
            .map_err(|why| format!("{KIT_JSON}: icon \"{icon}\" is not {why}"))?;
    }
    for f in &m.functions {
        if !matches!(f.runtime.as_str(), "wasm" | "agent") {
            return Err(format!(
                "{KIT_JSON}: function `{}` runs as `{}`; a function is `wasm` or `agent`",
                f.name, f.runtime
            ));
        }
    }
    let mut ids: Vec<&str> = m.inbox.iter().map(|s| s.id.as_str()).collect();
    ids.sort_unstable();
    if ids.windows(2).any(|w| w[0] == w[1]) {
        return Err(format!("{KIT_JSON}: two inbox sources share an id"));
    }
    for s in &m.inbox {
        if let Some(d) = &s.destination {
            if let Some(route) = d.route.as_deref()
                && !m.screens.iter().any(|x| x.route.as_deref() == Some(route))
            {
                return Err(format!(
                    "{KIT_JSON}: inbox source `{}`: destination route `{route}` is none of the \
                     kit's `screens[].route`",
                    s.id
                ));
            }
            if let Some(tool) = d.mcp_tool.as_deref()
                && !m.mcp_tools.iter().any(|t| t.name == tool)
            {
                return Err(format!(
                    "{KIT_JSON}: inbox source `{}`: destination tool `{tool}` is none of the \
                     kit's `mcp_tools`",
                    s.id
                ));
            }
        }
        match s.kind() {
            INBOX_KIND_QUERY => {
                if s.path.is_some() {
                    return Err(format!(
                        "{KIT_JSON}: inbox source `{}`: a `query` source has no `path`",
                        s.id
                    ));
                }
                if let Some(q) = &s.query
                    && q.get("type")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                {
                    return Err(format!(
                        "{KIT_JSON}: inbox source `{}`: `query` is a domain query naming its `type`",
                        s.id
                    ));
                }
            }
            INBOX_KIND_ENDPOINT => {
                if s.query.is_some() || s.workspace_field.is_some() {
                    return Err(format!(
                        "{KIT_JSON}: inbox source `{}`: an `endpoint` source has no `query` or \
                         `workspace_field`: its route answers the items",
                        s.id
                    ));
                }
                let Some(path) = s.path.as_deref() else {
                    return Err(format!(
                        "{KIT_JSON}: inbox source `{}`: an `endpoint` source names its `path`",
                        s.id
                    ));
                };
                if let Some(why) = endpoint_path_problem(path) {
                    return Err(format!(
                        "{KIT_JSON}: inbox source `{}`: `path` {path} is not a route it may \
                         name: {why}",
                        s.id
                    ));
                }
                let read = format!("GET {path}");
                if !m.permissions.reads.contains(&read) {
                    return Err(format!(
                        "{KIT_JSON}: inbox source `{}`: `permissions.reads` does not name \
                         `{read}`; the administrator approves the routes a kit calls",
                        s.id
                    ));
                }
            }
            INBOX_KIND_STUDIO => {
                // The sources a gear of this build registered: the core
                // names none.
                let mut registered: Vec<&str> =
                    studio_kit_ports::inbox::sources().map(|s| s.id).collect();
                registered.sort_unstable();
                if !registered.contains(&s.id.as_str()) {
                    return Err(format!(
                        "{KIT_JSON}: inbox source `{}`: a `{INBOX_KIND_STUDIO}` source is one \
                         Studio reads itself: {}",
                        s.id,
                        registered.join(", ")
                    ));
                }
                if s.query.is_some()
                    || s.path.is_some()
                    || s.workspace_field.is_some()
                    || s.title.is_some()
                {
                    return Err(format!(
                        "{KIT_JSON}: inbox source `{}`: a `{INBOX_KIND_STUDIO}` source has no \
                         `query`, `path`, `title` or `workspace_field`: Studio reads it",
                        s.id
                    ));
                }
            }
            other => {
                return Err(format!(
                    "{KIT_JSON}: inbox source `{}` is a `{other}`; a source is a `{INBOX_KIND_QUERY}`, \
                     an `{INBOX_KIND_ENDPOINT}` or a `{INBOX_KIND_STUDIO}`",
                    s.id
                ));
            }
        }
    }
    if m.model.as_ref().is_some_and(|v| !v.is_object()) {
        return Err(format!("{KIT_JSON}: `model` is an object"));
    }
    for s in &m.screens {
        if let Some(n) = s.needs.iter().find(|n| !needs_id_ok(n)) {
            return Err(format!(
                "{KIT_JSON}: screen `{}` needs `{n}`, which is not a domain type's GTS id \
                 (`gts.cf.studio.domain.<type>.v1~`, the type's id with `-` as `_`)",
                s.label
            ));
        }
    }
    check_requires(m)?;
    check_claims(m)?;
    check_every_organization(m, shelf)?;
    check_run_gears(m)?;
    check_assembly_strategy(m)?;
    // The overlay's own rules (ADR-0067 §6); the organization's model is
    // checked against it when the kit is installed.
    let overlay = overlay_of(m)?;
    let subtypes = overlay.as_ref().map_or(0, |o| {
        o.types
            .iter()
            .filter(|t| t.id.is_none() && t.extends.as_deref() == Some(PROJECT_ENTITY))
            .count()
    });
    // A kit may derive several types from Project (ADR-0073 Amendment 3):
    // each is a project type.
    let project_type = subtypes > 0;
    if m.project_type && !project_type {
        return Err(format!(
            "{KIT_JSON}: `project_type` says the kit is a project type, but its `model` derives no type of its own from `{PROJECT_ENTITY}`"
        ));
    }
    if project_type && !m.levels.iter().any(|level| level == "project") {
        return Err(format!(
            "{KIT_JSON}: a project type must name the project level"
        ));
    }
    check_project_creation(m, project_type)?;
    check_project_types(m, overlay.as_ref())?;
    Ok(())
}

/// `project_types`: one entry per project type of the kit's own, at most,
/// each with a creation that passes on its own.
fn check_project_types(m: &KitManifest, overlay: Option<&KitOverlay>) -> Result<(), String> {
    let names: Vec<&str> = overlay
        .map(|o| {
            o.project_subtypes()
                .into_iter()
                .map(|t| t.name.as_str())
                .collect()
        })
        .unwrap_or_default();
    let mut seen: Vec<&str> = Vec::new();
    for (i, p) in m.project_types.iter().enumerate() {
        let name = p.type_name.as_str();
        if !names.contains(&name) {
            return Err(format!(
                "{KIT_JSON}: project_types[{i}]: `{name}` is no type of the kit's `model` that extends `{PROJECT_ENTITY}`"
            ));
        }
        if seen.contains(&name) {
            return Err(format!(
                "{KIT_JSON}: project_types[{i}]: `{name}` is named twice"
            ));
        }
        seen.push(name);
        check_creation(
            m,
            p.project_creation.as_ref(),
            Some(name),
            true,
            &format!("project_types[{i}].project_creation"),
        )?;
    }
    Ok(())
}

/// A lucide icon's prefix, as a screen's `presentation.icon` takes it.
pub const LUCIDE_ICON_PREFIX: &str = "lucide:";

/// A kit's icon, read ([`kit_icon`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KitIcon<'a> {
    /// A lucide glyph by name (`package`), which the shell draws itself.
    Lucide(&'a str),
    /// An SVG file in one of the kit's bundles: the `<package>` of
    /// `mfe/<package>` and the file's path inside it.
    Bundled { package: &'a str, file: &'a str },
}

/// Read a kit's `icon` against the bundles the kit declares (`mfe`):
/// `lucide:<name>` (lowercase letters, digits and `-`), or
/// `mfe/<package>/<path>.svg` where `mfe/<package>` is one of `mfe` and the
/// path is one the bundle route serves (relative, no `..`, no hidden part).
/// The error says what an icon is.
pub fn kit_icon<'a>(icon: &'a str, mfe: &[String]) -> Result<KitIcon<'a>, String> {
    if let Some(name) = icon.strip_prefix(LUCIDE_ICON_PREFIX) {
        let ok = !name.is_empty()
            && name.len() <= 64
            && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        return if ok {
            Ok(KitIcon::Lucide(name))
        } else {
            Err("a lucide name: `lucide:` and lowercase letters, digits and `-`".to_owned())
        };
    }
    let bundled =
        "`lucide:<name>` or an SVG in one of the kit's bundles, `mfe/<package>/<file>.svg`";
    let Some((package_path, file)) = icon
        .strip_prefix("mfe/")
        .and_then(|rest| rest.split_once('/'))
        .map(|(package, file)| (&icon[..4 + package.len()], file))
    else {
        return Err(bundled.to_owned());
    };
    let Some(package) = super::bundles::package_name(package_path) else {
        return Err(bundled.to_owned());
    };
    if !mfe.iter().any(|p| p == package_path) {
        return Err(format!(
            "in a bundle the kit declares: `mfe` does not name \"{package_path}\""
        ));
    }
    match super::bundles::BundleFile::parse(file) {
        Some(parsed) if parsed.content_type() == "image/svg+xml" => {
            Ok(KitIcon::Bundled { package, file })
        }
        _ => Err(format!(
            "{bundled}: \"{file}\" is not a relative `.svg` path without `..` or hidden parts"
        )),
    }
}

/// The kits a `.cf-studio-kit.toml` names, `(slug, name)` in its order.
pub fn toml_kits(body: &str) -> Vec<(String, String)> {
    let mut kits: Vec<(String, String)> = Vec::new();
    let mut in_kit = false;
    for raw in body.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_kit = line == "[[kits]]";
            if in_kit {
                kits.push((String::new(), String::new()));
            }
            continue;
        }
        if !in_kit {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').to_owned();
        if let Some(last) = kits.last_mut() {
            match key.trim() {
                "slug" => last.0 = value,
                "name" => last.1 = value,
                _ => {}
            }
        }
    }
    kits.retain(|(slug, _)| !slug.is_empty());
    kits
}

/// A `.cf-studio-kit.toml` as a manifest: the kit `want` names (the only
/// one when it names none), with what it brings into a checkout.
pub fn read_cf_studio_kit(body: &str, want: Option<&str>) -> Result<KitManifest, String> {
    if body.len() > MAX_MANIFEST_BYTES {
        return Err(format!(
            "{CF_STUDIO_KIT_TOML} is {} bytes; a manifest is at most {MAX_MANIFEST_BYTES}",
            body.len()
        ));
    }
    let kits = toml_kits(body);
    let (slug, name) = match want {
        Some(want) => kits
            .into_iter()
            .find(|(slug, _)| slug == want)
            .ok_or_else(|| format!("{CF_STUDIO_KIT_TOML} names no kit `{want}`"))?,
        None => match kits.as_slice() {
            [one] => one.clone(),
            [] => return Err(format!("{CF_STUDIO_KIT_TOML} names no kit")),
            many => {
                return Err(format!(
                    "{CF_STUDIO_KIT_TOML} names several kits ({}): say which with `slug`",
                    many.iter()
                        .map(|(s, _)| format!("`{s}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        },
    };
    let contents = super::contents::read_manifest(body, &slug)
        .ok_or_else(|| format!("{CF_STUDIO_KIT_TOML} names no kit `{slug}`"))?;
    let manifest = KitManifest {
        name: if name.trim().is_empty() {
            slug.clone()
        } else {
            name
        },
        slug,
        levels: vec!["project".to_owned()],
        material: contents
            .material
            .into_iter()
            .map(|m| ManifestMaterial {
                path: m.path,
                description: m.description,
            })
            .collect(),
        kinds: contents.kinds,
        ..KitManifest::default()
    };
    check(&manifest, Shelf::Organization)?;
    Ok(manifest)
}

/// What a manifest says a kit brings, by the sections of [`KitContents`].
pub fn contents_of(m: &KitManifest) -> KitContents {
    let named = |items: &[ManifestNamed]| {
        items
            .iter()
            .map(|n| KitNamed {
                name: n.name.clone(),
                description: n.description.clone(),
            })
            .collect()
    };
    let (types, model) = model_contents(&m.slug, m.model.as_ref());
    KitContents {
        screens: m
            .screens
            .iter()
            .map(|s| KitScreen {
                kind: if s.kind == "section" {
                    "section"
                } else {
                    "tab"
                },
                level: s.level.clone(),
                label: s.label.clone(),
                route: s.route.clone(),
                slot: s.slot.clone(),
                needs: s.needs.clone(),
            })
            .collect(),
        types,
        rules: named(&m.rules),
        functions: m
            .functions
            .iter()
            .map(|f| KitFunction {
                name: f.name.clone(),
                runtime: if f.runtime == "agent" {
                    "agent"
                } else {
                    "wasm"
                },
                description: f.description.clone(),
            })
            .collect(),
        services: named(&m.services),
        inbox: m
            .inbox
            .iter()
            .map(|s| KitInboxSource {
                id: s.id.clone(),
                label: s.label.clone(),
                destination: s.destination.clone(),
            })
            .collect(),
        // The tools it names, and the gears' tools it claims (ADR-0071 §2).
        mcp_tools: {
            let mut tools: Vec<KitNamed> = named(&m.mcp_tools);
            for name in m.gears.iter().flat_map(|g| &g.mcp_tools) {
                if !tools.iter().any(|t| &t.name == name) {
                    tools.push(KitNamed {
                        name: name.clone(),
                        description: None,
                    });
                }
            }
            tools
        },
        gears: m.gears.clone(),
        run_gears: m.run_gears.clone(),
        permissions: KitPermissions {
            reads: m.permissions.reads.clone(),
            writes: m.permissions.writes.clone(),
            listens: m.permissions.listens.clone(),
        },
        material: m
            .material
            .iter()
            .map(|x| KitMaterial {
                path: x.path.clone(),
                description: x.description.clone(),
            })
            .collect(),
        kinds: m.kinds.clone(),
        docs: m.docs.clone(),
        mfe: m.mfe.clone(),
        requires: m.requires.clone(),
        model,
    }
}

/// The relation type of a tab in Studio's model (ADR-0066).
const SHOWS: &str = "shows";

/// `key` of `v` as text, `None` when absent or blank.
fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// What a manifest's model overlay brings, read as leniently as its types
/// always were (a model that does not validate still describes): its types
/// with their fields, and the fields, relations and tabs it adds elsewhere.
/// `on` and `target` name one of the kit's types by its `name` and any other
/// by its model id; both come out as model ids.
fn model_contents(slug: &str, model: Option<&Value>) -> (Vec<KitType>, KitModel) {
    let mut out = KitModel::default();
    let Some(model) = model else {
        return (Vec::new(), out);
    };
    let list = |key: &str| -> &[Value] {
        model
            .get(key)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    };
    let ids: Vec<(String, String)> = list("types")
        .iter()
        .filter_map(|t| {
            let name = text(t, "name")?;
            // A kit's own type is the entity `<slug>-<name>` (kit_overlay).
            let id = text(t, "id").map_or_else(|| format!("{slug}-{name}"), str::to_owned);
            Some((name.to_owned(), id))
        })
        .collect();
    let resolve = |x: &str| {
        ids.iter()
            .find(|(name, _)| name == x)
            .map_or_else(|| x.to_owned(), |(_, id)| id.clone())
    };

    let siblings: Vec<OverlayType> = list("types")
        .iter()
        .filter_map(|t| serde_json::from_value(t.clone()).ok())
        .collect();
    let mut types = Vec::new();
    for t in list("types") {
        let Some(name) = t.get("name").and_then(Value::as_str) else {
            continue;
        };
        let declared: Option<OverlayType> = serde_json::from_value(t.clone()).ok();
        let id = resolve(name);
        let mut fields: Vec<KitField> = t
            .get("fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| field(None, f, ORIGIN_KIT))
            .collect();
        // A type moved out of the core carries its whole definition.
        let moved = t
            .get("entity")
            .and_then(|e| e.get("properties"))
            .and_then(Value::as_array);
        for p in moved.into_iter().flatten() {
            if let Some(f) = property(&id, p, ORIGIN_CORE, &mut out) {
                fields.push(KitField { on: None, ..f });
            }
        }
        types.push(KitType {
            gts: declared.map_or_else(|| kit_type_gts(slug, name), |d| d.gts_in(slug, &siblings)),
            name: text(t, "label").unwrap_or(name).to_owned(),
            description: text(t, "description").map(str::to_owned),
            adopts: text(t, "id").is_some(),
            id,
            fields,
        });
    }
    for f in list("fields") {
        let Some(on) = text(f, "on") else { continue };
        out.fields.extend(field(Some(resolve(on)), f, ORIGIN_KIT));
    }
    for r in list("relations") {
        let (Some(on), Some(name), Some(target)) =
            (text(r, "on"), text(r, "name"), text(r, "target"))
        else {
            continue;
        };
        out.relations.push(KitRelation {
            on: resolve(on),
            name: name.to_owned(),
            target: resolve(target),
            label: text(r, "label").map(str::to_owned),
            verb: Some(text(r, "verb").unwrap_or("references").to_owned()),
            origin: ORIGIN_KIT,
        });
    }
    for tab in list("tabs") {
        let (Some(level), Some(name), Some(target)) =
            (text(tab, "level"), text(tab, "name"), text(tab, "target"))
        else {
            continue;
        };
        out.tabs.push(KitModelTab {
            level: level.to_owned(),
            name: name.to_owned(),
            label: text(tab, "label").unwrap_or(name).to_owned(),
            target: resolve(target),
        });
    }
    for p in list("properties") {
        let (Some(on), Some(written)) = (text(p, "on"), p.get("property")) else {
            continue;
        };
        let on = resolve(on);
        if let Some(f) = property(&on, written, ORIGIN_CORE, &mut out) {
            out.fields.push(f);
        }
    }
    (types, out)
}

/// A field as an overlay or a type declares it (`name`, `type`, ...).
fn field(on: Option<String>, f: &Value, origin: &'static str) -> Option<KitField> {
    Some(KitField {
        on,
        name: text(f, "name")?.to_owned(),
        type_name: text(f, "type").unwrap_or_default().to_owned(),
        description: text(f, "description").map(str::to_owned),
        required: f.get("required").and_then(Value::as_bool).unwrap_or(false),
        origin,
    })
}

/// A property of type `on` as Studio's model writes it: a `shows` relation
/// is a tab of the level `on`, another relation an edge (both go into
/// `model`), anything else a field, returned.
fn property(on: &str, p: &Value, origin: &'static str, model: &mut KitModel) -> Option<KitField> {
    let name = text(p, "name")?;
    let Some(target) = text(p, "relation") else {
        return field(Some(on.to_owned()), p, origin);
    };
    let label = text(p, "relationLabel");
    let verb = text(p, "relationType");
    if verb == Some(SHOWS) {
        model.tabs.push(KitModelTab {
            level: on.to_owned(),
            name: name.to_owned(),
            label: label.unwrap_or(name).to_owned(),
            target: target.to_owned(),
        });
    } else {
        model.relations.push(KitRelation {
            on: on.to_owned(),
            name: name.to_owned(),
            target: target.to_owned(),
            label: label.map(str::to_owned),
            verb: verb.map(str::to_owned),
            origin,
        });
    }
    None
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "strategy_manifest_tests.rs"]
mod strategy_tests;
