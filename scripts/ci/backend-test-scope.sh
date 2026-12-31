#!/usr/bin/env bash
# Which backend tests a branch run needs, from the paths it changed.
#
#   git diff --name-only main...HEAD | scripts/ci/backend-test-scope.sh
#   scripts/ci/backend-test-scope.sh --root <repository> < paths.txt
#
# Prints one line on stdout: `all`, or a nextest filterset for
# `cargo nextest run --workspace -E '<filterset>'`. On stderr, one line per
# changed path saying what it selected, for the job summary. Used by
# .github/workflows/studio-delivery.yml (test-changes) on branch pushes and
# fork pull requests; main, tags and dispatches always run everything.
#
# Why a filterset over one `--workspace` build rather than `-p <crate> ...`:
# with resolver 2 a `-p` subset unifies other features than the workspace does
# (`cargo tree -e features`, checked 2026-12-30: cf-gears-quota-resolver-sdk
# loses `rest-server`, and the kits with a self dev-dependency lose
# `test-support` in the assembly's link). That rebuilds dependencies against
# main's rust-cache entry and tests another build than main does. One
# workspace build keeps both; the filter only skips running the tests.
#
# The selection, every rule a reason:
# - The core, the assembly, the ports and the vendored plugin always run: the
#   core's tests read every kit's folder and kit.json, and cross-kit clashes
#   (OpenAPI names, inventory ids, routes) surface only in the assembly.
# - A kit's crate runs with everything that depends on it (`rdeps`): e.g.
#   delivery-kit brings constructor-research-e2e, catalog-graph brings
#   components-kit and project-product-kit.
# - Couplings Cargo does not see, through files a crate compiles in or its
#   tests read: project-product-kit embeds spec-mapping's and gears-matcher's
#   kit.json; delivery-kit embeds deploy/k8s/studio-environments; components-kit
#   reads studio-frontend's MFE descriptions, the service.gdl passports
#   (theia/, keycloak/, graph-postgres) and infra/.
# - Everything runs on a change that can reach every crate (the ports, the
#   workspace manifest and lock, the toolchain, nextest's config, the workflow,
#   this script) and on any path no rule knows.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
while [ $# -gt 0 ]; do
  case "$1" in
    --root) root=$2; shift 2 ;;
    *) echo "usage: $0 [--root <repository>] < changed-paths" >&2; exit 2 ;;
  esac
done

# The packages that always run.
CORE=(cf-studio-backend studio-backend studio-kit-ports studio-postgres-usage-collector-plugin)

# The [package] name of the crate at $1 (a folder holding Cargo.toml).
crate_name() {
  awk '
    /^\[/ { in_pkg = ($0 == "[package]") ; next }
    in_pkg && $1 == "name" { gsub(/[" ]/, "", $3); print $3; exit }
  ' "$1/Cargo.toml"
}

# The crates a kit folder holds: kits/<k>/{backend,e2e,gear,engine}.
kit_crates() {
  local dir
  for dir in "$root/kits/$1"/backend "$root/kits/$1"/e2e "$root/kits/$1"/gear \
    "$root/kits/$1"/engine; do
    [ -f "$dir/Cargo.toml" ] && crate_name "$dir"
  done
  return 0
}

full=""
declare -A rdeps=()
declare -A pkgs=()
say() { printf '%s\n' "$*" >&2; }

select_kit() { # <path> <kit>
  local c found=""
  while IFS= read -r c; do
    [ -n "$c" ] || continue
    rdeps[$c]=1
    found="$found rdeps($c)"
  done < <(kit_crates "$2")
  say "$1 -> core${found:- only (the kit has no crate)}"
}

while IFS= read -r path || [ -n "$path" ]; do
  path=${path%$'\r'}
  [ -n "$path" ] || continue
  case "$path" in
    studio-backend/crates/studio-kit-ports/* | studio-backend/Cargo.toml | studio-backend/Cargo.lock | \
    Cargo.lock | Cargo.toml | rust-toolchain.toml | studio-backend/rust-toolchain.toml | \
    studio-backend/.config/* | .github/workflows/studio-delivery.yml | scripts/ci/*)
      say "$path -> all (reaches every crate)"; full=1 ;;
    studio-backend/docker/graph-postgres/*)
      pkgs[components-kit]=1; say "$path -> core + components-kit (service.gdl passports)" ;;
    studio-backend/*)
      say "$path -> core" ;;
    studio-frontend/* | theia/* | keycloak/* | infra/*)
      pkgs[components-kit]=1; say "$path -> core + components-kit (reads it from the checkout)" ;;
    deploy/k8s/studio-environments/*)
      rdeps[delivery-kit]=1; say "$path -> core + rdeps(delivery-kit) (compiled in)" ;;
    kits/ide/theia/* | kits/ide/vscode/*)
      say "$path -> core (an IDE image, not a crate)" ;;
    kits/spec-mapping/* | kits/gears-matcher/*)
      k=${path#kits/}; k=${k%%/*}
      select_kit "$path" "$k"
      pkgs[project-product-kit]=1; say "$path -> + project-product-kit (embeds its kit.json)" ;;
    kits/shared/*/*)
      s=${path#kits/shared/}; s=${s%%/*}
      if [ -f "$root/kits/shared/$s/Cargo.toml" ]; then
        c=$(crate_name "$root/kits/shared/$s")
        rdeps[$c]=1; say "$path -> core + rdeps($c)"
      else
        say "$path -> all (a shared folder that is no crate)"; full=1
      fi ;;
    kits/*/*)
      k=${path#kits/}; k=${k%%/*}
      select_kit "$path" "$k" ;;
    kits/*)
      say "$path -> core (the kits tree the core's tests read)" ;;
    *)
      say "$path -> all (no rule for this path)"; full=1 ;;
  esac
done

if [ -n "$full" ]; then
  echo all
  exit 0
fi

terms=()
for c in "${CORE[@]}"; do terms+=("package(=$c)"); done
while IFS= read -r c; do [ -n "$c" ] && terms+=("package(=$c)"); done < <(printf '%s\n' "${!pkgs[@]}" | sort)
while IFS= read -r c; do [ -n "$c" ] && terms+=("rdeps(=$c)"); done < <(printf '%s\n' "${!rdeps[@]}" | sort)
out=""
for t in "${terms[@]}"; do out="${out:+$out | }$t"; done
echo "$out"
