#!/usr/bin/env bash
# Run graph-storage load scenarios in the grafana/k6 container.
#
#   run.sh <scenario> [extra k6 args...]
#
# Scenarios: studio-browse, glasshouse-session, graph-hot (one k6 run per
# route in ROUTES, alias HOT_ROUTES; ROUTES=<one route> runs just that one,
# so a caller can renew the token between routes), seed (an empty
# organization's test data; SEED_REPOS=1 adds Git repositories),
# studio-author (writes; ALLOW_WRITES=1), cleanup
# (deletes loadtest-<RUN_ID>-*; ALLOW_WRITES=1), all (the read scenarios,
# then author and cleanup when ALLOW_WRITES=1, with a health check and a
# cool-down between them), dry-run (parse every script and run one
# iteration each against BASE_URL; meant for a BASE_URL that does not answer).
#
# From Windows, through WSL (Docker and kubectl live there):
#   wsl -e bash -lc 'cd /mnt/c/<checkout>/tools/load/graph-storage && STAND=dev BASE_URL=... TOKEN_FILE=... ORG_ID=... ./run.sh all'
#
# The token: TOKEN_FILE names a file holding it. The file is mounted
# read-only into the container and only its in-container path is passed;
# the token never appears on a command line, in the container's environment
# or in any output. A 401 mid-run stops that scenario (k6 exit 108) and the
# runner says the token was refused or expired and stops.
#
# STAND=dev|test turns on the side sampler (sample.sh) and the backend
# health check between scenarios; without it nothing touches the cluster.
#
# Results go to RESULTS_DIR (default ~/studio-load-results/<RUN_ID>), which
# must be outside the repository.
set -uo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(git -C "$here" rev-parse --show-toplevel 2>/dev/null || true)"

scenario="${1:-}"
[ -n "$scenario" ] || { sed -n '2,28p' "$0"; exit 2; }
shift || true

: "${BASE_URL:?set BASE_URL (the gateway origin of the stand, e.g. https://studio.example.test)}"
if [ -z "${TOKEN_FILE:-}" ]; then
  if [ "$scenario" = dry-run ]; then TOKEN_FILE="$(mktemp)"; echo dry-run >"$TOKEN_FILE"
  else echo "set TOKEN_FILE (a file holding the bearer token)" >&2; exit 2; fi
fi
[ -r "$TOKEN_FILE" ] || { echo "TOKEN_FILE is not readable" >&2; exit 2; }

