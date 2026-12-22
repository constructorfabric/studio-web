{{- define "studio-web.name" -}}{{ .Chart.Name }}{{- end -}}
{{- define "studio-web.fullname" -}}
{{- if contains .Chart.Name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name .Chart.Name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end -}}
{{- define "studio-web.labels" -}}
app.kubernetes.io/name: {{ include "studio-web.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end -}}
{{- define "studio-web.selectorLabels" -}}
app.kubernetes.io/name: {{ include "studio-web.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end -}}
{{- define "studio-web.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}{{ .Values.serviceAccount.name | default (include "studio-web.fullname" .) }}{{ else }}default{{ end -}}
{{- end -}}

{{/* One canonical S3 backend document, consumed by both control and data planes. */}}
{{- define "studio-web.fileStorageS3Backends" -}}
{{- $s3 := .Values.backend.fileStorage.s3 -}}
{{- list (dict "id" .Values.backend.fileStorage.backendId "endpoint" $s3.endpoint "region" $s3.region "bucket" (required "backend.fileStorage.s3.bucket is required when fileStorage is enabled" $s3.bucket) "path_style" $s3.pathStyle) | toJson -}}
{{- end -}}

{{/* The Research emulator's public URL: the portal's hostname and the emulator's path. */}}
{{- define "studio-web.researchEmulatorUrl" -}}
{{- $e := .Values.researchEmulator -}}
{{- if $e.publicUrl -}}
{{- $e.publicUrl | trimSuffix "/" -}}
{{- else -}}
{{- printf "https://%s%s" (required "global.hostname is required for the Research emulator" .Values.global.hostname) ($e.path | trimSuffix "/") -}}
{{- end -}}
{{- end -}}

{{/* The portal callbacks a Research sign-in comes back to. */}}
{{- define "studio-web.researchRedirectUri" -}}
{{- .Values.backend.research.redirectUri | default (printf "https://%s/connections/oauth/callback" .Values.global.hostname) -}}
{{- end -}}

{{/* The spec-graph service of this release (specGraph.enabled): its Service's address. */}}
{{- define "studio-web.specGraphUrl" -}}
{{- printf "http://%s-spec-graph:%v" (include "studio-web.fullname" .) .Values.specGraph.port -}}
{{- end -}}

{{/* The backend's gateway with /cf, as the spec-graph Pod reaches it: graph-storage and the Git proxy. */}}
{{- define "studio-web.specGraphGatewayUrl" -}}
{{- .Values.specGraph.gatewayUrl | default (printf "http://%s-backend/cf" (include "studio-web.fullname" .)) | trimSuffix "/" -}}
{{- end -}}

{{/*
STUDIO_LLM_GATEWAYS' JSON: backend.llmGateways, each entry's baseUrl replaced
by backend.llmGatewayBaseUrls.<its id> when that is set (an address the deploy
supplies rather than a values file).
*/}}
{{- define "studio-web.llmGateways" -}}
{{- $urls := .Values.backend.llmGatewayBaseUrls | default dict -}}
{{- $out := list -}}
{{- range .Values.backend.llmGateways -}}
{{- $entry := deepCopy . -}}
{{- with get $urls (toString $entry.id) -}}
{{- $_ := set $entry "baseUrl" . -}}
{{- end -}}
{{- $out = append $out $entry -}}
{{- end -}}
{{- toJson $out -}}
{{- end -}}

{{/* The namespace kit gears run in, beside Studio's (backend.kitGears.namespace; ADR-0077
     Amendment 2, decision 8). */}}
{{- define "studio-web.kitGearsNamespace" -}}
{{- .Values.backend.kitGears.namespace | default (printf "%s-kits" .Release.Namespace) -}}
{{- end -}}

{{/* The audience of the platform plane's ServiceAccount tokens (backend.kitGears.audience). */}}
{{- define "studio-web.kitGearsAudience" -}}
{{- .Values.backend.kitGears.audience | default (printf "%s-platform-plane" .Release.Namespace) -}}
{{- end -}}

{{/* Keycloak's token endpoint of the realm, for the spec-graph service's own token: this release's
     Keycloak inside the cluster when it runs one, else the public host. */}}
{{- define "studio-web.specGraphTokenUrl" -}}
{{- if .Values.specGraph.tokenUrl -}}
{{- .Values.specGraph.tokenUrl -}}
{{- else if .Values.keycloak.enabled -}}
{{- printf "http://%s-keycloak%s/realms/%s/protocol/openid-connect/token" (include "studio-web.fullname" .) (.Values.keycloak.relativePath | trimSuffix "/") .Values.specGraph.realm -}}
{{- else -}}
{{- printf "https://%s/auth/realms/%s/protocol/openid-connect/token" (required "global.hostname (or specGraph.tokenUrl) is required for the spec-graph service" .Values.global.hostname) .Values.specGraph.realm -}}
{{- end -}}
{{- end -}}

{{/* What the portal's entry point routes, as JSON {"hosts": [...], "paths": [...]}: every host
     (global.hostname, then global.customDomains, empty ones left out) gets every path, in this
     order. templates/ingress.yaml and templates/httproute.yaml both render from it, so the
     Ingress and the HTTPRoute cannot route differently. A path names its Service's port both
     ways: `portName` for the Ingress, `port` (the same port's number in its service.yaml)
     for the HTTPRoute, whose backendRefs take a number only. */}}
{{- define "studio-web.portalRoutes" -}}
{{- $full := include "studio-web.fullname" . -}}
{{- $hosts := list -}}
{{- range prepend (.Values.global.customDomains | default list) .Values.global.hostname -}}
{{- if . }}{{ $hosts = append $hosts . }}{{ end -}}
{{- end -}}
{{- $paths := list -}}
{{- if .Values.backend.fileStorage.enabled -}}
{{- /* Same-origin signed upload/download URLs: no extra DNS or CORS. */ -}}
{{- $paths = append $paths (dict "path" "/api/file-storage-data" "pathType" "Prefix" "service" (printf "%s-backend" $full) "portName" "file-storage" "port" 8087) -}}
{{- end -}}
{{- if .Values.researchEmulator.enabled -}}
{{- /* The Research emulator, same origin: the browser's sign-in and the backend's calls both
       come here (docs/research-emulator.md). */ -}}
{{- $paths = append $paths (dict "path" (.Values.researchEmulator.path | trimSuffix "/") "pathType" "Prefix" "service" (printf "%s-research-emulator" $full) "portName" "http" "port" 80) -}}
{{- end -}}
{{- $paths = append $paths (dict "path" "/cf" "pathType" "Prefix" "service" (printf "%s-backend" $full) "portName" "http" "port" 80) -}}
{{- $paths = append $paths (dict "path" "/" "pathType" "Prefix" "service" (printf "%s-frontend" $full) "portName" "http" "port" 80) -}}
{{- toJson (dict "hosts" $hosts "paths" $paths) -}}
{{- end -}}

{{/* What Keycloak's entry point routes (keycloak.hostname and keycloak.relativePath), in the
     shape of studio-web.portalRoutes; templates/keycloak/ingress.yaml and httproute.yaml. */}}
{{- define "studio-web.keycloakRoutes" -}}
{{- $path := dict "path" .Values.keycloak.relativePath "pathType" "Prefix" "service" (printf "%s-keycloak" (include "studio-web.fullname" .)) "portName" "http" "port" 80 -}}
{{- toJson (dict "hosts" (list .Values.keycloak.hostname) "paths" (list $path)) -}}
{{- end -}}

{{/* One Gateway API HTTPRoute (gateway.networking.k8s.io/v1) from routes in the shape of
     studio-web.portalRoutes: each Ingress path becomes a rule with the same match and backend,
     in the same order. TLS is the Gateway listener's (parentRefs[].sectionName), not the
     route's. Takes a dict: root (the chart's context), name, component (optional), what (the
     values key, for messages), routes, parentRefs, annotations, timeouts. */}}
{{- define "studio-web.httpRoute" -}}
{{- $root := .root -}}
{{- if not .parentRefs -}}
{{- fail (printf "%s.enabled: no parentRefs. Set httpRoute.parentRefs (keycloak.httpRoute.parentRefs overrides it for Keycloak's route) to the Gateway listener(s) the HTTPRoute attaches to" .what) -}}
{{- end -}}
{{- if not .routes.hosts -}}
{{- fail (printf "%s.enabled: no hostname (global.hostname, global.customDomains). An HTTPRoute without hostnames takes every host its listener serves" .what) -}}
{{- end -}}
{{- $pathTypes := dict "Prefix" "PathPrefix" "Exact" "Exact" -}}
apiVersion: gateway.networking.k8s.io/v1
kind: HTTPRoute
metadata:
  name: {{ .name }}
  labels: {{- include "studio-web.labels" $root | nindent 4 }}
    {{- with .component }}
    app.kubernetes.io/component: {{ . }}
    {{- end }}
  {{- with .annotations }}
  annotations: {{- toYaml . | nindent 4 }}
  {{- end }}
spec:
  parentRefs: {{- toYaml .parentRefs | nindent 4 }}
  hostnames:
    {{- range .routes.hosts }}
    - {{ . | quote }}
    {{- end }}
  rules:
    {{- $timeouts := .timeouts }}
    {{- range .routes.paths }}
    - matches:
        - path: { type: {{ get $pathTypes .pathType | required (printf "pathType %s has no Gateway API path match" .pathType) }}, value: {{ .path | quote }} }
      backendRefs:
        - name: {{ .service }}
          port: {{ .port | int }}
      {{- with $timeouts }}
      timeouts: {{- toYaml . | nindent 8 }}
      {{- end }}
    {{- end }}
{{- end -}}
