#!/bin/sh
# Writes the portal's /version.json at image build time: the commit, the
# branch or tag and the time CI built it from, as the build arguments
# STUDIO_BUILD_COMMIT, STUDIO_BUILD_REF and STUDIO_BUILD_TIME give them (a
# build without them writes nulls). About this Studio reads it beside the
# backend's GET /cf/studio-assembly/v1/versions.
#
#   version-json.sh <file>
set -eu

# A JSON string of $1, or null when it is empty. A build argument holds no
# line break; a quote or backslash is escaped, any other control byte dropped.
json_value() {
  if [ -n "$1" ]; then
    printf '"%s"' "$(printf '%s' "$1" | tr -d '\000-\037' | sed 's/\\/\\\\/g; s/"/\\"/g')"
  else
    printf 'null'
  fi
}

printf '{"commit":%s,"source_ref":%s,"built_at":%s}\n' \
  "$(json_value "${STUDIO_BUILD_COMMIT:-}")" \
  "$(json_value "${STUDIO_BUILD_REF:-}")" \
  "$(json_value "${STUDIO_BUILD_TIME:-}")" > "$1"
