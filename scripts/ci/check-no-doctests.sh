#!/usr/bin/env bash
# CI runs no doc tests (test-backend dropped `cargo test --doc`: every doc
# example in the backend was ```ignore, ```text or data, and the step took a
# minute to run none of them). This keeps that true: a doc comment's code block
# that rustdoc would compile -- a fence with no language, or `rust`,
# `no_run`, `should_panic`, `compile_fail` -- fails here, so an example is not
# written in the belief that something runs it. Mark it ```ignore or
# ```text, or bring the doc-test step back.
#
#   bash scripts/ci/check-no-doctests.sh [<repository>]
set -euo pipefail

root=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
cd "$root"

found=$(git ls-files -z -- 'studio-backend/*.rs' 'kits/*.rs' | xargs -0 awk '
  FNR == 1 { infence = 0 }
  /^[[:space:]]*(\/\/\/|\/\/!)/ {
    line = $0
    sub(/^[[:space:]]*(\/\/\/|\/\/!)[[:space:]]?/, "", line)
    if (line ~ /^[[:space:]]*```/) {
      if (!infence) {
        info = line; sub(/^[[:space:]]*```+/, "", info); gsub(/[[:space:]]/, "", info)
        infence = 1
        if (info !~ /ignore/ && (info == "" || info ~ /(^|,)(rust|no_run|should_panic|compile_fail|edition[0-9]+)(,|$)/))
          print FILENAME ":" FNR ": ```" info
      } else {
        infence = 0
      }
    }
    next
  }
  { infence = 0 }
')

if [ -n "$found" ]; then
  echo "Doc comments with an example rustdoc would compile, which CI does not run:" >&2
  echo "$found" >&2
  exit 1
fi
echo "No runnable doc examples."
