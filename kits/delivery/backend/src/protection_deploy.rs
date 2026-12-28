//! What a protected deploy may not turn on (#1306), read off the chart as
//! `helm template` rendered it, before anything is installed.
//!
//! Where the edition guarantees build protection a release is refused, with
//! [`RUNTIME_UNPROTECTED`], when its rendered manifests:
//!
//! - start Node's inspector (`--inspect…` in a container's command or
//!   arguments or in `NODE_OPTIONS`), or open its port (9229);
//! - run Node as a development server (`NODE_ENV=development`);
//! - ask for source maps (`GENERATE_SOURCEMAP=true`);
//! - turn on nginx's directory listing (`autoindex on;` in a ConfigMap).
//!
//! What the image itself serves is the build's check: an image with a
//! source map or the source tree in it was never published
//! (`protection_image`). This reads only what the chart says; a
//! server that lists folders or opens a debugger of its own accord, said
//! nowhere in the chart, is not seen here.

use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

/// The code a refused release's reason starts with.
pub const RUNTIME_UNPROTECTED: &str = "DEPLOY_RUNTIME_UNPROTECTED";

/// Node's inspector port.
const INSPECTOR_PORT: i64 = 9229;

static AUTOINDEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*autoindex\s+on\s*;").expect("a valid pattern"));

/// Why the rendered chart may not be installed where the edition guarantees
/// build protection; `None` elsewhere, and when it turns on nothing.
pub fn refused(rendered: &str) -> Option<String> {
    if !super::protection::guaranteed() {
        return None;
    }
    let found = findings(rendered);
    (!found.is_empty()).then(|| {
        format!(
            "{RUNTIME_UNPROTECTED}: build protection deploys no debugger, source maps or \
             directory listing, and the chart turns on {}",
            found.join("; ")
        )
    })
}

/// What the rendered chart turns on that a protected deploy may not.
pub fn findings(rendered: &str) -> Vec<String> {
    let mut out = Vec::new();
    for doc in serde_yaml::Deserializer::from_str(rendered) {
        let Ok(doc) = Value::deserialize(doc) else {
            continue;
        };
        let kind = doc.get("kind").and_then(Value::as_str).unwrap_or_default();
        let name = doc
            .pointer("/metadata/name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind == "ConfigMap" {
            let listed = doc.get("data").and_then(Value::as_object).is_some_and(|d| {
                d.values()
                    .filter_map(Value::as_str)
                    .any(|v| AUTOINDEX.is_match(v))
            });
            if listed {
                out.push(format!(
                    "a directory listing (ConfigMap {name}: autoindex on)"
                ));
            }
            continue;
        }
        let Some(pod) = pod_spec(&doc, kind) else {
            continue;
        };
        for list in ["initContainers", "containers"] {
            for c in pod
                .get(list)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let container = c.get("name").and_then(Value::as_str).unwrap_or_default();
                for why in container_findings(c) {
                    out.push(format!("{why} ({kind} {name}, container {container})"));
                }
            }
        }
    }
    out
}

/// The pod template of a workload, or a pod's own spec.
fn pod_spec<'a>(doc: &'a Value, kind: &str) -> Option<&'a Value> {
    match kind {
        "Deployment" | "StatefulSet" | "DaemonSet" | "ReplicaSet" | "Job" => {
            doc.pointer("/spec/template/spec")
        }
        "CronJob" => doc.pointer("/spec/jobTemplate/spec/template/spec"),
        "Pod" => doc.get("spec"),
        _ => None,
    }
}

fn container_findings(c: &Value) -> Vec<&'static str> {
    let mut out = Vec::new();
    let words = ["command", "args"]
        .into_iter()
        .filter_map(|k| c.get(k).and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_str);
    if words
        .flat_map(str::split_whitespace)
        .any(|w| w.starts_with("--inspect"))
    {
        out.push("Node's inspector");
    }
    for e in c.get("env").and_then(Value::as_array).into_iter().flatten() {
        let name = e.get("name").and_then(Value::as_str).unwrap_or_default();
        let value = e.get("value").and_then(Value::as_str).unwrap_or_default();
        match name {
            "NODE_OPTIONS" if value.contains("--inspect") => out.push("Node's inspector"),
            "NODE_ENV" if value.trim().eq_ignore_ascii_case("development") => {
                out.push("a development server (NODE_ENV=development)");
            }
            "GENERATE_SOURCEMAP" if value.trim().eq_ignore_ascii_case("true") => {
                out.push("source maps (GENERATE_SOURCEMAP=true)");
            }
            _ => {}
        }
    }
    let inspector_port = c
        .get("ports")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|p| p.get("containerPort").and_then(Value::as_i64) == Some(INSPECTOR_PORT));
    if inspector_port {
        out.push("Node's inspector port (9229)");
    }
    out.dedup();
    out
}
