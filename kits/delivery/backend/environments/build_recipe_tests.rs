use super::*;

use std::path::PathBuf;

/// A repository from `(path, text)` pairs: every path listed, the texts
/// [`wanted`] names kept, as the service reads them.
fn repo(source: Option<&str>, full_path: &str, files: &[(&str, &str)]) -> RepoFiles {
    let paths: Vec<String> = files.iter().map(|(p, _)| (*p).to_owned()).collect();
    let want = wanted(&paths);
    let texts = files
        .iter()
        .filter(|(p, _)| want.iter().any(|w| w == p))
        .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
        .collect();
    RepoFiles {
        source: source.map(str::to_owned),
        full_path: full_path.to_owned(),
        paths,
        texts,
    }
}

/// `testdata/build_recipe/<name>`: compared with `actual`; written instead
/// when `STUDIO_UPDATE_GOLDEN=1`.
fn golden(name: &str, actual: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../kits/delivery/backend/environments/testdata/build_recipe")
        .join(name);
    if std::env::var("STUDIO_UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| {
            panic!(
                "no golden {}: run with STUDIO_UPDATE_GOLDEN=1",
                path.display()
            )
        })
        .replace("\r\n", "\n");
    assert_eq!(actual, expected, "{name} differs from its golden");
}

const VITE_APP: &str = "import { defineConfig } from 'vite';\nexport default defineConfig({});\n";

fn app_package(name: &str, extra_scripts: &str) -> String {
    format!(
        r#"{{ "name": "@acme/{name}", "private": true,
  "scripts": {{ "dev": "vite", "build": "vite build"{extra_scripts} }},
  "dependencies": {{ "@acme/ui": "workspace:*" }},
  "devDependencies": {{ "vite": "^6.0.0" }} }}"#
    )
}

/// A pnpm 10 + Turbo workspace of four Vite apps and a Vite library, no
/// Dockerfile, packages from a private registry.
fn storefront() -> RepoFiles {
    let admin = app_package("admin", "");
    let shop = app_package("shop", "");
    let checkout = app_package("checkout", "");
    let account = app_package(
        "account",
        r#", "build:playground": "vite build --mode playground""#,
    );
    repo(
        None,
        "acme/storefront",
        &[
            (
                "package.json",
                r#"{ "name": "storefront", "private": true, "packageManager": "pnpm@10.30.2",
                     "engines": { "node": ">=24.22.2" },
                     "devDependencies": { "turbo": "^2.5.0" } }"#,
            ),
            (
                "pnpm-workspace.yaml",
                "packages:\n  - apps/*\n  - packages/*\n",
            ),
            ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
            (
                "turbo.json",
                r#"{ "tasks": { "build": { "dependsOn": ["^build"] } } }"#,
            ),
            (".nvmrc", "24.22.2\n"),
            (".npmrc", "@acme:registry=https://npm.acme.example/\n"),
            ("apps/admin/package.json", &admin),
            (
                "apps/admin/vite.config.ts",
                "export default defineConfig({ build: { outDir: 'build/admin' } });\n",
            ),
            ("apps/shop/package.json", &shop),
            ("apps/shop/vite.config.ts", VITE_APP),
            ("apps/shop/.env.example", "VITE_API_URL=\n"),
            ("apps/shop/.env", "VITE_TITLE=Shop\n"),
            ("apps/checkout/package.json", &checkout),
            (
                "apps/checkout/vite.config.ts",
                "export default defineConfig({ define: { v: process.env.APP_RELEASE } });\n",
            ),
            ("apps/account/package.json", &account),
            ("apps/account/vite.config.ts", VITE_APP),
            (
                "packages/ui/package.json",
                r#"{ "name": "@acme/ui", "scripts": { "build": "vite build" }, "devDependencies": { "vite": "^6" } }"#,
            ),
            (
                "packages/ui/vite.config.ts",
                "export default defineConfig({ build: { lib: { entry: 'src/index.ts' } } });\n",
            ),
            ("apps/shop/e2e/package.json", r#"{ "name": "shop-e2e" }"#),
        ],
    )
}