RUN_ID="${RUN_ID:-$(date -u +%Y%m%dt%H%M%S)}"
export RUN_ID
RESULTS_DIR="${RESULTS_DIR:-$HOME/studio-load-results/$RUN_ID}"
mkdir -p "$RESULTS_DIR"
results="$(cd "$RESULTS_DIR" && pwd)"
if [ -n "$repo" ]; then
  case "$results/" in "$repo"/*) echo "RESULTS_DIR is inside the repository; pick one outside it" >&2; exit 2 ;; esac
fi

# SEED_ENV: the seed.env a `seed` run wrote (WORKSPACE_ID, PROJECT_ID,
# PROJECT_IDS); values already set in the environment win.
if [ -n "${SEED_ENV:-}" ] && [ -r "$SEED_ENV" ]; then
  while IFS='=' read -r k v; do
    case "$k" in WORKSPACE_ID|PROJECT_ID|PROJECT_IDS) [ -z "${!k:-}" ] && export "$k=$v" ;; esac
  done <"$SEED_ENV"
fi

IMAGE="${K6_IMAGE:-grafana/k6:latest}"
COOLDOWN="${COOLDOWN:-60}"
token_abs="$(cd "$(dirname "$TOKEN_FILE")" && pwd)/$(basename "$TOKEN_FILE")"
DEFAULT_HOT="dm.types,dm.objects,dm.query,dm.query_projects,dm.objects_graph,dm.model_graph,ai.edges,ai.nodes_q,ai.source_activity,docs.spec_rows,org.metrics,org.rollups"

# The variables the scripts read, passed as k6 -e (k6 does not read the
# container's environment). None of them is a secret.
k6env=()
for v in BASE_URL API_PREFIX ORG_ID WORKSPACE_ID PROJECT_ID PROJECT_IDS RATE STEPS DURATION RAMP \
         P95_MS MAX_ERROR_RATE THINK_MS ALLOW_WRITES HTTP_TIMEOUT MAX_VUS DM_TYPE DM_PROJECT_TYPE \
         DM_INCLUDE SEARCH_TEXT AUTHOR_DOC_TYPE GLASSHOUSE_AUDIT CLEANUP_ALL SEED_PROJECTS SEED_DOCS \
         SEED_REPOS SEED_REPO_PROJECTS SEED_FILES SEED_PRS; do
  if [ -n "${!v:-}" ]; then k6env+=(-e "$v=${!v}"); fi
done

log() { echo "[$(date -u +%TZ)] $*" | tee -a "$results/run.log"; }

health() {
  [ -n "${STAND:-}" ] || return 0
  "$here/sample.sh" health "$STAND" >>"$results/run.log" 2>&1 || {
    log "backend on $STAND is not healthy: stopping everything"; stop_sampler; exit 3; }
}

start_sampler() {
  [ -n "${STAND:-}" ] || return 0
  "$here/sample.sh" start "$STAND" "$results/signals" >>"$results/run.log" 2>&1
}
stop_sampler() {
  [ -n "${STAND:-}" ] && [ -f "$results/signals/.pid" ] || return 0
  "$here/sample.sh" stop "$results/signals" >>"$results/run.log" 2>&1 || true
  rm -f "$results/signals/.pid"
}

# k6 exit codes: 0 fine, 99 a threshold crossed (abortOnFail: the scenario
# was stopped), 108 the script aborted (preflight refused, or a 401), 105 an
# init error.
# TOKEN_CMD: a command that writes a fresh token to TOKEN_FILE. It runs,
# silenced, before every k6 run and once more when a run is refused with a
# 401, which is then retried once.
refresh_token() {
  [ -n "${TOKEN_CMD:-}" ] || return 0
  bash -c "$TOKEN_CMD" >/dev/null 2>&1 || { log "TOKEN_CMD failed"; return 1; }
}

run_one() { # <script> <summary-name> [k6 args...]
  local script="$1" name="$2"; shift 2
  refresh_token || { stop_sampler; exit 4; }
  k6_once "$script" "$name" "$@"
  local rc=$?
  if [ "$rc" = 108 ] && [ -n "${TOKEN_CMD:-}" ] && grep -q '401 on\|token is refused' "$results/$name.log"; then
    log "<< $name: refused with a 401; renewing the token and trying once more"
    refresh_token || { stop_sampler; exit 4; }
    k6_once "$script" "$name" "$@"
    rc=$?
  fi
  report "$name" "$rc"
}

k6_once() {
  local script="$1" name="$2"; shift 2
  local raw=()
  [ "${RAW:-1}" = "1" ] && raw=(--out "csv=/results/$name.csv.gz")
  log ">> $name (run $RUN_ID)"
  docker run --rm -i ${DOCKER_NET:+--network "$DOCKER_NET"} \
    --user "$(id -u):$(id -g)" \
    -v "$here:/scripts:ro" \
    -v "$results:/results" \
    -v "$token_abs:/run/secrets/studio-token:ro" \
    "$IMAGE" run --no-usage-report --quiet "${raw[@]}" \
      -e TOKEN_FILE=/run/secrets/studio-token -e RUN_ID="$RUN_ID" -e SUMMARY_DIR=/results \
      "${k6env[@]}" "$@" "/scripts/scenarios/$script.js" 2>&1 | tee "$results/$name.log"
  return "${PIPESTATUS[0]}"
}

# The run's exit code: the worst of its k6 runs. 5 when one stopped at an
# abort threshold (a caller climbing the ramp stops there), 6 when one was
# aborted by its script for another reason (no route answered its probe,
# the stand did not answer), 7 for any other k6 failure.
final=0
worst() { [ "$1" -gt "$final" ] && final="$1"; return 0; }

report() { # <name> <rc>
  local name="$1" rc="$2"
  case "$rc" in
    0) log "<< $name: done" ;;
    99)
      if grep -q 'ABORT thresholds crossed' "$results/$name.log"; then
        log "<< $name: stopped at an abort threshold (p95 > ${P95_MS:-3000} ms or errors > ${MAX_ERROR_RATE:-0.05})"
        worst 5
      else
        log "<< $name: done; some routes or steps were over the line (see the summary)"
      fi ;;
    108)
      if grep -q '401 on\|token is refused' "$results/$name.log"; then
        log "<< $name: the token was refused or has expired; stopping. Renew TOKEN_FILE and rerun with RUN_ID=$RUN_ID"
        stop_sampler; exit 4
      fi
      log "<< $name: aborted by the script (see $name.log)"; worst 6 ;;
    *) log "<< $name: k6 exit $rc"; worst 7 ;;
  esac
  return 0
}

hot() {
  local routes="${ROUTES:-${HOT_ROUTES:-$DEFAULT_HOT}}" r
  IFS=',' read -ra list <<<"$routes"
  local i=0
  for r in "${list[@]}"; do
    [ "$i" -gt 0 ] && sleep "$COOLDOWN"
    i=$((i + 1))
    health
    run_one graph-hot "graph-hot-$r" -e HOT_ROUTE="$r" "$@"
  done
}

case "$scenario" in
  dry-run)
    rc=0
    RAW=0
    k6env+=(-e ORG_ID=dry -e WORKSPACE_ID=dry -e PROJECT_ID=dry -e ALLOW_WRITES=1)
    for s in studio-browse studio-author glasshouse-session graph-hot seed cleanup; do
      if docker run --rm -i -v "$here:/scripts:ro" "$IMAGE" inspect -e BASE_URL="$BASE_URL" -e TOKEN=dry-run \
           -e ORG_ID=dry -e WORKSPACE_ID=dry -e PROJECT_ID=dry "/scripts/scenarios/$s.js" >/dev/null; then
        log "inspect $s: ok"
      else log "inspect $s: FAILED"; rc=1; fi
      run_one "$s" "dry-$s" --vus 1 --iterations 1 "$@"
    done
    # Each script is expected to stop at its preflight here.
    exit $rc
    ;;
  studio-browse|glasshouse-session|studio-author|cleanup|seed)
    start_sampler; health
    run_one "$scenario" "$scenario" "$@"
    stop_sampler
    ;;
  graph-hot)
    start_sampler
    hot "$@"
    stop_sampler
    ;;
  all)
    start_sampler
    for s in studio-browse glasshouse-session; do
      health; run_one "$s" "$s" "$@"; sleep "$COOLDOWN"
    done
    hot "$@"
    if [ "${ALLOW_WRITES:-}" = "1" ]; then
      health; run_one studio-author studio-author "$@"
      sleep 35 # the rollups the cleanup reads are cached for 30 s
      run_one cleanup cleanup
    else
      log "studio-author skipped: ALLOW_WRITES is not 1"
    fi
    stop_sampler
    ;;
  *) echo "unknown scenario: $scenario" >&2; exit 2 ;;
esac
log "results in $results"
[ "$final" = 0 ] || log "exit $final"
exit "$final"
