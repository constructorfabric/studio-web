//! Studio's own chart for a repository that carries none (ADR-0054 §7).
//!
//! An own build names its repository's Helm chart, or names none: then the
//! build's prepare step writes this chart into its work folder, and publish
//! packages and pushes it like a repository's chart. Everything after that
//! (the chart's record, the deploy, "Open the product") is unchanged.
//!
//! The chart runs the build's one image as a single-image web app: one
//! Deployment, one Service, one Ingress. [`WebApp`] (the build's `web`
//! section) sets the container's side: port, health path, writable paths,
//! user, read-only root filesystem, resources and environment. It is written
//! into the chart's `values.yaml` under the image's app, where a binding's
//! values may still override any of it. The binding sets the address:
//! `host` (required), `paths`, `ingressClassName` and `studio.url`, the same
//! values contract as the hand-written charts under `scripts/glasshouse/`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::model::{Invalid, invalid};

/// How the default chart runs an own build's image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebApp {
    /// The port the container listens on; `8080` by default.
    #[serde(default = "default_port")]
    pub port: u32,
    /// The path the readiness and liveness probes `GET`; `/` by default.
    #[serde(default = "default_health_path")]
    pub health_path: String,
    /// Folders the container writes, each an `emptyDir` mounted there
    /// (`/data`, `/config`): what a read-only root filesystem leaves open.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writable_paths: Vec<String>,
    /// The user (and group) the container runs as; the image's own when
    /// absent. Never root: the pod says `runAsNonRoot`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_as_user: Option<u32>,
    /// Mount the image's filesystem read-only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only_root_filesystem: bool,
    /// The container's requests and limits.
    #[serde(default, skip_serializing_if = "WebResources::is_default")]
    pub resources: WebResources,
    /// Plain environment variables (not secrets: those are the project's
    /// configuration secrets, which a deploy hands the chart itself).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

impl Default for WebApp {
    fn default() -> Self {
        Self {
            port: default_port(),
            health_path: default_health_path(),
            writable_paths: Vec::new(),
            run_as_user: None,
            read_only_root_filesystem: false,
            resources: WebResources::default(),
            env: BTreeMap::new(),
        }
    }
}

fn default_port() -> u32 {
    8080
}

fn default_health_path() -> String {
    "/".to_owned()
}

/// The default chart's container size: Kubernetes quantities, small unless
/// said otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebResources {
    #[serde(default = "default_cpu_request")]
    pub cpu_request: String,
    #[serde(default = "default_memory_request")]
    pub memory_request: String,
    #[serde(default = "default_cpu_limit")]
    pub cpu_limit: String,
    #[serde(default = "default_memory_limit")]
    pub memory_limit: String,
}

impl Default for WebResources {
    fn default() -> Self {
        Self {
            cpu_request: default_cpu_request(),
            memory_request: default_memory_request(),
            cpu_limit: default_cpu_limit(),
            memory_limit: default_memory_limit(),
        }
    }
}

