{{- /*
  The Constructor Research kit's part of the backend Deployment
  (_kits.tpl): Constructor Research's sign-in and platform-account API
  (backend.research), or the Research emulator (researchEmulator,
  templates/research-emulator).
*/}}
{{- define "studio-web.kit.constructor-research.places" -}}credstore{{- end -}}

{{- define "studio-web.kit.constructor-research.env.credstore" }}
            # Constructor Research (ADR-0049). Without api_url the driver is not
            # registered; without a client id it takes pasted rk- keys only, so the
            # secret is optional.
            {{- if .Values.researchEmulator.enabled }}
            # The Research emulator stands in (docs/research-emulator.md); its
            # client secret guards nothing, so it is a plain value.
            {{- $emu := include "studio-web.researchEmulatorUrl" . }}
            - name: STUDIO_RESEARCH_ISSUER
              value: {{ printf "%s/idp" $emu | quote }}
            - name: STUDIO_RESEARCH_CLIENT_ID
              value: "constructor-studio"
            - name: STUDIO_RESEARCH_REDIRECT_URI
              value: {{ include "studio-web.researchRedirectUri" . | quote }}
            - name: STUDIO_RESEARCH_API_URL
              value: {{ printf "%s/api/platform-account/v1" $emu | quote }}
            - name: STUDIO_RESEARCH_CLIENT_SECRET
              value: {{ .Values.researchEmulator.clientSecret | quote }}
            {{- else }}
            {{- with .Values.backend.research }}
            - name: STUDIO_RESEARCH_ISSUER
              value: {{ .issuer | default "" | quote }}
            - name: STUDIO_RESEARCH_CLIENT_ID
              value: {{ .clientId | default "" | quote }}
            - name: STUDIO_RESEARCH_REDIRECT_URI
              value: {{ .redirectUri | default "" | quote }}
            - name: STUDIO_RESEARCH_API_URL
              value: {{ .apiUrl | default "" | quote }}
            {{- end }}
            - name: STUDIO_RESEARCH_CLIENT_SECRET
              valueFrom: { secretKeyRef: { name: {{ .Values.backend.appSecrets.existingSecret }}, key: research_client_secret, optional: true } }
            {{- end }}
{{- end }}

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
