//! Configuration overlays: a small file laid over a deployment profile at
//! start, so that a host profile is switched by configuration and not by a
//! new image (ADR-0077 §2). `--overlay <name>` reads `overlays/<name>.yaml`
//! beside the profile. The first one is `kit-gears` (studio-kits §3.23,
//! step 2).
//!
//! An overlay holds `gears:` only. It is expanded as the profile is
//! (`${VAR}` must be set, `${VAR:-default}` need not be), then laid over the
//! loaded configuration: a mapping merges into the profile's key by key, and
//! anything else (a scalar, a list) replaces the profile's value. It comes
//! after the profile's `APP__` variables, so its keys win over them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value};

/// An overlay, read and expanded: the gear sections it lays over a profile.
pub(crate) struct Overlay {
    gears: Map<String, Value>,
}

/// Where `--overlay <name>` is read from: `overlays/<name>.yaml` in the
/// profile's directory. A name is lowercase letters, digits and `-`, so it
/// cannot reach outside that directory.
pub(crate) fn path_of(profile: &Path, name: &str) -> Result<PathBuf> {
    let named = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !named {
        bail!(
            "--overlay {name:?}: an overlay is named by lowercase letters, digits and `-`, \
             e.g. `kit-gears`"
        );
    }
    let dir = profile.parent().unwrap_or_else(|| Path::new("."));
    Ok(dir.join("overlays").join(format!("{name}.yaml")))
}

/// The overlay `name` beside `profile`, its variables expanded.
pub(crate) fn read(profile: &Path, name: &str) -> Result<Overlay> {
    let path = path_of(profile, name)?;
    let raw = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "--overlay {name}: {} is not readable (an overlay lives in `overlays/` beside the \
             profile)",
            path.display()
        )
    })?;
    let expanded = toolkit_utils::var_expand::expand_env_vars(&raw).map_err(|e| {
        anyhow::anyhow!(
            "{}: {e}; every ${{VAR}} in an overlay must be set in the environment \
             (write ${{VAR:-default}} for an optional one)",
            path.display()
        )
    })?;
    parse(&expanded).with_context(|| path.display().to_string())
}

/// An overlay from its expanded text.
pub(crate) fn parse(text: &str) -> Result<Overlay> {
    let value: Value = serde_yaml::from_str(text).context("an overlay is YAML")?;
    let Value::Object(mut top) = value else {
        bail!("an overlay is a mapping whose one key is `gears`");
    };
    let Some(Value::Object(gears)) = top.remove("gears") else {
        bail!("an overlay has a `gears:` mapping");
    };
    if let Some(other) = top.keys().next() {
        bail!("an overlay holds `gears:` only; `{other}` belongs in the profile");
    }
    Ok(Overlay { gears })
}

impl Overlay {
    /// Lay this overlay over a configuration's gear sections.
    pub(crate) fn apply(&self, gears: &mut HashMap<String, Value>) {
        for (gear, section) in &self.gears {
            merge(gears.entry(gear.clone()).or_insert(Value::Null), section);
        }
    }
}

