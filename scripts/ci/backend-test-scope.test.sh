#!/usr/bin/env bash
# Tests of backend-test-scope.sh against this checkout's crates.
#   bash scripts/ci/backend-test-scope.test.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
scope="$here/backend-test-scope.sh"
CORE='package(=cf-studio-backend) | package(=studio-backend) | package(=studio-kit-ports) | package(=studio-postgres-usage-collector-plugin)'
failed=0

check() { # <name> <expected> <paths...>
  local name=$1 want=$2 got
  shift 2
  got=$(printf '%s\n' "$@" | bash "$scope" --root "$root" 2>/dev/null)
  if [ "$got" = "$want" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name"; echo "  want: $want"; echo "  got:  $got"; failed=1
  fi
}

# The packages the script names must exist, or nextest fails on an unknown one.
for c in cf-studio-backend studio-backend studio-kit-ports studio-postgres-usage-collector-plugin \
         components-kit project-product-kit delivery-kit catalog-graph; do
  if ! grep -rqs --include=Cargo.toml -E "^name = \"$c\"" "$root/studio-backend" "$root/kits"; then
    echo "FAIL the workspace has no crate $c"; failed=1
  fi
done

check "core only" "$CORE" studio-backend/src/lib.rs studio-backend/assembly/src/main.rs
check "core config" "$CORE" studio-backend/config/dev.yaml
check "one kit" "$CORE | rdeps(=vm-sessions-kit)" kits/vm-sessions/backend/src/probe.rs
check "a kit's non-crate file" "$CORE | rdeps(=audit-kit)" kits/audit/kit.json
check "a kit with a gear crate" "$CORE | rdeps(=project-lifecycle-kit) | rdeps(=project-lifecycle-kit-gear)" \
  kits/project-lifecycle/config/dev.yaml
check "a kit with an engine crate" "$CORE | rdeps(=spec-graph-engine) | rdeps(=spec-graph-kit)" \
  kits/spec-graph/engine/src/lib.rs
check "delivery and research share the e2e by rdeps" \
  "$CORE | rdeps(=constructor-research-e2e) | rdeps(=constructor-research-kit) | rdeps(=delivery-kit)" \
  kits/delivery/backend/src/deploy.rs kits/constructor-research/backend/src/lib.rs
check "catalog-graph by rdeps" "$CORE | rdeps(=catalog-graph)" kits/shared/catalog-graph/src/lib.rs
check "spec-mapping brings project-product" "$CORE | package(=project-product-kit) | rdeps(=spec-mapping-kit)" \
  kits/spec-mapping/kit.json
check "gears-matcher brings project-product" "$CORE | package(=project-product-kit) | rdeps(=gears-matcher-kit)" \
  kits/gears-matcher/backend/src/lib.rs
check "environments bootstrap into delivery" "$CORE | rdeps(=delivery-kit)" \
  deploy/k8s/studio-environments/bootstrap.yaml
check "frontend descriptions into components" "$CORE | package(=components-kit)" \
  studio-frontend/src-app/mfe_packages/projects-mfe/mfe.json
check "passports into components" "$CORE | package(=components-kit)" \
  keycloak/service.gdl studio-backend/docker/graph-postgres/service.gdl infra/postgresql/service.gdl theia/service.gdl
check "the IDE images are no crate" "$CORE" kits/ide/theia/studio/src/x.ts kits/ide/vscode/package.json
check "the ide kit" "$CORE | rdeps(=ide-kit)" kits/ide/bridge/protocol.json
check "a kit without a crate" "$CORE" kits/nonexistent-kit/kit.json
check "the kits tree" "$CORE" kits/eslint.config.js
check "duplicates once" "$CORE | rdeps(=audit-kit)" kits/audit/kit.json kits/audit/backend/src/lib.rs
check "CRLF and blank lines" "$CORE | rdeps(=audit-kit)" $'kits/audit/kit.json\r' ''

for p in studio-backend/crates/studio-kit-ports/src/lib.rs studio-backend/Cargo.toml studio-backend/Cargo.lock \
         rust-toolchain.toml studio-backend/.config/nextest.toml .github/workflows/studio-delivery.yml \
         scripts/ci/backend-test-scope.sh README.md '"a,b.rs"'; do
  check "all on $p" all kits/audit/kit.json "$p"
done

if [ "$(printf '' | bash "$scope" --root "$root" 2>/dev/null)" != "$CORE" ]; then
  echo "FAIL no paths: the core alone"; failed=1
else
  echo "ok   no paths"
fi

exit $failed
