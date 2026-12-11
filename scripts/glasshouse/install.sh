#!/usr/bin/env bash
# Install (or upgrade) a Glasshouse installation of Studio (docs/glasshouse/demo-b.md)
# into its own namespace, after checking everything a cluster administrator has
# to provide first. Read-only by default. The runbook, with its local
# counterpart (scripts/glasshouse/local-cluster.sh), is docs/glasshouse/run.md.
#
#   bash scripts/glasshouse/install.sh --tag sha-<commit>                 # checks + helm template
#   bash scripts/glasshouse/install.sh --tag sha-<commit> -f my.yaml      # same, with overrides
#   bash scripts/glasshouse/install.sh --tag sha-<commit> -f my.yaml --apply
#
# Options:
#   -n, --namespace NS      default studio-glasshouse
#   -c, --context CTX       kube context, default webstudio
#   -r, --release NAME      Helm release, default studio
#   -f, --values FILE       overrides on top of deploy/helm/values-glasshouse.example.yaml
#                           (repeatable; see scripts/glasshouse/install-overrides.example.yaml)
#   --tag TAG               image tag of backend, frontend and the session image (sha-<commit>)
#   --image-prefix P        e.g. ghcr.io/andrejk666/studio-web: backend, frontend,
#                           file-storage-sidecar, keycloak and the session image come from P
#   --session-image NAME    the session image's name under P: cf-studio-theia (default;
#                           the gear builds in a build Job, not in the IDE) or
#                           cf-studio-theia-rust (cargo in the IDE, demo-b.md)
#   --build-namespace NS    also check the namespace the project's build Jobs run in
#                           (environments: `{project}-build`, e.g. gears-rust-build)
#   --session-tag TAG       the session image's tag when it differs from --tag
#   --keycloak-tag TAG      cf-studio-keycloak tag (infra-vX.Y.Z), from the same prefix
#   --pull-token-file F     with --apply: (re)create the pull Secret named in
#                           imagePullSecrets from this token (ghcr.io, user --pull-user)
#   --pull-user U           default AndrejK666
#   --apply                 run `helm upgrade --install` (only when no check failed)
#
# Default mode changes nothing: it reads the cluster (kubectl get / auth can-i),
# renders the chart, and on a namespace that exists runs a server-side dry run.
# Every check that fails prints what the cluster administrator has to do;
# docs/glasshouse/admin-request.md is the same list as a request.
# Exit: 0 all good (and installed with --apply), 2 something is missing, 1 error.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
CHART="$ROOT/deploy/helm/studio-web"
BASE_VALUES="$ROOT/deploy/helm/values-glasshouse.example.yaml"

NS=studio-glasshouse
CTX=webstudio
RELEASE=studio
TAG=""
PREFIX=""
KC_TAG=""
PULL_TOKEN_FILE=""
PULL_USER=AndrejK666
SESSION_IMAGE_NAME=cf-studio-theia
BUILD_NS=""
SESSION_TAG=""
APPLY=false
VALUES=()

while [ $# -gt 0 ]; do
  case "$1" in
    -n|--namespace) NS=$2; shift 2 ;;
    -c|--context) CTX=$2; shift 2 ;;
    -r|--release) RELEASE=$2; shift 2 ;;
    -f|--values) VALUES+=("$2"); shift 2 ;;
    --tag) TAG=$2; shift 2 ;;
    --image-prefix) PREFIX=${2%/}; shift 2 ;;
    --keycloak-tag) KC_TAG=$2; shift 2 ;;
    --session-tag) SESSION_TAG=$2; shift 2 ;;
    --session-image) SESSION_IMAGE_NAME=$2; shift 2 ;;
    --build-namespace) BUILD_NS=$2; shift 2 ;;
    --pull-token-file) PULL_TOKEN_FILE=$2; shift 2 ;;
    --pull-user) PULL_USER=$2; shift 2 ;;
    --apply) APPLY=true; shift ;;
    --dry-run) APPLY=false; shift ;;
    -h|--help) sed -n '2,36p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1 (see --help)" >&2; exit 1 ;;
  esac
done

