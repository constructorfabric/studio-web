#!/usr/bin/env bash
# The Helm values files of one environment and one edition, as `-f <file>`
# pairs, one word per line (for `mapfile -t`), from the repository root:
#   mapfile -t args < <(bash deploy/helm/edition-values.sh test glasshouse)
#   helm template studio deploy/helm/studio-web "${args[@]}" ...
# Edition `studio` is the environment's values alone; `glasshouse` adds
# editions/glasshouse.yaml and, when it exists, editions/glasshouse-<env>.yaml.
# The studio-delivery deploy jobs use it, so a hand deploy that uses it too
# renders what CI renders (docs/deploy/editions.md).
set -euo pipefail

env="${1:?usage: edition-values.sh <dev|test> [studio|glasshouse]}"
edition="${2:-studio}"
dir=deploy/helm

case "$env" in
  dev|test) ;;
  *) echo "edition-values.sh: unknown environment '$env' (dev|test)" >&2; exit 2 ;;
esac
test -f "$dir/values-$env.example.yaml" || {
  echo "edition-values.sh: run it from the repository root" >&2; exit 2;
}

printf -- '-f\n%s\n' "$dir/values-$env.example.yaml"
case "$edition" in
  studio) ;;
  glasshouse)
    printf -- '-f\n%s\n' "$dir/editions/glasshouse.yaml"
    if [ -f "$dir/editions/glasshouse-$env.yaml" ]; then
      printf -- '-f\n%s\n' "$dir/editions/glasshouse-$env.yaml"
    fi
    ;;
  *) echo "edition-values.sh: unknown edition '$edition' (studio|glasshouse)" >&2; exit 2 ;;
esac
