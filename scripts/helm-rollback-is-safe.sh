#!/usr/bin/env bash
# Prints `true` when a Helm rollback of <release> could not put an older
# backend, or an older Keycloak, on a migrated schema, `false` otherwise.
#
#   helm-rollback-is-safe.sh <release> <namespace> <backend-tag> [<keycloak-tag>]
#
# The backend's pre-upgrade Job and its boot migrate the gear databases
# forward, and an older backend does not start on the newer schema
# (`resource-group unreachable`). `--rollback-on-failure` returns the release
# to its last *deployed* revision, which is not necessarily the one running
# now: after a failed backend upgrade the Deployment already names the new
# image while the last good revision still names the old one. So compare the
# tag this upgrade deploys with the backend image of that revision, not with
# the running Deployment. No deployed revision (a first install) is safe:
# there is nothing to roll back to.
#
# Keycloak migrates its own database when its version moves, and an older
# Keycloak does not run on it either. Given <keycloak-tag>, a revision whose
# Keycloak image has another tag is not safe to return to; one with no
# Keycloak of its own (an external IdP, or Keycloak not yet installed) is.
set -euo pipefail

release="${1:?usage: helm-rollback-is-safe.sh <release> <namespace> <backend-tag>}"
namespace="${2:?usage: helm-rollback-is-safe.sh <release> <namespace> <backend-tag>}"
tag="${3:?usage: helm-rollback-is-safe.sh <release> <namespace> <backend-tag>}"
keycloak_tag="${4:-}"

history="$(helm history "$release" -n "$namespace" --max 256 -o json 2>/dev/null || echo '[]')"
revision="$(jq -r '[.[] | select(.status == "deployed")] | last | .revision // empty' <<<"$history")"
if [ -z "$revision" ]; then
  echo "No deployed revision of $release: nothing to roll back to." >&2
  echo true
  exit 0
fi

manifest="$(helm get manifest "$release" -n "$namespace" --revision "$revision")"
target="$(grep -oE '/studio-backend:[^"[:space:]]+' <<<"$manifest" | head -n1 | cut -d: -f2- || true)"
if [ "$target" != "$tag" ]; then
  echo "A rollback would return to revision $revision, backend ${target:-<unknown>}, while this upgrade deploys $tag." >&2
  echo false
  exit 0
fi
if [ -n "$keycloak_tag" ]; then
  keycloak_target="$(grep -oE '/cf-studio-keycloak:[^"[:space:]]+' <<<"$manifest" | head -n1 | cut -d: -f2- || true)"
  if [ -n "$keycloak_target" ] && [ "$keycloak_target" != "$keycloak_tag" ]; then
    echo "A rollback would return to revision $revision, Keycloak $keycloak_target, while this upgrade deploys $keycloak_tag." >&2
    echo false
    exit 0
  fi
fi
echo "A rollback returns to revision $revision, whose backend is $target too${keycloak_tag:+ and whose Keycloak is not another one}." >&2
echo true
