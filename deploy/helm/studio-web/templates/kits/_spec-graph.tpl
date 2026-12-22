{{- /*
  The Spec graph kit's part of the backend Deployment (_kits.tpl): the
  spec-graph service (backend.specGraph, and specGraph when this release runs
  it, templates/spec-graph).
*/}}
{{- define "studio-web.kit.spec-graph.places" -}}keys{{- end -}}

{{- define "studio-web.kit.spec-graph.env.keys" }}
            # The spec-graph service (studio-spec-graph): its address, its key
            # (secret key spec_graph_secret), and the gateway address it clones
            # projects' sources through. With specGraph.enabled the service runs
            # in this release and each one defaults to it (templates/spec-graph).
            {{- $sg := .Values.specGraph | default dict }}
            {{- $sgUrl := "" }}{{ $sgGit := "" }}{{ $sgSubject := "" }}
            {{- if $sg.enabled }}
            {{- $sgUrl = include "studio-web.specGraphUrl" . }}
            {{- $sgGit = include "studio-web.specGraphGatewayUrl" . }}
            {{- $sgSubject = $sg.serviceSubject | default "" }}
            {{- end }}
            - name: STUDIO_SPEC_GRAPH_URL
              value: {{ .Values.backend.specGraph.url | default $sgUrl | quote }}
            - name: STUDIO_SPEC_GRAPH_GIT_URL
              value: {{ .Values.backend.specGraph.gitUrl | default $sgGit | quote }}
            - name: STUDIO_SPEC_GRAPH_SUBJECT
              value: {{ .Values.backend.specGraph.serviceSubject | default $sgSubject | quote }}
            {{- if $sg.enabled }}
            # The same key the service checks: its own Secret's NS_API_KEY.
            - name: STUDIO_SPEC_GRAPH_SECRET
              valueFrom: { secretKeyRef: { name: {{ $sg.existingSecret }}, key: NS_API_KEY } }
            {{- else }}
            - name: STUDIO_SPEC_GRAPH_SECRET
              valueFrom: { secretKeyRef: { name: {{ .Values.backend.appSecrets.existingSecret }}, key: spec_graph_secret, optional: true } }
            {{- end }}
{{- end }}

{{/* The spec-graph service of this release (specGraph.enabled): its Service's address. */}}
{{- define "studio-web.specGraphUrl" -}}
{{- printf "http://%s-spec-graph:%v" (include "studio-web.fullname" .) .Values.specGraph.port -}}
{{- end -}}

{{/* The backend's gateway with /cf, as the spec-graph Pod reaches it: graph-storage and the Git proxy. */}}
{{- define "studio-web.specGraphGatewayUrl" -}}
{{- .Values.specGraph.gatewayUrl | default (printf "http://%s-backend/cf" (include "studio-web.fullname" .)) | trimSuffix "/" -}}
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
