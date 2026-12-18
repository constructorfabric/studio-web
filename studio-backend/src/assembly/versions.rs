//! What is deployed here: the build of every component this backend can
//! name, for a bug report and for a look at a stand.
//!
//! Three sources, each read where it cannot drift:
//!
//! * **compiled in** (`build.rs`) — this binary's commit, the branch or tag
//!   CI built, when, and the platform release it was pinned to;
//! * **fixed at start** — the edition and the kits that run (the
//!   composition switch, `crate::composition`) and the IDE image a session
//!   starts from (`studio-session`'s own config, resolved for its runtime);
//! * **read per request** — what the Helm chart deployed: its version, the
//!   release revision and the image of each component, from the file the
//!   chart mounts (`STUDIO_DEPLOYED_FILE`). A ConfigMap, not variables: a
//!   frontend or Keycloak deploy changes it without restarting the backend,
//!   and the kubelet brings the new file within a minute or so.
//!
//! An image is answered without its registry host: the name (the last path
//! segment), the tag and the digest.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::studio_session::sdk::StudioSessionConfig;

/// Where the chart's facts are mounted (`deploy/helm/studio-web`,
/// `templates/backend/deployed-configmap.yaml`). Unset: no chart deployed
/// this backend (compose, a local run).
pub const DEPLOYED_FILE_ENV: &str = "STUDIO_DEPLOYED_FILE";

/// An image reference without the registry it is pulled from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// The last segment of the repository path: `cf-studio-theia`.
    pub name: String,
    pub tag: Option<String>,
    /// `sha256:…`, when the reference pins one.
    pub digest: Option<String>,
}

/// `[host[:port]/]path/name[:tag][@digest]` as an [`Image`]; `None` for an
/// empty reference.
pub fn image_of(reference: &str) -> Option<Image> {
    let reference = reference.trim();
    let (rest, digest) = match reference.split_once('@') {
        Some((rest, digest)) => (rest, Some(digest.trim()).filter(|d| !d.is_empty())),
        None => (reference, None),
    };
    // A `:` after the last `/` is the tag's; one before it is a host's port.
    let (path, tag) = match rest.rsplit_once(':') {
        Some((path, tag)) if !tag.contains('/') => (path, Some(tag).filter(|t| !t.is_empty())),
        _ => (rest, None),
    };
    let name = path.rsplit('/').next().unwrap_or(path).trim();
    (!name.is_empty()).then(|| Image {
        name: name.to_owned(),
        tag: tag.map(str::to_owned),
        digest: digest.map(str::to_owned),
    })
}

/// One image the deployment runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deployed {
    /// `backend`, `frontend`, `session` (the IDE image a session starts
    /// from) or `keycloak`.
    pub component: String,
    /// For `session`: the IDE runtime (`theia`, `vscode`).
    pub runtime: Option<String>,
    pub image: Image,
}

/// The Helm chart that deployed this backend, as its file says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chart {
    pub name: Option<String>,
    pub version: Option<String>,
    pub app_version: Option<String>,
    /// The Helm release's revision: one more with every upgrade.
    pub revision: Option<u32>,
}

/// The chart's file, as written (`deployed.json`).
#[derive(Debug, Default, Deserialize)]
struct DeployedFile {
    #[serde(default)]
    chart: ChartFile,
    #[serde(default)]
    revision: Option<u32>,
    /// Component → full image reference.
    #[serde(default)]
    images: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
struct ChartFile {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    app_version: Option<String>,
}

/// What a chart's file says: the chart, and the images it deployed by
/// component, in the order backend, frontend, keycloak, then any other.
/// `None` when the text does not read.
pub fn chart_facts(text: &str) -> Option<(Chart, Vec<Deployed>)> {
    let file: DeployedFile = serde_json::from_str(text).ok()?;
    let chart = Chart {
        name: nonempty(file.chart.name),
        version: nonempty(file.chart.version),
        app_version: nonempty(file.chart.app_version),
        revision: file.revision,
    };
    let rank = |component: &str| {
        ["backend", "frontend", "keycloak"]
            .iter()
            .position(|c| *c == component)
            .unwrap_or(usize::MAX)
    };
    let mut images: Vec<Deployed> = file
        .images
        .into_iter()
        .filter_map(|(component, reference)| {
            image_of(&reference).map(|image| Deployed {
                component,
                runtime: None,
                image,
            })
        })
        .collect();
    images.sort_by_key(|d| rank(d.component.as_str()));
    Some((chart, images))
}

fn nonempty(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// The chart's file, read now: `None` where no chart mounted one, or it
/// does not read (a warning, once per call, says which).
pub async fn read_chart(path: Option<&Path>) -> Option<(Chart, Vec<Deployed>)> {
    let path = path?;
    match tokio::fs::read_to_string(path).await {
        Ok(text) => {
            let facts = chart_facts(&text);
            if facts.is_none() {
                tracing::warn!(path = %path.display(), "studio-assembly: the chart's deployed file does not read");
            }
            facts
        }
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "studio-assembly: the chart's deployed file is not there");
            None
        }
    }
}