#[test]
fn a_pnpm_turbo_workspace_of_four_vite_apps_is_four_static_web_parts() {
    let parts = detect(&storefront());
    let dirs: Vec<&str> = parts.iter().map(|p| p.dir.as_str()).collect();
    // The library (build.lib), the workspace root and the e2e folder are not parts.
    assert_eq!(
        dirs,
        ["apps/account", "apps/admin", "apps/checkout", "apps/shop"]
    );
    for p in &parts {
        assert_eq!(p.recipe, Recipe::StaticWeb);
        assert!(p.supported);
        assert_eq!(p.confidence, Confidence::High, "{:?}", p.notes);
        let i = p.image.as_ref().unwrap();
        assert_eq!(i.context, ".");
        assert_eq!(i.dockerfile, format!("{}/Dockerfile", p.dir));
        let g = i.generated.as_ref().unwrap();
        assert_eq!(g.recipe, "static-web");
        assert!(g.dockerfile.contains("ARG NODE_VERSION=24.22.2"));
        assert!(
            g.dockerfile
                .contains("corepack prepare pnpm@10.30.2 --activate")
        );
        assert!(g.dockerfile.contains("pnpm install --frozen-lockfile"));
        assert!(g.dockerfile.contains(&format!(
            "pnpm exec turbo run build --filter=@acme/{}",
            i.name
        )));
        // A COPY --chmod would make the folders it creates unreadable to
        // nginx's uid.
        assert!(!g.dockerfile.contains("--chmod"), "{}", g.dockerfile);
        let w = p.web.as_ref().unwrap();
        assert_eq!(
            (w.port, w.health_path.as_str(), w.run_as_user),
            (8080, "/healthz", Some(101))
        );
        assert!(p.evidence.iter().any(|e| e.path == ".npmrc"));
        assert!(p.notes.iter().any(|n| n.contains("private registry")));
    }
    let by = |d: &str| parts.iter().find(|p| p.dir == d).unwrap();
    // Vite's build.outDir is read.
    let admin = by("apps/admin").image.clone().unwrap().generated.unwrap();
    assert!(
        admin
            .dockerfile
            .contains("/src/apps/admin/build/admin /usr/share/nginx/html")
    );
    // An .env.example key without a value is asked; an .env with one is not.
    let shop = by("apps/shop");
    let keys: Vec<&str> = shop.questions.iter().map(|q| q.key.as_str()).collect();
    assert_eq!(keys, ["VITE_API_URL"]);
    assert!(!shop.questions[0].required);
    // What a Vite config reads from the environment is asked too.
    let checkout = by("apps/checkout");
    assert_eq!(checkout.questions[0].key, "APP_RELEASE");
    // Extra build scripts are named, not run.
    assert!(
        by("apps/account")
            .notes
            .iter()
            .any(|n| n.contains("build:playground"))
    );
    golden(
        "storefront-shop.Dockerfile",
        &shop
            .image
            .as_ref()
            .unwrap()
            .generated
            .as_ref()
            .unwrap()
            .dockerfile,
    );
}

#[test]
fn the_workspace_becomes_one_component_per_app_on_studios_chart() {
    let p = propose(&[storefront()]);
    let b = p.build.clone().expect("a build");
    assert_eq!(b.components.len(), 4);
    assert!(
        b.components
            .iter()
            .all(|c| c.source.is_none() && c.chart.is_none())
    );
    // What is proposed passes the checks a save does, the home repository
    // four times included.
    let checked = super::super::model::checked_own_build(b.clone()).unwrap();
    super::super::model::check_own_sources(
        &checked,
        &["acme/storefront".to_owned()],
        Some("acme/storefront"),
    )
    .unwrap();
    // And survives the wire.
    let back: OwnBuild = serde_json::from_value(serde_json::to_value(&b).unwrap()).unwrap();
    assert_eq!(back, b);
}