K=(kubectl --context "$CTX")
H=(helm --kube-context "$CTX")
MISSING=()
WARNINGS=()
ok()   { printf '  ok    %s\n' "$*"; }
miss() { printf '  MISS  %s\n' "$1"; MISSING+=("$1${2:+ -- $2}"); }
warn() { printf '  warn  %s\n' "$*"; WARNINGS+=("$*"); }
section() { printf '\n== %s\n' "$*"; }

# Quantities, for comparisons: CPU in millicores, memory in MiB.
cpu_m() {
  local q=$1
  case "$q" in
    "") echo 0 ;;
    *m) echo "${q%m}" ;;
    *) awk -v q="$q" 'BEGIN { printf "%d", q * 1000 }' ;;
  esac
}
mem_mi() {
  local q=$1
  case "$q" in
    "") echo 0 ;;
    *Ki) echo $(( ${q%Ki} / 1024 )) ;;
    *Mi) echo "${q%Mi}" ;;
    *Gi) echo $(( ${q%Gi} * 1024 )) ;;
    *Ti) echo $(( ${q%Ti} * 1024 * 1024 )) ;;
    *k) echo $(( ${q%k} * 1000 / 1048576 )) ;;
    *M) echo $(( ${q%M} * 1000000 / 1048576 )) ;;
    *G) echo $(( ${q%G} * 1000000000 / 1048576 )) ;;
    *) echo $(( q / 1048576 )) ;;
  esac
}

section "Tools and context"
for t in kubectl helm; do
  command -v "$t" >/dev/null || { echo "need $t on PATH" >&2; exit 1; }
