#!/usr/bin/env bash
# The chart's Gateway API routes (`httpRoute`, `keycloak.httpRoute`) must send
# every request where its Ingresses send it: the same hostnames, the same paths
# in the same order, the same match (Ingress Prefix = Gateway PathPrefix, Exact
# = Exact), the same Service, and as port the number of the port the Ingress
# names on that Service. A cluster moves from an ingress controller to a
# Gateway by turning one on and the other off, so a difference here is a path
# that works on one cluster and 404s on the other.
#
#   check-chart-routes.sh [chart]    (test-deployment-config; from the repository root)
#
# Renders with `helm template` only (no cluster) and reads the YAML with POSIX
# awk, so it runs wherever helm does. Also asserts the guards: no parentRefs or
# no hostname refuses to render, Keycloak's route inherits httpRoute.parentRefs,
# and a values set without the new keys (helm upgrade --reuse-values) renders
# what it rendered before.
set -euo pipefail

chart="${1:-deploy/helm/studio-web}"
base=(--set-string backend.image.tag=t --set-string frontend.image.tag=t --set-string keycloak.image.tag=t)
gateway=(--set 'httpRoute.parentRefs[0].name=example-gateway'
         --set 'httpRoute.parentRefs[0].namespace=envoy-gateway-system'
         --set 'httpRoute.parentRefs[0].sectionName=https')
on=(--set httpRoute.enabled=true --set keycloak.httpRoute.enabled=true "${gateway[@]}")
# Two portal hosts and Keycloak on the first, as the environments run it.
hosts=(--set global.hostname=studio.example.com --set 'global.customDomains[0]=studio-alt.example.com'
       --set keycloak.enabled=true --set keycloak.hostname=studio.example.com)
files=(--set backend.fileStorage.enabled=true --set backend.fileStorage.s3.bucket=example-bucket)
emulator=(--set researchEmulator.enabled=true)

fail() { echo "::error::$*" >&2; exit 1; }
render() { helm template guard "$chart" "${base[@]}" "$@"; }

