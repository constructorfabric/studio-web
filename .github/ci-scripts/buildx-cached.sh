#!/usr/bin/env bash
# buildx-cached.sh <cache name> <docker buildx build arguments...>
#
# `docker buildx build` with the BuildKit S3 cache that the ci-cache action
# sets up (`ci-cache-buildx-args <cache name>`). If the build fails because the
# cache import cannot read a layer, it builds once more without the import:
# a cache manifest can name a layer the bucket no longer holds (S3 NoSuchKey),
# and every cached build of that image then fails the same way until a build
# writes a new manifest. The retry still exports the cache (on a job that may
# write it), so it also repairs the manifest. Any other failure fails as is.
#
# It comes from the workflow's own commit (.workflow-rev), like the action,
# so a manual build of an older commit has it too.
set -euo pipefail
[ $# -ge 2 ] || { echo "usage: buildx-cached.sh <cache name> <buildx build args...>" >&2; exit 2; }
name=$1
shift

cache=()
while read -r flag value; do
  [ -n "$flag" ] && cache+=("$flag" "$value")
done < <(ci-cache-buildx-args "$name")

log="$(mktemp)"
trap 'rm -f "$log"' EXIT
if docker buildx build ${cache[@]+"${cache[@]}"} "$@" 2>&1 | tee "$log"; then
  exit 0
fi
if ! grep -qE 'operation error S3: GetObject.*NoSuchKey' "$log"; then
  exit 1
fi

echo "::warning::The BuildKit cache for $name names a layer the bucket no longer has; building without importing it (the export writes a new manifest)."
export_only=()
for ((i = 0; i < ${#cache[@]}; i += 2)); do
  [ "${cache[i]}" = --cache-from ] || export_only+=("${cache[i]}" "${cache[i + 1]}")
done
docker buildx build ${export_only[@]+"${export_only[@]}"} "$@"
