#!/usr/bin/env bash
# The organization's side of the local Glasshouse stand, through Studio's REST
# API (docs/glasshouse/run.md "Local"): after `local-cluster.sh up` and the
# compose stand with docker-compose.glasshouse-local.yml.
#
#   STUDIO_TOKEN=<bearer> ORG_ID=<organization id> bash scripts/glasshouse/local-setup.sh
#   ... PROJECT_ID=<project id> bash scripts/glasshouse/local-setup.sh   # + the project's build and binding
#
# Makes (or finds by label/name, so it can run again):
#   1. an organization `kubernetes` connection "glasshouse (local kind)": the
#      deployer's kubeconfig from local-cluster.sh, server
#      https://glasshouse-control-plane:6443 (the backend is on the kind network);
#   2. an organization `registry` connection "glasshouse (local registry)":
#      http://kind-registry:5000, anonymous (the credential is a placeholder
#      the registry never asks for; STUDIO_PLAIN_HTTP_REGISTRIES lets the
#      address be plain http on this stand only);
#   2b. when local-cluster.sh made the stand's Gitea ($STATE/gitea.env): an
#      organization `gitea` connection "glasshouse (local Gitea)",
#      http://glasshouse-gitea:3000 with its access token (the company's Git:
#      vendor snapshots land in its organization `glasshouse`;
#      STUDIO_PLAIN_HTTP_GIT_HOSTS lets the address be plain http here only);
#   3. the environment `demo` (kind `kubernetes`, strictness dev, registry
#      prefix kind-registry:5000/glasshouse) bound to both, then tests it and
#      reads its readiness;
#   4. with PROJECT_ID: the project's own build (the gears-rust overlay's
#      project-build.json, with the build cache on the cluster's default
#      StorageClass and BUILD_PROFILE dev) and its binding to `demo` (host
#      gear.localhost: http://gear.localhost:8088/api/v1/<gear>/...).
#
# Environment:
#   STUDIO_TOKEN    a bearer token of an organization administrator (required)
#   ORG_ID          the organization's id (required)
#   STUDIO_API      default http://localhost:8090/cf (the stand's backend)
#   PROJECT_ID      optional, see 4.
#   GLASSHOUSE_ENV_NAME      default demo
#   GLASSHOUSE_GEAR          default simple-user-settings
#   GLASSHOUSE_GEAR_HOST     default gear.localhost
#   GLASSHOUSE_BUILD_PROFILE default dev (the overlay's is release)
#   GLASSHOUSE_CACHE_SIZE    default 20Gi (10Gi..500Gi); empty: no build cache
#   GLASSHOUSE_LOCAL_STATE   where local-cluster.sh wrote stand.env (default ~/.glasshouse-local)
# Needs: curl, node (JSON only).
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
STATE=${GLASSHOUSE_LOCAL_STATE:-$HOME/.glasshouse-local}
if [ -f "$STATE/stand.env" ]; then
  set -a
  # shellcheck disable=SC1091 # written by local-cluster.sh
  . "$STATE/stand.env"
  set +a
fi

