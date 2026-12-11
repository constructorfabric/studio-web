#!/usr/bin/env bash
# Gitea beside Studio on TEST: the installation's Git, where vendor snapshots
# land (docs/glasshouse/test-rollout.md). The cluster counterpart of
# `local-cluster.sh gitea`. Manifests: deploy/glasshouse/gitea/gitea.yaml.
#
#   bash scripts/glasshouse/test-gitea.sh up [--dry-run]   # apply, wait, admin + token
#   bash scripts/glasshouse/test-gitea.sh status
#   bash scripts/glasshouse/test-gitea.sh down [--purge]   # --purge drops the data and the Secret
#   bash scripts/glasshouse/test-gitea.sh connect          # Studio's organization connection
#
# `up` makes the administrator `glasshouse-admin` (generated password), the
# private organization `glasshouse` and an access token for Studio
# (write:repository, write:organization, read:user), and keeps all of it in
# the Secret `gitea-admin` (keys url, org, username, password, token). Nothing
# secret is printed or written to disk; a Secret that is already there is
# kept (`up --rotate-token` replaces the token).
#
# `connect` makes the organization's `gitea` connection in Studio from that
# Secret: STUDIO_API (…/cf), STUDIO_TOKEN_FILE (or STUDIO_TOKEN), ORG_ID.
# It needs a backend with the gitea driver (the glasshouse rollout).
#
# Environment: KUBE_CONTEXT (webstudio), GITEA_NAMESPACE (studio-test).
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
MANIFEST=$ROOT/deploy/glasshouse/gitea/gitea.yaml
CTX=${KUBE_CONTEXT:-webstudio}
NS=${GITEA_NAMESPACE:-studio-test}
URL=https://studio-test.cfabric.org/gitea
ORG=glasshouse
ADMIN=glasshouse-admin
SECRET=gitea-admin
CONN_LABEL="glasshouse (TEST Gitea)"
K=(kubectl --context "$CTX" -n "$NS")

die() { echo "test-gitea: $*" >&2; exit 1; }
say() { printf '\n== %s\n' "$*"; }

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
chmod 700 "$WORK"

# node on Windows reads C:/… paths, not /tmp/…
wpath() { if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf %s "$1"; fi; }
b64() { printf '%s' "$1" | base64 | tr -d '\r\n'; }
random_secret() { head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 32; }
gexec() { "${K[@]}" exec -i deploy/gitea -c gitea -- "$@"; }
# Gitea's own answer: the portal's SPA answers 200 with its index.html for any
# path under its host, /gitea included, until the Ingress below takes it.
healthz() { if curl -fsS "$URL/api/healthz" 2>/dev/null | grep -q '"status": *"pass"'; then echo 200; else echo 'not Gitea'; fi; }

quota() {
  "${K[@]}" get resourcequota "$NS" \
    -o jsonpath='{"limits.cpu "}{.status.used.limits\.cpu}{"/"}{.status.hard.limits\.cpu}{"  limits.memory "}{.status.used.limits\.memory}{"/"}{.status.hard.limits\.memory}{"  requests.storage "}{.status.used.requests\.storage}{"/"}{.status.hard.requests\.storage}{"  pvc "}{.status.used.persistentvolumeclaims}{"/"}{.status.hard.persistentvolumeclaims}{"\n"}' 2>/dev/null || echo "(no quota $NS)"
}

