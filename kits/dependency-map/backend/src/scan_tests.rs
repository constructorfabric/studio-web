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
    assert_eq!(classify("apps/web/README.md"), Some(Role::Readme));
    assert_eq!(classify("apps/web/readme-notes.txt"), None);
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

#[test]
fn workspace_solution_settings_env_docs_and_pipeline_parts_are_classified() {
    assert_eq!(classify("pnpm-workspace.yaml"), Some(Role::Workspace));
    assert_eq!(classify("turbo.json"), Some(Role::Workspace));
    assert_eq!(classify("Backend.slnx"), Some(Role::Solution));
    assert_eq!(classify("src/Shop.sln"), Some(Role::Solution));
    assert_eq!(
        classify("services/Orders/Api/appsettings.json"),
        Some(Role::Settings)
    );
    assert_eq!(classify("appsettings.Development.json"), None);
    assert_eq!(classify(".env"), Some(Role::Env));
    assert_eq!(classify("local/.env.example"), Some(Role::Env));
    assert_eq!(
        classify("documentation/architecture/DESIGN.md"),
        Some(Role::Doc)
    );
    assert_eq!(classify("docs/adr/0001-x.md"), None);
    assert_eq!(
        classify(".gitlab-ci-release.yml"),
        Some(Role::Pipeline("GitLab CI"))
    );
    assert!(is_test_dir("tests/Orders.Tests"));
    assert!(is_test_dir("services/Orders.Tests.Unit"));
    assert!(is_test_dir("apps/web-e2e"));
    assert!(!is_test_dir("services/contest"));
    assert!(!is_test_dir("apps/web"));
}

