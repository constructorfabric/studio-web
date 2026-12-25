#!/usr/bin/env bash
# Read-only server signals beside a load run.
#
#   sample.sh start <stand> <dir>   # dev | test; begins sampling in the background
#   sample.sh stop  <dir>           # stops it and pulls the run window from VictoriaMetrics
#   sample.sh health <stand>        # exit 0 if the backend pod is Ready and not restarting
#
# What it reads, and only reads:
#   - `kubectl top pods` of the stand's namespace every SAMPLE_EVERY seconds
#     (default 15) into top.csv;
#   - the pods' restart counts and readiness into pods.csv, same cadence;
#   - after the run, range queries over VictoriaMetrics (through a short
#     `kubectl port-forward` to the monitoring namespace) for the window, at
#     15 s resolution, into vm/<name>.json and a flat vm.csv;
#   - with PG_DIAG=1, a snapshot of pg_stat_activity, lock waits and (if the
#     extension is already there) the top statements, through psql in the
#     Postgres pod, at start and at stop.
#
# Nothing is restarted, scaled or reconfigured. Pod names are resolved at
# run time; nothing about the stands is written in this file but the names
# of their namespaces and the monitoring service, which the chart fixes.
set -euo pipefail

CTX="${KUBE_CONTEXT:-webstudio}"
MON_NS="${MON_NS:-studio-monitoring}"
VM_SVC="${VM_SVC:-vm-victoria-metrics-single-server}"
EVERY="${SAMPLE_EVERY:-15}"

ns_of() { echo "studio-$1"; }
k() { kubectl --context "$CTX" "$@"; }

backend_pod() { k -n "$1" get pods -o name | grep -m1 'web-backend' | sed 's#pod/##'; }
pg_pod() { k -n "$1" get pods -l cnpg.io/instanceRole=primary -o name 2>/dev/null | head -1 | sed 's#pod/##'; }

pg_diag() { # <ns> <out>
  local ns="$1" out="$2" pod
  pod="$(pg_pod "$ns")"
  [ -n "$pod" ] || { echo "no primary postgres pod found" >"$out"; return 0; }
  k -n "$ns" exec "$pod" -c postgres -- psql -U postgres -X -q -A -F $'\t' -c "
    select now() as at;
    select datname, state, wait_event_type, count(*) from pg_stat_activity
      where backend_type = 'client backend' group by 1,2,3 order by 4 desc;
    select a.datname, l.locktype, l.mode, count(*) as waiting, max(now() - a.query_start) as longest
      from pg_locks l join pg_stat_activity a using (pid) where not l.granted group by 1,2,3;
    select datname, xact_commit, xact_rollback, blks_read, blks_hit, tup_returned, tup_fetched,
      tup_inserted, tup_updated, deadlocks, temp_bytes from pg_stat_database where datname not like 'template%';
  " >"$out" 2>&1 || true
  if k -n "$ns" exec "$pod" -c postgres -- psql -U postgres -X -q -A -t -c \
      "select 1 from pg_extension where extname='pg_stat_statements'" 2>/dev/null | grep -q 1; then
    k -n "$ns" exec "$pod" -c postgres -- psql -U postgres -X -q -A -F $'\t' -c "
      select d.datname, s.calls, round(s.total_exec_time) as total_ms, round(s.mean_exec_time::numeric,2) as mean_ms,
        s.rows, left(regexp_replace(s.query, '\s+', ' ', 'g'), 200) as query
      from pg_stat_statements s join pg_database d on d.oid = s.dbid
      order by s.total_exec_time desc limit 30;" >>"$out" 2>&1 || true
  else
    echo "pg_stat_statements: not installed (not enabled by this kit)" >>"$out"
  fi
}

loop() { # <ns> <dir>
  local ns="$1" dir="$2"
  echo "at,pod,cpu_millicores,memory_mib" >"$dir/top.csv"
  echo "at,pod,ready,restarts,phase" >"$dir/pods.csv"
  while :; do
    local at; at="$(date -u +%FT%TZ)"
    k -n "$ns" top pods --no-headers 2>/dev/null \
      | awk -v at="$at" '{gsub("m","",$2); gsub("Mi","",$3); print at","$1","$2","$3}' >>"$dir/top.csv" || true
    k -n "$ns" get pods --no-headers \
      -o custom-columns=N:.metadata.name,R:.status.containerStatuses[*].ready,C:.status.containerStatuses[*].restartCount,P:.status.phase 2>/dev/null \
      | awk -v at="$at" '{print at","$1","$2","$3","$4}' >>"$dir/pods.csv" || true
    sleep "$EVERY"
  done
}

