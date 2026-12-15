#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::scan::*;

#[test]
fn the_files_that_matter_are_classified_and_build_output_is_not() {
    assert_eq!(classify("package.json"), Some(Role::Manifest(Eco::Node)));
    assert_eq!(
        classify("services/api/Cargo.toml"),
        Some(Role::Manifest(Eco::Rust))
    );
    assert_eq!(classify("svc/go.mod"), Some(Role::Manifest(Eco::Go)));
    assert_eq!(
        classify("src/Api/Api.csproj"),
        Some(Role::Manifest(Eco::Dotnet))
    );
    assert_eq!(classify("apps/web/Dockerfile"), Some(Role::Dockerfile));
    assert_eq!(classify("docker/api.Dockerfile"), Some(Role::Dockerfile));
    assert_eq!(classify("Dockerfile.prod"), Some(Role::Dockerfile));
    assert_eq!(classify("deploy/helm/web/Chart.yaml"), Some(Role::Chart));
    assert_eq!(
        classify("deploy/helm/web/values-prod.yaml"),
        Some(Role::Values)
    );
    assert_eq!(
        classify(".github/workflows/release.yml"),
        Some(Role::Pipeline("GitHub Actions"))
    );
    assert_eq!(
        classify(".gitlab-ci.yml"),
        Some(Role::Pipeline("GitLab CI"))
    );
    assert_eq!(classify("ci/Jenkinsfile"), Some(Role::Pipeline("Jenkins")));
    assert_eq!(classify("docker-compose.yml"), Some(Role::Compose));
    assert_eq!(classify("local/compose.dev.yaml"), Some(Role::Compose));
    assert_eq!(classify("README.md"), Some(Role::Readme));
    assert_eq!(classify("docs/README.md"), Some(Role::Readme));
    assert_eq!(classify("apps/web/README.md"), None);
    assert_eq!(classify("docs/index.md"), Some(Role::Doc));
    assert_eq!(classify("gears/x/gear.toml"), Some(Role::Gear));
    assert_eq!(classify("node_modules/react/package.json"), None);
    assert_eq!(classify("apps/web/dist/package.json"), None);
    assert_eq!(classify("crates/x/target/Cargo.toml"), None);
    assert_eq!(classify("src/main.rs"), None);
}

#[test]
fn a_path_is_joined_and_never_leaves_the_repository() {
    assert_eq!(
        join("services/api", "../common").as_deref(),
        Some("services/common")
    );
    assert_eq!(join("", "./apps/web").as_deref(), Some("apps/web"));
    assert_eq!(join("src/Api", "..\\Lib").as_deref(), Some("src/Lib"));
    assert_eq!(join("a", "/b/c").as_deref(), Some("b/c"));
    assert_eq!(join("", ".."), None);
}

#[test]
fn a_package_json_gives_its_name_dependencies_workspace_and_build() {
    let p = package_json(
        r#"{"name":"@acme/web","private":true,
            "scripts":{"dev":"vite","build":"vite build"},
            "dependencies":{"react":"19","@acme/ui":"workspace:*"},
            "devDependencies":{"typescript":"5"}}"#,
    )
    .unwrap();
    assert_eq!(p.name.as_deref(), Some("@acme/web"));
    let mut deps: Vec<&str> = p.deps.iter().map(|d| d.name.as_str()).collect();
    deps.sort_unstable();
    assert_eq!(deps, ["@acme/ui", "react", "typescript"]);
    assert!(p.runnable);
    assert_eq!(p.build_script.as_deref(), Some("vite build"));
    assert_eq!(p.workspace, None);
    assert_eq!(stack_of(&p.deps), ["React"]);

    let root = package_json(r#"{"private":true,"workspaces":{"packages":["apps/*"]}}"#).unwrap();
    assert_eq!(root.workspace, Some(vec!["apps/*".to_owned()]));
    assert!(package_json("not json").is_none());
}