/// A .NET repository: a web API with health checks, a class library and
/// a test project, no Dockerfile.
fn orders() -> RepoFiles {
    repo(
        Some("acme/orders"),
        "acme/orders",
        &[
            ("Acme.Orders.sln", ""),
            ("nuget.config", "<configuration/>"),
            (
                "src/Acme.Orders.Api/Acme.Orders.Api.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup><TargetFramework>net8.0</TargetFramework><AssemblyName>Acme.Orders.Api</AssemblyName></PropertyGroup>
</Project>"#,
            ),
            (
                "src/Acme.Orders.Api/Program.cs",
                "var app = builder.Build();\napp.MapHealthChecks(\"/health\");\napp.Run();\n",
            ),
            (
                "src/Acme.Orders.Domain/Acme.Orders.Domain.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
            ),
            (
                "tests/Acme.Orders.Tests/Acme.Orders.Tests.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk.Web"><ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk" /></ItemGroup></Project>"#,
            ),
        ],
    )
}

#[test]
fn a_dotnet_web_project_is_a_dotnet_service_published_onto_aspnet() {
    let parts = detect(&orders());
    assert_eq!(parts.len(), 1, "{parts:?}");
    let p = &parts[0];
    assert_eq!(p.recipe, Recipe::DotnetService);
    assert_eq!(p.dir, "src/Acme.Orders.Api");
    assert_eq!(p.source.as_deref(), Some("acme/orders"));
    assert_eq!(p.confidence, Confidence::High);
    assert!(
        p.questions.is_empty(),
        "MapHealthChecks answers the health path"
    );
    let w = p.web.as_ref().unwrap();
    assert_eq!(
        (w.port, w.health_path.as_str(), w.run_as_user),
        (8080, "/health", Some(1654))
    );
    let i = p.image.as_ref().unwrap();
    assert_eq!(i.name, "acme-orders-api");
    let g = i.generated.as_ref().unwrap();
    assert!(!g.dockerfile.contains("--chmod"));
    golden("orders-api.Dockerfile", &g.dockerfile);
    assert!(p.notes.iter().any(|n| n.contains("nuget.config")));
}

#[test]
fn a_dotnet_service_without_a_health_check_asks_for_its_path() {
    let mut r = orders();
    r.texts.remove("src/Acme.Orders.Api/Program.cs");
    let proposal = propose(&[r]);
    let p = &proposal.parts[0];
    assert_eq!(p.questions.len(), 1);
    assert_eq!(p.questions[0].kind, QuestionKind::HealthPath);
    assert!(p.questions[0].required);
    // Unanswered, it is an open question; answered, it is Studio's chart's probe.
    let none = BTreeMap::new();
    assert_eq!(
        open_questions(&proposal.parts, &none),
        [(p.id.clone(), "health_path".to_owned())]
    );
    let o: BTreeMap<String, PartOverride> = [(
        p.id.clone(),
        PartOverride {
            health_path: Some("/ready".into()),
            ..PartOverride::default()
        },
    )]
    .into();
    check_overrides(&proposal, &o, &BTreeMap::new()).unwrap();
    let (parts, stale) = configured(&proposal, &o);
    assert!(stale.is_empty());
    assert!(open_questions(&parts, &o).is_empty());
    let b = build_of(&parts).unwrap();
    assert_eq!(b.components[0].web.as_ref().unwrap().health_path, "/ready");
}

const MULTI_TARGET: &str = r#"ARG DOTNET=8.0
FROM mcr.microsoft.com/dotnet/sdk:${DOTNET} AS build
WORKDIR /src
COPY . .
RUN dotnet publish src/Api/Api.csproj -o /out/api && dotnet publish src/Worker/Worker.csproj -o /out/worker

FROM build AS test
RUN dotnet test

FROM mcr.microsoft.com/dotnet/aspnet:${DOTNET} AS api
COPY --from=build /out/api /app
EXPOSE 8080
USER 1654
ENTRYPOINT ["dotnet", "/app/Api.dll"]

FROM mcr.microsoft.com/dotnet/runtime:${DOTNET} AS worker
COPY --from=build /out/worker /app
ENTRYPOINT ["dotnet", "/app/Worker.dll"]
"#;

