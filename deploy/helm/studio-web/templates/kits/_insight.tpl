{{- /*
  The Constructor Insight kit's part of the backend Deployment (_kits.tpl): the
  Constructor Insight instance token. The host, which the comment below
  places in config/k8s.yaml, is the kit's section of that profile,
  kits/insight/config/k8s.yaml (the comment is rendered, so it is left as
  it was).
*/}}
{{- define "studio-web.kit.insight.places" -}}keys{{- end -}}

{{- define "studio-web.kit.insight.env.keys" }}
            # Constructor Insight instance token (analytics over its ClickHouse
            # warehouse — the Components page reads per-gear delivery metrics
            # through it). Optional in the same way: without it the gear reports
            # itself unconfigured and every call answers 503, rather than the
            # pod failing to start. The host is in config/k8s.yaml, so only the
            # credential comes from the Secret.
            - name: STUDIO_INSIGHT_API_KEY
              valueFrom: { secretKeyRef: { name: {{ .Values.backend.appSecrets.existingSecret }}, key: insight_api_key, optional: true } }
{{- end }}
