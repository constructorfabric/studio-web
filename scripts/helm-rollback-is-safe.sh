#!/usr/bin/env bash
# Prints `true` when a Helm rollback of <release> could not put an older
# backend on a migrated schema, `false` otherwise.
#
#   helm-rollback-is-safe.sh <release> <namespace> <backend-tag>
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
set -euo pipefail

release="${1:?usage: helm-rollback-is-safe.sh <release> <namespace> <backend-tag>}"
namespace="${2:?usage: helm-rollback-is-safe.sh <release> <namespace> <backend-tag>}"
tag="${3:?usage: helm-rollback-is-safe.sh <release> <namespace> <backend-tag>}"

history="$(helm history "$release" -n "$namespace" --max 256 -o json 2>/dev/null || echo '[]')"
revision="$(jq -r '[.[] | select(.status == "deployed")] | last | .revision // empty' <<<"$history")"
if [ -z "$revision" ]; then
  echo "No deployed revision of $release: nothing to roll back to." >&2
  echo true
  exit 0
fi

target="$(helm get manifest "$release" -n "$namespace" --revision "$revision" \
  | grep -oE '/studio-backend:[^"[:space:]]+' | head -n1 | cut -d: -f2- || true)"
if [ "$target" = "$tag" ]; then
  echo "A rollback returns to revision $revision, whose backend is $target too." >&2
  echo true
else
  echo "A rollback would return to revision $revision, backend ${target:-<unknown>}, while this upgrade deploys $tag." >&2
  echo false
fi