#[test]
fn each_final_target_of_a_multi_target_dockerfile_is_an_image_on_the_repositorys_chart() {
    assert_eq!(final_targets(MULTI_TARGET), ["api", "worker"]);
    let r = repo(
        None,
        "acme/platform",
        &[
            ("Dockerfile", MULTI_TARGET),
            (
                "src/Api/Api.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
            ),
            (
                "deploy/helm/platform/Chart.yaml",
                "apiVersion: v2\nname: platform\nversion: 1.0.0\n",
            ),
            (
                "deploy/helm/platform/values.yaml",
                "api:\n  image:\n    repository: acme/api\nworker:\n  image:\n    repository: acme/worker\n",
            ),
        ],
    );
    let parts = detect(&r);
    // The root Dockerfile names src/Api: no generated recipe beside it.
    assert_eq!(parts.len(), 2, "{parts:?}");
    for (p, t) in parts.iter().zip(["api", "worker"]) {
        assert_eq!(p.recipe, Recipe::Dockerfile);
        assert_eq!(p.id, format!("acme/platform:Dockerfile#{t}"));
        let i = p.image.as_ref().unwrap();
        assert_eq!(i.target.as_deref(), Some(t));
        assert_eq!(i.app, t);
        assert!(i.generated.is_none());
        assert_eq!(p.chart.as_deref(), Some("deploy/helm/platform"));
        assert!(p.web.is_none());
    }
    // Both images go into the one component of the chart.
    let b = propose(&[r]).build.unwrap();
    assert_eq!(b.components.len(), 1);
    assert_eq!(b.components[0].images.len(), 2);
    super::super::model::checked_own_build(b).unwrap();
}

#[test]
fn a_dockerfile_the_repository_has_wins_over_a_generated_one() {
    let r = repo(
        None,
        "acme/site",
        &[
            ("package.json", &app_package("site", "")),
            ("index.html", "<!doctype html>"),
            ("vite.config.ts", VITE_APP),
            (
                "Dockerfile",
                "FROM node:22 AS build\nRUN npm run build\nFROM nginx:1.29\nEXPOSE 8080\nUSER 101\n",
            ),
        ],
    );
    let parts = detect(&r);
    assert_eq!(parts.len(), 1, "{parts:?}");
    assert_eq!(parts[0].recipe, Recipe::Dockerfile);
    assert!(parts[0].image.as_ref().unwrap().generated.is_none());
    // A Dockerfile in an app's folder covers that app alone.
    let mut ws = storefront();
    ws.paths.push("apps/shop/Dockerfile".into());
    ws.texts
        .insert("apps/shop/Dockerfile".into(), "FROM nginx\n".into());
    let parts = detect(&ws);
    let shop: Vec<&Part> = parts.iter().filter(|p| p.dir == "apps/shop").collect();
    assert_eq!(shop.len(), 1);
    assert_eq!(shop[0].recipe, Recipe::Dockerfile);
    assert_eq!(
        parts
            .iter()
            .filter(|p| p.recipe == Recipe::StaticWeb)
            .count(),
        3
    );
}

#[test]
fn services_studio_does_not_generate_yet_are_shown_with_the_reason() {
    let r = repo(
        None,
        "acme/tools",
        &[
            ("gateway/go.mod", "module acme.example/gateway\n"),
            ("gateway/main.go", "package main\n"),
            (
                "api/package.json",
                r#"{ "name": "api", "scripts": { "start": "node index.js" }, "dependencies": { "express": "^5" } }"#,
            ),
        ],
    );
    let proposal = propose(&[r]);
    let recipes: Vec<Recipe> = proposal.parts.iter().map(|p| p.recipe).collect();
    assert_eq!(recipes, [Recipe::NodeService, Recipe::GoService]);
    assert!(
        proposal
            .parts
            .iter()
            .all(|p| !p.supported && p.reason.is_some())
    );
    assert!(proposal.build.is_none());
    let o: BTreeMap<String, PartOverride> = [(
        proposal.parts[0].id.clone(),
        PartOverride {
            build_args: [("PORT".to_owned(), "1".to_owned())].into(),
            ..PartOverride::default()
        },
    )]
    .into();
    assert!(
        check_overrides(&proposal, &o, &BTreeMap::new())
            .unwrap_err()
            .contains("does not generate")
    );
    // Leaving it out is all it takes.
    let out: BTreeMap<String, PartOverride> = [(
        proposal.parts[0].id.clone(),
        PartOverride {
            exclude: true,
            ..PartOverride::default()
        },
    )]
    .into();
    check_overrides(&proposal, &out, &BTreeMap::new()).unwrap();
    assert!(proposal.parts.iter().all(|p| p.output.kind == "none"));
}

