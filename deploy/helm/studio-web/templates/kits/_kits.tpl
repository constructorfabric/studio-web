{{- /*
  The kits' parts of this chart (docs/design/core-names-no-kit.md, wave 5b).

  The backend Deployment names no kit. Where a kit's environment goes, it
  names a place instead, and renders there what each kit below brings for it:

    {{- include "studio-web.kitEnv" (list . "keys") }}

  A kit's part is its own file beside this one, `_<slug>.tpl`, which defines
  `studio-web.kit.<slug>.places`, the places it fills (a space-separated
  list), and `studio-web.kit.<slug>.env.<place>` for each: the env entries,
  their comments and checks, each line indented as the Deployment's env is
  and starting on a new line. Its values stay where they are, under `backend.`
  and the chart's top level in values.yaml: Helm reads no other values file
  unless every call passes it.

  The places, after the core's entry each follows:
    connections  STUDIO_CONNECTOR_PRIVATE_HOSTS
    identity     STUDIO_SERVICE_SUBJECT
    workspaces   the workspaces the sessions share
    telemetry    STUDIO_POD_NAME
    browser      STUDIO_REQUIRES_CONSTRUCT
    keys         STUDIO_LLM_API_KEY
    credstore    STUDIO_CREDSTORE_KEY

  At one place the kits render in the order below. A kit with no part in this
  chart is not listed.
*/}}
{{- define "studio-web.kits" -}}
gitea project-git project-specs insight project-product assistant delivery spec-graph constructor-research
{{- end -}}

{{- /* Every listed kit's env for one place: (list <the chart's context> <place>). */}}
{{- define "studio-web.kitEnv" -}}
{{- $root := index . 0 -}}
{{- $place := index . 1 -}}
{{- range $slug := splitList " " (include "studio-web.kits" $root) -}}
{{- if has $place (splitList " " (include (printf "studio-web.kit.%s.places" $slug) $root)) -}}
{{- include (printf "studio-web.kit.%s.env.%s" $slug $place) $root -}}
{{- end -}}
{{- end -}}
{{- end -}}
