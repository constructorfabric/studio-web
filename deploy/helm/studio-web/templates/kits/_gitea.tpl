{{- /*
  The Gitea kit's part of the backend Deployment (_kits.tpl): the
  installation Git, seeded from backend.installationGit's Secret.
*/}}
{{- define "studio-web.kit.gitea.places" -}}connections{{- end -}}

{{- define "studio-web.kit.gitea.env.connections" }}
            {{- with .Values.backend.installationGit }}
            {{- if .enabled }}
            {{- if not .existingSecret }}
            {{- fail "backend.installationGit.existingSecret is required when backend.installationGit.enabled" }}
            {{- end }}
            # The installation Git, seeded from its Secret at every start
            # (ADR-0087). Every key optional: the backend seeds nothing
            # without an address and a token.
            - name: STUDIO_INSTALLATION_GIT_KIND
              value: {{ .kind | default "gitea" | quote }}
            - name: STUDIO_INSTALLATION_GIT_URL
              valueFrom: { secretKeyRef: { name: {{ .existingSecret }}, key: {{ .urlKey | default "url" }}, optional: true } }
            - name: STUDIO_INSTALLATION_GIT_TOKEN
              valueFrom: { secretKeyRef: { name: {{ .existingSecret }}, key: {{ .tokenKey | default "token" }}, optional: true } }
            - name: STUDIO_INSTALLATION_GIT_USERNAME
              valueFrom: { secretKeyRef: { name: {{ .existingSecret }}, key: {{ .usernameKey | default "username" }}, optional: true } }
            - name: STUDIO_INSTALLATION_GIT_PASSWORD
              valueFrom: { secretKeyRef: { name: {{ .existingSecret }}, key: {{ .passwordKey | default "password" }}, optional: true } }
            - name: STUDIO_INSTALLATION_GIT_ADMIN_TOKEN
              valueFrom: { secretKeyRef: { name: {{ .existingSecret }}, key: {{ .adminTokenKey | default "admin_token" }}, optional: true } }
            - name: STUDIO_INSTALLATION_GIT_ORG
              valueFrom: { secretKeyRef: { name: {{ .existingSecret }}, key: {{ .orgKey | default "org" }}, optional: true } }
            {{- end }}
            {{- end }}
{{- end }}