#[test]
fn the_configuration_leaves_parts_out_answers_and_edits_and_keeps_stale_choices() {
    let proposal = propose(&[storefront(), orders()]);
    assert_eq!(proposal.parts.len(), 5);
    let shop = proposal
        .parts
        .iter()
        .find(|p| p.dir == "apps/shop")
        .unwrap();
    let api = proposal
        .parts
        .iter()
        .find(|p| p.recipe == Recipe::DotnetService)
        .unwrap();
    let mut o: BTreeMap<String, PartOverride> = BTreeMap::new();
    for p in proposal
        .parts
        .iter()
        .filter(|p| p.id != shop.id && p.id != api.id)
    {
        o.insert(
            p.id.clone(),
            PartOverride {
                exclude: true,
                ..PartOverride::default()
            },
        );
    }
    o.insert(
        shop.id.clone(),
        PartOverride {
            build_args: [(
                "VITE_API_URL".to_owned(),
                "https://api.acme.example".to_owned(),
            )]
            .into(),
            ..PartOverride::default()
        },
    );
    o.insert(
        api.id.clone(),
        PartOverride {
            dockerfile: Some("FROM mcr.microsoft.com/dotnet/aspnet:8.0\n".to_owned()),
            ..PartOverride::default()
        },
    );
    check_overrides(&proposal, &o, &BTreeMap::new()).unwrap();
    // A choice about a part a later reading no longer finds is kept, not applied.
    o.insert(
        "acme/gone:apps/old".into(),
        PartOverride {
            exclude: true,
            ..PartOverride::default()
        },
    );
    assert!(
        check_overrides(&proposal, &o, &BTreeMap::new())
            .unwrap_err()
            .contains("not a part")
    );
    let (parts, stale) = configured(&proposal, &o);
    assert_eq!(stale, ["acme/gone:apps/old"]);
    assert_eq!(parts.iter().filter(|p| p.included).count(), 2);
    let b = build_of(&parts).unwrap();
    assert_eq!(b.components.len(), 2);
    let shop_image = &b.components[0].images[0];
    assert_eq!(
        shop_image.build_args["VITE_API_URL"],
        "https://api.acme.example"
    );
    assert!(!shop_image.generated.as_ref().unwrap().edited);
    assert_eq!(b.components[1].source.as_deref(), Some("acme/orders"));
    let g = b.components[1].images[0].generated.as_ref().unwrap();
    assert!(g.edited);
    super::super::model::checked_own_build(b).unwrap();

    // The repository's own Dockerfile is edited in the repository.
    let site = propose(&[repo(None, "acme/site", &[("Dockerfile", "FROM nginx\n")])]);
    let edit: BTreeMap<String, PartOverride> = [(
        site.parts[0].id.clone(),
        PartOverride {
            dockerfile: Some("FROM scratch\n".into()),
            ..PartOverride::default()
        },
    )]
    .into();
    assert!(
        check_overrides(&site, &edit, &BTreeMap::new())
            .unwrap_err()
            .contains("repository's own Dockerfile")
    );
}

#[test]
fn a_part_says_what_it_makes_how_and_what_deploys_it() {
    let mut r = storefront();
    for p in ["docker-compose.yml", ".github/workflows/release.yml"] {
        r.paths.push(p.into());
    }
    let want = wanted(&r.paths);
    assert!(want.contains(&"docker-compose.yml".to_owned()));
    assert!(want.contains(&".github/workflows/release.yml".to_owned()));
    r.texts.insert("docker-compose.yml".into(), "services:\n  shop:\n    build:\n      context: .\n      dockerfile: apps/shop/Dockerfile\n".into());
    r.texts.insert(
        ".github/workflows/release.yml".into(),
        "jobs:\n  admin:\n    steps:\n      - run: pnpm --filter ./apps/admin build\n".into(),
    );
    let parts = detect(&r);
    let by = |d: &str| parts.iter().find(|p| p.dir == d).unwrap();
    let shop = by("apps/shop");
    assert_eq!(shop.output.kind, "static-bundle-image");
    assert_eq!(shop.output.image.as_deref(), Some("shop"));
    assert_eq!(shop.filter.as_deref(), Some("@acme/shop"));
    assert_eq!(
        shop.toolchain,
        [
            ("Node".to_owned(), "24.22.2".to_owned()),
            ("pnpm".to_owned(), "10.30.2".to_owned())
        ]
    );
    assert_eq!(shop.steps.len(), 4);
    assert!(
        shop.steps[2].contains("turbo run build --filter=@acme/shop"),
        "{:?}",
        shop.steps
    );
    assert_eq!(shop.consumers[0].path, "docker-compose.yml");
    assert_eq!(
        by("apps/admin").consumers[0].path,
        ".github/workflows/release.yml"
    );
    assert!(by("apps/account").consumers.is_empty());
    assert!(IMAGE_REFERENCE.contains("{image}"));
}

