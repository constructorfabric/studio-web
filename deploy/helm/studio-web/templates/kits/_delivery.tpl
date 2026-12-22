{{- /*
  The delivery kit's part of the backend Deployment (_kits.tpl): the
  builder image and a build Job's BuildKit container (backend.builds).
*/}}
{{- define "studio-web.kit.delivery.places" -}}telemetry{{- end -}}

{{- define "studio-web.kit.delivery.env.telemetry" }}
            # The builder by digest (ADR-0062 §1), never this server's image:
            # empty takes the one the backend image was published with
            # (STUDIO_BUILDER_IMAGE_BUILT, baked by CI).
            - name: STUDIO_BUILDER_IMAGE
              value: {{ .Values.backend.builds.builderImage | quote }}
            - name: STUDIO_BUILDKIT_IMAGE
              value: {{ .Values.backend.builds.buildkitImage | quote }}
            {{- /* The build Job's BuildKit container: each rendered only when
                   set, so an installation that sets none keeps the backend's
                   defaults (2 CPU / 4Gi asked, 6 CPU / 10Gi at most). */}}
            {{- with .Values.backend.builds.resources }}
            {{- with (.requests | default dict).cpu }}
            - name: STUDIO_BUILD_CPU_REQUEST
              value: {{ . | quote }}
            {{- end }}
            {{- with (.requests | default dict).memory }}
            - name: STUDIO_BUILD_MEMORY_REQUEST
              value: {{ . | quote }}
            {{- end }}
            {{- with (.limits | default dict).cpu }}
            - name: STUDIO_BUILD_CPU_LIMIT
              value: {{ . | quote }}
            {{- end }}
            {{- with (.limits | default dict).memory }}
            - name: STUDIO_BUILD_MEMORY_LIMIT
              value: {{ . | quote }}
            {{- end }}
            {{- end }}
{{- end }}
