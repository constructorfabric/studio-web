{{- /*
  The Project Git kit's part of the backend Deployment (_kits.tpl): where
  the repository sync keeps its checkouts (backend.artifactClone) and how many
  syncs run at once (backend.ingest). STUDIO_INGEST_PARALLEL, which the
  comment below says config/k8s.yaml expands, is expanded by the kit's
  section of that profile, kits/project-git/config/k8s.yaml (the comment is
  rendered, so it is left as it was).
*/}}
{{- define "studio-web.kit.project-git.places" -}}identity workspaces{{- end -}}

{{- define "studio-web.kit.project-git.env.identity" }}
            {{- if .Values.backend.artifactClone.enabled }}
            # The root of the project checkouts when STUDIO_WORKSPACES_ROOT
            # is unset (`{root}/{project_id}/{dir}`, whole history), and of
            # the legacy shallow clones. Unset too, a sync falls back to the
            # connector's tree API — metadata with no file content.
            - name: STUDIO_ARTIFACT_WORKDIR
              value: {{ .Values.backend.artifactClone.mountPath | quote }}
            {{- end }}
{{- end }}

{{- define "studio-web.kit.project-git.env.workspaces" }}
            # Repository syncs at once; config/k8s.yaml expands it into the
            # artifact-ingest gear's `ingest.parallel`.
            - name: STUDIO_INGEST_PARALLEL
              value: {{ .Values.backend.ingest.parallel | default 1 | quote }}
{{- end }}