#[test]
fn the_same_app_name_in_two_repositories_is_told_apart() {
    let a = repo(
        None,
        "acme/web",
        &[
            ("package.json", &app_package("admin", "")),
            ("index.html", ""),
            ("vite.config.ts", VITE_APP),
        ],
    );
    let b = repo(
        Some("acme/legacy"),
        "acme/legacy",
        &[
            ("package.json", &app_package("admin", "")),
            ("index.html", ""),
            ("vite.config.ts", VITE_APP),
        ],
    );
    let p = propose(&[a, b]);
    let names: Vec<String> = p
        .parts
        .iter()
        .map(|p| p.image.as_ref().unwrap().name.clone())
        .collect();
    assert_eq!(names, ["admin", "legacy-admin"]);
    super::super::model::checked_own_build(p.build.unwrap()).unwrap();
}

#[test]
fn versions_and_output_folders_are_read_as_written() {
    assert_eq!(node_version_of("v20.11.1").as_deref(), Some("20.11.1"));
    assert_eq!(node_version_of(">=18 <23").as_deref(), Some("18"));
    assert_eq!(node_version_of("lts/*"), None);
    assert_eq!(dotnet_version("net9.0-windows").as_deref(), Some("9.0"));
    assert_eq!(dotnet_version("netcoreapp3.1"), None);
    assert_eq!(vite_out_dir("build: { outDir: \"../dist\" }"), None);
    assert_eq!(vite_out_dir("build: { outDir: `${root}/x` }"), None);
    assert_eq!(
        vite_out_dir("outDir: './public/'").as_deref(),
        Some("public")
    );
}

#[test]
fn a_dockerfiles_ignore_file_is_no_dockerfile_of_its_own() {
    assert!(is_dockerfile("Dockerfile.production"));
    assert!(!is_dockerfile("Dockerfile.dockerignore"));
    let p = propose(&[repo(
        None,
        "acme/site",
        &[
            ("Dockerfile", "FROM nginx\n"),
            ("Dockerfile.dockerignore", "node_modules\n"),
        ],
    )]);
    assert_eq!(p.parts.len(), 1);
    assert_eq!(p.parts[0].image.as_ref().unwrap().dockerfile, "Dockerfile");
}

#[test]
fn a_trailing_test_stage_does_not_hide_the_image_to_deploy() {
    // A test stage after the one to deploy: that one is named as the
    // target, or BuildKit would build the test stage, the last.
    let after = "FROM alpine AS app\nCMD [\"app\"]\n\nFROM alpine AS test\nRUN true\n";
    assert_eq!(final_targets(after), ["app"]);
    // A test stage built on it hides it no more.
    let on = "FROM alpine AS app\nCMD [\"app\"]\n\nFROM app AS test\nRUN true\n";
    assert_eq!(final_targets(on), ["app"]);
    // The last stage is the one to deploy: no target.
    let last = "FROM alpine AS build\nRUN true\nFROM alpine AS app\nCOPY --from=build /x /x\n";
    assert!(final_targets(last).is_empty());
    let p = propose(&[repo(None, "acme/tool", &[("Dockerfile", on)])]);
    let i = p.parts[0].image.as_ref().unwrap();
    assert_eq!(
        (i.name.as_str(), i.target.as_deref()),
        ("tool", Some("app"))
    );
}