vm_pull() { # <stand> <dir> <start> <end>
  local stand="$1" dir="$2" start="$3" end="$4" ns port=18428
  ns="$(ns_of "$stand")"
  mkdir -p "$dir/vm"
  k -n "$MON_NS" port-forward "svc/$VM_SVC" "$port:8428" >/dev/null 2>&1 &
  local pf=$!
  trap 'kill $pf 2>/dev/null || true' RETURN
  sleep 4
  local be='pod=~".*web-backend.*"' pg='pod=~"studio-postgres-.*"'
  declare -A Q=(
    [backend_cpu_cores]="sum(rate(container_cpu_usage_seconds_total{namespace=\"$ns\",$be,container=\"backend\"}[1m]))"
    [backend_cpu_throttled_ratio]="sum(rate(container_cpu_cfs_throttled_periods_total{namespace=\"$ns\",$be}[1m])) / sum(rate(container_cpu_cfs_periods_total{namespace=\"$ns\",$be}[1m]))"
    [backend_memory_bytes]="sum(container_memory_working_set_bytes{namespace=\"$ns\",$be,container=\"backend\"})"
    [postgres_cpu_cores]="sum(rate(container_cpu_usage_seconds_total{namespace=\"$ns\",$pg,container=\"postgres\"}[1m]))"
    [postgres_memory_bytes]="sum(container_memory_working_set_bytes{namespace=\"$ns\",$pg,container=\"postgres\"})"
    [pg_backends_by_db]="sum by (datname, state) (cnpg_backends_total{namespace=\"$ns\"})"
    [pg_backends_waiting]="sum(cnpg_backends_waiting_total{namespace=\"$ns\"})"
    [pg_max_tx_seconds]="max(cnpg_backends_max_tx_duration_seconds{namespace=\"$ns\"})"
    [pg_commits_per_s]="sum by (datname) (rate(cnpg_pg_stat_database_xact_commit{namespace=\"$ns\"}[1m]))"
    [pg_rows_returned_per_s]="sum by (datname) (rate(cnpg_pg_stat_database_tup_returned{namespace=\"$ns\"}[1m]))"
    [pg_blocks_read_per_s]="sum by (datname) (rate(cnpg_pg_stat_database_blks_read{namespace=\"$ns\"}[1m]))"
    [pg_deadlocks]="sum by (datname) (increase(cnpg_pg_stat_database_deadlocks{namespace=\"$ns\"}[1m]))"
    [http_rps_by_route]="sum by (http_route) (rate(http_server_request_duration_seconds_count{env=\"$stand\"}[1m]))"
    [http_p95_by_route]="histogram_quantile(0.95, sum by (le, http_route) (rate(http_server_request_duration_seconds_bucket{env=\"$stand\"}[1m])))"
    [http_5xx_per_s]="sum by (http_route) (rate(http_server_request_duration_seconds_count{env=\"$stand\",http_response_status_code=~\"5..\"}[1m]))"
    [http_active]="sum(http_server_active_requests{env=\"$stand\"})"
    [backend_open_fds]="sum(process_open_fds{env=\"$stand\"})"
  )
  echo "metric,labels,at,value" >"$dir/vm.csv"
  for name in "${!Q[@]}"; do
    curl -s --get "http://127.0.0.1:$port/api/v1/query_range" \
      --data-urlencode "query=${Q[$name]}" --data-urlencode "start=$start" \
      --data-urlencode "end=$end" --data-urlencode "step=15s" >"$dir/vm/$name.json" || true
    python3 - "$name" "$dir/vm/$name.json" >>"$dir/vm.csv" <<'PY' || true
import json, sys, datetime
name, path = sys.argv[1], sys.argv[2]
try:
    data = json.load(open(path))["data"]["result"]
except Exception:
    sys.exit(0)
for series in data:
    labels = ";".join(f"{k}={v}" for k, v in sorted(series["metric"].items()))
    for t, v in series["values"]:
        at = datetime.datetime.fromtimestamp(float(t), datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        print(f"{name},{labels},{at},{v}")
PY
  done
}

case "${1:-}" in
  start)
    stand="${2:?stand: dev or test}"; dir="${3:?dir}"
    mkdir -p "$dir"
    ns="$(ns_of "$stand")"
    date -u +%s >"$dir/.start"; echo "$stand" >"$dir/.stand"
    [ "${PG_DIAG:-0}" = "1" ] && pg_diag "$ns" "$dir/pg-start.tsv"
    loop "$ns" "$dir" &
    echo $! >"$dir/.pid"
    echo "sampling $stand into $dir (pid $(cat "$dir/.pid"))"
    ;;
  stop)
    dir="${2:?dir}"
    [ -f "$dir/.pid" ] && kill "$(cat "$dir/.pid")" 2>/dev/null || true
    stand="$(cat "$dir/.stand")"
    [ "${PG_DIAG:-0}" = "1" ] && pg_diag "$(ns_of "$stand")" "$dir/pg-stop.tsv"
    vm_pull "$stand" "$dir" "$(cat "$dir/.start")" "$(date -u +%s)"
    echo "signals in $dir (top.csv, pods.csv, vm.csv, vm/*.json)"
    ;;
  health)
    stand="${2:?stand}"; ns="$(ns_of "$stand")"
    pod="$(backend_pod "$ns")"
    [ -n "$pod" ] || { echo "no backend pod"; exit 1; }
    ready="$(k -n "$ns" get pod "$pod" -o jsonpath='{.status.containerStatuses[*].ready}')"
    case "$ready" in *false*) echo "backend not ready: $ready"; exit 1 ;; esac
    echo "backend ready"
    ;;
  *)
    sed -n '2,8p' "$0"; exit 2 ;;
esac
