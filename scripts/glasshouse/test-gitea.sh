#!/usr/bin/env bash
# Gitea beside Studio, in Studio's namespace on DEV or TEST: the installation's
# Git, where vendor snapshots land (docs/glasshouse/test-rollout.md). The
# cluster counterpart of `local-cluster.sh gitea`. Manifests:
# deploy/glasshouse/gitea/gitea.template.yaml, filled in here.
#
# "3. Deploy Infrastructure" (.github/workflows/studio-delivery.yml) runs `up`
# for the glasshouse edition, with its own kube context and the environment's
# namespace and host; by hand it does the same.
#
#   bash scripts/glasshouse/test-gitea.sh up [--dry-run] [--rotate-token]
#   bash scripts/glasshouse/test-gitea.sh render           # the filled-in manifests
#   bash scripts/glasshouse/test-gitea.sh status
#   bash scripts/glasshouse/test-gitea.sh down [--purge]   # --purge drops the data and the Secret
#   bash scripts/glasshouse/test-gitea.sh connect          # Studio's organization connection
#
# `up` installs or upgrades Gitea and converges, every time, on: the
# administrator `glasshouse-admin` (generated password), the private
# organization `glasshouse` and an access token for Studio (write:repository,
# write:organization, read:user), all kept in the Secret `gitea-admin` (keys
# url, org, username, password, token). Nothing secret is printed or written
# outside a mode-600 temporary directory. A Secret that is already there is
# kept: a missing password is generated, and a token is made only when the
# Secret has none, or Gitea refuses it (`up --rotate-token` makes a new one).
# The deployer may not `kubectl exec`, so `up` uses none: Gitea's init
# container makes the administrator from the Secret (and sets its password to
# the Secret's), and the token and the organization go through Gitea's API at
# its public address. The Secret is written before Gitea starts, never applied
# (`kubectl create`, then `patch`): no copy of a value in an annotation.
#
# The backend reads the Secret at its start only (backend.installationGit):
# after `up` changed it, restart the backend; the deploy job does.
#
# `connect` makes the organization's `gitea` connection in Studio from that
# Secret: STUDIO_API (…/cf), STUDIO_TOKEN_FILE (or STUDIO_TOKEN), ORG_ID.
# It needs a backend with the gitea driver (the glasshouse rollout).
#
# Environment: GITEA_ENVIRONMENT (test, or dev) names the defaults of
# GITEA_NAMESPACE (studio-<environment>) and GITEA_HOST
# (studio-<environment>.cfabric.org, the portal's host); GITEA_URL
# (https://<host>/gitea); KUBE_CONTEXT (webstudio).
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
TEMPLATE=$ROOT/deploy/glasshouse/gitea/gitea.template.yaml
ENVIRONMENT=${GITEA_ENVIRONMENT:-test}
CTX=${KUBE_CONTEXT:-webstudio}
NS=${GITEA_NAMESPACE:-studio-$ENVIRONMENT}
HOST=${GITEA_HOST:-studio-$ENVIRONMENT.cfabric.org}
URL=${GITEA_URL:-https://$HOST/gitea}
URL=${URL%/}
ORG=glasshouse
ADMIN=glasshouse-admin
SECRET=gitea-admin
CONN_LABEL="glasshouse ($(printf %s "${NS#studio-}" | tr '[:lower:]' '[:upper:]') Gitea)"
K=(kubectl --context "$CTX" -n "$NS")

die() { echo "test-gitea: $*" >&2; exit 1; }
say() { printf '\n== %s\n' "$*"; }

# Both go into sed and into the manifests: names, nothing else.
[[ "$NS" =~ ^[a-z0-9]([-a-z0-9]*[a-z0-9])?$ ]] || die "GITEA_NAMESPACE '$NS' is not a namespace name"
[[ "$HOST" =~ ^[a-z0-9]([-a-z0-9.]*[a-z0-9])?$ ]] || die "GITEA_HOST '$HOST' is not a host name"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
chmod 700 "$WORK"

# node and kubectl on Windows read C:/… paths, not /tmp/…
wpath() { if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf %s "$1"; fi; }
b64() { printf '%s' "$1" | base64 | tr -d '\r\n'; }
random_secret() { head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 32; }
# A value that is in a log is masked there (GitHub Actions); elsewhere nothing.
mask_file() { if [ "${GITHUB_ACTIONS:-}" = true ] && [ -s "$1" ]; then printf '::add-mask::%s\n' "$(cat "$1")"; fi; }
# Gitea's own answer: the portal's SPA answers 200 with its index.html for any
# path under its host, /gitea included, until the Ingress below takes it.
healthz() { if grep -q '"status": *"pass"' <<<"$(curl -fsS "$URL/api/healthz" 2>/dev/null)"; then echo 200; else echo 'not Gitea'; fi; }

quota() {
  "${K[@]}" get resourcequota "$NS" \
    -o jsonpath='{"limits.cpu "}{.status.used.limits\.cpu}{"/"}{.status.hard.limits\.cpu}{"  limits.memory "}{.status.used.limits\.memory}{"/"}{.status.hard.limits\.memory}{"  requests.storage "}{.status.used.requests\.storage}{"/"}{.status.hard.requests\.storage}{"  pvc "}{.status.used.persistentvolumeclaims}{"/"}{.status.hard.persistentvolumeclaims}{"\n"}' 2>/dev/null \
    || echo "(no quota $NS, or this account may not read it)"
}

render() {
  sed -e "s#\${NAMESPACE}#$NS#g" -e "s#\${HOST}#$HOST#g" "$TEMPLATE" > "$WORK/gitea.yaml"
  # shellcheck disable=SC2016 # a literal ${, the placeholders' start
  if grep -nF '${' "$WORK/gitea.yaml" >&2; then die "a placeholder is left in $TEMPLATE"; fi
}

# The Secret's key $1 into the file $2 (mode 600); false when it has none.
secret_key() {
  ( umask 077
    "${K[@]}" get secret "$SECRET" -o "jsonpath={.data.$1}" 2>/dev/null | base64 -d > "$2" ) || true
  [ -s "$2" ]
}

# Merge the keys given as name=file pairs into the Secret; the values go
# through a mode-600 file, never argv.
patch_secret() {
  local pair sep=""
  ( umask 077
    { printf '{"data":{'
      for pair in "$@"; do
        printf '%s"%s":"%s"' "$sep" "${pair%%=*}" "$(base64 < "${pair#*=}" | tr -d '\r\n')"
        sep=,
      done
      printf '}}\n'
    } > "$WORK/patch.json" )
  "${K[@]}" patch secret "$SECRET" --type merge --patch-file "$(wpath "$WORK/patch.json")" >/dev/null
  rm -f "$WORK/patch.json"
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
  render
  say "Gitea in $NS at $URL/ (context $CTX)"
  say "quota in $NS (gitea adds limits 1.2 CPU / 1088Mi, 10Gi storage, 1 PVC)"
  quota
  if $dry; then
    say "manifests ($TEMPLATE, filled in)"
    cat "$WORK/gitea.yaml"
    say "server-side dry run (admission, LimitRange, quota)"
    "${K[@]}" apply --dry-run=server -f "$(wpath "$WORK/gitea.yaml")"
    return
  fi

  # 1. The administrator's name and password, before Gitea starts: its init
  # container makes the administrator from them.
  local password_written=false
  local -a changed=()
  ( umask 077; printf '%s' "$URL" > "$WORK/url"; printf '%s' "$ORG" > "$WORK/org" )
  if "${K[@]}" get secret "$SECRET" >/dev/null 2>&1; then
    if ! secret_key username "$WORK/username"; then
      ( umask 077; printf '%s' "$ADMIN" > "$WORK/username" )
      changed+=(username="$WORK/username")
      password_written=true
    fi
    if ! secret_key password "$WORK/password"; then
      ( umask 077; random_secret > "$WORK/password" )
      changed+=(password="$WORK/password")
      password_written=true
    fi
    # The address and the organization follow this environment.
    if ! secret_key url "$WORK/url.now" || ! cmp -s "$WORK/url" "$WORK/url.now"; then
      changed+=(url="$WORK/url")
    fi
    if ! secret_key org "$WORK/org.now" || ! cmp -s "$WORK/org" "$WORK/org.now"; then
      changed+=(org="$WORK/org")
    fi
    if [ "${#changed[@]}" -eq 0 ]; then
      say "Secret $SECRET is there: kept"
    else
      say "Secret $SECRET is there: written ${changed[*]%%=*}"
      patch_secret "${changed[@]}"
    fi
  else
    ( umask 077; printf '%s' "$ADMIN" > "$WORK/username" )
    say "Secret $SECRET: made (url, org, username, password; the token follows)"
    ( umask 077; random_secret > "$WORK/password" )
    # The values reach kubectl on stdin, never in argv.
    {
      printf 'apiVersion: v1\nkind: Secret\nmetadata:\n  name: %s\n  namespace: %s\n' "$SECRET" "$NS"
      printf '  labels: { app.kubernetes.io/name: gitea, app.kubernetes.io/part-of: glasshouse }\n'
      printf 'type: Opaque\ndata:\n'
      printf '  url: %s\n  org: %s\n  username: %s\n' "$(b64 "$URL")" "$(b64 "$ORG")" "$(b64 "$ADMIN")"
      printf '  password: %s\n' "$(base64 < "$WORK/password" | tr -d '\r\n')"
    } | "${K[@]}" create -f - >/dev/null
    password_written=true
  fi
  mask_file "$WORK/password"

  # 2. Gitea itself. A new password reaches a running Gitea through its init
  # container, so it is restarted then.
  local existed=false
  "${K[@]}" get deploy/gitea >/dev/null 2>&1 && existed=true
  say "apply"
  "${K[@]}" apply -f "$(wpath "$WORK/gitea.yaml")"
  if $password_written && $existed; then
    "${K[@]}" rollout restart deploy/gitea
  fi
  if ! "${K[@]}" rollout status deploy/gitea --timeout=300s; then
    "${K[@]}" get events --sort-by=.lastTimestamp 2>/dev/null | tail -n 15 >&2 || true
    die "Gitea did not become ready (kubectl -n $NS logs deploy/gitea -c admin, -c gitea; the quota)"
  fi
  say "ingress $URL"
  local code="" _
  for _ in $(seq 1 30); do
    code=$(healthz)
    [ "$code" = 200 ] && break
    sleep 5
  done
  [ "$code" = 200 ] || die "$URL/api/healthz answers ${code:-nothing} (kubectl -n $NS logs deploy/gitea -c proxy)"
  echo "answers 200"

  # 3. Studio's token: kept while Gitea takes it.
  local make_token=true
  if ! $rotate && secret_key token "$WORK/token"; then
    mask_file "$WORK/token"
    ( umask 077; printf 'Authorization: token %s\n' "$(cat "$WORK/token")" > "$WORK/auth" )
    code=$(curl -sS -o /dev/null -w '%{http_code}' -H @"$WORK/auth" "$URL/api/v1/user")
    case "$code" in
      200) make_token=false; say "token in $SECRET: Gitea takes it, kept" ;;
      401|403) say "token in $SECRET: Gitea refuses it ($code), a new one" ;;
      *) die "Gitea answers $code to the token in $SECRET" ;;
    esac
  fi
  if $make_token; then
    say "Studio's token (as $(cat "$WORK/username"))"
    ( umask 077
      printf 'Authorization: Basic %s\n' "$({ cat "$WORK/username"; printf ':'; cat "$WORK/password"; } | base64 | tr -d '\r\n')" \
        > "$WORK/basic" )
    code=$(curl -sS -o "$WORK/answer.json" -w '%{http_code}' -X POST -H @"$WORK/basic" \
      -H 'content-type: application/json' \
      --data-binary "{\"name\":\"studio-$(date +%Y%m%d%H%M%S)\",\"scopes\":[\"write:repository\",\"write:organization\",\"read:user\"]}" \
      "$URL/api/v1/users/$(cat "$WORK/username")/tokens")
    # A refusal names no secret; a 201 is never printed.
    [ "$code" = 201 ] || die "Gitea made no token ($code: $(head -c 300 "$WORK/answer.json"); kubectl -n $NS logs deploy/gitea -c admin)"
    ( umask 077; sed -n 's/.*"sha1": *"\([^"]*\)".*/\1/p' "$WORK/answer.json" > "$WORK/token" )
    rm -f "$WORK/answer.json" "$WORK/basic"
    grep -qE '^[A-Za-z0-9_]+$' "$WORK/token" || die "Gitea's answer held no token"
    mask_file "$WORK/token"
    ( umask 077; printf 'Authorization: token %s\n' "$(cat "$WORK/token")" > "$WORK/auth" )
    patch_secret token="$WORK/token"
    echo "written to $SECRET (key token)"
  fi

  # 4. The organization Studio's Git spaces and snapshots go to.
  say "organization $ORG"
  code=$(curl -sS -o /dev/null -w '%{http_code}' -H @"$WORK/auth" "$URL/api/v1/orgs/$ORG")
  case "$code" in
    200) echo "is there" ;;
    404)
      curl -fsS -o /dev/null -X POST -H @"$WORK/auth" -H 'content-type: application/json' \
        --data-binary "{\"username\":\"$ORG\",\"visibility\":\"private\",\"full_name\":\"Glasshouse\"}" \
        "$URL/api/v1/orgs" || die "could not make the organization $ORG"
      echo "made"
      ;;
    *) die "Gitea answers $code for the organization $ORG" ;;
  esac
  echo "Gitea: $URL/ (sign in as $(cat "$WORK/username"); the password is in the Secret $NS/$SECRET)"
}

status() {
  say "gitea in $NS ($CTX)"
  "${K[@]}" get deploy,pod,svc,ingress,pvc -l app.kubernetes.io/name=gitea 2>&1
  say "ingress"
  echo "$URL/api/healthz -> $(healthz)"
  say "Secret $SECRET"
  # Key names only, never the values.
  if "${K[@]}" get secret "$SECRET" >/dev/null 2>&1; then
    # shellcheck disable=SC2016 # a go-template, not a shell expansion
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
  [ -n "$api" ] || die "STUDIO_API is not set (the gateway, https://$HOST/cf)"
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
    secret_key token "$WORK/gitea-token" || die "no token in the Secret $SECRET: run up"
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
  render) render; cat "$WORK/gitea.yaml" ;;
  status) status ;;
  down) down "$@" ;;
  connect) connect ;;
  *) sed -n '2,41p' "$0"; exit 2 ;;
esac
