//! What a build plan says a build makes and needs before it starts (#1052):
//! the images an own build produces, the build secrets its Dockerfiles read
//! and whether the environment sets each, and the build setup's questions
//! and whether each is answered. Read from the build and the setup, never
//! from a secret's value: a plan says which keys are set, not what they are.

use super::build_recipe::{Part, QuestionKind};
use super::model::OwnBuild;

/// One image an own build produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanImage {
    pub app: String,
    /// Its name under the environment's registry.
    pub name: String,
    /// The repository it is built from; `None`: the project's own.
    pub repository: Option<String>,
    pub dockerfile: String,
    pub context: String,
    /// The stage of a multi-stage Dockerfile; `None`: the last.
    pub target: Option<String>,
    /// The recipe Studio generated its Dockerfile by; `None`: the repository's own.
    pub generated: Option<String>,
}

/// One configuration secret the Dockerfiles read while they build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanBuildSecret {
    /// The configuration secret's key (`NPMRC`).
    pub key: String,
    /// What reads it, `<app>.<secret id>` (`web.npmrc`).
    pub used_by: Vec<String>,
    /// The environment the build runs in sets it.
    pub set: bool,
}

/// One answer the build setup asks for before a part builds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanInput {
    /// The part of the build setup that asks.
    pub part: String,
    /// The build arg's name, or `health_path`.
    pub key: String,
    /// `build_arg` or `health_path`.
    pub kind: String,
    pub prompt: String,
    /// Answered in the build configuration.
    pub set: bool,
}

/// The images `own` produces, in its order.
pub fn plan_images(own: &OwnBuild) -> Vec<PlanImage> {
    own.components
        .iter()
        .flat_map(|c| {
            c.images.iter().map(|i| PlanImage {
                app: i.app.clone(),
                name: i.name.clone(),
                repository: c.source.clone(),
                dockerfile: i.dockerfile.clone(),
                context: i.context.clone(),
                target: i.target.clone(),
                generated: i.generated.as_ref().map(|g| g.recipe.clone()),
            })
        })
        .collect()
}

/// The configuration secrets `own`'s Dockerfiles read, by key, each `set`
/// where `is_set` says the environment sets it.
pub fn plan_build_secrets(own: &OwnBuild, is_set: impl Fn(&str) -> bool) -> Vec<PlanBuildSecret> {
    let mut by_key: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for (used_by, key) in super::build::build_secret_files(own) {
        by_key.entry(key).or_default().push(used_by);
    }
    by_key
        .into_iter()
        .map(|(key, used_by)| PlanBuildSecret {
            set: is_set(&key),
            key,
            used_by,
        })
        .collect()
}

/// The questions the included `parts` must have answered, each `set`
/// unless `open` (the setup's `(part, key)` not answered) names it.
pub fn plan_inputs(parts: &[Part], open: &[(String, String)]) -> Vec<PlanInput> {
    parts
        .iter()
        .filter(|p| p.included)
        .flat_map(|p| {
            p.questions
                .iter()
                .filter(|q| q.required && q.default.is_none())
                .map(|q| PlanInput {
                    part: p.id.clone(),
                    key: q.key.clone(),
                    kind: match q.kind {
                        QuestionKind::BuildArg => "build_arg",
                        QuestionKind::HealthPath => "health_path",
                    }
                    .to_owned(),
                    prompt: q.prompt.clone(),
                    set: !open
                        .iter()
                        .any(|(part, key)| *part == p.id && *key == q.key),
                })
        })
        .collect()
}

/// What to do before the build starts, a sentence each: every build secret
/// the environment does not set, then every question not answered.
pub fn next_steps(
    environment: &str,
    secrets: &[PlanBuildSecret],
    inputs: &[PlanInput],
) -> Vec<String> {
    let mut out: Vec<String> = secrets
        .iter()
        .filter(|s| !s.set)
        .map(|s| {
            format!(
                "Set the configuration secret {key} of the project in environment \
                 '{environment}' ({by} reads it while it builds): `config_secret_set` with key \
                 {key}, or PUT /studio-environments/v1/config-secrets/{key}; then plan again",
                key = s.key,
                by = s.used_by.join(", "),
            )
        })
        .collect();
    out.extend(inputs.iter().filter(|i| !i.set).map(|i| {
        format!(
            "Answer {key} of part {part} in the build configuration: `build_setup_configure` \
             (the part's {what}), or the Build tab's plan",
            key = i.key,
            part = i.part,
            what = if i.kind == "health_path" {
                "health_path"
            } else {
                "build_args"
            },
        )
    }));
    out
}

#[cfg(test)]
#[path = "plan_needs_tests.rs"]
mod tests;