/// [`DEPLOYED_FILE_ENV`], when set.
pub fn deployed_file() -> Option<PathBuf> {
    std::env::var(DEPLOYED_FILE_ENV)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The image a session starts from, for the runtime it runs: `None` while
/// sessions are off, or when no runtime resolves (then no session starts).
pub fn ide_image(session: &StudioSessionConfig) -> Option<Deployed> {
    if !session.enabled {
        return None;
    }
    let runtime = crate::ide_runtime::resolve(session.ide.as_deref()).ok()?;
    image_of(&session.image_for(runtime)).map(|image| Deployed {
        // Not the IDE kit's slug: a core module names no kit (ADR-0079).
        component: "session".to_owned(),
        runtime: Some(runtime.id.to_owned()),
        image,
    })
}

/// One kit this deployment runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kit {
    pub slug: String,
    /// Its `kit.json` version.
    pub version: Option<String>,
    /// Its level in the edition: `required`, `default` or `optional`.
    pub level: String,
}

/// The kits of the deployment's edition that run, strongest level first,
/// each with its `kit.json` version. A kit the edition lists but this build
/// does not link does not run, and is not listed.
pub fn running_kits(edition: &str) -> Vec<Kit> {
    let Ok(manifest) = crate::composition::edition_manifest(edition) else {
        return Vec::new();
    };
    manifest
        .levels()
        .into_iter()
        .filter_map(|(slug, level)| {
            let kit = crate::kit_registry::builtin_manifest(&slug)?;
            crate::composition::kit_on(&slug).then(|| Kit {
                version: kit.version,
                level: level.as_str().to_owned(),
                slug,
            })
        })
        .collect()
}

/// A platform pin this backend was built against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub name: &'static str,
    pub version: Option<&'static str>,
    pub commit: Option<&'static str>,
}

/// The platform release compiled in from `platform-release.toml`: the
/// gears-rust commit the Gearbox corpus is read at, the toolkit crate and
/// the Gearbox engine. Empty for a build context without the file.
pub fn upstreams() -> Vec<Upstream> {
    let some = |v: &'static str| (!v.is_empty()).then_some(v);
    [
        Upstream {
            name: "gears-rust",
            version: None,
            commit: some(env!("STUDIO_PIN_GEARS_RUST_COMMIT")),
        },
        Upstream {
            name: "toolkit",
            version: some(env!("STUDIO_PIN_TOOLKIT_VERSION")),
            commit: None,
        },
        Upstream {
            name: "gearbox",
            version: some(env!("STUDIO_PIN_GEARBOX_VERSION")),
            commit: some(env!("STUDIO_PIN_GEARBOX_REF")),
        },
    ]
    .into_iter()
    .filter(|u| u.version.is_some() || u.commit.is_some())
    .collect()
}

/// The branch or tag CI built this binary from; `None` for a local build.
pub fn build_ref() -> Option<String> {
    let value = env!("STUDIO_BUILD_REF");
    (!value.is_empty()).then(|| value.to_owned())
}

/// When CI built this binary (RFC 3339); `None` for a local build.
pub fn build_time() -> Option<String> {
    let value = env!("STUDIO_BUILD_TIME");
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_named_without_its_registry() {
        let image = |r: &str| image_of(r).map(|i| (i.name, i.tag, i.digest));
        assert_eq!(
            image("registry.example.org/proxy/acme/studio-web/cf-studio-theia:sha-abc"),
            Some(("cf-studio-theia".into(), Some("sha-abc".into()), None))
        );
        assert_eq!(
            image("localhost:5000/cf-studio-theia"),
            Some(("cf-studio-theia".into(), None, None)),
            "a port is not a tag"
        );
        assert_eq!(
            image("cf-studio-theia:local"),
            Some(("cf-studio-theia".into(), Some("local".into()), None))
        );
        assert_eq!(
            image("example.org/a/b@sha256:0123"),
            Some(("b".into(), None, Some("sha256:0123".into())))
        );
        assert_eq!(
            image("example.org/a/b:v1@sha256:0123"),
            Some(("b".into(), Some("v1".into()), Some("sha256:0123".into())))
        );
        assert_eq!(
            image("example.org/a/b:"),
            Some(("b".into(), None, None)),
            "a chart with an empty tag"
        );
        assert_eq!(image("  "), None);
    }

    #[test]
    fn the_charts_file_gives_the_chart_and_its_images_backend_first() {
        let (chart, images) = chart_facts(
            r#"{"chart": {"name": "studio-web", "version": "0.1.0", "app_version": ""},
                "revision": 7,
                "images": {
                    "keycloak": "example.org/acme/cf-studio-keycloak:infra-v1.0.0",
                    "frontend": "example.org/acme/studio-frontend:sha-1",
                    "backend": "example.org/acme/studio-backend:sha-1"
                }}"#,
        )
        .expect("reads");
        assert_eq!(chart.version.as_deref(), Some("0.1.0"));
        assert_eq!(chart.app_version, None, "an empty value is none");
        assert_eq!(chart.revision, Some(7));
        let order: Vec<&str> = images.iter().map(|d| d.component.as_str()).collect();
        assert_eq!(order, ["backend", "frontend", "keycloak"]);
        assert_eq!(images[2].image.tag.as_deref(), Some("infra-v1.0.0"));
        assert!(chart_facts("not json").is_none());
    }

    #[test]
    fn the_platform_release_is_compiled_in() {
        let names: Vec<&str> = upstreams().iter().map(|u| u.name).collect();
        assert_eq!(names, ["gears-rust", "toolkit", "gearbox"]);
    }
}