impl WebResources {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

fn default_cpu_request() -> String {
    "50m".to_owned()
}
fn default_memory_request() -> String {
    "64Mi".to_owned()
}
fn default_cpu_limit() -> String {
    "500m".to_owned()
}
fn default_memory_limit() -> String {
    "256Mi".to_owned()
}

/// How many writable paths and environment variables one app takes.
const MAX_WRITABLE_PATHS: usize = 16;
const MAX_ENV: usize = 64;
const MAX_ENV_VALUE: usize = 4096;

/// An absolute folder in the container: `/`-led, no `..`, no `:`, no
/// backslash, no whitespace, not `/` itself.
fn is_container_path(p: &str) -> bool {
    p.len() > 1
        && p.len() <= 256
        && p.starts_with('/')
        && !p.contains(['\\', ':'])
        && !p.contains(|c: char| c.is_whitespace() || c.is_control())
        && p.split('/')
            .skip(1)
            .all(|s| !s.is_empty() && s != ".." && s != ".")
}

/// An environment variable's name: `[A-Za-z_][A-Za-z0-9_]*`, at most 128.
fn is_env_name(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 128
        && !k.starts_with(|c: char| c.is_ascii_digit())
        && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A [`WebApp`] as written, checked; strings trimmed, paths normalised.
pub fn checked_web_app(mut w: WebApp) -> Result<WebApp, Invalid> {
    if !(1..=65535).contains(&w.port) {
        return Err(invalid("web", "the port is from 1 to 65535, e.g. 8080"));
    }
    w.health_path = w.health_path.trim().to_owned();
    if w.health_path.is_empty() {
        w.health_path = default_health_path();
    }
    let path_ok = w.health_path.starts_with('/')
        && w.health_path.len() <= 256
        && !w
            .health_path
            .contains(|c: char| c.is_whitespace() || c.is_control());
    if !path_ok {
        return Err(invalid(
            "web",
            format!(
                "'{}' is not a health path: a path from '/', e.g. /healthz",
                w.health_path
            ),
        ));
    }
    if w.writable_paths.len() > MAX_WRITABLE_PATHS {
        return Err(invalid(
            "web",
            format!("at most {MAX_WRITABLE_PATHS} writable paths"),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut paths = Vec::with_capacity(w.writable_paths.len());
    for p in std::mem::take(&mut w.writable_paths) {
        let p = p.trim().trim_end_matches('/').to_owned();
        if !is_container_path(&p) {
            return Err(invalid(
                "web",
                format!("'{p}' is not a folder in the container: an absolute path, e.g. /data"),
            ));
        }
        if !seen.insert(p.clone()) {
            return Err(invalid("web", format!("writable path {p} is named twice")));
        }
        paths.push(p);
    }
    w.writable_paths = paths;
    if w.run_as_user == Some(0) {
        return Err(invalid(
            "web",
            "the app runs as a user other than root (0), e.g. 10001",
        ));
    }
    let r = &mut w.resources;
    for (what, q) in [
        ("cpu_request", &mut r.cpu_request),
        ("memory_request", &mut r.memory_request),
        ("cpu_limit", &mut r.cpu_limit),
        ("memory_limit", &mut r.memory_limit),
    ] {
        *q = q.trim().to_owned();
        if !super::build::is_quantity(q) {
            return Err(invalid(
                "web",
                format!("{what} '{q}' is not a Kubernetes quantity, e.g. 500m or 256Mi"),
            ));
        }
    }
    if w.env.len() > MAX_ENV {
        return Err(invalid(
            "web",
            format!("at most {MAX_ENV} environment variables"),
        ));
    }
    let mut env = BTreeMap::new();
    for (k, v) in std::mem::take(&mut w.env) {
        let k = k.trim().to_owned();
        if !is_env_name(&k) {
            return Err(invalid(
                "web",
                format!("'{k}' is not an environment variable: letters, digits and '_'"),
            ));
        }
        if v.len() > MAX_ENV_VALUE || v.chars().any(char::is_control) {
            return Err(invalid(
                "web",
                format!(
                    "the value of {k} is one line of at most {MAX_ENV_VALUE} bytes, without \
                     control characters"
                ),
            ));
        }
        if env.insert(k.clone(), v).is_some() {
            return Err(invalid("web", format!("{k} is named twice")));
        }
    }
    w.env = env;
    Ok(w)
}

/// The default chart's name: the image's name when it is a DNS label
/// (`showcase`), else its last segment when that is, else the app.
pub fn chart_name(app: &str, image: &str) -> String {
    let last = image.rsplit('/').next().unwrap_or(image);
    [image, last]
        .into_iter()
        .find(|n| super::model::is_dns_label(n))
        .unwrap_or(app)
        .to_owned()
}

/// The chart's files, `(path in the chart, text)`, for app `app` (a DNS
/// label, checked by the model) running as `web` says.
pub fn files(chart: &str, app: &str, web: &WebApp) -> anyhow::Result<Vec<(&'static str, String)>> {
    let chart_yaml = format!(
        "apiVersion: v2\n\
         name: {chart}\n\
         description: >-\n  \
         Studio's default chart (studio-backend environments/default_chart.rs): the\n  \
         repository's one image as a web app, one Deployment, Service and Ingress.\n\
         type: application\n\
         version: 0.1.0\n\
         appVersion: \"0.1.0\"\n"
    );
    Ok(vec![
        ("Chart.yaml", chart_yaml),
        ("values.yaml", values_yaml(app, web)?),
        ("templates/app.yaml", template(app)),
    ])
}

/// Write the chart into `dir` (made when missing).
pub fn write(dir: &Path, chart: &str, app: &str, web: &WebApp) -> anyhow::Result<()> {
    for (rel, text) in files(chart, app, web)? {
        let at = dir.join(rel);
        if let Some(parent) = at.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(at, text)?;
    }
    Ok(())
}

/// The chart's values: the address the binding sets, then the app as `web`
/// says, with the image and configuration secret a deploy sets left empty.
pub fn values(app: &str, web: &WebApp) -> serde_json::Value {
    let r = &web.resources;
    serde_json::json!({
        "host": "",
        "ingressClassName": "traefik",
        "paths": ["/"],
        "studio": { "url": "" },
        "global": { "imagePullSecrets": [] },
        app: {
            "image": { "repository": "", "tag": "" },
            "replicas": 1,
            "port": web.port,
            "healthPath": web.health_path,
            "runAsUser": web.run_as_user,
            "readOnlyRootFilesystem": web.read_only_root_filesystem,
            "writablePaths": web.writable_paths,
            "resources": {
                "requests": { "cpu": r.cpu_request, "memory": r.memory_request },
                "limits": { "cpu": r.cpu_limit, "memory": r.memory_limit },
            },
            "env": web.env,
            "existingSecret": "",
            "secretKeys": [],
        },
    })
}

fn values_yaml(app: &str, web: &WebApp) -> anyhow::Result<String> {
    let body = serde_yaml::to_string(&values(app, web))?;
    Ok(format!(
        "# Studio's default chart. The binding's values (PUT\n\
         # /studio-environments/v1/bindings) set `host` (required) and may set\n\
         # `paths`, `ingressClassName` and `studio.url`; the deploy sets\n\
         # `{app}.image.*`, `{app}.existingSecret`, `{app}.secretKeys` and\n\
         # `global.imagePullSecrets`. The rest is the build's `web` section.\n\
         {body}"
    ))
}

/// The chart's one template, the app's values read at `app`.
fn template(app: &str) -> String {
    TEMPLATE.replace("__APP__", app)
}

const TEMPLATE: &str = r#"{{- $v := index .Values "__APP__" }}
{{- if not .Values.host }}{{ fail "host is required: set it in the binding's values" }}{{ end }}
{{- if not $v.image.repository }}{{ fail "__APP__.image.repository is required" }}{{ end }}
{{- $name := .Release.Name | trunc 63 | trimSuffix "-" }}
{{- $labels := dict "app.kubernetes.io/name" "__APP__" "app.kubernetes.io/instance" .Release.Name }}
apiVersion: apps/v1
kind: Deployment
metadata:
  name: {{ $name }}
  labels: {{- toYaml $labels | nindent 4 }}
spec:
  replicas: {{ $v.replicas | default 1 }}
  selector:
    matchLabels: {{- toYaml $labels | nindent 6 }}
  template:
    metadata:
      labels: {{- toYaml $labels | nindent 8 }}
    spec:
      automountServiceAccountToken: false
      {{- with .Values.global.imagePullSecrets }}
      imagePullSecrets:
        {{- range . }}
        - name: {{ . }}
        {{- end }}
      {{- end }}
      securityContext:
        runAsNonRoot: true
        {{- with $v.runAsUser }}
        runAsUser: {{ . | int }}
        runAsGroup: {{ . | int }}
        fsGroup: {{ . | int }}
        {{- end }}
        seccompProfile: { type: RuntimeDefault }
      containers:
        - name: __APP__
          image: "{{ $v.image.repository }}{{ with $v.image.tag }}:{{ . }}{{ end }}"
          {{- if or $v.env (and $v.existingSecret $v.secretKeys) }}
          env:
            {{- range $k, $val := $v.env }}
            - { name: {{ $k }}, value: {{ $val | toString | quote }} }
            {{- end }}
            {{- if $v.existingSecret }}
            {{- range $v.secretKeys }}
            - name: {{ . }}
              valueFrom:
                secretKeyRef: { name: {{ $v.existingSecret }}, key: {{ . }} }
            {{- end }}
            {{- end }}
          {{- end }}
          ports:
            - { name: http, containerPort: {{ $v.port | int }} }
          readinessProbe:
            httpGet: { path: {{ $v.healthPath | quote }}, port: http }
            periodSeconds: 5
          livenessProbe:
            httpGet: { path: {{ $v.healthPath | quote }}, port: http }
            initialDelaySeconds: 10
            periodSeconds: 20
          resources: {{- toYaml $v.resources | nindent 12 }}
          securityContext:
            allowPrivilegeEscalation: false
            readOnlyRootFilesystem: {{ $v.readOnlyRootFilesystem | default false }}
            capabilities: { drop: ["ALL"] }
          {{- with $v.writablePaths }}
          volumeMounts:
            {{- range $i, $p := . }}
            - { name: writable-{{ $i }}, mountPath: {{ $p | quote }} }
            {{- end }}
          {{- end }}
      {{- with $v.writablePaths }}
      volumes:
        {{- range $i, $p := . }}
        - { name: writable-{{ $i }}, emptyDir: {} }
        {{- end }}
      {{- end }}
---
apiVersion: v1
kind: Service
metadata:
  name: {{ $name }}
  labels: {{- toYaml $labels | nindent 4 }}
spec:
  type: ClusterIP
  selector: {{- toYaml $labels | nindent 4 }}
  ports:
    - { name: http, port: 80, targetPort: http }
---
# TLS is the host's (Traefik), no secret here.
apiVersion: networking.k8s.io/v1
kind: Ingress
metadata:
  name: {{ $name }}
  labels: {{- toYaml $labels | nindent 4 }}
  annotations:
    # Where Studio's "Open the product" leads (environments/app_url.rs).
    studio.constructor.tech/url: {{ (.Values.studio).url | default (printf "https://%s%s" .Values.host (first .Values.paths | default "/")) | quote }}
spec:
  ingressClassName: {{ .Values.ingressClassName }}
  rules:
    - host: {{ .Values.host | quote }}
      http:
        paths:
          {{- range .Values.paths }}
          - path: {{ . | quote }}
            pathType: Prefix
            backend:
              service:
                name: {{ $name }}
                port: { name: http }
          {{- end }}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn showcase() -> WebApp {
        WebApp {
            port: 8080,
            health_path: "/".into(),
            writable_paths: vec!["/data".into(), "/config/".into()],
            run_as_user: Some(10001),
            read_only_root_filesystem: true,
            resources: WebResources::default(),
            env: [("LOG_LEVEL".to_owned(), "info".to_owned())].into(),
        }
    }

    #[test]
    fn a_web_section_written_short_takes_the_defaults() {
        let w: WebApp = serde_json::from_str("{}").unwrap();
        assert_eq!(w, WebApp::default());
        assert_eq!(w.port, 8080);
        assert_eq!(w.health_path, "/");
        assert_eq!(w.resources.cpu_limit, "500m");
        assert_eq!(
            serde_json::to_string(&w).unwrap(),
            r#"{"port":8080,"health_path":"/"}"#
        );
    }

    #[test]
    fn a_web_section_is_checked() {
        let ok = checked_web_app(showcase()).unwrap();
        assert_eq!(ok.writable_paths, ["/data", "/config"]);
        let blank_health = checked_web_app(WebApp {
            health_path: "  ".into(),
            ..WebApp::default()
        })
        .unwrap();
        assert_eq!(blank_health.health_path, "/");
        let bad = |f: &dyn Fn(&mut WebApp)| {
            let mut w = showcase();
            f(&mut w);
            checked_web_app(w).unwrap_err().field
        };
        assert_eq!(bad(&|w| w.port = 0), "web");
        assert_eq!(bad(&|w| w.port = 70000), "web");
        assert_eq!(bad(&|w| w.health_path = "healthz".into()), "web");
        assert_eq!(bad(&|w| w.health_path = "/a b".into()), "web");
        assert_eq!(bad(&|w| w.writable_paths = vec!["data".into()]), "web");
        assert_eq!(bad(&|w| w.writable_paths = vec!["/".into()]), "web");
        assert_eq!(bad(&|w| w.writable_paths = vec!["/a/../etc".into()]), "web");
        assert_eq!(
            bad(&|w| w.writable_paths = vec!["/data".into(), "/data/".into()]),
            "web"
        );
        assert_eq!(bad(&|w| w.run_as_user = Some(0)), "web");
        assert_eq!(bad(&|w| w.resources.memory_limit = "lots".into()), "web");
        assert_eq!(
            bad(&|w| w.env = [("1X".to_owned(), "v".to_owned())].into()),
            "web"
        );
        assert_eq!(
            bad(&|w| w.env = [("X".to_owned(), "a\nb".to_owned())].into()),
            "web"
        );
    }

    #[test]
    fn the_chart_is_named_after_the_image_when_it_can_be() {
        assert_eq!(chart_name("web", "showcase"), "showcase");
        assert_eq!(chart_name("web", "apps/showcase"), "showcase");
        assert_eq!(chart_name("web", "apps/show_case"), "web");
    }

    #[test]
    fn the_values_carry_the_web_section_under_the_app() {
        let w = checked_web_app(showcase()).unwrap();
        let v = values("showcase", &w);
        assert_eq!(v["host"], "");
        assert_eq!(v["ingressClassName"], "traefik");
        assert_eq!(v["paths"], serde_json::json!(["/"]));
        let app = &v["showcase"];
        assert_eq!(app["port"], 8080);
        assert_eq!(app["healthPath"], "/");
        assert_eq!(app["runAsUser"], 10001);
        assert_eq!(app["readOnlyRootFilesystem"], true);
        assert_eq!(
            app["writablePaths"],
            serde_json::json!(["/data", "/config"])
        );
        assert_eq!(app["resources"]["limits"]["memory"], "256Mi");
        assert_eq!(app["env"]["LOG_LEVEL"], "info");
        // Where a deploy lays the image and the configuration secret
        // (`model::deploy_values`, the convention's paths).
        assert_eq!(app["image"]["repository"], "");
        assert_eq!(app["existingSecret"], "");
        // The file round-trips through YAML as written.
        let text = values_yaml("showcase", &w).unwrap();
        assert!(text.starts_with("# Studio's default chart."));
        let back: serde_json::Value = serde_yaml::from_str(&text).unwrap();
        assert_eq!(back, v);
    }

    #[test]
    fn the_template_runs_the_app_locked_down_behind_an_ingress_studio_can_open() {
        let t = template("showcase");
        assert!(!t.contains("__APP__"));
        assert!(t.starts_with(r#"{{- $v := index .Values "showcase" }}"#));
        assert!(t.contains(r#"{{ fail "host is required: set it in the binding's values" }}"#));
        for kind in ["kind: Deployment", "kind: Service", "kind: Ingress"] {
            assert_eq!(t.matches(kind).count(), 1, "{kind}");
        }
        // The pod: never root, the image's user unless one is named.
        assert!(t.contains("runAsNonRoot: true"));
        assert!(t.contains("{{- with $v.runAsUser }}\n        runAsUser: {{ . | int }}"));
        assert!(t.contains("seccompProfile: { type: RuntimeDefault }"));
        assert!(t.contains("automountServiceAccountToken: false"));
        // The container.
        assert!(t.contains("- name: showcase\n"));
        assert!(t.contains("containerPort: {{ $v.port | int }}"));
        assert!(
            t.contains("readOnlyRootFilesystem: {{ $v.readOnlyRootFilesystem | default false }}")
        );
        assert!(t.contains("allowPrivilegeEscalation: false"));
        assert!(t.contains(r#"capabilities: { drop: ["ALL"] }"#));
        assert_eq!(
            t.matches(r#"httpGet: { path: {{ $v.healthPath | quote }}, port: http }"#)
                .count(),
            2
        );
        // Each writable path an emptyDir of its own.
        assert!(t.contains("- { name: writable-{{ $i }}, mountPath: {{ $p | quote }} }"));
        assert!(t.contains("- { name: writable-{{ $i }}, emptyDir: {} }"));
        // The configuration secret, key by key.
        assert!(t.contains("secretKeyRef: { name: {{ $v.existingSecret }}, key: {{ . }} }"));
        // The Ingress: the binding's host and class, and the address Studio
        // reads after the deploy.
        assert!(t.contains(&format!(
            "    {}: ",
            super::super::deploy::app_url::URL_ANNOTATION
        )));
        assert!(t.contains("ingressClassName: {{ .Values.ingressClassName }}"));
        assert!(t.contains("- host: {{ .Values.host | quote }}"));
        assert!(t.contains("port: 80, targetPort: http"));
    }

    #[test]
    fn the_chart_is_written_where_publish_packages_it() {
        let dir =
            std::env::temp_dir().join(format!("studio-default-chart-{}", uuid::Uuid::new_v4()));
        write(&dir, "showcase", "showcase", &WebApp::default()).unwrap();
        let chart = std::fs::read_to_string(dir.join("Chart.yaml")).unwrap();
        assert!(chart.contains("name: showcase\n"));
        assert_eq!(super::super::build::chart_base_version(&chart), "0.1.0");
        let yaml: serde_yaml::Value = serde_yaml::from_str(&chart).unwrap();
        assert_eq!(yaml["apiVersion"].as_str(), Some("v2"));
        assert!(dir.join("values.yaml").is_file());
        assert!(dir.join("templates/app.yaml").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
