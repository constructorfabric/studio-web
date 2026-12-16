#!/usr/bin/env bash
# Keycloak starts `--optimized`: its build-time options (KC_DB,
# KC_METRICS_ENABLED, KC_EVENT_METRICS_USER_ENABLED, KC_HTTP_RELATIVE_PATH, ...)
# are fixed when keycloak/Dockerfile runs `kc.sh build`, and the chart's
# Deployment repeats them. When the two differ, Keycloak refuses to start
# (exit 2, "The following build time options have values that differ from
# what is persisted") and the pod crash-loops. That happens whenever a chart
# newer than the running infra-v* image adds or changes one: infrastructure
# images are built only from infra-v* tags, while a Services deploy keeps the
# running Keycloak image and applies the new chart.
#
#   check-keycloak-build-options.sh static <keycloak-deployment.yaml> [Dockerfile]
#     No Docker. Every KC_* the Dockerfile's `builder` stage sets must be set
#     by the rendered Deployment to the same value. (test-deployment-config)
#
#   check-keycloak-build-options.sh image <keycloak-deployment.yaml> [image]
#     Asks the image itself: starts it `--optimized` with the Deployment's
#     literal KC_* environment and fails if Keycloak reports a build-time
#     option that differs. This also catches a build-time option the chart
#     sets and the image was never built with, which `static` cannot know.
#     The image defaults to the one the Deployment names. It stops on its own
#     within seconds (no database, no vault), well after the check, which is
#     the first thing Keycloak does. (test-infra, and before every deploy)
#
# <keycloak-deployment.yaml> is the chart rendered with
#   helm template ... --show-only templates/keycloak/deployment.yaml
# Values taken from Secrets (valueFrom) are runtime-only and are skipped, so
# nothing secret is read or printed.
set -euo pipefail

mode="${1:?usage: check-keycloak-build-options.sh static|image <keycloak-deployment.yaml> [Dockerfile|image]}"
rendered="${2:?usage: check-keycloak-build-options.sh static|image <keycloak-deployment.yaml> [Dockerfile|image]}"
test -s "$rendered" || { echo "::error::$rendered is empty: is keycloak.enabled false?" >&2; exit 2; }

