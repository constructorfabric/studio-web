#!/usr/bin/env bash
# Pre-warm the Glasshouse demo's Rust caches, so the first build in the IDE is
# an incremental one (docs/glasshouse/demo-a.md).
#
#   scripts/glasshouse/prewarm.sh <gear>                       # cold: deps only
#   scripts/glasshouse/prewarm.sh <gear> --workspace <host dir> [--dir <name>]
#
# Runs the cf-studio-theia-rust image (the session image's `rust` target) on
# the host, with the SAME volumes at the SAME paths a session gets from
# docker-compose.glasshouse.yml:
#
#   studio-glasshouse-cargo  -> /workspace/.cargo   (CARGO_HOME: registry, git deps)
#   studio-glasshouse-target -> /workspace/.target  (CARGO_TARGET_DIR)
#
# and builds what the demo builds: `gear-demo-deploy --build-only <gear>` (the
# example server with the gear's feature, debug — what `make run GEAR=` builds)
# and the gear's tests without running them (`make test GEAR= --no-run`).
#
# Cold (no --workspace): clones gears-rust into the studio-glasshouse-src
# volume at /workspace/gears-rust. That warms the registry and every
# third-party crate; the ~90 workspace crates still rebuild once in the session,
# because cargo sees a fresh clone's newer mtimes.
#
# Warm (--workspace): builds in the demo workspace's own checkout — the host
# directory the session mounts at /workspace, i.e.
# /srv/cf-studio-workspaces/<workspace id> on the compose stand (open the
# project in the IDE once so it is cloned, then run this). Same paths, same
# files, same mtimes: the session's first `make run`/deploy is a relink.
#
# Env: GEARS_RUST_URL (default https://github.com/constructorfabric/gears-rust.git),
#      GEARS_RUST_REF (default: the default branch), IMAGE (default
#      cf-studio-theia-rust:local), CARGO_BUILD_JOBS (pass to cap memory),
#      SKIP_TESTS=1 (skip the test build).
set -euo pipefail

usage() { sed -n '2,6p' "$0" | sed 's/^# \{0,1\}//'; exit "${1:-2}"; }

gear=""
workspace=""
dir=gears-rust
while [ $# -gt 0 ]; do
    case "$1" in
        --workspace) workspace=${2:?}; shift 2 ;;
        --dir) dir=${2:?}; shift 2 ;;
        -h|--help) usage 0 ;;
        -*) echo "prewarm: unknown option $1" >&2; usage ;;
        *) [ -z "$gear" ] || usage; gear=$1; shift ;;
    esac
done
[ -n "$gear" ] || usage

image=${IMAGE:-cf-studio-theia-rust:local}
url=${GEARS_RUST_URL:-https://github.com/constructorfabric/gears-rust.git}
ref=${GEARS_RUST_REF:-}
cargo_volume=studio-glasshouse-cargo
target_volume=studio-glasshouse-target
src_volume=studio-glasshouse-src

docker image inspect "$image" >/dev/null 2>&1 || {
    echo "prewarm: no $image — build it first:" >&2
    echo "  docker compose -f docker-compose.yml -f docker-compose.glasshouse.yml build session-image" >&2
    exit 1
}

# A named volume mounted where the image has no directory starts root-owned;
# the session runs as node (uid 1000).
for v in "$cargo_volume" "$target_volume"; do
    docker volume create "$v" >/dev/null
    docker run --rm --user 0:0 --entrypoint chown -v "$v:/v" "$image" 1000:1000 /v
done

if [ -n "$workspace" ]; then
    [ -d "$workspace" ] || { echo "prewarm: $workspace is not a directory on this host" >&2; exit 1; }
    workspace_mount="$workspace:/workspace"
else
    docker volume create "$src_volume" >/dev/null
    docker run --rm --user 0:0 --entrypoint chown -v "$src_volume:/v" "$image" 1000:1000 /v
    workspace_mount="$src_volume:/workspace"
fi

# Same mounts as a session; the cargo cache volumes sit inside /workspace.
run() {
    docker run --rm -i \
        -v "$workspace_mount" \
        -v "$cargo_volume:/workspace/.cargo" \
        -v "$target_volume:/workspace/.target" \
        ${CARGO_BUILD_JOBS:+-e CARGO_BUILD_JOBS="$CARGO_BUILD_JOBS"} \
        -e GEARS_RUST_URL="$url" -e GEARS_RUST_REF="$ref" \
        -e GEAR="$gear" -e DIR="$dir" -e SKIP_TESTS="${SKIP_TESTS:-0}" \
        --entrypoint bash "$image" -s
}

run <<'IN_CONTAINER'
set -euo pipefail
cd /workspace
if [ ! -d "$DIR/.git" ] && [ "$DIR" != . ]; then
    echo "[prewarm] cloning $GEARS_RUST_URL into /workspace/$DIR"
    git clone ${GEARS_RUST_REF:+--branch "$GEARS_RUST_REF"} "$GEARS_RUST_URL" "$DIR"
fi
cd "/workspace/$DIR"
echo "[prewarm] gears-rust at $(git rev-parse --short HEAD); $(rustc --version)"
# A toolchain pinned newer than the image's is installed now, not in the demo.
rustup show active-toolchain >/dev/null 2>&1 || rustup toolchain install
time gear-demo-deploy --build-only "$GEAR"
if [ "$SKIP_TESTS" != 1 ]; then
    time make test GEAR="$GEAR" GEAR_TEST_ARGS=--no-run
fi
du -sh /workspace/.target /workspace/.cargo 2>/dev/null || true
IN_CONTAINER

echo "[prewarm] done. Volumes: $cargo_volume, $target_volume$([ -z "$workspace" ] && echo ", $src_volume")"