up() {
  local dry=false rotate=false
  for a in "$@"; do
    case "$a" in
      --dry-run) dry=true ;;
      --rotate-token) rotate=true ;;
      *) die "up: unknown argument $a" ;;
    esac
  done
  say "quota in $NS (gitea adds limits 1.2 CPU / 1088Mi, 10Gi storage, 1 PVC)"
  quota
  if $dry; then
    say "manifests ($MANIFEST)"
    cat "$MANIFEST"
    say "server-side dry run (admission, LimitRange, quota)"
    kubectl --context "$CTX" apply --dry-run=server -f "$MANIFEST"
    return
  fi

  say "apply"
  kubectl --context "$CTX" apply -f "$MANIFEST"
  "${K[@]}" rollout status deploy/gitea --timeout=300s
  say "ingress $URL"
  local code="" _
  for _ in $(seq 1 30); do
    code=$(healthz)
    [ "$code" = 200 ] && break
    sleep 5
  done
  [ "$code" = 200 ] || die "$URL/api/healthz answers ${code:-nothing} (kubectl -n $NS logs deploy/gitea -c proxy)"
  echo "answers 200"

  if "${K[@]}" get secret "$SECRET" >/dev/null 2>&1 && ! $rotate; then
    say "Secret $SECRET is there: kept (up --rotate-token makes a new token)"
    return
  fi

  say "administrator $ADMIN and Studio's token"
  local password token
  password=$(random_secret)
  # The password goes in on stdin, never on a command line.
  if gexec gitea admin user list --admin 2>/dev/null | awk 'NR > 1 {print $2}' | grep -qx "$ADMIN"; then
    printf '%s\n' "$password" | gexec sh -c \
      'read -r P; gitea admin user change-password --username "$0" --password "$P" --must-change-password=false' "$ADMIN" >/dev/null
  else
    printf '%s\n' "$password" | gexec sh -c \
      'read -r P; gitea admin user create --admin --username "$0" --email "$0@glasshouse.example" --password "$P" --must-change-password=false' "$ADMIN" >/dev/null
  fi
  token=$(gexec gitea admin user generate-access-token --username "$ADMIN" \
    --token-name "studio-$(date +%Y%m%d%H%M%S)" \
    --scopes write:repository,write:organization,read:user --raw 2>/dev/null | tr -d '\r\n')
  [ -n "$token" ] || die "Gitea made no access token (kubectl -n $NS logs deploy/gitea -c gitea)"

  ( umask 077; printf 'Authorization: token %s\n' "$token" > "$WORK/auth" )
  say "organization $ORG"
  if [ "$(curl -sS -o /dev/null -w '%{http_code}' -H @"$WORK/auth" "$URL/api/v1/orgs/$ORG")" != 200 ]; then
    curl -fsS -o /dev/null -X POST -H @"$WORK/auth" -H 'content-type: application/json' \
      --data-binary "{\"username\":\"$ORG\",\"visibility\":\"private\",\"full_name\":\"Glasshouse\"}" \
      "$URL/api/v1/orgs" || die "could not make the organization $ORG"
    echo "made"
  else
    echo "is there"
  fi

  say "Secret $SECRET"
  # The values reach kubectl on stdin, never in argv.
  {
    printf 'apiVersion: v1\nkind: Secret\nmetadata:\n  name: %s\n  namespace: %s\n' "$SECRET" "$NS"
    printf '  labels: { app.kubernetes.io/name: gitea, app.kubernetes.io/part-of: glasshouse }\n'
    printf 'type: Opaque\ndata:\n'
    printf '  url: %s\n  org: %s\n  username: %s\n' "$(b64 "$URL")" "$(b64 "$ORG")" "$(b64 "$ADMIN")"
    printf '  password: %s\n  token: %s\n' "$(b64 "$password")" "$(b64 "$token")"
  } | "${K[@]}" apply -f - >/dev/null
  unset password token
  echo "written (keys url, org, username, password, token)"
  echo "Gitea: $URL/ (sign in as $ADMIN; the password is in the Secret $NS/$SECRET)"
}

status() {
  say "gitea in $NS ($CTX)"
  "${K[@]}" get deploy,pod,svc,ingress,pvc -l app.kubernetes.io/name=gitea 2>&1
  say "ingress"
  echo "$URL/api/healthz -> $(healthz)"
  say "Secret $SECRET"
  # Key names only, never the values.
  if "${K[@]}" get secret "$SECRET" >/dev/null 2>&1; then
    echo "keys: $("${K[@]}" get secret "$SECRET" -o go-template='{{range $k, $v := .data}}{{$k}} {{end}}')"
  else
    echo "(none: run up)"
  fi
  say "quota"
  quota
}

