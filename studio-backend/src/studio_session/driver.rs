//! Session driver abstraction (ADR-0003).
//!
//! [`SessionService`](super::service::SessionService) owns everything that is
//! independent of *how* a session container runs — validation, the workspace
//! manifest, the in-memory registry, tenant isolation, credstore-resolved
//! tokens, the reaper. A [`SessionDriver`] owns the one thing that is not:
//! launching, probing, destroying, and re-adopting the actual runtime.
//!
//! The Docker driver ([`super::docker::DockerDriver`]) is the MVP: one
//! container per workspace on the local daemon, published on a loopback port.
//! The Kubernetes driver is its successor: one Pod+Service per session behind
//! the backend's authenticated proxy. Both satisfy this trait, so the REST
//! surface and the portal flow do not change with the backend.

pub use studio_kit_ports::session::*;

/// The control token a session was launched with, read back from the env its
/// runtime names, first found wins (ADR-0080 §4: a session started before the
/// switch to v2 keeps its bridge). Empty for a runtime this build no longer
/// has: nothing here could speak to it.
pub fn adopted_control_token<'a>(
    ide_label: Option<&str>,
    env_value: impl Fn(&str) -> Option<&'a str>,
) -> String {
    crate::ide_runtime::of_label(ide_label)
        .and_then(|runtime| {
            runtime
                .adopt_token_envs
                .iter()
                .find_map(|name| env_value(name).filter(|v| !v.is_empty()))
        })
        .unwrap_or_default()
        .to_string()
}

/// Rebuild a session's source summaries from the env it was launched with.
///
/// The launch path derives these from the request; adoption has only the
/// runtime, so it reads back the same two variables the entrypoint uses.
/// `STUDIO_SOURCES` is JSON — an array of objects with a `name` — and its
/// tokens are ignored here: only names reach the summary.
///
/// Local binds are not represented. They are Docker-only, live nowhere in the
/// env, and the Kubernetes driver rejects them at launch — so on the path that
/// actually runs multi-replica this is the complete list.
pub fn adopted_sources(root_url: Option<&str>, studio_sources: Option<&str>) -> Vec<String> {
    let root = root_url
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(|_| "workspace root (git)".to_string());

    let listed = studio_sources
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| {
            entry
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map(|name| format!("{name} (git)"))
        });

    root.into_iter().chain(listed).collect()
}

#[cfg(test)]
mod tests {
    use super::{adopted_control_token, adopted_sources};

    #[test]
    fn adoption_reads_the_token_from_the_env_the_runtime_names() {
        use crate::ide_runtime::testing;

        let env = [
            ("FAKE_V1_TOKEN", "v1-token"),
            ("STUDIO_IDE_CONTROL_TOKEN", "v2-token"),
        ];
        let lookup = |name: &str| env.iter().find(|(k, _)| *k == name).map(|(_, v)| *v);
        // No label: the session predates it and is the default runtime's,
        // whose own token env comes first.
        assert_eq!(adopted_control_token(None, lookup), "v1-token");
        assert_eq!(
            adopted_control_token(Some(testing::MINIMAL), lookup),
            "v2-token"
        );
        // A runtime this build no longer has: nothing could speak to it.
        assert_eq!(adopted_control_token(Some("emacs"), lookup), "");
        // A v2-only session of the default runtime still keeps its bridge.
        let v2_only = |name: &str| (name == "STUDIO_IDE_CONTROL_TOKEN").then_some("v2-token");
        assert_eq!(adopted_control_token(None, v2_only), "v2-token");
    }

    const TWO: &str = r#"[{"name":"docs","dir":"docs","url":"https://git/docs.git","branch":null,"token":"secret"},
                          {"name":"api","dir":"api","url":"https://git/api.git","branch":"main","token":null}]"#;

    #[test]
    fn lists_the_root_first_then_each_named_source() {
        assert_eq!(
            adopted_sources(Some("https://git/root.git"), Some(TWO)),
            ["workspace root (git)", "docs (git)", "api (git)"]
        );
    }

    #[test]
    fn each_variable_stands_on_its_own() {
        assert_eq!(
            adopted_sources(Some("https://git/root.git"), None),
            ["workspace root (git)"]
        );
        assert_eq!(
            adopted_sources(None, Some(TWO)),
            ["docs (git)", "api (git)"]
        );
        assert!(adopted_sources(None, None).is_empty());
    }

    /// A session launched with no root repository has the variable set to an
    /// empty string rather than left out, so blank must read as absent.
    #[test]
    fn treats_a_blank_root_url_as_absent() {
        assert!(adopted_sources(Some("   "), None).is_empty());
    }

    /// Adoption must never fail over a summary. Anything unreadable in
    /// `STUDIO_SOURCES` costs the names, not the session.
    #[test]
    fn survives_a_payload_it_cannot_read() {
        assert!(adopted_sources(None, Some("not json")).is_empty());
        assert!(adopted_sources(None, Some(r#"{"name":"docs"}"#)).is_empty());
        assert_eq!(
            adopted_sources(None, Some(r#"[{"dir":"docs"},{"name":"api"}]"#)),
            ["api (git)"]
        );
    }

    /// The tokens in `STUDIO_SOURCES` are read past, not carried: a summary
    /// ends up in an API response, and the env it came from does not.
    #[test]
    fn carries_no_token_into_the_summary() {
        for summary in adopted_sources(Some("https://git/root.git"), Some(TWO)) {
            assert!(!summary.contains("secret"), "{summary} leaked a token");
        }
    }
}