done
ok "$(helm version --short 2>/dev/null) / kubectl $(kubectl version --client -o json 2>/dev/null | sed -n 's/.*"gitVersion": *"\([^"]*\)".*/\1/p' | head -1)"
if ! kubectl config get-contexts "$CTX" >/dev/null 2>&1; then
  echo "no kube context '$CTX' (kubectl config get-contexts)" >&2; exit 1
fi
if ! "${K[@]}" auth whoami >/dev/null 2>&1 && ! "${K[@]}" get --raw /version >/dev/null 2>&1; then
  echo "cannot reach the cluster of context '$CTX'" >&2; exit 1
fi
ok "context $CTX, namespace $NS, release $RELEASE"

# ── Values → rendered chart ──────────────────────────────────────────────────
section "Render"
SETS=()
[ -n "$TAG" ] && SETS+=(--set-string "backend.image.tag=$TAG" --set-string "frontend.image.tag=$TAG"
                        --set-string "backend.sessions.image.tag=${SESSION_TAG:-$TAG}" --set-string "backend.fileStorage.image.tag=$TAG")
if [ -n "$PREFIX" ]; then
  SETS+=(--set-string "backend.image.repository=$PREFIX/studio-backend"
         --set-string "frontend.image.repository=$PREFIX/studio-frontend"
         --set-string "backend.fileStorage.image.repository=$PREFIX/file-storage-sidecar"
         --set-string "backend.sessions.image.repository=$PREFIX/$SESSION_IMAGE_NAME"
         --set-string "keycloak.image.repository=$PREFIX/cf-studio-keycloak")
fi
[ -n "$KC_TAG" ] && SETS+=(--set-string "keycloak.image.tag=$KC_TAG")
VFLAGS=(-f "$BASE_VALUES")
for v in "${VALUES[@]+"${VALUES[@]}"}"; do
  [ -f "$v" ] || { echo "no values file $v" >&2; exit 1; }
  VFLAGS+=(-f "$v")
done

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
RENDERED="$WORK/rendered.yaml"
if ! helm template "$RELEASE" "$CHART" -n "$NS" "${VFLAGS[@]}" "${SETS[@]+"${SETS[@]}"}" >"$RENDERED" 2>"$WORK/err"; then
  cat "$WORK/err" >&2; echo "helm template failed" >&2; exit 1
fi
ok "helm template: $(grep -c '^kind:' "$RENDERED") objects ($(grep '^kind:' "$RENDERED" | sort | uniq -c | awk '{printf "%s %s, ", $1, $3}' | sed 's/, $//'))"

envv() { # the value of a backend env var in the rendered Deployment
  { grep -A1 -- "- name: $1\$" "$RENDERED" || true; } | sed -n 's/^ *value: *"\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' | head -1
}
HOST=$(sed -n 's/^ *- host: *"\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' "$RENDERED" | head -1)
SESSION_IMAGE=$(envv STUDIO_SESSION_IMAGE)
S_CPU_REQ=$(envv STUDIO_SESSION_CPU_REQUEST);   S_MEM_REQ=$(envv STUDIO_SESSION_MEMORY_REQUEST)
S_CPU_LIM=$(envv STUDIO_SESSION_CPU_LIMIT);     S_MEM_LIM=$(envv STUDIO_SESSION_MEMORY_LIMIT)
WS_CLASS=$(envv STUDIO_WORKSPACE_STORAGE_CLASS)
SA=$(awk '/^kind: ServiceAccount/{f=1} f && /^  name:/{print $2; exit}' "$RENDERED")
PULL_SECRETS=$(awk '/imagePullSecrets:/{f=1; next} f && /- name:/{print $3; next} {f=0}' "$RENDERED" | sort -u)
IMAGES=$(sed -n 's/^ *image: *"\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' "$RENDERED" | sort -u)
echo "  host $HOST; session image $SESSION_IMAGE"
echo "  session requests ${S_CPU_REQ:-default} CPU / ${S_MEM_REQ:-default}, limits ${S_CPU_LIM:-default} CPU / ${S_MEM_LIM:-default}"

section "Values"
if grep -q 'REPLACE_ME' "$RENDERED"; then
  miss "an image tag is still sha-REPLACE_ME" "pass --tag sha-<commit> (and --keycloak-tag infra-vX.Y.Z) or set the tags in an overrides file"
else ok "no REPLACE_ME tags"; fi
for img in $IMAGES; do
  case "$img" in harbor.constr.dev/*)
    warn "image $img is on harbor.constr.dev: this cluster ($CTX) does not use Harbor (Dev/Test pull ghcr.io/andrejk666); pass --image-prefix or check the cluster can pull it" ;;
  esac
done
if grep -qE 'STUDIO_PLATFORM_ADMINS' "$RENDERED" && [ -z "$(envv STUDIO_PLATFORM_ADMINS)" ]; then
  warn "backend.platformAdmins is empty: nobody administers the installation until a subject id of ITS realm is set (after the first sign-in) and the release upgraded"
fi
KC_HOST=$(awk '/^kind: Deployment/{d=0} /name: .*keycloak$/{d=1} d && /KC_HOSTNAME$/{getline; print; exit}' "$RENDERED" | sed -n 's/.*value: *"\{0,1\}\([^"]*\)"\{0,1\}$/\1/p')
[ -n "$KC_HOST" ] && echo "  keycloak hostname $KC_HOST"

# ── Namespace ────────────────────────────────────────────────────────────────
section "Namespace $NS"
NS_EXISTS=false
if "${K[@]}" get ns "$NS" >/dev/null 2>&1; then
  NS_EXISTS=true
  ok "namespace exists ($("${K[@]}" get ns "$NS" -o jsonpath='{.metadata.labels.pod-security\.kubernetes\.io/enforce}' 2>/dev/null | sed 's/^/pod-security enforce=/'))"
else
  miss "namespace $NS does not exist" "admin: create it with the labels of studio-test (admin-request.md §1)"
fi

# ── LimitRange and quota ─────────────────────────────────────────────────────
section "LimitRange and ResourceQuota"
chart_lr=$(grep -c '^kind: LimitRange' "$RENDERED" || true)
chart_rq=$(grep -c '^kind: ResourceQuota' "$RENDERED" || true)
need_cpu=$(cpu_m "${S_CPU_LIM:-2}"); need_mem=$(mem_mi "${S_MEM_LIM:-2Gi}")
if $NS_EXISTS; then
  lrs=$("${K[@]}" -n "$NS" get limitrange -o jsonpath='{range .items[*]}{.metadata.name}{" "}{.metadata.annotations.meta\.helm\.sh/release-name}{" "}{range .spec.limits[?(@.type=="Container")]}{.max.cpu}{" "}{.max.memory}{end}{"\n"}{end}' 2>/dev/null || true)
  if [ -z "$lrs" ]; then
    if [ "$chart_lr" -gt 0 ]; then ok "no LimitRange yet; the chart creates one (capacity.enabled)"
    else warn "no LimitRange in $NS and the chart renders none: containers without limits are unbounded"; fi
  fi
  while read -r name owner mcpu mmem; do
    [ -n "$name" ] || continue
    if [ "$chart_lr" -gt 0 ] && [ "$owner" != "$RELEASE" ]; then
      miss "LimitRange $name exists and is not this release's: helm cannot adopt it" "admin: delete it (the chart's capacity block replaces it) or set capacity.enabled=false in the overrides"
    fi
    if [ "$owner" = "$RELEASE" ] && [ "$chart_lr" -gt 0 ]; then
      ok "LimitRange $name is this release's; helm sets max from capacity.containerDefaults.max"
    elif [ -n "$mcpu" ] && { [ "$(cpu_m "$mcpu")" -lt "$need_cpu" ] || [ "$(mem_mi "$mmem")" -lt "$need_mem" ]; }; then
      miss "LimitRange $name max is $mcpu CPU / $mmem per container, a session needs $S_CPU_LIM CPU / $S_MEM_LIM" "admin: raise max to >= 8 CPU / 16Gi (admin-request.md §2)"
    else
      ok "LimitRange $name max ${mcpu:-none} CPU / ${mmem:-none}"
    fi
  done <<<"$lrs"

  rqs=$("${K[@]}" -n "$NS" get resourcequota -o jsonpath='{range .items[*]}{.metadata.name}{" "}{.metadata.annotations.meta\.helm\.sh/release-name}{" "}{.spec.hard.limits\.cpu}{" "}{.status.used.limits\.cpu}{" "}{.spec.hard.limits\.memory}{" "}{.status.used.limits\.memory}{"\n"}{end}' 2>/dev/null || true)
  [ -z "$rqs" ] && { [ "$chart_rq" -gt 0 ] && ok "no ResourceQuota yet; the chart creates one" || warn "no ResourceQuota in $NS"; }
  while read -r name owner hcpu ucpu hmem umem; do
    [ -n "$name" ] || continue
    if [ "$chart_rq" -gt 0 ] && [ "$owner" != "$RELEASE" ]; then
      miss "ResourceQuota $name exists and is not this release's: helm cannot adopt it" "admin: delete it or set capacity.enabled=false in the overrides"
      continue
    fi
    [ "$owner" = "$RELEASE" ] && [ "$chart_rq" -gt 0 ] && { ok "ResourceQuota $name is this release's (capacity block)"; continue; }
    free_cpu=$(( $(cpu_m "${hcpu:-0}") - $(cpu_m "${ucpu:-0}") )); free_mem=$(( $(mem_mi "${hmem:-0}") - $(mem_mi "${umem:-0}") ))
    # The platform (backend, frontend, keycloak, prepull) ~ 4 CPU / 6Gi of limits, plus one session.
    want_cpu=$(( need_cpu + 4000 )); want_mem=$(( need_mem + 6144 ))
    if [ -n "$hcpu" ] && { [ "$free_cpu" -lt "$want_cpu" ] || [ "$free_mem" -lt "$want_mem" ]; }; then
      miss "ResourceQuota $name leaves ${free_cpu}m CPU / ${free_mem}Mi of limits; the platform + one session need ~${want_cpu}m / ${want_mem}Mi" "admin: raise limits.cpu/limits.memory (admin-request.md §2)"
    else ok "ResourceQuota $name: ${free_cpu}m CPU / ${free_mem}Mi of limits free"; fi
  done <<<"$rqs"
fi
# Does any node fit one session at all?
if alloc=$("${K[@]}" get nodes -l '!node-role.kubernetes.io/master,!node-role.kubernetes.io/control-plane' -o jsonpath='{range .items[*]}{.status.allocatable.cpu}{" "}{.status.allocatable.memory}{"\n"}{end}' 2>/dev/null) && [ -n "$alloc" ]; then
  best=$(while read -r c m; do echo "$(cpu_m "$c") $(mem_mi "$m")"; done <<<"$alloc" | sort -n -k2 | tail -1)
  if [ "${best%% *}" -lt "$(cpu_m "${S_CPU_REQ:-0}")" ] || [ "${best##* }" -lt "$(mem_mi "${S_MEM_REQ:-0}")" ]; then
    miss "no worker node has ${S_CPU_REQ} CPU / ${S_MEM_REQ} allocatable (largest: ${best%% *}m / ${best##* }Mi)" "lower backend.sessions.resources.requests"
  else ok "largest worker: ${best%% *}m CPU / ${best##* }Mi allocatable"; fi
fi

# ── Postgres (CNPG) and the other Secrets the chart reads ────────────────────
section "Postgres and Secrets"
if $NS_EXISTS; then
  if "${K[@]}" -n "$NS" get clusters.postgresql.cnpg.io >/dev/null 2>&1; then
    clusters=$("${K[@]}" -n "$NS" get clusters.postgresql.cnpg.io -o jsonpath='{range .items[*]}{.metadata.name}={.status.phase}{" "}{end}')
    [ -n "$clusters" ] && ok "CNPG cluster(s): $clusters" || miss "no CloudNativePG Cluster in $NS" "admin: deploy/k8s/cloudnative-pg/test-cluster.template.yaml with namespace $NS (admin-request.md §5)"
  else
    warn "cannot list CNPG clusters (CRD missing or no permission); checking only the Secrets"
  fi
fi
# name key optional? -- from every secretKeyRef, plus volume Secrets.
refs=$(sed -n 's/.*secretKeyRef: *{ *name: *\([^,]*\), *key: *\([^ ,}]*\)\(, *optional: *true\)\{0,1\}.*/\1 \2 \3/p' "$RENDERED" | sort -u)
vols=$(sed -n 's/^ *secretName: *"\{0,1\}\([^" ]*\)"\{0,1\}$/\1/p' "$RENDERED" | sort -u)
secret_names=$( { echo "$refs" | awk 'NF{print $1}'; echo "$vols"; } | sort -u)
for s in $secret_names; do
  [ -n "$s" ] || continue
  if ! $NS_EXISTS; then miss "Secret $s (namespace missing)"; continue; fi
  if ! "${K[@]}" -n "$NS" get secret "$s" >/dev/null 2>&1; then
    if echo "$refs" | awk -v s="$s" '$1==s && $3==""' | grep -q .; then
      miss "Secret $s is missing" "admin: create it (admin-request.md §5/§6 lists its keys)"
    elif echo "$vols" | grep -qx "$s"; then
      miss "Secret $s (mounted as a volume) is missing" "admin: create it"
    else warn "optional Secret $s is missing"; fi
    continue
  fi
  # Key names only (a key may be present and empty, e.g. a public client's secret).
  have=" $("${K[@]}" -n "$NS" get secret "$s" -o go-template='{{range $k, $v := .data}}{{$k}} {{end}}' 2>/dev/null) "
  absent=""
  for key in $(echo "$refs" | awk -v s="$s" '$1==s && $3=="" {print $2}'); do
    case "$have" in *" $key "*) ;; *) absent="$absent $key" ;; esac
  done
  [ -z "$absent" ] && ok "Secret $s" || miss "Secret $s lacks key(s):$absent"