down() {
  local purge=false
  [ "${1:-}" = --purge ] && purge=true
  say "removing Gitea from $NS"
  "${K[@]}" delete ingress/gitea svc/gitea deploy/gitea configmap/gitea-proxy --ignore-not-found
  if $purge; then
    "${K[@]}" delete pvc/gitea-data "secret/$SECRET" --ignore-not-found
    echo "its data and the Secret $SECRET are gone"
  else
    echo "its data (pvc/gitea-data) and the Secret $SECRET stay (down --purge drops them)"
  fi
}

connect() {
  local api=${STUDIO_API:-} org=${ORG_ID:-} studio_token
  [ -n "$api" ] || die "STUDIO_API is not set (the gateway, https://studio-test.cfabric.org/cf)"
  [ -n "$org" ] || die "ORG_ID is not set (the organization's tenant id)"
  api=${api%/}
  command -v node >/dev/null || die "node is needed for JSON"
  if [ -n "${STUDIO_TOKEN_FILE:-}" ]; then
    studio_token=$(tr -d '\r\n' < "$STUDIO_TOKEN_FILE")
  else
    studio_token=${STUDIO_TOKEN:-}
  fi
  [ -n "$studio_token" ] || die "no Studio token: STUDIO_TOKEN_FILE or STUDIO_TOKEN"
  ( umask 077; printf 'Authorization: Bearer %s\n' "$studio_token" > "$WORK/studio-auth" )
  unset studio_token STUDIO_TOKEN

  local listing="$WORK/connections.json" id
  find_id() {
    curl -fsS -H @"$WORK/studio-auth" "$api/studio-connector/v1/connections?tenant=$org" > "$(wpath "$listing")"
    L=$CONN_LABEL node -e 'const v=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8"));
      const c=(v.items||[]).find(c=>c.provider==="gitea"&&c.label===process.env.L&&!c.inherited);
      if(c)console.log(c.id)' "$(wpath "$listing")"
  }
  id=$(find_id)
  if [ -z "$id" ]; then
    # The Gitea token goes from the Secret into a 600 file, then into the body.
    ( umask 077
      "${K[@]}" get secret "$SECRET" -o jsonpath='{.data.token}' | base64 -d > "$WORK/gitea-token" )
    [ -s "$WORK/gitea-token" ] || die "no token in the Secret $SECRET: run up"
    ( umask 077
      L=$CONN_LABEL B=$URL O=$org node -e 'const fs=require("fs");
        const t=fs.readFileSync(process.argv[1],"utf8").trim();
        fs.writeFileSync(process.argv[2], JSON.stringify({provider:"gitea",label:process.env.L,
          base_url:process.env.B,token:t,scope:"organization",owner_tenant_id:process.env.O}))' \
        "$(wpath "$WORK/gitea-token")" "$(wpath "$WORK/body.json")" )
    local code
    code=$(curl -sS -o "$WORK/answer.json" -w '%{http_code}' -X POST -H @"$WORK/studio-auth" \
      -H 'content-type: application/json' --data-binary @"$WORK/body.json" \
      "$api/studio-connector/v1/connections")
    case "$code" in
      2??) ;;
      *) die "Studio refused the connection ($code): $(cat "$WORK/answer.json")" ;;
    esac
    id=$(find_id)
  fi
  [ -n "$id" ] || die "the connection was not found after it was made"
  echo "GITEA_CONNECTION=$id"
}

cmd=${1:-}
[ $# -gt 0 ] && shift
case "$cmd" in
  up) up "$@" ;;
  status) status ;;
  down) down "$@" ;;
  connect) connect ;;
  *) sed -n '2,22p' "$0"; exit 2 ;;
esac
