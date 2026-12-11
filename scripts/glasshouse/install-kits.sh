#!/usr/bin/env bash
# Install the opt-in kits the Glasshouse demo shows (default: spec-graph) on a
# running installation, through Studio's own API. Idempotent: installing a kit
# again only sets its version to Studio's.
#
#   STUDIO_TOKEN=<bearer> bash scripts/glasshouse/install-kits.sh --url https://studio-glasshouse.cfabric.org
#   STUDIO_TOKEN=<bearer> bash scripts/glasshouse/install-kits.sh --url http://localhost:8090 --org <organization id>
#
# Without --org each kit becomes a BASE kit: installed for every organization,
# the ones made later included (a new demo organization has it from its first
# second). That is one call per kit, a platform administrator's
# (backend.platformAdmins / STUDIO_PLATFORM_ADMINS):
#
#   PUT <url>/cf/studio-kits/v1/base-kits/spec-graph            body {}
#
# With --org it is installed for that one organization only, by its owner or a
# platform administrator:
#
#   PUT <url>/cf/studio-kits/v1/organization-kits/spec-graph?organization_id=<id>
#
# The token is a portal sign-in's access token (the browser's devtools, or a
# password grant on a dev realm). The spec-graph kit needs its service: the
# chart's specGraph.enabled (deploy/helm/values-glasshouse.example.yaml) or the
# spec-graph service of docker-compose.glasshouse.yml; without it the kit's tab
# shows and its routes answer 503.
#
# Options:
#   --url URL       Studio's address, the gateway's /cf is appended (default http://localhost:8090)
#   --org ID        install for this organization only
#   --kit SLUG      a kit to install (repeatable; default spec-graph)
#   -k, --insecure  accept a self-signed certificate (the compose stand)
set -euo pipefail

URL=http://localhost:8090
ORG=""
KITS=()
CURL_TLS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --url) URL=${2%/}; shift 2 ;;
    --org) ORG=$2; shift 2 ;;
    --kit) KITS+=("$2"); shift 2 ;;
    -k|--insecure) CURL_TLS=(-k); shift ;;
    -h|--help) sed -n '2,30p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1 (see --help)" >&2; exit 1 ;;
  esac
done
[ "${#KITS[@]}" -gt 0 ] || KITS=(spec-graph)
: "${STUDIO_TOKEN:?set STUDIO_TOKEN to a platform administrator's (or, with --org, the organization owner's) access token}"
case "$URL" in */cf) ;; *) URL="$URL/cf" ;; esac

for kit in "${KITS[@]}"; do
  case "$kit" in *[!a-z0-9-]*|'') echo "not a kit slug: $kit" >&2; exit 1 ;; esac
  if [ -n "$ORG" ]; then
    target="$URL/studio-kits/v1/organization-kits/$kit?organization_id=$ORG"; scope="organization $ORG"
  else
    target="$URL/studio-kits/v1/base-kits/$kit"; scope="every organization (base kit)"
  fi
  out=$(mktemp)
  code=$(curl -sS "${CURL_TLS[@]+"${CURL_TLS[@]}"}" -o "$out" -w '%{http_code}' -X PUT \
    -H "Authorization: Bearer $STUDIO_TOKEN" -H 'Content-Type: application/json' \
    --data '{}' "$target") || code=000
  case "$code" in
    2*) echo "  ok    $kit installed for $scope" ;;
    *) echo "  FAIL  $kit: HTTP $code $(head -c 400 "$out")" >&2; rm -f "$out"; exit 2 ;;
  esac
  rm -f "$out"
done