done
# The realm and the OIDC issuer must name THIS host (values only compared, never printed).
if $NS_EXISTS && [ -n "$HOST" ]; then
  realm_secret=$(echo "$vols" | grep -m1 'keycloak-realm' || true)
  if [ -n "$realm_secret" ] && "${K[@]}" -n "$NS" get secret "$realm_secret" >/dev/null 2>&1; then
    if "${K[@]}" -n "$NS" get secret "$realm_secret" -o jsonpath='{.data.realm-studio\.json}' | base64 -d 2>/dev/null | grep -q "$HOST"; then
      ok "Keycloak realm ($realm_secret) names $HOST in its redirect URIs"
    else miss "Keycloak realm ($realm_secret, realm-studio.json) does not mention $HOST" "the studio client's redirectUris/webOrigins must be https://$HOST/*"; fi
  fi
  idp_secret=$(echo "$refs" | awk '$2=="issuer_url"{print $1; exit}')
  if [ -n "$idp_secret" ] && "${K[@]}" -n "$NS" get secret "$idp_secret" >/dev/null 2>&1; then
    if "${K[@]}" -n "$NS" get secret "$idp_secret" -o jsonpath='{.data.issuer_url}' | base64 -d 2>/dev/null | grep -q "^https://$HOST/"; then
      ok "OIDC issuer ($idp_secret) is on $HOST"
    else miss "$idp_secret issuer_url is not https://$HOST/auth/realms/studio" "set it to this installation's realm"; fi
  fi