#[test]
fn the_context_of_a_target_counts_what_its_build_stage_copies() {
    let text = "FROM node:24 AS build\nCOPY apps/api/package.json ./\nRUN npm ci\n\
                FROM node:24-slim AS api\nCOPY --from=build /app /app\nCMD [\"node\"]\n\
                FROM node:24-slim AS jobs\nCOPY --from=build /app /app\nCMD [\"node\", \"jobs\"]\n";
    let p = propose(&[repo(None, "acme/svc", &[("apps/api/Dockerfile", text)])]);
    assert_eq!(p.parts.len(), 2);
    for part in &p.parts {
        assert_eq!(part.image.as_ref().unwrap().context, ".", "{}", part.id);
    }
}

#[test]
fn a_node_image_without_corepack_is_given_a_pinned_one() {
    let p = propose(&[storefront()]);
    let g = p.parts[0]
        .image
        .as_ref()
        .unwrap()
        .generated
        .as_ref()
        .unwrap();
    assert!(
        g.dockerfile.contains(&format!(
            "command -v corepack >/dev/null || npm install -g corepack@{COREPACK_VERSION}"
        )),
        "{}",
        g.dockerfile
    );
}

#[test]
fn a_standalone_app_takes_the_package_manager_of_its_own_folder() {
    let pkg = r#"{ "name": "shop", "packageManager": "pnpm@10.30.2",
      "scripts": { "build": "vite build" }, "devDependencies": { "vite": "^6" } }"#;
    let p = propose(&[repo(
        None,
        "acme/sites",
        &[
            ("apps/shop/package.json", pkg),
            ("apps/shop/pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
            ("apps/shop/index.html", ""),
            ("apps/shop/vite.config.ts", VITE_APP),
        ],
    )]);
    assert_eq!(p.parts.len(), 1);
    let part = &p.parts[0];
    let g = part.image.as_ref().unwrap().generated.as_ref().unwrap();
    assert!(
        g.dockerfile.contains("corepack prepare pnpm@10.30.2"),
        "{}",
        g.dockerfile
    );
    assert!(
        g.dockerfile.contains("pnpm install --frozen-lockfile"),
        "{}",
        g.dockerfile
    );
    assert!(
        part.evidence
            .iter()
            .any(|e| e.path == "apps/shop/package.json" && e.says.contains("pnpm@10.30.2"))
    );
}

#[test]
fn a_private_registry_is_named_by_its_host_alone() {
    assert_eq!(
        npm_registries(
            "registry=https://user:s3cret@npm.acme.example:4873/repo/?token=x\n\
             @acme:registry=https://npm.acme.example/other\n\
             //npm.acme.example/:_authToken=abc\n\
             @pub:registry=https://registry.npmjs.org/\n"
        ),
        ["npm.acme.example"]
    );
    let p = propose(&[storefront()]);
    let e = p.parts[0]
        .evidence
        .iter()
        .find(|e| e.path == ".npmrc")
        .unwrap();
    assert_eq!(e.says, "packages from npm.acme.example");
}

#[test]
fn a_project_of_several_frameworks_publishes_the_one_it_is_built_on() {
    let p = propose(&[repo(
        None,
        "acme/api",
        &[
            (
                "src/Api/Api.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFrameworks>net8.0;net7.0</TargetFrameworks></PropertyGroup></Project>"#,
            ),
            ("src/Api/Program.cs", "app.MapHealthChecks(\"/health\");\n"),
        ],
    )]);
    let g = p.parts[0]
        .image
        .as_ref()
        .unwrap()
        .generated
        .as_ref()
        .unwrap();
    assert!(g.dockerfile.contains("sdk:8.0"));
    assert!(
        g.dockerfile
            .contains("dotnet publish \"src/Api/Api.csproj\" -f net8.0 -c Release"),
        "{}",
        g.dockerfile
    );
    // A project of one framework names none.
    let one = propose(&[orders()]);
    let g = one.parts[0]
        .image
        .as_ref()
        .unwrap()
        .generated
        .as_ref()
        .unwrap();
    assert!(!g.dockerfile.contains(" -f "));
}

