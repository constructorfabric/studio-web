{{- /*
  The Project specs kit's part of the backend Deployment (_kits.tpl): the
  spec-quality detector service (backend.specQuality).
*/}}
{{- define "studio-web.kit.project-specs.places" -}}keys{{- end -}}

{{- define "studio-web.kit.project-specs.env.keys" }}
            # External spec-quality detector bearer secret. Optional keeps the
            # backend bootable in environments where analysis is intentionally
            # disabled; the gear returns a clear configuration error instead.
            - name: STUDIO_SPEC_QUALITY_API_KEY
              valueFrom: { secretKeyRef: { name: {{ .Values.backend.appSecrets.existingSecret }}, key: spec_quality_api_key, optional: true } }
            # Its address (backend.specQuality.baseUrl). Unset, the detectors
            # are off, whatever the Secret holds.
            {{- with (.Values.backend.specQuality | default dict).baseUrl }}
            - name: STUDIO_SPEC_QUALITY_BASE_URL
              value: {{ . | quote }}
            {{- end }}
{{- end }}