fi

# ── Images and pull Secrets ──────────────────────────────────────────────────
section "Images"
for p in $PULL_SECRETS; do
  if $NS_EXISTS && [ "$("${K[@]}" -n "$NS" get secret "$p" -o jsonpath='{.type}' 2>/dev/null)" = "kubernetes.io/dockerconfigjson" ]; then
    ok "pull Secret $p"
  elif [ -n "$PULL_TOKEN_FILE" ]; then
    warn "pull Secret $p is missing; --apply creates it from $PULL_TOKEN_FILE"
  else
    miss "pull Secret $p is missing" "kubectl -n $NS create secret docker-registry $p --docker-server=ghcr.io --docker-username=<user> --docker-password=<read:packages token>, or pass --pull-token-file"
  fi
done
# Anonymous pull check, for ghcr.io only (registry API, no Docker needed).
anon_pullable() {
  local ref=$1 repo tag token
  case "$ref" in ghcr.io/*) ;; *) return 2 ;; esac
  repo=${ref#ghcr.io/}; tag=${repo##*:}; repo=${repo%:*}
  command -v curl >/dev/null || return 2
  token=$(curl -fsS "https://ghcr.io/token?scope=repository:$repo:pull" 2>/dev/null | sed -n 's/.*"token":"\([^"]*\)".*/\1/p')
  [ -n "$token" ] || return 1
  curl -fsS -o /dev/null -H "Authorization: Bearer $token" \
    -H 'Accept: application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json' \
    "https://ghcr.io/v2/$repo/manifests/$tag" 2>/dev/null
}
for img in $IMAGES; do
  case "$img" in *REPLACE_ME*) continue ;; esac
  if anon_pullable "$img"; then ok "$img (public)"
  else rc=$?
    if [ "$rc" = 2 ]; then warn "$img: not checked (not ghcr.io)"
    elif [ -n "$PULL_SECRETS" ]; then warn "$img: not anonymously pullable; relies on pull Secret $(echo $PULL_SECRETS) -- or it does not exist"
    else miss "$img is not anonymously pullable and the chart names no imagePullSecrets"; fi
  fi