API=${STUDIO_API:-http://localhost:8090/cf}
: "${STUDIO_TOKEN:?a bearer token of an organization administrator}"
: "${ORG_ID:?the organization id}"
export ORG_ID
: "${GLASSHOUSE_DEPLOYER_KUBECONFIG:?no stand.env: run scripts/glasshouse/local-cluster.sh up first}"
ENV_NAME=${GLASSHOUSE_ENV_NAME:-demo}
CLUSTER_SERVER=${GLASSHOUSE_CLUSTER_SERVER:-https://glasshouse-control-plane:6443}
REGISTRY_URL=${GLASSHOUSE_REGISTRY_URL:-http://kind-registry:5000}
REGISTRY_PREFIX=${GLASSHOUSE_REGISTRY_PREFIX:-kind-registry:5000/glasshouse}
K8S_LABEL="glasshouse (local kind)"
REG_LABEL="glasshouse (local registry)"
GITEA_LABEL="glasshouse (local Gitea)"
OVERLAY=$HERE/gears-rust-overlay/deploy/glasshouse/studio

command -v node >/dev/null 2>&1 || { echo "local-setup: node is needed for JSON" >&2; exit 1; }

# `js EXPR` evaluates EXPR with `v` = the JSON on stdin (or null) and the
# environment in `e`; prints a string as it is, anything else as JSON.
js() {
  node -e '
    let s = "";
    process.stdin.on("data", d => (s += d)).on("end", () => {
      const v = s.trim() ? JSON.parse(s) : null;
      const r = new Function("v", "e", "return (" + process.argv[1] + ");")(v, process.env);
      if (r !== undefined && r !== null) console.log(typeof r === "string" ? r : JSON.stringify(r));
    });' "$1"
}

# `api METHOD PATH [BODY]`: the answer's body; a non-2xx answer stops here.
api() {
  local method=$1 path=$2 body=${3:-} out code
  local args=(-sS -X "$method" -H "Authorization: Bearer $STUDIO_TOKEN" -w '\n%{http_code}')
  [ -n "$body" ] && args+=(-H 'content-type: application/json' --data-binary "$body")
  out=$(curl "${args[@]}" "$API$path")
  code=${out##*$'\n'}
  out=${out%$'\n'*}
  case "$code" in
    2??) printf '%s' "$out" ;;
    *) printf 'local-setup: %s %s -> %s\n%s\n' "$method" "$path" "$code" "$out" >&2; return 1 ;;
  esac
}

say() { printf '\n== %s\n' "$*"; }

# An organization connection by provider and label, made when missing.
connection() {
  local provider=$1 label=$2 base=$3 credential=$4 id body
  id=$(api GET "/studio-connector/v1/connections?tenant=$ORG_ID" |
    P=$provider L=$label js '(v.items.find(c => c.provider === e.P && c.label === e.L && !c.inherited) || {}).id')
  if [ -n "$id" ]; then
    echo "$id"
    return
  fi
  # Made after the driver's test passes: the cluster or the registry answers.
  body=$(P=$provider L=$label B=$base T=$credential js 'JSON.stringify({provider: e.P, label: e.L, base_url: e.B, token: e.T, scope: "organization", owner_tenant_id: e.ORG_ID})' </dev/null)
  # The answer does not carry the new id in every version: read it back.
  api POST /studio-connector/v1/connections "$body" >/dev/null || return 1
  api GET "/studio-connector/v1/connections?tenant=$ORG_ID" |
    P=$provider L=$label js '(v.items.find(c => c.provider === e.P && c.label === e.L && !c.inherited) || {}).id'
}

say "kubernetes connection ($CLUSTER_SERVER)"
KUBECONFIG_TEXT=$(cat "$GLASSHOUSE_DEPLOYER_KUBECONFIG")
K8S_ID=$(connection kubernetes "$K8S_LABEL" "$CLUSTER_SERVER" "$KUBECONFIG_TEXT")
echo "$K8S_ID"

say "registry connection ($REGISTRY_URL)"
REG_ID=$(connection registry "$REG_LABEL" "$REGISTRY_URL" "studio:local")
echo "$REG_ID"

if [ -f "$STATE/gitea.env" ]; then
  GITEA_URL=$(sed -n 's/^GITEA_URL=//p' "$STATE/gitea.env")
  GITEA_TOKEN=$(sed -n 's/^GITEA_TOKEN=//p' "$STATE/gitea.env")
  say "gitea connection (${GITEA_URL:-?})"
  if [ -n "$GITEA_URL" ] && [ -n "$GITEA_TOKEN" ]; then
    GITEA_ID=$(connection gitea "$GITEA_LABEL" "$GITEA_URL" "$GITEA_TOKEN")
    echo "$GITEA_ID"
  else
    echo "$STATE/gitea.env names no GITEA_URL/GITEA_TOKEN: run local-cluster.sh gitea up"
  fi
fi

say "environment $ENV_NAME"
ENV_BODY=$(N=$ENV_NAME C=$K8S_ID R=$REG_ID P=$REGISTRY_PREFIX js 'JSON.stringify({
  name: e.N,
  description: "The local kind cluster of this stand (scripts/glasshouse/local-cluster.sh)",
  kind: "kubernetes",
  connection_id: e.C,
  registry: e.P,
  registry_connection_id: e.R,
  strictness: "dev",
})' </dev/null)
ENVS=$(api GET "/studio-environments/v1/environments?organization_id=$ORG_ID")
ENV_ID=$(printf '%s' "$ENVS" | N=$ENV_NAME js '(v.items.find(x => x.name === e.N && !x.project_id) || {}).id')
if [ -n "$ENV_ID" ]; then
  api PUT "/studio-environments/v1/environments/$ENV_ID?organization_id=$ORG_ID" "$ENV_BODY" >/dev/null
else
  ENV_ID=$(api POST "/studio-environments/v1/environments?organization_id=$ORG_ID" "$ENV_BODY" | js 'v.id')
fi
echo "$ENV_ID"

say "test and readiness"
api POST "/studio-environments/v1/environments/$ENV_ID/test?organization_id=$ORG_ID" | js 'v' || true
echo
api GET "/studio-environments/v1/environments/$ENV_ID/readiness?organization_id=$ORG_ID" | js 'v' || true
echo

if [ -n "${PROJECT_ID:-}" ]; then
  say "project $PROJECT_ID: own build and binding"
  BUILD_BODY=$(GEAR=${GLASSHOUSE_GEAR:-simple-user-settings} PROFILE=${GLASSHOUSE_BUILD_PROFILE:-dev} \
    SIZE=${GLASSHOUSE_CACHE_SIZE-20Gi} js '(() => {
      const b = v;
      for (const i of b.images) i.build_args = { ...i.build_args, GEAR: e.GEAR, BUILD_PROFILE: e.PROFILE };
      if (e.SIZE) b.cache = { size: e.SIZE }; else delete b.cache;
      return JSON.stringify(b);
    })()' <"$OVERLAY/project-build.json")
  api PUT "/studio-environments/v1/project-build?project_id=$PROJECT_ID" "$BUILD_BODY" >/dev/null
  BIND_BODY=$(E=$ENV_ID GEAR=${GLASSHOUSE_GEAR:-simple-user-settings} HOST=${GLASSHOUSE_GEAR_HOST:-gear.localhost} js '(() => {
      const b = v;
      for (const i of b.items) { i.environment_id = e.E; i.values = { ...i.values, gearName: e.GEAR, host: e.HOST }; }
      return JSON.stringify(b);
    })()' <"$OVERLAY/bindings.json")
  # Replaces all of the project's bindings (demo-b.md).
  api PUT "/studio-environments/v1/bindings?project_id=$PROJECT_ID" "$BIND_BODY" >/dev/null
  echo "project build and binding set"
fi

cat <<EOF

Done. For the demo steps (docs/glasshouse/run.md "The demo"):
  export API=$API E=$ENV_ID${PROJECT_ID:+ P=$PROJECT_ID}${GITEA_ID:+ GITEA_CONNECTION=$GITEA_ID}
EOF
