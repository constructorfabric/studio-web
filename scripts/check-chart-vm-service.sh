#!/usr/bin/env bash
# The session API Service for VM sessions (backend.sessionApi.vmService,
# vm-sessions kit, #1341): off by default; on, one LoadBalancer Service with
# the session API port alone, the listener started on the backend, the
# backend told where to read its address, Pod sessions' gateway unchanged;
# refused without sessions.
set -euo pipefail
chart=deploy/helm/studio-web
base=(-f deploy/helm/values-test.example.yaml --set-string backend.image.tag=t
      --set-string frontend.image.tag=t --set backend.sessions.enabled=true)
vm=backend.sessionApi.vmService
fail() { echo "check-chart-vm-service: $*" >&2; exit 1; }

off=$(helm template guard "$chart" "${base[@]}")
grep -q 'name: guard-studio-web-backend-vm' <<<"$off" && fail "the VM Service renders by default"
grep -q 'STUDIO_VM_GATEWAY_SERVICE' <<<"$off" && fail "the backend looks for the VM Service by default"
pods_gateway=$(grep -A4 'name: STUDIO_SESSION_GATEWAY_URL' <<<"$off" | grep -m1 'value:')

on=$(helm template guard "$chart" "${base[@]}" --set "$vm.enabled=true" \
  --set-json "$vm.annotations={\"service.beta.kubernetes.io/openstack-internal-load-balancer\":\"true\"}" \
  --set-json "$vm.loadBalancerSourceRanges=[\"192.0.2.0/24\"]")
service=$(helm template guard "$chart" "${base[@]}" --set "$vm.enabled=true" \
  --show-only templates/backend/session-api-vm-service.yaml)
grep -q 'type: LoadBalancer' <<<"$service" || fail "the VM Service is not a LoadBalancer"
ports=$(grep -c 'port: ' <<<"$(sed -n '/^  ports:/,/^---/p' <<<"$service")")
[[ $ports == 1 ]] || fail "the VM Service exposes $ports ports, not the session API port alone"
grep -q 'name: session-api, port: 8091, targetPort: session-api' <<<"$service" \
  || fail "the VM Service does not map 8091 to the session API listener"
grep -q 'openstack-internal-load-balancer: "true"' <<<"$on" || fail "annotations are not rendered"
grep -q -- '- 192.0.2.0/24' <<<"$on" || fail "loadBalancerSourceRanges are not rendered"
grep -q 'name: session-api, containerPort: 8091' <<<"$on" || fail "the backend has no session-api port"
grep -q 'name: STUDIO_SESSION_API_BIND' <<<"$on" || fail "the session API listener is not started"
grep -A1 'name: STUDIO_VM_GATEWAY_SERVICE' <<<"$on" | grep -q 'guard-studio-web-backend-vm' \
  || fail "the backend is not told the VM Service's name"
grep -q "resourceNames: \[\"guard-studio-web-backend-vm\"\]" <<<"$on" \
  || fail "the backend may not read the VM Service"
[[ $(grep -A4 'name: STUDIO_SESSION_GATEWAY_URL' <<<"$on" | grep -m1 'value:') == "$pods_gateway" ]] \
  || fail "Pod sessions' gateway changed"

fixed=$(helm template guard "$chart" "${base[@]}" --set "$vm.enabled=true" \
  --set "$vm.gatewayUrl=http://192.0.2.10:8091/cf")
grep -A1 'name: STUDIO_VM_GATEWAY_URL' <<<"$fixed" | grep -q 'http://192.0.2.10:8091/cf' \
  || fail "a fixed gateway URL is not passed on"

if helm template guard "$chart" -f deploy/helm/values-test.example.yaml --set-string backend.image.tag=t \
    --set-string frontend.image.tag=t --set backend.sessions.enabled=false --set "$vm.enabled=true" \
    >/dev/null 2>&1; then
  fail "the VM Service rendered without sessions"
fi
echo ok