done
# Session Pods are created by the backend with NO imagePullSecrets (the chart
# does not wire k8s_image_pull_secret), and pull IfNotPresent: the session
# image must be public, or already on every node (backend.sessions.prepull).
if [ -n "$SESSION_IMAGE" ] && [ "${SESSION_IMAGE#*REPLACE_ME}" = "$SESSION_IMAGE" ]; then
  if anon_pullable "$SESSION_IMAGE"; then ok "session image is public"
  elif grep -q 'session-prepull' "$RENDERED"; then
    warn "session image $SESSION_IMAGE is not public: only the prepull Pods (with the pull Secret) bring it to a node; a node they have not reached yet fails the session with ErrImagePull. Make the ghcr package public."
  else miss "session image $SESSION_IMAGE is not public and prepull is off" "make the package public or enable backend.sessions.prepull"; fi
fi

# ── DNS ──────────────────────────────────────────────────────────────────────
section "DNS and TLS"
resolve() {
  local h=$1
  if command -v getent >/dev/null && getent hosts "$h" >/dev/null 2>&1; then return 0; fi
  if command -v dig >/dev/null; then [ -n "$(dig +short "$h" 2>/dev/null)" ] && return 0; fi
  if command -v nslookup >/dev/null; then nslookup "$h" 2>/dev/null | awk '/^Name:/{f=1} f && /^Address/{found=1} END{exit !found}' && return 0; fi
  return 1
}
if [ -z "$HOST" ]; then miss "no ingress host rendered (global.hostname)"
elif resolve "$HOST"; then ok "$HOST resolves"
else miss "$HOST does not resolve" "admin: a DNS record for $HOST like studio-test.cfabric.org's (Cloudflare-proxied, origin = Traefik LB) -- admin-request.md §3"; fi
if grep -q '^  tls:' "$RENDERED"; then ok "ingress carries TLS"
else echo "  info  ingress has no tls: block; TLS is terminated in front of Traefik, as for studio-test.cfabric.org"; fi

