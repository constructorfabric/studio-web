{{- /*
  The Assistant kit's part of the backend Deployment (_kits.tpl): the
  model gateways studio-llm-proxy offers (backend.llmGateway,
  backend.llmGateways, backend.llmGatewayBaseUrls; the deprecated
  backend.tokenFactory).
*/}}
{{- define "studio-web.kit.assistant.places" -}}identity browser{{- end -}}

{{- define "studio-web.kit.assistant.env.identity" }}
            # A model gateway's hosts; unset offers none.
            {{- with .Values.backend.llmGateway.hosts }}
            - name: STUDIO_LLM_GATEWAY_HOSTS
              value: {{ . | quote }}
            {{- end }}
            # The installation's OpenAI-compatible gateways (llm_proxy); unset
            # offers none.
            {{- if .Values.backend.llmGateways }}
            - name: STUDIO_LLM_GATEWAYS
              value: {{ include "studio-web.llmGateways" . | quote }}
            {{- end }}
{{- end }}

{{- define "studio-web.kit.assistant.env.browser" }}
            {{- with .Values.backend.tokenFactory }}
            {{- if .baseUrl }}
            # DEPRECATED values (backend.tokenFactory): read by the backend as
            # one llmGateways entry of id token-factory. Use llmGateways.
            - name: STUDIO_TOKEN_FACTORY_BASE_URL
              value: {{ .baseUrl | quote }}
            - name: STUDIO_TOKEN_FACTORY_MODEL
              value: {{ .model | default "" | quote }}
            - name: STUDIO_TOKEN_FACTORY_STAGING_TLS
              value: {{ .stagingTls | default false | quote }}
            {{- end }}
            {{- end }}
{{- end }}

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
