use super::*;

/// cfabric/frontx-showcase's Dockerfile, as its repository has it.
const SHOWCASE: &str = include_str!("testdata/frontx-showcase.Dockerfile");

#[test]
fn reads_the_showcase_dockerfile() {
    let p = parse_dockerfile(SHOWCASE);
    assert_eq!(p.stages, vec!["build".to_owned()]);
    assert_eq!(p.port, Some(8080));
    assert_eq!(p.user.as_deref(), Some("site"));
    // `adduser -S -D -H -u 10001 -G site site` names site's uid.
    assert_eq!(p.run_as_user, Some(10001));
    // `wget --spider "http://127.0.0.1:${PORT}/"`.
    assert_eq!(p.health_path.as_deref(), Some("/"));
    assert_eq!(p.base_image.as_deref(), Some("caddy:2.11.7-alpine"));
    // SITE_ORIGIN is declared in the build stage without a default, and the
    // build refuses without it: its error says what it is.
    assert_eq!(p.required_args.len(), 1);
    let a = &p.required_args[0];
    assert_eq!(a.name, "SITE_ORIGIN");
    assert!(a.enforced);
    assert_eq!(
        a.comment.as_deref(),
        Some(
            "SITE_ORIGIN is required: docker build --build-arg SITE_ORIGIN=https://<domain>[/<sub-path>] ."
        )
    );
}

#[test]
fn proposes_the_showcase_build_on_the_default_chart() {
    let d = propose(
        "cfabric/frontx-showcase",
        vec![DetectedDockerfile {
            path: "Dockerfile".into(),
            parsed: parse_dockerfile(SHOWCASE),
        }],
        None,
        true,
    );
    let b = d.build.expect("a build");
    // The proposal passes the same checks a save does.
    super::super::model::checked_own_build(b.clone()).expect("a valid build");
    assert_eq!(b.components[0].chart, None);
    let i = &b.components[0].images[0];
    assert_eq!(i.app, "site");
    assert_eq!(i.name, "frontx-showcase");
    assert_eq!(i.dockerfile, "Dockerfile");
    assert_eq!(i.context, ".");
    let w = b.components[0].web.clone().expect("the default chart");
    assert_eq!(w.port, 8080);
    assert_eq!(w.health_path, "/");
    assert_eq!(w.run_as_user, Some(10001));
    assert_eq!(d.required_args[0].name, "SITE_ORIGIN");
    assert!(d.notes.is_empty(), "{:?}", d.notes);
}

const MULTI: &str = r#"# syntax=docker/dockerfile:1
ARG RUST_VERSION=1.85
ARG BASE_IMAGE
FROM ${BASE_IMAGE:-debian:bookworm-slim} AS base

FROM rust:${RUST_VERSION} AS builder
WORKDIR /src
# The crate to build, e.g. api or worker.
ARG CRATE
ARG PROFILE=release
ARG UNUSED
COPY api/ api/
COPY Cargo.toml Cargo.lock ./
RUN cargo build --profile "$PROFILE" -p ${CRATE}

FROM base AS runtime
ARG TARGETARCH
RUN useradd --system --uid 1001 --no-create-home app \
 && mkdir /data
COPY --from=builder /src/target/release/server /usr/local/bin/server
ENV APP_PORT=3000
EXPOSE $APP_PORT/tcp
VOLUME ["/data", "/tmp"]
USER app:app
HEALTHCHECK CMD curl -fsS localhost:3000/healthz?full=1 || exit 1
CMD ["server"]
"#;

#[test]
fn reads_a_multi_stage_dockerfile() {
    let p = parse_dockerfile(MULTI);
    assert_eq!(p.stages, vec!["base", "builder", "runtime"]);
    assert_eq!(p.port, Some(3000));
    assert_eq!(p.run_as_user, Some(1001));
    assert_eq!(p.health_path.as_deref(), Some("/healthz"));
    assert_eq!(p.volumes, vec!["/data", "/tmp"]);
    // BASE_IMAGE (global, used by FROM) and CRATE are needed; PROFILE has a
    // default, UNUSED is never read, TARGETARCH is BuildKit's.
    let names: Vec<&str> = p.required_args.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, vec!["BASE_IMAGE", "CRATE"]);
    let crate_arg = &p.required_args[1];
    assert!(!crate_arg.enforced);
    assert_eq!(
        crate_arg.comment.as_deref(),
        Some("The crate to build, e.g. api or worker.")
    );
}

#[test]
fn a_dockerfile_copying_its_own_folder_by_name_builds_from_the_root() {
    let d = propose(
        "acme/Shop Platform",
        vec![DetectedDockerfile {
            path: "api/Dockerfile".into(),
            parsed: parse_dockerfile(MULTI),
        }],
        Some("deploy/chart".into()),
        true,
    );
    let b = d.build.unwrap();
    assert_eq!(b.components[0].images[0].context, ".");
    assert_eq!(b.components[0].images[0].app, "app");
    assert_eq!(b.components[0].images[0].name, "shop-platform");
    assert_eq!(b.components[0].chart.as_deref(), Some("deploy/chart"));
    assert!(b.components[0].web.is_none());

    let own = parse_dockerfile("FROM node:22\nCOPY . .\nUSER 1000\nEXPOSE 3000\n");
    assert_eq!(own.run_as_user, Some(1000));
    assert_eq!(context_of("web/Dockerfile", &own), "web");
    assert_eq!(context_of("deploy/web/Dockerfile", &own), ".");
}

#[test]
fn says_what_it_could_not_read() {
    let d = propose(
        "acme/x",
        vec![DetectedDockerfile {
            path: "Dockerfile".into(),
            parsed: parse_dockerfile("FROM alpine\nUSER nobody\n"),
        }],
        None,
        false,
    );
    assert_eq!(
        d.build.as_ref().unwrap().components[0]
            .web
            .as_ref()
            .unwrap()
            .port,
        8080
    );
    assert_eq!(d.notes.len(), 3, "{:?}", d.notes);
    let none = propose("acme/x", vec![], None, true);
    assert!(none.build.is_none());
    assert_eq!(none.notes.len(), 1);
}

#[test]
fn root_runs_as_nobody_known() {
    assert_eq!(parse_dockerfile("FROM x\nUSER 0\n").run_as_user, None);
    assert_eq!(parse_dockerfile("FROM x\nUSER root\n").run_as_user, None);
    assert_eq!(
        parse_dockerfile("FROM x\nHEALTHCHECK NONE\n").health_path,
        None
    );
}

#[test]
fn finds_dockerfiles_root_first_and_charts_shallowest_first() {
    let paths: Vec<String> = [
        "src/deep/Dockerfile",
        "deploy/site/Dockerfile",
        "worker/Dockerfile",
        "Dockerfile",
        "api/Dockerfile",
        "README.md",
        "deploy/helm/shop/Chart.yaml",
        "chart/Chart.yaml",
        "chart/templates/sub/Chart.yaml",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(
        dockerfile_candidates(&paths),
        vec![
            "Dockerfile",
            "api/Dockerfile",
            "worker/Dockerfile",
            "deploy/site/Dockerfile"
        ]
    );
    assert_eq!(chart_candidates(&paths), vec!["chart", "deploy/helm/shop"]);
}