# ── RBAC ─────────────────────────────────────────────────────────────────────
section "RBAC"
if grep -q '^kind: Role$' "$RENDERED"; then
  ok "the chart creates the sessions Role (backend.sessions.rbac.create)"
  can="$("${K[@]}" auth can-i create roles -n "$NS" 2>/dev/null || true)"
  [ "$can" = yes ] || miss "you may not create Roles in $NS" "set backend.sessions.rbac.create=false and have the admin bootstrap the Role"
elif $NS_EXISTS; then
  for r in pods services persistentvolumeclaims; do
    case "$r" in persistentvolumeclaims) [ "$(envv STUDIO_WORKSPACE_PERSISTENT)" = true ] || continue ;; esac
    for verb in create get list watch delete; do
      if ! out=$("${K[@]}" auth can-i "$verb" "$r" -n "$NS" --as "system:serviceaccount:$NS:$SA" 2>&1); then
        case "$out" in
          no*) miss "ServiceAccount $SA may not $verb $r" "admin: the sessions Role (admin-request.md §4)"; break ;;
          *) warn "cannot check $SA's rights (impersonation denied?)"; break 2 ;;
        esac
      fi
    done
  done
  echo "  info  checked $SA's rights over session Pods/Services/claims"
fi
if $NS_EXISTS; then
  for kind in $(grep '^kind:' "$RENDERED" | awk '{print $2}' | sort -u); do
    res=$(echo "$kind" | tr '[:upper:]' '[:lower:]')
    [ "$("${K[@]}" auth can-i create "$res" -n "$NS" 2>/dev/null || true)" = yes ] || miss "you may not create $kind in $NS" "the deployer needs it, or an admin installs"
  done
fi
if [ -n "$WS_CLASS" ]; then
  if "${K[@]}" get storageclass "$WS_CLASS" >/dev/null 2>&1; then ok "storage class $WS_CLASS"
  else miss "storage class $WS_CLASS does not exist"; fi
fi