#[test]
fn two_projects_of_one_folder_are_two_parts_with_ids_of_their_own() {
    let web = |name: &str| {
        format!(
            r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net8.0</TargetFramework><AssemblyName>{name}</AssemblyName></PropertyGroup></Project>"#
        )
    };
    let (api, admin) = (web("Api"), web("Admin"));
    let p = propose(&[repo(
        None,
        "acme/backoffice",
        &[
            ("src/Api.csproj", &api),
            ("src/Admin.csproj", &admin),
            ("src/Program.cs", "app.MapHealthChecks(\"/health\");\n"),
        ],
    )]);
    let ids: BTreeSet<&str> = p.parts.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        ["acme/backoffice:src#admin", "acme/backoffice:src#api"].into()
    );
    // A choice about one leaves the other out of it.
    let o: BTreeMap<String, PartOverride> = [(
        "acme/backoffice:src#api".to_owned(),
        PartOverride {
            exclude: true,
            ..PartOverride::default()
        },
    )]
    .into();
    let (parts, _) = configured(&p, &o);
    assert_eq!(parts.iter().filter(|p| p.included).count(), 1);
}

#[test]
fn a_name_still_taken_after_the_repository_prefix_is_numbered() {
    let app = |scope: &str| {
        format!(
            r#"{{ "name": "@{scope}/admin", "scripts": {{ "build": "vite build" }}, "devDependencies": {{ "vite": "^6" }} }}"#
        )
    };
    let (a, b, c) = (app("a"), app("b"), app("c"));
    let p = propose(&[repo(
        None,
        "acme/web",
        &[
            ("package.json", r#"{ "name": "web", "private": true }"#),
            ("pnpm-workspace.yaml", "packages:\n  - apps/*\n"),
            ("pnpm-lock.yaml", ""),
            ("apps/a/package.json", &a),
            ("apps/a/vite.config.ts", VITE_APP),
            ("apps/b/package.json", &b),
            ("apps/b/vite.config.ts", VITE_APP),
            ("apps/c/package.json", &c),
            ("apps/c/vite.config.ts", VITE_APP),
        ],
    )]);
    let names: Vec<&str> = p
        .parts
        .iter()
        .map(|p| p.image.as_ref().unwrap().name.as_str())
        .collect();
    assert_eq!(names, ["admin", "web-admin", "web-admin-2"]);
    super::super::model::checked_own_build(p.build.unwrap()).unwrap();
    assert_eq!(
        unused(&["x".repeat(50)].into(), &"x".repeat(50)),
        format!("{}-2", "x".repeat(48))
    );
}

#[test]
fn a_kept_choice_about_a_part_no_longer_found_goes_back_unchanged() {
    let proposal = propose(&[storefront()]);
    let gone = PartOverride {
        exclude: true,
        ..PartOverride::default()
    };
    let stored: BTreeMap<String, PartOverride> =
        [("acme/gone:apps/old".to_owned(), gone.clone())].into();
    check_overrides(&proposal, &stored, &stored).unwrap();
    // Changed, it is a new choice about an unknown part.
    let changed: BTreeMap<String, PartOverride> = [(
        "acme/gone:apps/old".to_owned(),
        PartOverride {
            health_path: Some("/up".into()),
            ..gone
        },
    )]
    .into();
    assert!(
        check_overrides(&proposal, &changed, &stored)
            .unwrap_err()
            .contains("not a part")
    );
}

#[test]
fn an_edited_dockerfile_keeps_studios_text_to_go_back_to() {
    let proposal = propose(&[orders()]);
    let api = &proposal.parts[0];
    let studio = api
        .image
        .as_ref()
        .unwrap()
        .generated
        .as_ref()
        .unwrap()
        .dockerfile
        .clone();
    let o: BTreeMap<String, PartOverride> = [(
        api.id.clone(),
        PartOverride {
            dockerfile: Some("FROM scratch\n".into()),
            ..PartOverride::default()
        },
    )]
    .into();
    let (parts, _) = configured(&proposal, &o);
    let g = parts[0].image.as_ref().unwrap().generated.as_ref().unwrap();
    assert_eq!(g.dockerfile, "FROM scratch\n");
    assert_eq!(parts[0].studio_dockerfile.as_deref(), Some(studio.as_str()));
    let (parts, _) = configured(&proposal, &BTreeMap::new());
    assert_eq!(parts[0].studio_dockerfile, None);
}