# One line per host and path a rendered Ingress or HTTPRoute routes:
#   ingress|route <object> <host> <match type> <path> <service> <port number>
# An Ingress port is named, so it is looked up in the rendered Service.
routes() {
  awk '
    function unq(s) { gsub(/["\047]/, "", s); return s }
    function grab(s, re, lead,   m) {
      if (!match(s, re)) return ""
      m = substr(s, RSTART, RLENGTH); sub(lead, "", m); return unq(m)
    }
    function end_item(   type) {
      if (item == "") return
      type = grab(item, "pathType: *[A-Za-z]+", "^pathType: *")
      if (type == "Prefix") type = "PathPrefix"; else if (type != "Exact") type = "unmapped-" type
      ning++
      isvc[ning] = grab(item, "service:[ {]*name: *[^ ,}]+", "^.*name: *")
      iline[ning] = name " " host " " type " " grab(item, "path: *[^ ]+", "^path: *") " " isvc[ning]
      if (match(item, "port: *[{] *name: ")) iport[ning] = "name:" grab(item, "port: *[{] *name: *[^ }]+", "^.*name: *")
      else iport[ning] = grab(item, "port: *[{] *number: *[0-9]+", "^.*number: *")
      item = ""
    }
    function end_rule(   refs, n, t) {
      if (rule == "") return
      nrule++
      rtype[nrule] = grab(rule, "type: *[A-Za-z]+", "^type: *")
      rpath[nrule] = grab(rule, "value: *[^ ,}]+", "^value: *")
      refs = rule; sub(/^.*backendRefs:/, "", refs)
      rsvc[nrule] = grab(refs, "name: *[^ ,}]+", "^name: *")
      rport[nrule] = grab(refs, "port: *[0-9]+", "^port: *")
      # An Ingress path has one backend and matches on the path alone.
      t = rule; n = gsub(/path:/, "", t); if (n != 1) rpath[nrule] = "matches-" n
      t = refs; n = gsub(/name:/, "", t); if (n != 1) rsvc[nrule] = "backends-" n
      if (rule ~ /(filters|headers|queryParams|method):/) rtype[nrule] = "conditional-" rtype[nrule]
      rule = ""
    }
    function end_doc(   i, j, s, m, p, n) {
      if (kind == "Ingress") end_item()
      if (kind == "HTTPRoute") {
        end_rule()
        for (i = 1; i <= nhost; i++) for (j = 1; j <= nrule; j++)
          print "route", name, hosts[i], rtype[j], rpath[j], rsvc[j], rport[j]
      }
      if (kind == "Service") {
        s = ports
        while (match(s, "name: *[^ ,}]+,? +port: *[0-9]+")) {
          m = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH)
          p = m; sub(/,? +port:.*$/, "", p); sub(/^name: */, "", p)
          n = m; sub(/^.*port: */, "", n)
          svcport[name SUBSEP p] = n
        }
      }
      kind = ""; name = ""; item = ""; rule = ""; sect = ""; ports = ""; inports = 0; nhost = 0; nrule = 0
    }
    /^---/ { end_doc(); next }
    /^[ ]*#/ { next }
    /^kind: / { kind = $2; next }
    /^  name: / && name == "" { name = unq($2); next }
    kind == "Ingress" && /- host: / { end_item(); host = $0; sub(/^.*- host: */, "", host); host = unq(host); next }
    kind == "Ingress" && /- path: / { end_item(); item = $0; next }
    kind == "Ingress" && item != "" { item = item " " $0; next }
    kind == "HTTPRoute" && /^  [a-zA-Z]/ { end_rule(); sect = $1; next }
    kind == "HTTPRoute" && sect == "hostnames:" && /^ +- / { h = $0; sub(/^ +- */, "", h); hosts[++nhost] = unq(h); next }
    kind == "HTTPRoute" && sect == "rules:" && /^    - / { end_rule(); rule = $0; next }
    kind == "HTTPRoute" && sect == "rules:" { rule = rule " " $0; next }
    kind == "Service" && /^  ports:/ { inports = 1 }
    kind == "Service" && inports { ports = ports " " $0 }
    END {
      end_doc()
      for (i = 1; i <= ning; i++) {
        p = iport[i]
        if (p ~ /^name:/) { k = isvc[i] SUBSEP substr(p, 6); p = (k in svcport) ? svcport[k] : "unresolved-" p }
        print "ingress", iline[i], p
      }
    }'
}

# The parentRefs block of the HTTPRoute named $1.
parent_refs() {
  awk -v want="$1" '
    /^---/ { kind = ""; name = ""; inrefs = 0 }
    /^kind: / { kind = $2 }
    /^  name: / && name == "" { name = $2 }
    inrefs && /^  [a-zA-Z]/ { inrefs = 0 }
    inrefs { print }
    kind == "HTTPRoute" && name == want && /^  parentRefs:/ { inrefs = 1 }'
}

# parity <label> <expected count or "any"> <helm args...>: the Ingresses and
# the HTTPRoutes rendered from the same values route the same host/path pairs,
# each host's paths in the same order.
parity() {
  local label="$1" want="$2"; shift 2
  local all ing rt n
  all=$(render "$@" | routes)
  ing=$(grep '^ingress ' <<<"$all" | cut -d' ' -f2- | LC_ALL=C sort -s -k1,2 || true)
  rt=$(grep '^route ' <<<"$all" | cut -d' ' -f2- | LC_ALL=C sort -s -k1,2 || true)
  [ -n "$ing" ] || fail "$label: the chart rendered no Ingress path to compare with"
  if [ "$ing" != "$rt" ]; then
    echo "$label: Ingress (<) and HTTPRoute (>) route differently:" >&2
    diff <(printf '%s\n' "$ing") <(printf '%s\n' "$rt") >&2 || true
    exit 1
  fi
  n=$(grep -c '' <<<"$ing")
  [ "$want" = any ] || [ "$n" = "$want" ] || fail "$label: $n host/path routes, expected $want"
  echo "ok  $label: $n host/path routes the same"
}

# Renders: on, with each optional path on and off. Two hosts x (file storage,
# emulator, /cf, /) + Keycloak's one.
parity "file storage and emulator on" 9 "${on[@]}" "${hosts[@]}" "${files[@]}" "${emulator[@]}"
parity "file storage on" 7 "${on[@]}" "${hosts[@]}" "${files[@]}"
parity "emulator on" 7 "${on[@]}" "${hosts[@]}" "${emulator[@]}"
parity "both off" 5 "${on[@]}" "${hosts[@]}"
out=$(render "${on[@]}" "${hosts[@]}" "${files[@]}" "${emulator[@]}" | routes)
grep -q '^route guard-studio-web studio-alt.example.com PathPrefix /api/file-storage-data guard-studio-web-backend 8087$' <<<"$out" \
  || fail "the file-storage path is not on the second host's route"
grep -q '^route guard-studio-web-keycloak studio.example.com PathPrefix /auth guard-studio-web-keycloak 80$' <<<"$out" \
  || fail "Keycloak's route is not keycloak.hostname + keycloak.relativePath"

# Every environment and edition the deploy offers, with the routes on.
for env in dev test; do
  for edition in studio glasshouse; do
    mapfile -t args < <(bash deploy/helm/edition-values.sh "$env" "$edition")
    parity "$env/$edition" any "${args[@]}" "${on[@]}"
  done
done
helm lint "$chart" -f deploy/helm/values-dev.example.yaml "${base[@]}" "${on[@]}" >/dev/null \
  || fail "helm lint fails with the routes on"
echo "ok  helm lint with the routes on"

# Off by default; a values set without the new keys (an upgrade with
# --reuse-values keeps the previous release's) renders no route and keeps
# Keycloak's Ingress.
out=$(render "${hosts[@]}")
if grep -q '^kind: HTTPRoute' <<<"$out"; then fail "the default values render an HTTPRoute"; fi
out=$(render "${hosts[@]}" --set httpRoute=null --set keycloak.httpRoute=null --set keycloak.ingress.enabled=null)
if grep -q '^kind: HTTPRoute' <<<"$out"; then fail "values without httpRoute render an HTTPRoute"; fi
grep -q '^# Source: studio-web/templates/keycloak/ingress.yaml' <<<"$out" \
  || fail "values without keycloak.ingress.enabled drop Keycloak's Ingress"
echo "ok  off by default, and values without the new keys render as before"

# Ingress off, routes on: only the routes (keycloak.ingress has its own switch).
out=$(render "${on[@]}" "${hosts[@]}" --set ingress.enabled=false --set keycloak.ingress.enabled=false)
if grep -q '^kind: Ingress' <<<"$out"; then fail "ingress.enabled=false and keycloak.ingress.enabled=false still render an Ingress"; fi
[ "$(grep -c '^kind: HTTPRoute' <<<"$out")" = 2 ] || fail "the routes do not render with the Ingresses off"
echo "ok  routes without the Ingresses"

# Refusals: an HTTPRoute with no parent attaches to nothing, one with no
# hostname takes every host of its listener.
refuses() {  # <expected message part> <helm args...>
  local want="$1" err; shift
  if err=$(render "$@" 2>&1 >/dev/null); then fail "rendered, expected a refusal: $*"; fi
  grep -qF -- "$want" <<<"$err" || fail "refused with another message than '$want': $err"
}
refuses "httpRoute.enabled: no parentRefs" "${hosts[@]}" --set httpRoute.enabled=true
refuses "keycloak.httpRoute.enabled: no parentRefs" "${hosts[@]}" --set keycloak.httpRoute.enabled=true
refuses "httpRoute.enabled: no hostname" --set httpRoute.enabled=true "${gateway[@]}"
echo "ok  refuses no parentRefs and no hostname"

# Keycloak's route inherits httpRoute.parentRefs, or keeps its own.
out=$(render "${on[@]}" "${hosts[@]}")
portal=$(parent_refs guard-studio-web <<<"$out")
idp=$(parent_refs guard-studio-web-keycloak <<<"$out")
grep -q 'name: example-gateway' <<<"$portal" || fail "the portal route has not httpRoute.parentRefs: $portal"
[ "$idp" = "$portal" ] || fail "Keycloak's route does not inherit httpRoute.parentRefs: $idp"
out=$(render "${on[@]}" "${hosts[@]}" --set 'keycloak.httpRoute.parentRefs[0].name=example-idp-gateway')
idp=$(parent_refs guard-studio-web-keycloak <<<"$out")
grep -q 'name: example-idp-gateway' <<<"$idp" && ! grep -q 'name: example-gateway$' <<<"$idp" \
  || fail "keycloak.httpRoute.parentRefs is not Keycloak's route's own: $idp"
# Keycloak's route alone takes httpRoute.parentRefs too.
out=$(render "${hosts[@]}" "${gateway[@]}" --set keycloak.httpRoute.enabled=true)
grep -q '^kind: HTTPRoute' <<<"$out" || fail "keycloak.httpRoute alone does not render with httpRoute.parentRefs"
echo "ok  Keycloak's route inherits httpRoute.parentRefs, or has its own"

# httpRoute.timeouts reach every rule of the portal's route; annotations the route.
out=$(render "${on[@]}" "${hosts[@]}" "${files[@]}" --set-string httpRoute.timeouts.request=0s \
  --set-string 'httpRoute.annotations.example\.com/owner=platform' --show-only templates/httproute.yaml)
[ "$(grep -c '^      timeouts:$' <<<"$out")" = "$(grep -c '^    - matches:$' <<<"$out")" ] \
  && [ "$(grep -c '^        request: 0s$' <<<"$out")" = 3 ] || fail "httpRoute.timeouts is not on every rule: $out"
grep -q '^    example.com/owner: platform$' <<<"$out" || fail "httpRoute.annotations are not on the route"
echo "ok  timeouts on every rule, annotations on the route"