#[test]
fn a_cargo_manifest_gives_renamed_and_path_dependencies() {
    let p = cargo_toml(
        r#"
[package]
name = "orders"

[dependencies]
axum = "0.8"
common = { path = "../common", package = "acme-common" }

[target.'cfg(unix)'.dependencies]
nix = "0.29"

[dev-dependencies]
tokio = { version = "1" }
"#,
        true,
    )
    .unwrap();
    assert_eq!(p.name.as_deref(), Some("orders"));
    assert!(p.runnable);
    assert!(p.workspace.is_none());
    let common = p.deps.iter().find(|d| d.name == "acme-common").unwrap();
    assert_eq!(common.path.as_deref(), Some("../common"));
    for name in ["axum", "nix", "tokio"] {
        assert!(p.deps.iter().any(|d| d.name == name), "{name}");
    }
    let ws = cargo_toml("[workspace]\nmembers = [\"a\", \"b\"]\n", false).unwrap();
    assert_eq!(ws.workspace, Some(vec!["a".to_owned(), "b".to_owned()]));
    assert_eq!(ws.name, None);
}

#[test]
fn a_go_module_gives_its_requires_and_local_replaces() {
    let p = go_mod(
        "module github.com/acme/billing\n\ngo 1.23\n\nrequire (\n\tgithub.com/gin-gonic/gin v1.10.0 // indirect\n\tgithub.com/acme/common v0.0.0\n)\n\nreplace github.com/acme/common => ../common\n",
        true,
    )
    .unwrap();
    assert_eq!(p.name.as_deref(), Some("github.com/acme/billing"));
    assert_eq!(p.deps.len(), 2);
    assert_eq!(p.deps[1].path.as_deref(), Some("../common"));
    assert_eq!(stack_of(&p.deps), ["Gin"]);
}

#[test]
fn python_java_and_dotnet_manifests_are_read() {
    let py = pyproject(
        "[project]\nname = \"acme-ml\"\ndependencies = [\"fastapi[all]>=0.110\", \"acme_common\"]\n[project.scripts]\nml = \"acme.cli:main\"\n",
    )
    .unwrap();
    assert_eq!(py.name.as_deref(), Some("acme-ml"));
    assert_eq!(
        py.deps.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
        ["fastapi", "acme_common"]
    );
    assert!(py.runnable);
    assert_eq!(
        requirements("# x\nflask==3\n-r base.txt\n").deps[0].name,
        "flask"
    );
    assert_eq!(
        setup_py("setup(name='legacy', version='1')")
            .name
            .as_deref(),
        Some("legacy")
    );

    let pom = pom_xml(
        "<project><parent><artifactId>acme-parent</artifactId></parent><artifactId>orders</artifactId>\
         <dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId></dependency>\
         <dependency><artifactId>acme-common</artifactId></dependency></dependencies></project>",
    );
    assert_eq!(pom.name.as_deref(), Some("orders"));
    assert_eq!(pom.deps.len(), 2);
    assert_eq!(stack_of(&pom.deps), ["Spring Boot"]);

    let gradle = gradle("dependencies { implementation(project(\":libs:core\")) }");
    assert_eq!(gradle.deps[0].name, "core");
    assert_eq!(gradle.deps[0].path.as_deref(), Some("/libs/core"));

    let cs = dotnet_project(
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><ItemGroup>
           <PackageReference Include="Serilog" Version="3" />
           <ProjectReference Include="..\Acme.Core\Acme.Core.csproj" /></ItemGroup></Project>"#,
        "Acme.Api",
    );
    assert_eq!(cs.name.as_deref(), Some("Acme.Api"));
    assert!(cs.runnable);
    assert_eq!(cs.deps[1].name, "Acme.Core");
    assert_eq!(cs.deps[1].path.as_deref(), Some("../Acme.Core"));
}

#[test]
fn a_dockerfile_gives_its_bases_but_not_its_own_stages() {
    let d = dockerfile(
        "ARG BASE=debian\nFROM --platform=$BUILDPLATFORM node:20 AS build\nRUN npm ci\nFROM build AS test\nFROM ${BASE}\nFROM nginx:1.27\nCOPY --from=build /app/dist /usr/share/nginx/html\nEXPOSE 80\n",
    );
    assert_eq!(d.bases, ["node:20", "nginx:1.27"]);
    assert_eq!(d.ports, ["80"]);
    assert_eq!(image_name("ghcr.io/acme/web:1.2@sha256:abc"), "web");
    assert_eq!(image_name("localhost:5000/api"), "api");
    assert_eq!(image_name("Orders"), "orders");
}