# ── The build namespace (environments/build.rs) ─────────────────────────────
# The gear is built by Studio's build Job (prepare, rootless BuildKit, publish)
# in the project's build namespace, not in the IDE. The `build` container asks
# for 2 CPU / 4Gi and may use 6 CPU / 10Gi (hard-coded in build.rs), needs
# seccomp and AppArmor Unconfined (rootless BuildKit), and keeps BuildKit's
# state in a 40Gi emptyDir plus a 20Gi one for the work tree.
if [ -n "$BUILD_NS" ]; then
  section "Build namespace $BUILD_NS"
  if "${K[@]}" get ns "$BUILD_NS" >/dev/null 2>&1; then
    ok "namespace exists"
    psa=$("${K[@]}" get ns "$BUILD_NS" -o jsonpath='{.metadata.labels.pod-security\.kubernetes\.io/enforce}')
    case "$psa" in
      baseline|restricted) miss "$BUILD_NS enforces pod-security $psa: the BuildKit container (seccomp/AppArmor Unconfined) is refused" "admin: pod-security.kubernetes.io/enforce=privileged on $BUILD_NS (admin-request.md §7)" ;;
      *) ok "pod-security enforce=${psa:-unset (cluster default)}" ;;
    esac
    blr=$("${K[@]}" -n "$BUILD_NS" get limitrange -o jsonpath='{range .items[*]}{range .spec.limits[?(@.type=="Container")]}{.max.cpu}{" "}{.max.memory}{"
"}{end}{end}' 2>/dev/null || true)
    while read -r mcpu mmem; do
      [ -n "$mcpu$mmem" ] || continue
      if [ "$(cpu_m "${mcpu:-1000000}")" -lt 6000 ] || [ "$(mem_mi "${mmem:-1Ti}")" -lt 10240 ]; then
        miss "$BUILD_NS LimitRange max $mcpu CPU / $mmem refuses the build container (6 CPU / 10Gi)" "admin: max >= 8 CPU / 14Gi (admin-request.md §7)"
      else ok "$BUILD_NS LimitRange max $mcpu / $mmem"; fi
    done <<<"$blr"
    [ -z "$blr" ] && ok "no LimitRange in $BUILD_NS"
    bq=$("${K[@]}" -n "$BUILD_NS" get resourcequota -o jsonpath='{range .items[*]}{.metadata.name}: limits {.spec.hard.limits\.cpu} CPU / {.spec.hard.limits\.memory}{"
"}{end}' 2>/dev/null || true)
    [ -n "$bq" ] && echo "  info  quota $bq (a build needs ~9 CPU / ~13Gi of limits)" || ok "no ResourceQuota in $BUILD_NS"
  else
    echo "  info  $BUILD_NS does not exist yet: the environment's cluster connection creates it on the first build (it may create namespaces labelled managed-by=constructor-studio)"
  fi
fi

# ── Server-side dry run ──────────────────────────────────────────────────────
HFLAGS=(upgrade --install "$RELEASE" "$CHART" -n "$NS" "${VFLAGS[@]}" "${SETS[@]+"${SETS[@]}"}")
if $NS_EXISTS; then
  section "Server-side dry run"
  if "${H[@]}" "${HFLAGS[@]}" --dry-run=server >"$WORK/dry" 2>&1; then ok "the API server accepts every object"
  else miss "helm --dry-run=server failed: $(tail -3 "$WORK/dry" | tr '\n' ' ')"; fi
fi

# ── Verdict ──────────────────────────────────────────────────────────────────
section "Result"
if [ "${#MISSING[@]}" -gt 0 ]; then
  echo "Missing (${#MISSING[@]}), for the cluster administrator -- see docs/glasshouse/admin-request.md:"
  for m in "${MISSING[@]}"; do echo "  - $m"; done
fi
[ "${#WARNINGS[@]}" -gt 0 ] && { echo "Warnings (${#WARNINGS[@]}):"; for w in "${WARNINGS[@]}"; do echo "  - $w"; done; }

if ! $APPLY; then
  echo
  echo "Dry run: nothing was changed. The install would be:"
  printf '  helm --kube-context %s' "$CTX"; printf ' %q' "${HFLAGS[@]}"; echo " --wait --timeout 20m"
  [ "${#MISSING[@]}" -eq 0 ] && exit 0 || exit 2
fi
if [ "${#MISSING[@]}" -gt 0 ]; then
  echo "Not installing: fix the missing items first." >&2; exit 2
fi

section "Install"
if [ -n "$PULL_TOKEN_FILE" ]; then
  [ -s "$PULL_TOKEN_FILE" ] || { echo "empty $PULL_TOKEN_FILE" >&2; exit 1; }
  for p in $PULL_SECRETS; do
    "${K[@]}" -n "$NS" create secret docker-registry "$p" \
      --docker-server=ghcr.io --docker-username="$PULL_USER" \
      --docker-password="$(tr -d '\r\n' <"$PULL_TOKEN_FILE")" \
      --dry-run=client -o yaml | "${K[@]}" -n "$NS" apply -f -
  done
fi
# Helm 4 renamed --atomic.
case "$(helm version --short 2>/dev/null)" in v3*) ROLLBACK=--atomic ;; *) ROLLBACK=--rollback-on-failure ;; esac
"${H[@]}" "${HFLAGS[@]}" "$ROLLBACK" --wait --timeout 20m --history-max 10
"${K[@]}" -n "$NS" get deploy -o custom-columns=NAME:.metadata.name,READY:.status.readyReplicas,IMAGE:.spec.template.spec.containers[0].image
echo "Installed. Next: sign in at https://$HOST, set backend.platformAdmins to your subject id, upgrade again (docs/glasshouse/demo-b.md, Rehearsal)."
if grep -q 'app.kubernetes.io/component: spec-graph' "$RENDERED"; then
  echo "Then the Spec graph kit for every organization: STUDIO_TOKEN=<your access token> bash scripts/glasshouse/install-kits.sh --url https://$HOST"
fi