#[test]
fn manifests_say_what_they_are_and_whether_they_are_tests() {
    let p = package_json(r#"{"name":"@acme/kit","private":true,"description":"Shared UI kit"}"#)
        .unwrap();
    assert!(p.private);
    assert_eq!(p.description.as_deref(), Some("Shared UI kit"));
    let web = dotnet_project(
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><Description>Orders API</Description></PropertyGroup></Project>"#,
        "Api",
    );
    assert_eq!(web.sdk, Some("ASP.NET Core"));
    assert_eq!(web.description.as_deref(), Some("Orders API"));
    assert!(web.runnable && !web.test);
    let worker = dotnet_project(
        r#"<Project Sdk="Microsoft.NET.Sdk.Worker"></Project>"#,
        "Jobs",
    );
    assert_eq!(worker.sdk, Some("Worker"));
    let test = dotnet_project(
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk" Version="17" /></ItemGroup></Project>"#,
        "Orders.Tests",
    );
    assert!(test.test);
    let go = go_mod(
        "module example.com/accounts\nrequire (\n\tgithub.com/jackc/pgx/v5 v5.7.0\n\tgithub.com/go-sql-driver/mysql v1.8.0 // indirect\n)\n",
        true,
    )
    .unwrap();
    assert!(!go.deps[0].indirect);
    assert!(go.deps[1].indirect);
}

#[test]
fn a_multi_target_dockerfile_names_each_image_and_the_directory_it_is_built_in() {
    let d = dockerfile(
        "FROM mcr.example/dotnet/aspnet:10 AS base\nWORKDIR /app\n\
         FROM mcr.example/dotnet/sdk:10 AS build\nWORKDIR /src\nCOPY . .\nRUN dotnet build\n\
         FROM build AS publish-orders\nWORKDIR /src/services/Orders/Api\nRUN dotnet publish -o /out\n\
         FROM base AS orders-api\nCOPY --from=publish-orders /out .\n\
         FROM build AS publish-billing\nWORKDIR /src/services/Billing/Api\nRUN dotnet publish -o /out\n\
         FROM base AS billing-api\nCOPY --from=publish-billing /out .\n",
    );
    assert_eq!(
        d.bases,
        ["mcr.example/dotnet/aspnet:10", "mcr.example/dotnet/sdk:10"]
    );
    assert_eq!(
        d.targets,
        [
            DockerTarget {
                name: "orders-api".into(),
                workdir: Some("/src/services/Orders/Api".into())
            },
            DockerTarget {
                name: "billing-api".into(),
                workdir: Some("/src/services/Billing/Api".into())
            },
        ]
    );
    // One final stage: no targets.
    assert!(
        dockerfile("FROM node:20 AS build\nRUN npm ci\nFROM nginx\nCOPY --from=build /a /b\n")
            .targets
            .is_empty()
    );
}

#[test]
fn a_gitlab_pipeline_gives_its_includes_stages_gates_and_triggers() {
    let p = pipeline(
        "include:\n\
         \x20 - /.gitlab/stages/apps.yml\n\
         \x20 - local: .gitlab-ci-release.yml\n\
         \x20   inputs:\n\
         \x20     environment: stage\n\
         \x20 - component: $CI_SERVER_FQDN/acme/ci/build-deploy-web@2\n\
         \x20   inputs:\n\
         \x20     app_path: apps/portal\n\
         \x20     paths: [a, b]\n\
         \x20 - project: acme/ci\n\
         \x20   ref: v1.2\n\
         \x20   file: [/templates/a.yml, /templates/b.yml]\n\
         \x20 - template: Security/SAST.gitlab-ci.yml\n\
         stages: [build, deploy-dev, deploy-prod]\n\
         .hidden:\n  script: [echo]\n\
         build:\n  stage: build\n\
         deploy-dev:\n  stage: deploy-dev\n\
         deploy-prod:\n  stage: deploy-prod\n  environment:\n    name: prod\n  rules:\n    - if: $CI_COMMIT_TAG\n      when: manual\n\
         promote:\n  stage: deploy\n  trigger:\n    project: acme/gitops\n",
    );
    assert_eq!(p.stages, ["build", "deploy-dev", "deploy-prod"]);
    assert_eq!(p.jobs, 4);
    assert_eq!(p.environments, ["dev", "prod", "stage"]);
    assert_eq!(p.manual, ["prod"]);
    assert_eq!(p.triggers, ["acme/gitops"]);
    let kinds: Vec<(&str, String)> = p.includes.iter().map(|i| (i.kind, i.label())).collect();
    assert_eq!(
        kinds,
        [
            ("local", ".gitlab/stages/apps.yml".to_owned()),
            ("local", ".gitlab-ci-release.yml".to_owned()),
            ("component", "acme/ci/build-deploy-web@2".to_owned()),
            ("project", "acme/ci:templates/a.yml@v1.2".to_owned()),
            ("project", "acme/ci:templates/b.yml@v1.2".to_owned()),
            ("template", "Security/SAST.gitlab-ci.yml".to_owned()),
        ]
    );
    assert_eq!(
        p.includes[2].inputs,
        [
            ("app_path".to_owned(), "apps/portal".to_owned()),
            ("paths".to_owned(), "a, b".to_owned())
        ]
    );
    // A file with a `spec:` header is two documents; `<<:` merges.
    let t = pipeline(
        "spec:\n  inputs:\n    environment:\n---\n.base: &base\n  stage: deploy-test\ndeploy:\n  <<: *base\n  script: [x]\n",
    );
    assert_eq!(t.environments, ["test"]);
    assert_eq!(t.jobs, 1);
    // GitHub: a reusable workflow is an include.
    let gh = pipeline(
        "jobs:\n  ship:\n    uses: acme/workflows/.github/workflows/deploy.yml@v3\n    with:\n      service: api\n",
    );
    assert_eq!(gh.includes[0].kind, "workflow");
    assert_eq!(
        gh.includes[0].label(),
        "acme/workflows/.github/workflows/deploy.yml@v3"
    );
    assert_eq!(stage_environment("promote_prod").as_deref(), Some("prod"));
    assert_eq!(stage_environment("deploy-docs"), None);
    assert_eq!(stage_environment("deploy"), None);
    assert!(ci_delivers("acme/ci/build-deploy-web"));
    assert!(ci_delivers("acme/ci:templates/helm-publish.yml"));
    assert!(!ci_delivers("acme/ci/helm-validate"));
    assert!(!ci_delivers("acme/ci/web-tests"));
}

#[test]
fn infrastructure_is_read_from_clients_images_settings_and_env() {
    for (dep, id) in [
        ("Npgsql.EntityFrameworkCore.PostgreSQL", "postgresql"),
        ("github.com/jackc/pgx/v5", "postgresql"),
        ("Confluent.Kafka", "kafka"),
        ("StackExchange.Redis", "redis"),
        ("RabbitMQ.Client", "rabbitmq"),
        ("@aws-sdk/client-s3", "s3"),
        ("mongoose", "mongodb"),
    ] {
        assert_eq!(infra_of_dependency(dep), Some(id), "{dep}");
    }
    assert_eq!(
        infra_of_dependency("Serilog.Formatting.Elasticsearch"),
        None
    );
    assert_eq!(infra_of_dependency("react"), None);
    assert_eq!(infra_of_image("postgres:16"), Some("postgresql"));
    assert_eq!(infra_of_image("bitnami/kafka:3"), Some("kafka"));
    assert_eq!(
        infra_of_image("registry.example/mirror/minio:latest"),
        Some("s3")
    );
    assert_eq!(infra_of_image("provectuslabs/kafka-ui"), None);
    assert_eq!(infra_label("s3"), "S3 / MinIO");
    assert_eq!(
        settings_infra(
            r#"{"ConnectionStrings":{"Main":"Host=db;Database=orders"},"Redis":{"Host":"cache"},"Logging":{}}"#
        ),
        ["postgresql", "redis"]
    );
    let vars = env_file(
        "# local\nexport KAFKA_BROKERS=kafka:9092\nPREFIX=${PREFIX:-registry.example/acme/}\nTAG=\":1\"\nIMAGE=${PREFIX}orders${TAG}\n",
    );
    assert_eq!(vars["PREFIX"], "registry.example/acme/");
    assert_eq!(env_infra(&vars), ["kafka"]);
    assert_eq!(expand("${IMAGE}", &vars), "registry.example/acme/orders:1");
    assert_eq!(expand("${MISSING:-x}/$TAG", &vars), "x/:1");
    assert_eq!(expand("${MISSING}", &vars), "${MISSING}");
}

#[test]
fn a_document_gives_its_first_paragraph_of_prose() {
    assert_eq!(
        prose(
            "---\ntype: design\n---\n# Design\n\n- [ ] `p1` - **ID**: x\n\n## Overview\n\nShop is a set of micro-frontends and services, deployed together to one cluster.\n"
        )
        .as_deref(),
        Some("Shop is a set of micro-frontends and services, deployed together to one cluster.")
    );
    assert_eq!(prose("# Title\n\nShort.\n"), None);
}

#[test]
fn an_api_is_named_by_its_prefix_in_paths_urls_and_literals() {
    assert_eq!(
        api_prefix("/api/orders/v1/items").as_deref(),
        Some("/api/orders")
    );
    assert_eq!(
        api_prefix("https://host:8080/api/orders/").as_deref(),
        Some("/api/orders")
    );
    assert_eq!(
        api_prefix("${BASE}/api/orders/${id}").as_deref(),
        Some("/api/orders")
    );
    assert_eq!(
        api_prefix("api/orders/swagger").as_deref(),
        Some("/api/orders")
    );
    assert_eq!(api_prefix("/orders/api/v1").as_deref(), Some("/orders/api"));
    assert_eq!(api_prefix("/api/v1/items"), None);
    assert_eq!(api_prefix("/static/app.js"), None);
    assert_eq!(api_name("/api/orders"), "orders");
    assert_eq!(api_name("/orders/api"), "orders");
    assert_eq!(
        called_prefixes(
            "const a = '/api/orders/v1';\nconst b = `${base}/api/billing/${id}`;\nimport x from '@/api/orders/x';\nconst c = \"text/plain\";\nconst d = 'https://cdn.example/api/orders/v2';\n"
        ),
        ["/api/orders", "/api/billing"]
    );
    assert_eq!(
        env_called_prefixes("VITE_API_URL=https://host/api/search\nVITE_TITLE=Shop\n"),
        ["/api/search"]
    );
    assert_eq!(
        launch_prefixes(
            r#"{"profiles":{"a":{"launchUrl":"api/orders/swagger"},"b":{"launchUrl":"swagger"}}}"#
        ),
        ["/api/orders"]
    );
    assert_eq!(
        openapi_prefixes(
            "openapi: 3.0.0\nservers:\n  - url: https://x.test/api/accounts/v1\n    description: dev\n  - url: '/api/accounts-admin'\npaths:\n  /users: {}\n"
        ),
        ["/api/accounts", "/api/accounts-admin"]
    );
    assert_eq!(
        openapi_prefixes("swagger: '2.0'\nbasePath: /api/legacy\n"),
        ["/api/legacy"]
    );
    assert_eq!(
        values_routes(
            "orders:\n  image:\n    repository: registry.example/orders-api\n  ingress:\n    hosts:\n      - paths:\n          - path: /api/orders\n          - path: /api/orders/health\nprobe:\n  path: /api/ready\n"
        ),
        [(
            Some("registry.example/orders-api".to_owned()),
            "/api/orders".to_owned()
        )]
    );
    assert_eq!(name_stem("OrdersApi"), "orders");
    assert_eq!(name_stem("orders-api"), "orders");
    assert_eq!(name_stem("example.com/acme/orders-service"), "orders");
    assert_eq!(name_stem("km-handlers"), "kmhandlers");
    assert_eq!(
        classify("services/Orders/Api/Properties/launchSettings.json"),
        Some(Role::LaunchSettings)
    );
    assert_eq!(classify("api/openapi.yaml"), Some(Role::OpenApi));
    assert_eq!(
        call_source_rank("apps/web/src/api/orders.endpoints.ts"),
        Some(0)
    );
    assert_eq!(
        call_source_rank("apps/web/src/api/orders.endpoints.test.ts"),
        None
    );
    assert_eq!(call_source_rank("apps/web/src/__mocks__/api.ts"), None);
    assert_eq!(call_source_rank("apps/web/src/components/Cart.vue"), None);
}