/// `over` laid on `base`: mappings merge key by key, anything else replaces.
/// The kits' sections of a profile are laid the same way ([`crate::kit_config`]).
pub(crate) fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(base), Value::Object(over)) => {
            for (key, value) in over {
                merge(base.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
        (base, over) => *base = over.clone(),
    }
}

/// `text` with each `${NAME}` and `${NAME:-default}` replaced from `vars`
/// (the default when a name is not there), as the loader's expansion does
/// from the environment. For tests that must not write the environment.
#[cfg(test)]
pub(crate) fn expand_with(text: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let end = rest[start..].find('}').expect("a closing brace") + start;
        let inner = &rest[start + 2..end];
        let (name, default) = match inner.split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (inner, None),
        };
        let value = vars
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| *v)
            .or(default)
            .unwrap_or_else(|| panic!("{name} is required and not given"));
        out.push_str(value);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn gears(value: Value) -> HashMap<String, Value> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_mapping_merges_and_anything_else_replaces() {
        let mut base = gears(json!({
            "api-gateway": { "config": { "bind_addr": "0.0.0.0:8090", "prefix_path": "/cf" } },
            "grpc-hub": { "config": { "listen_addr": "uds:///tmp/hub" } },
            "service-discovery": { "config": { "platform_namespaces": ["a", "b"] } }
        }));
        let overlay = parse(
            r#"
gears:
  api-gateway:
    config:
      gateway_proxy: { enabled: true }
  grpc-hub:
    config:
      listen_addr: "0.0.0.0:50051"
  service-discovery:
    config:
      platform_namespaces: ["c"]
  studio-new:
    config: { flag: true }
"#,
        )
        .unwrap();
        overlay.apply(&mut base);
        assert_eq!(
            base["api-gateway"]["config"],
            json!({ "bind_addr": "0.0.0.0:8090", "prefix_path": "/cf",
                    "gateway_proxy": { "enabled": true } })
        );
        assert_eq!(base["grpc-hub"]["config"]["listen_addr"], "0.0.0.0:50051");
        // A list is a value, not a set to add to.
        assert_eq!(
            base["service-discovery"]["config"]["platform_namespaces"],
            json!(["c"])
        );
        assert_eq!(base["studio-new"], json!({ "config": { "flag": true } }));
    }

    #[test]
    fn an_overlay_holds_gears_only() {
        let refused = |text: &str| parse(text).err().map(|e| e.to_string());
        assert!(
            refused("server:\n  home_dir: /x\ngears: {}\n")
                .is_some_and(|e| e.contains("`server` belongs in the profile"))
        );
        assert!(refused("- a\n- b\n").is_some_and(|e| e.contains("mapping")));
        assert!(refused("vendor: {}\n").is_some_and(|e| e.contains("`gears:`")));
        assert!(parse("gears: {}\n").is_ok());
    }

    #[test]
    fn an_overlay_is_read_beside_the_profile_by_a_plain_name() {
        let profile = Path::new("/app/config/k8s.yaml");
        assert_eq!(
            path_of(profile, "kit-gears").unwrap(),
            Path::new("/app/config/overlays/kit-gears.yaml")
        );
        for bad in [
            "",
            "../secrets",
            "Kit",
            "kit_gears",
            "a/b",
            "kit-gears.yaml",
        ] {
            assert!(path_of(profile, bad).is_err(), "{bad:?}");
        }
    }

    /// The overlay as shipped, through the loader's own expansion: it reads
    /// with its variables set, and a missing one stops the start naming it.
    #[test]
    fn the_kit_gears_overlay_expands_from_the_environment() {
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/k8s.yaml");
        let vars = [
            ("STUDIO_NAMESPACE", "studio"),
            ("STUDIO_KITS_NAMESPACE", "studio-kits"),
            ("STUDIO_KIT_GEARS_ADVERTISE", "backend.studio.svc:50051"),
            ("STUDIO_KIT_GEARS_AUDIENCE", "studio-platform-plane"),
        ];
        let _guard = crate::test_env::lock();
        for (name, value) in vars {
            // SAFETY: under the process's one environment lock.
            unsafe { std::env::set_var(name, value) };
        }
        let read_ok = read(&profile, "kit-gears");
        // SAFETY: as above.
        unsafe { std::env::remove_var("STUDIO_KITS_NAMESPACE") };
        let missing = read(&profile, "kit-gears").err().map(|e| format!("{e:#}"));
        for (name, _) in vars {
            // SAFETY: as above.
            unsafe { std::env::remove_var(name) };
        }
        let overlay = read_ok.unwrap();
        let mut merged = HashMap::new();
        overlay.apply(&mut merged);
        assert_eq!(
            merged["service-discovery"]["config"]["platform_namespaces"],
            json!(["studio", "studio-kits"])
        );
        assert_eq!(merged["grpc-hub"]["config"]["listen_addr"], "0.0.0.0:50051");
        assert!(
            missing.is_some_and(|e| e.contains("STUDIO_KITS_NAMESPACE")),
            "a missing variable is named"
        );
    }

    #[test]
    fn expand_with_takes_a_default_when_a_name_is_not_given() {
        assert_eq!(
            expand_with("a ${X} b ${Y:-7} c", &[("X", "1")]),
            "a 1 b 7 c"
        );
    }
}
