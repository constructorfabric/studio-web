{{- /*
  The Project product kit's part of the backend Deployment (_kits.tpl): the
  Gearbox engine (backend.gearbox), where a product's frontend starts
  (backend.frontx) and the gears-matcher service (backend.gearsMatcher).
*/}}
{{- define "studio-web.kit.project-product.places" -}}identity keys{{- end -}}

{{- define "studio-web.kit.project-product.env.identity" }}
            {{- with .Values.backend.gearbox }}
            {{- if .enabled }}
            # Turns on the Gearbox engine (product/gearbox.rs): the
            # gear catalogue, product previews and the corpus relay.
            - name: STUDIO_GEARBOX_WORKDIR
              value: {{ .mountPath | quote }}
            - name: STUDIO_GEARBOX_CORPUS_URL
              value: {{ required "backend.gearbox.corpusUrl: name the platform's gear corpus (ADR-0042)" .corpusUrl | quote }}
            {{- with .corpusRef }}
            - name: STUDIO_GEARBOX_CORPUS_REF
              value: {{ . | quote }}
            {{- end }}
            {{- with .corpusId }}
            - name: STUDIO_GEARBOX_CORPUS_ID
              value: {{ . | quote }}
            {{- end }}
            {{- with .refreshSecs }}
            - name: STUDIO_GEARBOX_REFRESH_SECS
              value: {{ . | quote }}
            {{- end }}
            {{- end }}
            {{- end }}
            # Where a product's frontend starts (product/frontx.rs); unset is
            # FrontX's own templates.
            {{- with .Values.backend.frontx.shellTemplate }}
            - name: STUDIO_FRONTX_SHELL_TEMPLATE
              value: {{ . | quote }}
            {{- end }}
            {{- with .Values.backend.frontx.source }}
            - name: STUDIO_FRONTX_SOURCE
              value: {{ . | quote }}
            {{- end }}
{{- end }}

{{- define "studio-web.kit.project-product.env.keys" }}
            # The gears-matcher service (gear matches, studio-product): its
            # in-cluster address and the shared secret it takes. Both optional:
            # without either, gear matches answer 503 and nothing else changes.
            - name: STUDIO_GEARS_MATCHER_URL
              value: {{ .Values.backend.gearsMatcher.url | default "" | quote }}
            - name: STUDIO_GEARS_MATCHER_SECRET
              valueFrom: { secretKeyRef: { name: {{ .Values.backend.appSecrets.existingSecret }}, key: gears_matcher_secret, optional: true } }
{{- end }}
