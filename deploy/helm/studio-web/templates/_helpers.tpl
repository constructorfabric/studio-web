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

{{/* The namespace kit gears run in, beside Studio's (backend.kitGears.namespace; ADR-0077
     Amendment 2, decision 8). */}}
{{- define "studio-web.kitGearsNamespace" -}}
{{- .Values.backend.kitGears.namespace | default (printf "%s-kits" .Release.Namespace) -}}
{{- end -}}

{{/* Whether sessions call Studio through the session API listener (#1330): where the
     session NetworkPolicy is closed, the listener's port is the only backend port a session
     reaches, and the backend lets a call on only on the session allow-list. "true" or "". */}}
{{- define "studio-web.sessionApiOn" -}}
{{- $np := .Values.backend.sessions.networkPolicy -}}
{{- if and .Values.backend.sessions.enabled $np.enabled (eq ($np.mode | default "open") "closed") -}}true{{- end -}}
{{- end -}}

{{/* Whether the backend runs the session API listener: where sessions call Studio through
     it (sessionApiOn), or where VM sessions reach it on their own Service
     (backend.sessionApi.vmService, #1341). "true" or "". */}}
{{- define "studio-web.sessionApiListen" -}}
{{- if or (include "studio-web.sessionApiOn" .) (and .Values.backend.sessions.enabled .Values.backend.sessionApi.vmService.enabled) -}}true{{- end -}}
{{- end -}}

{{/* Studio's API as a session container reaches it: the session API listener's Service
     port where sessionApiOn, else the backend Service's port 80 (which maps to targetPort
     http). */}}
{{- define "studio-web.sessionGatewayUrl" -}}
{{- if include "studio-web.sessionApiOn" . -}}
http://{{ include "studio-web.fullname" . }}-backend:{{ .Values.backend.sessions.apiPort | default 8091 }}/cf
{{- else -}}
http://{{ include "studio-web.fullname" . }}-backend/cf
{{- end -}}
{{- end -}}

{{/* The audience of the platform plane's ServiceAccount tokens (backend.kitGears.audience). */}}
{{- define "studio-web.kitGearsAudience" -}}
{{- .Values.backend.kitGears.audience | default (printf "%s-platform-plane" .Release.Namespace) -}}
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

{{/*
backend.kitGears.functions as STUDIO_KIT_FUNCTION_GEARS reads it: `kit=gear`
pairs separated by commas, by kit (ADR-0077 Amendment 6).
*/}}
{{- define "studio-web.kitFunctionGears" -}}
{{- $pairs := list -}}
{{- range $kit, $gear := .Values.backend.kitGears.functions -}}
{{- $pairs = append $pairs (printf "%s=%s" $kit $gear) -}}
{{- end -}}
{{- join "," $pairs -}}
{{- end }}
