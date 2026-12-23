#!/usr/bin/env bash
# The values a deployment takes from its GitHub Environment rather than from a
# file in this repository (addresses that are not public), as one Helm values
# document on stdout, from the repository root:
#   bash deploy/helm/deploy-time-values.sh test glasshouse > "$RUNNER_TEMP/deploy-time.yaml"
#   helm upgrade ... "${values[@]}" -f "$RUNNER_TEMP/deploy-time.yaml"
# Each address is read from the environment variable of the same name. The
# studio-delivery deploy jobs fill those from the GitHub Environment (its
# secret of that name, else its variable); a hand deploy exports them first
# (docs/deploy/editions.md). A values file, not `--set`, so that the deploy
# never prints them.
#
# What each environment and edition needs; without it the script fails,
# naming the variable, before anything is rendered, so a deploy never goes
# out with an empty or placeholder address in place of one it had:
#
#   STUDIO_SPEC_QUALITY_URL   dev, test               backend.specQuality.baseUrl
#   STUDIO_TOKEN_FACTORY_URL  test with glasshouse    backend.llmGatewayBaseUrls.token-factory
#                             (the gateway editions/glasshouse-test.yaml names)
#   STUDIO_RESEARCH_ISSUER    dev, with the Research  backend.research.issuer
#   STUDIO_RESEARCH_API_URL   emulator off            backend.research.apiUrl
#
# A variable that is set is passed whether it is needed or not (the Research
# addresses then turn Research on where the emulator is off), so set each in
# the Environment that uses it only. Each must be an http(s) address, and not
# a reserved example host (RFC 2606), which only a placeholder would be.
set -euo pipefail

env="${1:?usage: deploy-time-values.sh <dev|test> [studio|glasshouse]}"
edition="${2:-studio}"
dir=deploy/helm

# Also checks the environment and the edition, and where it is run from.
values_files="$(bash "$dir/edition-values.sh" "$env" "$edition" | grep -v -x -- '-f')"

# researchEmulator.enabled as this deploy's values files set it, the last one
# that says winning; the chart's default is off.
research_emulator=false
while IFS= read -r file; do
  value="$(awk '
    /^[^[:space:]#]/ { inside = ($1 == "researchEmulator:"); next }
    inside && /^  enabled:/ {
      sub(/^  enabled:[[:space:]]*/, ""); sub(/[[:space:]]*#.*$/, ""); gsub(/["'\'']/, "")
      print; exit
    }
  ' "$file")"
  if [ -n "$value" ]; then research_emulator="$value"; fi
done <<<"$values_files"

problems=()
fail() { problems+=("$1"); }

address_re='^https?://[^[:space:]"\\]+$'
placeholder_re='^https?://([^/@]*@)?([^/:]*\.)?(example(\.(com|org|net))?|invalid)(:[0-9]+)?(/|$)'

# Variable $1 into the shell variable $2, blank read as unset; checked when set.
read_address() {
  local value="${!1:-}"
  value="${value#"${value%%[![:space:]]*}"}"
  value="${value%"${value##*[![:space:]]}"}"
  if [ -n "$value" ]; then
    if [[ ! "$value" =~ $address_re ]]; then
      fail "$1 is not an http(s) address"
    elif [[ "$value" =~ $placeholder_re ]]; then
      fail "$1 names a reserved example host, a placeholder"
    fi
  fi
  printf -v "$2" '%s' "$value"
}

# Variable $1, whose value is $2, must be set: $3 says what it is.
need() {
  if [ -z "$2" ]; then
    fail "$1 is not set: $3"
  fi
}

read_address STUDIO_SPEC_QUALITY_URL spec_quality
read_address STUDIO_TOKEN_FACTORY_URL token_factory
read_address STUDIO_RESEARCH_ISSUER research_issuer
read_address STUDIO_RESEARCH_API_URL research_api

need STUDIO_SPEC_QUALITY_URL "$spec_quality" \
  "the spec-quality detector service's base URL, without /v1"
if [ "$env" = test ] && [ "$edition" = glasshouse ]; then
  need STUDIO_TOKEN_FACTORY_URL "$token_factory" \
    "the Token Factory gateway's OpenAI-compatible root, ending in /v1"
fi
if [ "$env" = dev ] && [ "$research_emulator" != true ]; then
  need STUDIO_RESEARCH_ISSUER "$research_issuer" \
    "Constructor Research's identity provider (its issuer), needed while the emulator is off"
  need STUDIO_RESEARCH_API_URL "$research_api" \
    "Constructor Research's platform-account API, needed while the emulator is off"
fi

if [ "${#problems[@]}" -gt 0 ]; then
  for problem in "${problems[@]}"; do
    message="The $env deploy (edition $edition) stops here: $problem. Set it as a variable (or a secret) of the GitHub Environment '$env' (docs/deploy/editions.md)."
    if [ "${GITHUB_ACTIONS:-}" = true ]; then
      echo "::error::$message" >&2
    else
      echo "deploy-time-values.sh: $message" >&2
    fi
  done
  exit 1
fi

# Only what is set. Every value has been checked to need no escaping inside
# double quotes. An empty `backend:` would be null, which Helm reads as
# "delete backend", so nothing set is `{}`.
body=""
if [ -n "$spec_quality" ]; then
  body+=$'  specQuality:\n'"    baseUrl: \"$spec_quality\""$'\n'
fi
if [ -n "$token_factory" ]; then
  body+=$'  llmGatewayBaseUrls:\n'"    token-factory: \"$token_factory\""$'\n'
fi
if [ -n "$research_issuer" ] || [ -n "$research_api" ]; then
  body+=$'  research:\n'
  if [ -n "$research_issuer" ]; then body+="    issuer: \"$research_issuer\""$'\n'; fi
  if [ -n "$research_api" ]; then body+="    apiUrl: \"$research_api\""$'\n'; fi
fi
echo "# Deploy-time values (deploy/helm/deploy-time-values.sh $env $edition)."
if [ -n "$body" ]; then
  printf 'backend:\n%s' "$body"
else
  echo "{}"
fi
