# syntax=docker/dockerfile:1.7
#
# One gear of this repository in cf-gears-example-server, for the Glasshouse
# demo B "Build in Kubernetes" (studio-web docs/glasshouse/demo-b.md). Studio
# builds it in the project's build namespace with rootless BuildKit, from the
# project's own-build settings:
#
#   images: [{ app: gear, name: gear-demo,
#              dockerfile: deploy/glasshouse/Dockerfile, context: ".",
#              build_args: { GEAR: simple-user-settings } }]
#   chart:  deploy/glasshouse/chart
#   cache:  { size: 60Gi, storage_class: cinder-postgres }
#
# The server is the one `make run GEAR=$GEAR` runs (gears-rust.mk,
# GEAR_SERVER_FEATURE_ARGS): `--no-default-features --features
# $GEAR,static-tenants,static-authn,static-authz` (+ a gear's extras), built
# like `make build` (release by default). `make build GEAR=$GEAR` alone builds
# only the gear's crates, which serve nothing.
#
# Fast repeat builds: Cargo's registry and target dir are BuildKit cache
# mounts, which survive between builds when the project's own build keeps a
# cache claim (`cache` above). Every build clones afresh, so every file is new
# to Cargo's mtime check; the RUN below gives unchanged files an old mtime and
# changed ones the current time (by content hash, kept in the target cache),
# so only the crates that really changed are compiled again.
#
# Build by hand: docker build -f deploy/glasshouse/Dockerfile \
#   --build-arg GEAR=simple-user-settings -t gear-demo .

FROM rust:1.98.1-bookworm@sha256:93ce27a88655056a51dbdd8f5f2d7ddc071c7b0070fb288a37b5a285fc83971e AS build

# The gear: an example-server feature (apps/cf-gears-example-server/Cargo.toml),
# e.g. simple-user-settings, file-parser, nodes-registry. Required.
ARG GEAR
# More example-server features, comma-separated, e.g. static-credstore.
ARG GEAR_EXTRA_FEATURES=""
# release (as `make build`) or dev (faster to compile, slower to run).
ARG BUILD_PROFILE=release
# The release profile compiles each crate as one unit (Cargo.toml); set e.g.
# 16 to trade a little speed at run time for a faster rebuild.
ARG RELEASE_CODEGEN_UNITS=""

# cmake and protoc: prost-build and the native crates (as deploy/docker/oop-gear.Dockerfile).
RUN apt-get update && \
    apt-get install -y --no-install-recommends cmake protobuf-compiler libprotobuf-dev && \
    rm -rf /var/lib/apt/lists/*

WORKDIR /build
COPY . .

# In order: the features as gears-rust.mk's GEAR_SERVER_FEATURES (an
# always-linked gear has no feature of its own; mini-chat and construct need
# their extras); unchanged files made old to Cargo and changed ones new (see
# the header); the build; the config with the gateway on every address under
# /api (the ingress strips nothing).

RUN --mount=type=cache,id=gears-rust-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=gears-rust-cargo-git,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,id=gears-rust-target,target=/build/target,sharing=locked \
    set -eu; \
    [ -n "${GEAR:-}" ] || { echo "build arg GEAR is required (a cf-gears-example-server feature)" >&2; exit 1; }; \
    case "$GEAR" in \
      api-gateway|service-discovery|types-registry|tenant-resolver|authn-resolver|authz-resolver) FEATURES="" ;; \
      *) FEATURES="$GEAR," ;; \
    esac; \
    FEATURES="${FEATURES}static-tenants,static-authn,static-authz"; \
    case "$GEAR" in \
      mini-chat) FEATURES="$FEATURES,static-credstore" ;; \
      construct) FEATURES="$FEATURES,graph-storage" ;; \
    esac; \
    [ -z "$GEAR_EXTRA_FEATURES" ] || FEATURES="$FEATURES,$GEAR_EXTRA_FEATURES"; \
    STAMP=target/.glasshouse-sources.sha256; \
    find . -path ./target -prune -o -type f -print0 | sort -z | xargs -0 sha256sum > /tmp/new.sha256; \
    find . -path ./target -prune -o -print0 | xargs -0 touch -h -d @946684800; \
    if [ -f "$STAMP" ]; then \
      sort "$STAMP" > /tmp/old.sorted; sort /tmp/new.sha256 > /tmp/new.sorted; \
      comm -13 /tmp/old.sorted /tmp/new.sorted | cut -c67- > /tmp/changed; \
      echo "$(wc -l < /tmp/changed) file(s) changed since the last build"; \
      while IFS= read -r f; do if [ -e "$f" ]; then touch -h -- "$f"; fi; done < /tmp/changed; \
    else \
      echo "no earlier build in the cache: a cold build"; \
    fi; \
    if [ "$BUILD_PROFILE" = "release" ]; then PROFILE_FLAG="--release"; OUT=release; \
    else PROFILE_FLAG=""; OUT=debug; fi; \
    if [ -n "$RELEASE_CODEGEN_UNITS" ]; then export CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$RELEASE_CODEGEN_UNITS"; fi; \
    echo "cargo build $PROFILE_FLAG --bin cf-gears-example-server --no-default-features --features $FEATURES"; \
    cargo build --locked $PROFILE_FLAG --bin cf-gears-example-server --no-default-features --features "$FEATURES"; \
    cp "target/$OUT/cf-gears-example-server" /tmp/cf-gears-example-server; \
    cp /tmp/new.sha256 "$STAMP"; \
    sed -E -e 's#(bind_addr:[[:space:]]*")[^"]*:8087"#\10.0.0.0:8087"#' \
           -e 's#(prefix_path:[[:space:]]*")[^"]*"#\1/api"#' \
           config/quickstart.yaml > /tmp/config.yaml; \
    grep -q 'bind_addr:[[:space:]]*"0.0.0.0:8087"' /tmp/config.yaml; \
    grep -q 'prefix_path:[[:space:]]*"/api"' /tmp/config.yaml

FROM debian:bookworm-slim

RUN apt-get update && \
    apt-get install -y --no-install-recommends ca-certificates && \
    rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=build --chmod=0755 /tmp/cf-gears-example-server /app/cf-gears-example-server
COPY --from=build --chmod=0644 /tmp/config.yaml /app/config.yaml

# The chart runs it as 65532 with HOME=/data (an emptyDir): home_dir
# "~/.cf-gears" and the logs land there.
ENV HOME=/data
EXPOSE 8087
USER 65532:65532
ENTRYPOINT ["/app/cf-gears-example-server", "--config", "/app/config.yaml", "run"]