#[test]
fn a_chart_and_its_values_give_name_dependencies_images_and_environments() {
    let c = chart(
        "apiVersion: v2\nname: shop\ndescription: The shop\ndependencies:\n  - name: postgresql\n    repository: oci://registry/charts\n  - name: web\n    repository: file://../web\n",
    );
    assert_eq!(c.name.as_deref(), Some("shop"));
    assert_eq!(c.description.as_deref(), Some("The shop"));
    assert_eq!(
        c.dependencies[1],
        ("web".to_owned(), "file://../web".to_owned())
    );
    assert_eq!(
        values_images(
            "image:\n  registry: ghcr.io\n  repository: acme/web\nworker:\n  image: acme/worker:2\nsidecar:\n  image:\n    repository: \"\"\n"
        ),
        ["ghcr.io/acme/web", "acme/worker:2"]
    );
    assert_eq!(
        values_environment("values-prod.yaml").as_deref(),
        Some("prod")
    );
    assert_eq!(
        values_environment("values.staging.yml").as_deref(),
        Some("staging")
    );
    assert_eq!(
        values_environment("values-dev.example.yaml").as_deref(),
        Some("dev")
    );
    assert_eq!(values_environment("values.yaml"), None);
    assert_eq!(values_environment("values.example.yaml"), None);
}

#[test]
fn a_pipeline_names_the_environments_its_jobs_deploy_to() {
    let gh = pipeline(
        "name: Release\non: push\njobs:\n  build: {runs-on: ubuntu-latest}\n  stage:\n    environment: staging\n  prod:\n    environment:\n      name: production\n      url: https://x\n  preview:\n    environment: ${{ inputs.env }}\n",
    );
    assert_eq!(gh.name.as_deref(), Some("Release"));
    assert_eq!(gh.environments, ["staging", "production"]);
    let gl = pipeline(
        "stages: [deploy]\ndeploy_review:\n  environment:\n    name: review/$CI_COMMIT_REF\ndeploy_prod:\n  environment: prod\n",
    );
    assert_eq!(gl.environments, ["prod"]);
}

#[test]
fn a_compose_file_gives_its_services_contexts_images_and_dependencies() {
    let s = compose(
        "services:\n  api:\n    build: ./services/api\n    depends_on: [db]\n  web:\n    build:\n      context: apps/web\n      dockerfile: Dockerfile\n    image: acme/web\n    depends_on:\n      api:\n        condition: service_started\n  db:\n    image: postgres:17\n",
    );
    assert_eq!(s.len(), 3);
    assert_eq!(s[0].context.as_deref(), Some("./services/api"));
    assert_eq!(s[0].depends_on, ["db"]);
    assert_eq!(s[1].context.as_deref(), Some("apps/web"));
    assert_eq!(s[1].depends_on, ["api"]);
    assert_eq!(s[2].image.as_deref(), Some("postgres:17"));
}

#[test]
fn a_path_is_mentioned_only_as_a_path_of_its_own() {
    assert!(mentions(
        "docker build -f apps/web/Dockerfile .",
        "apps/web/Dockerfile"
    ));
    assert!(mentions("context: ./apps/web\n", "apps/web"));
    assert!(mentions("  working-directory: apps/web", "apps/web"));
    assert!(mentions("paths: ['apps/web/**']", "apps/web"));
    assert!(!mentions("context: other/apps/web", "apps/web"));
    assert!(!mentions("cd apps/webhooks", "apps/web"));
    assert!(!mentions("anything", "."));
    assert!(builds_image("uses: docker/build-push-action@v6"));
    assert!(!builds_image("run: cargo test"));
}

#[test]
fn a_readme_gives_its_title_and_first_paragraph_without_markdown() {
    let (title, text) = readme(
        "<!-- banner -->\n# Acme **Shop**\n\n[![CI](https://x/badge.svg)](https://x)\n\nAcme Shop is an [online store](https://acme.example):\na `storefront` and an API.\n\n## Build\n\nRun it.\n",
    );
    assert_eq!(title.as_deref(), Some("Acme Shop"));
    assert_eq!(
        text.as_deref(),
        Some("Acme Shop is an online store: a storefront and an API.")
    );
    let (title, text) = readme("Legacy\n======\n\nA legacy system.\n");
    assert_eq!(title.as_deref(), Some("Legacy"));
    assert_eq!(text.as_deref(), Some("A legacy system."));
    assert_eq!(
        readme("# Only a title\n"),
        (Some("Only a title".to_owned()), None)
    );
    assert_eq!(cut("one two three", 9), "one two…");
}