# NAME=value for each KC_* with a literal value, in either form the template
# uses: `- { name: KC_X, value: "v" }` and `- name: KC_X` / `value: v`.
chart_env() {
  awk '
    function unquote(v) { sub(/^[ \t]+/, "", v); sub(/[ \t]+$/, "", v); if (v ~ /^".*"$/ || v ~ /^\x27.*\x27$/) v = substr(v, 2, length(v) - 2); return v }
    /^[ \t]*- \{ *name: *KC_[A-Z0-9_]+ *, *value: / {
      line = $0
      sub(/^[ \t]*- \{ *name: */, "", line)
      name = line; sub(/ *,.*/, "", name)
      val = line; sub(/^[^,]*, *value: */, "", val); sub(/ *\} *$/, "", val)
      print name "=" unquote(val); pending = ""; next
    }
    /^[ \t]*- name: *KC_[A-Z0-9_]+ *$/ { pending = $0; sub(/^[ \t]*- name: */, "", pending); sub(/ *$/, "", pending); next }
    pending != "" && /^[ \t]*value: / { val = $0; sub(/^[ \t]*value: */, "", val); print pending "=" unquote(val); pending = ""; next }
    { pending = "" }
  ' "$rendered"
}

# The infra-v* release that carries keycloak/Dockerfile as this checkout has
# it, for the message: the first tag containing the file's last change.
needed_infra_tag() {
  local sha tag
  sha="$(git log -1 --format=%H -- keycloak/Dockerfile 2>/dev/null || true)"
  if [ -z "$sha" ]; then
    echo "an infra-v* release built from this commit"
    return
  fi
  tag="$(git tag --contains "$sha" --list 'infra-v*' --sort=v:refname 2>/dev/null | head -n1 || true)"
  if [ -n "$tag" ]; then
    echo "$tag (or later; the first infra-v* release containing keycloak/Dockerfile at ${sha:0:12})"
  else
    echo "a new infra-v* release (none contains keycloak/Dockerfile at ${sha:0:12} yet: tag one from main and run Build and publish on it)"
  fi
}

case "$mode" in
  static)
    dockerfile="${3:-keycloak/Dockerfile}"
    build_env="$(awk '
      /^FROM / { builder = ($0 ~ / [Aa][Ss] +builder *$/); next }
      builder && /^ENV +KC_[A-Z0-9_]+=/ { sub(/^ENV +/, ""); print }
    ' "$dockerfile")"
    test -n "$build_env" || { echo "::error::no 'ENV KC_*=' lines in the builder stage of $dockerfile" >&2; exit 2; }
    chart="$(chart_env)"
    fail=0
    while IFS='=' read -r name value; do
      got="$(grep -m1 "^$name=" <<<"$chart" | cut -d= -f2- || true)"
      if ! grep -q "^$name=" <<<"$chart"; then
        echo "::error::$dockerfile builds Keycloak with $name=$value; the chart's keycloak Deployment does not set it. Set it there to the same value." >&2
        fail=1
      elif [ "$got" != "$value" ]; then
        echo "::error::$dockerfile builds Keycloak with $name=$value; the chart's keycloak Deployment sets $name=$got. Keycloak (--optimized) refuses to start on that." >&2
        fail=1
      else
        echo "  ok    $name=$value"
      fi
    done <<<"$build_env"
    exit "$fail"
    ;;
  image)
    image="${3:-$(awk '/^ *image: / { sub(/^ *image: */, ""); gsub(/"/, ""); print; exit }' "$rendered")}"
    test -n "$image" || { echo "::error::no image in $rendered" >&2; exit 2; }
    env_args=()
    while IFS= read -r kv; do
      [ -n "$kv" ] && env_args+=(-e "$kv")
    done < <(chart_env)
    # Keycloak validates the persisted build options before it opens the
    # database; these only keep it from waiting on one afterwards.
    env_args+=(-e KC_DB_URL_HOST=127.0.0.1 -e KC_DB_URL_PORT=1 -e KC_DB_URL_DATABASE=check
               -e KC_DB_USERNAME=check -e KC_DB_PASSWORD=check)
    echo "Checking $image against the chart's $(chart_env | wc -l | tr -d ' ') literal KC_* variables"
    # Pull first, on its own clock, so a slow or failed download is told
    # apart from the check and never eats the check's timeout.
    if ! timeout 600 docker pull -q "$image" >/dev/null 2>&1; then
      if ! docker image inspect "$image" >/dev/null 2>&1; then
        echo "::error::could not pull $image to check its build options" >&2
        exit 2
      fi
    fi
    status=0
    out="$(timeout 180 docker run --pull=never --rm --entrypoint /opt/keycloak/bin/kc.sh "${env_args[@]}" "$image" \
      start --optimized 2>&1)" || status=$?
    if grep -qi 'build time options have values that differ' <<<"$out"; then
      differing="$(grep -i 'build time options have values that differ' <<<"$out" | sed 's/.*run: *//' | head -n1)"
      echo "::error::Keycloak image $image was built with build-time options that differ from what this chart sets: $differing. Keycloak would crash-loop (exit 2). Deploy Infrastructure with $(needed_infra_tag) first, or deploy a chart that matches the running image." >&2
      echo "What the image was built with:" >&2
      timeout 120 docker run --rm --entrypoint /opt/keycloak/bin/kc.sh "$image" show-config 2>&1 \
        | grep '(Persisted)' | grep -v 'kc\.provider\.' >&2 || true
      echo "What the chart sets (literal KC_*):" >&2
      chart_env | sed 's/^/  /' >&2
      exit 1
    fi
    if [ "$status" = 125 ] || grep -qiE 'manifest unknown|pull access denied|unauthorized: ' <<<"$out"; then
      echo "::error::could not run $image to check its build options:" >&2
      tail -n 5 <<<"$out" >&2
      exit 2
    fi
    # Keycloak exits within seconds here (no database, no vault). Still
    # running after 180s proves nothing about the check: fail, do not guess.
    if [ "$status" = 124 ]; then
      echo "::error::Keycloak in $image neither failed nor passed its build-time check within 180s; the check is inconclusive." >&2
      tail -n 5 <<<"$out" >&2
      exit 2
    fi
    echo "  ok    $image matches the chart's Keycloak build-time options"
    ;;
  *)
    echo "usage: check-keycloak-build-options.sh static|image <keycloak-deployment.yaml> [Dockerfile|image]" >&2
    exit 2
    ;;
esac
