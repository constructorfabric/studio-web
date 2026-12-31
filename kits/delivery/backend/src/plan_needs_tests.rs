use super::*;

use crate::build_recipe::{RepoFiles, open_questions, propose, wanted};
use crate::model::{GeneratedDockerfile, OwnBuild, OwnComponent, OwnImage};

fn image(app: &str, secrets: &[(&str, &str)]) -> OwnImage {
    OwnImage {
        app: app.into(),
        name: format!("{app}-image"),
        dockerfile: "Dockerfile".into(),
        context: ".".into(),
        values: Default::default(),
        build_args: Default::default(),
        target: None,
        build_secrets: secrets
            .iter()
            .map(|(id, key)| ((*id).to_owned(), (*key).to_owned()))
            .collect(),
        generated: None,
    }
}

/// A pnpm frontend reading `npmrc` from `NPMRC`, built from a stage of
/// another repository, and an API reading the same key and one more.
fn own() -> OwnBuild {
    let mut web = image("web", &[("npmrc", "NPMRC")]);
    web.target = Some("web".into());
    let mut api = image(
        "api",
        &[("npmrc", "NPMRC"), ("nuget.config", "NUGET_CONFIG")],
    );
    api.generated = Some(GeneratedDockerfile {
        recipe: "dotnet-service".into(),
        dockerfile: "FROM scratch\n".into(),
        dockerignore: None,
        edited: false,
    });
    OwnBuild {
        components: vec![
            OwnComponent {
                source: Some("vendor/frontend".into()),
                images: vec![web],
                chart: None,
                web: None,
            },
            OwnComponent {
                source: None,
                images: vec![api],
                chart: None,
                web: None,
            },
        ],
        cache: None,
    }
}

#[test]
fn a_plan_names_each_image_with_its_dockerfile_stage_and_repository() {
    let images = plan_images(&own());
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].app, "web");
    assert_eq!(images[0].repository.as_deref(), Some("vendor/frontend"));
    assert_eq!(images[0].target.as_deref(), Some("web"));
    assert_eq!(images[0].generated, None);
    assert_eq!(images[1].repository, None);
    assert_eq!(images[1].generated.as_deref(), Some("dotnet-service"));
}

#[test]
fn a_missing_build_secret_is_said_by_key_and_gets_a_next_step() {
    let secrets = plan_build_secrets(&own(), |key| key == "NUGET_CONFIG");
    assert_eq!(
        secrets,
        [
            PlanBuildSecret {
                key: "NPMRC".into(),
                used_by: vec!["web.npmrc".into(), "api.npmrc".into()],
                set: false,
            },
            PlanBuildSecret {
                key: "NUGET_CONFIG".into(),
                used_by: vec!["api.nuget.config".into()],
                set: true,
            },
        ]
    );
    let steps = next_steps("dev", &secrets, &[]);
    assert_eq!(steps.len(), 1, "only the secret not set: {steps:?}");
    assert!(steps[0].contains("NPMRC"));
    assert!(steps[0].contains("'dev'"));
    assert!(steps[0].contains("config_secret_set"));
    assert!(!steps[0].contains("NUGET_CONFIG"));
}

#[test]
fn every_set_build_secret_leaves_nothing_to_do() {
    let secrets = plan_build_secrets(&own(), |_| true);
    assert!(secrets.iter().all(|s| s.set));
    assert!(next_steps("dev", &secrets, &[]).is_empty());
}

#[test]
fn a_build_without_build_secrets_needs_none() {
    let mut o = own();
    for c in &mut o.components {
        for i in &mut c.images {
            i.build_secrets.clear();
        }
    }
    assert!(plan_build_secrets(&o, |_| false).is_empty());
}

/// A .NET web project with no health check: its part asks for the path.
fn service_without_health() -> RepoFiles {
    let files = [
        ("Acme.Orders.sln", ""),
        (
            "src/Acme.Orders.Api/Acme.Orders.Api.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
        ),
    ];
    let paths: Vec<String> = files.iter().map(|(p, _)| (*p).to_owned()).collect();
    let want = wanted(&paths);
    RepoFiles {
        source: None,
        full_path: "acme/orders".into(),
        texts: files
            .iter()
            .filter(|(p, _)| want.iter().any(|w| w == p))
            .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
            .collect(),
        paths,
    }
}

#[test]
fn an_open_question_is_an_input_not_set_and_an_answered_one_is_set() {
    let proposal = propose(&[service_without_health()]);
    let parts = proposal.parts;
    let open = open_questions(&parts, &Default::default());
    assert_eq!(open.len(), 1, "{open:?}");
    let inputs = plan_inputs(&parts, &open);
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].key, "health_path");
    assert_eq!(inputs[0].kind, "health_path");
    assert!(!inputs[0].set);
    let steps = next_steps("dev", &[], &inputs);
    assert_eq!(steps.len(), 1);
    assert!(steps[0].contains("build_setup_configure"));
    // Answered: the same input, set, and nothing to do.
    let answered = plan_inputs(&parts, &[]);
    assert!(answered[0].set);
    assert!(next_steps("dev", &[], &answered).is_empty());
}
