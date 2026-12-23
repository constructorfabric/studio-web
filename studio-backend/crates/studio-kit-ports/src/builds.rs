//! A project's builds as their records say them (ADR-0045, ADR-0048 §4): what
//! the gear that records a pipeline's builds (the core's artifact ingest) and
//! the gear that runs and deploys builds (the delivery kit) both name.
//!
//! Moved from the core (`artifact_ingest::port`), which re-exports each item.
//! [`BuildRecords`] is on the ClientHub, filled by the gear that keeps the
//! records; [`PublishedImages`] is the delivery kit's, where a pipeline's
//! published images become the project's image records ([`record_published`]).

use async_trait::async_trait;

/// One build as its record says (ADR-0045, ADR-0048 §4): what another gear
/// deploys when it is told a build's id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildRecord {
    pub build_id: String,
    /// Where it ran: `studio`, `research`, `ci`, `desktop`.
    pub r#where: Option<String>,
    /// `running` | `passed` | `failed` | `cancelled`.
    pub status: String,
    pub product: Option<String>,
    pub profile: Option<String>,
    pub commit: Option<String>,
    pub lock_hash: Option<String>,
    /// `(app, image)`: what it published, with registry and digest.
    pub images: Vec<(String, String)>,
    pub chart_ref: Option<String>,
    pub chart_version: Option<String>,
    /// Every chart of a build of several components (ADR-0054 §7), the
    /// first being [`Self::chart_ref`]; empty for a build of one chart.
    pub charts: Vec<BuildChart>,
    /// Why it failed, and the step it failed in: `start` when it never
    /// reached the cluster.
    pub failure: Option<String>,
    pub failure_step: Option<String>,
    /// Where it ran and with what, for a build Studio ran.
    pub place: BuildPlace,
    /// When it started, RFC 3339: every record written says.
    pub started_at: Option<String>,
    /// The repository it built, `owner/name`.
    pub repository: Option<String>,
}

/// Where a build Studio ran, and with what: the environment, the namespace,
/// the code it cloned and through which connection, the image its steps ran
/// in and the engine that generated it. Each is absent from a record written
/// before it was recorded, and from a build Studio did not run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildPlace {
    pub environment_id: Option<String>,
    /// The environment's name.
    pub environment: Option<String>,
    pub namespace: Option<String>,
    /// The branch, tag or commit asked for; the repository's branch when
    /// absent.
    pub git_ref: Option<String>,
    /// The connection the repository was cloned through, and its label.
    pub source_connection_id: Option<String>,
    pub source_connection: Option<String>,
    /// The image `prepare` and `publish` ran in.
    pub builder_image: Option<String>,
    /// The engine's commit in that image, as `publish` read it.
    pub gearbox_version: Option<String>,
    /// The commit of each source the build fetched, `id=commit` comma
    /// separated (ADR-0060 §3): what a dev build took from each branch.
    pub source_commits: Option<String>,
    /// What each image of a Research build was made from, `app=key` comma
    /// separated: a later build whose image has the same key reuses it
    /// rather than building it again.
    pub image_keys: Option<String>,
    /// For "Build and run in Research": the environment the build deploys
    /// to itself once its images are built.
    pub deploys_to: Option<String>,
    /// The deployment such a build started, once it did.
    pub deployment_id: Option<String>,
    /// Why such a build did not start its deploy.
    pub deploy_failure: Option<String>,
}

impl BuildPlace {
    /// The keys a build's node keeps these under, with their values.
    pub fn fields(&self) -> [(&'static str, Option<&str>); 13] {
        [
            ("environment_id", self.environment_id.as_deref()),
            ("environment", self.environment.as_deref()),
            ("namespace", self.namespace.as_deref()),
            ("git_ref", self.git_ref.as_deref()),
            ("source_connection_id", self.source_connection_id.as_deref()),
            ("source_connection", self.source_connection.as_deref()),
            ("builder_image", self.builder_image.as_deref()),
            ("gearbox_version", self.gearbox_version.as_deref()),
            ("source_commits", self.source_commits.as_deref()),
            ("image_keys", self.image_keys.as_deref()),
            ("deploys_to", self.deploys_to.as_deref()),
            ("deployment_id", self.deployment_id.as_deref()),
            ("deploy_failure", self.deploy_failure.as_deref()),
        ]
    }

    /// The place out of a build node's payload.
    pub fn of(value: &serde_json::Value) -> Self {
        let text = |k: &str| value.get(k).and_then(|v| v.as_str()).map(str::to_owned);
        BuildPlace {
            environment_id: text("environment_id"),
            environment: text("environment"),
            namespace: text("namespace"),
            git_ref: text("git_ref"),
            source_connection_id: text("source_connection_id"),
            source_connection: text("source_connection"),
            builder_image: text("builder_image"),
            gearbox_version: text("gearbox_version"),
            source_commits: text("source_commits"),
            image_keys: text("image_keys"),
            deploys_to: text("deploys_to"),
            deployment_id: text("deployment_id"),
            deploy_failure: text("deploy_failure"),
        }
    }
}

impl BuildRecord {
    /// A record's fields out of its node's payload.
    pub fn of(value: &serde_json::Value) -> Self {
        let text = |k: &str| value.get(k).and_then(|v| v.as_str()).map(str::to_owned);
        BuildRecord {
            build_id: text("build_id").unwrap_or_default(),
            r#where: text("where"),
            status: text("status").unwrap_or_default(),
            product: text("product"),
            profile: text("profile"),
            commit: text("commit"),
            lock_hash: text("lock_hash"),
            images: value
                .get("images")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|i| {
                            Some((
                                i.get("app")?.as_str()?.to_owned(),
                                i.get("image")?.as_str()?.to_owned(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            chart_ref: value
                .get("chart")
                .and_then(|c| c.get("reference"))
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            chart_version: value
                .get("chart")
                .and_then(|c| c.get("version"))
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            charts: value
                .get("charts")
                .and_then(|v| v.as_array())
                .map(|items| items.iter().filter_map(BuildChart::of).collect())
                .unwrap_or_default(),
            failure: text("failure"),
            failure_step: text("failure_step"),
            place: BuildPlace::of(value),
            started_at: text("started_at"),
            repository: text("repository"),
        }
    }
}

/// A build Studio ran in an organization's cluster (ADR-0048 §9), as its
/// gear records it: running, then passed with what it published, or failed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildOutcome {
    pub build_id: String,
    /// `research` for a build Constructor Research compiled; `None` for one
    /// in the organization's cluster (`studio`).
    pub r#where: Option<String>,
    /// `running` | `passed` | `failed`.
    pub status: String,
    pub product: Option<String>,
    pub profile: Option<String>,
    /// `owner/name`.
    pub repository: Option<String>,
    pub commit: Option<String>,
    pub lock_hash: Option<String>,
    pub failure: Option<String>,
    pub failure_step: Option<String>,
    /// The step a running build is in.
    pub step: Option<String>,
    pub images: Vec<(String, String)>,
    pub chart_ref: Option<String>,
    pub chart_version: Option<String>,
    /// Every chart of a build of several components, the first being
    /// [`Self::chart_ref`]; empty for a build of one chart.
    pub charts: Vec<BuildChart>,
    /// The revision of the product description it was built with (ADR-0053
    /// §2); `None` when it read the file in the checkout.
    pub description_revision: Option<i64>,
    /// Where it ran and with what. A later record that leaves a field out
    /// keeps what an earlier one said.
    pub place: BuildPlace,
}

/// One chart of a build of several components (ADR-0054 §7): what a deploy
/// installs as a release of its own, named [`Self::product`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildChart {
    /// The chart's name, which is its release.
    pub product: String,
    /// `oci://…` and its version.
    pub reference: String,
    pub version: String,
    /// The repository it was built from, `full_path`, and its commit.
    pub source: Option<String>,
    pub commit: Option<String>,
    /// The applications whose images it runs, of the build's `images`.
    pub apps: Vec<String>,
}

impl BuildChart {
    /// One entry of a build node's `charts`.
    pub fn of(value: &serde_json::Value) -> Option<Self> {
        let text = |k: &str| value.get(k).and_then(|v| v.as_str()).map(str::to_owned);
        Some(BuildChart {
            product: text("product")?,
            reference: text("reference")?,
            version: text("version")?,
            source: text("source"),
            commit: text("commit"),
            apps: value
                .get("apps")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    /// How a build node keeps it.
    pub fn to_value(&self) -> serde_json::Value {
        let mut v = serde_json::json!({
            "product": self.product,
            "reference": self.reference,
            "version": self.version,
        });
        if let Some(s) = &self.source {
            v["source"] = s.clone().into();
        }
        if let Some(c) = &self.commit {
            v["commit"] = c.clone().into();
        }
        if !self.apps.is_empty() {
            v["apps"] = serde_json::json!(self.apps);
        }
        v
    }
}

impl BuildOutcome {
    pub fn running(build_id: &str, repository: &str, profile: &str) -> Self {
        Self {
            build_id: build_id.to_owned(),
            status: "running".into(),
            repository: Some(repository.to_owned()),
            profile: Some(profile.to_owned()),
            ..Self::default()
        }
    }

    pub fn failed(
        build_id: &str,
        repository: &str,
        profile: &str,
        failure: &str,
        step: &str,
    ) -> Self {
        Self {
            build_id: build_id.to_owned(),
            status: "failed".into(),
            repository: Some(repository.to_owned()),
            profile: Some(profile.to_owned()),
            failure: Some(one_line(failure).chars().take(500).collect()),
            failure_step: Some(step.to_owned()),
            ..Self::default()
        }
    }
}

/// A tool's output as the one line a build's `failure` holds: its lines
/// joined with ` · `, any other control character dropped. The record refuses
/// a control character, and a refused failure left the build `running` for
/// good, its watch giving up on recording it.
fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

#[cfg(test)]
mod build_outcome_tests {
    use super::*;

    #[test]
    fn a_record_reads_its_failure_and_where_it_ran() {
        let r = BuildRecord::of(&serde_json::json!({
            "build_id": "studio-1", "status": "failed",
            "failure": "the cluster said no", "failure_step": "start",
            "environment_id": "e1", "environment": "dev", "namespace": "shop-dev",
            "git_ref": "main", "repository": "acme/shop",
            "source_connection_id": "c1", "source_connection": "GitHub (acme)",
            "builder_image": "ghcr.io/acme/studio-backend:sha-1", "gearbox_version": "361e703",
        }));
        assert_eq!(r.failure_step.as_deref(), Some("start"));
        assert_eq!(r.failure.as_deref(), Some("the cluster said no"));
        assert_eq!(r.place.namespace.as_deref(), Some("shop-dev"));
        assert_eq!(r.place.source_connection.as_deref(), Some("GitHub (acme)"));
        assert_eq!(r.place.gearbox_version.as_deref(), Some("361e703"));
        // An older record has none of them.
        let old = BuildRecord::of(&serde_json::json!({ "build_id": "b", "status": "passed" }));
        assert_eq!(old.place, BuildPlace::default());
    }

    #[test]
    fn a_failure_of_many_lines_is_recorded_as_one() {
        let o = BuildOutcome::failed(
            "b",
            "acme/shop",
            "prod",
            "Error: gearbox generate failed: error [GBX0511] no plugin\r\n\terror: nothing was generated\n",
            "prepare",
        );
        assert_eq!(
            o.failure.as_deref(),
            Some(
                "Error: gearbox generate failed: error [GBX0511] no plugin · error: nothing was generated"
            )
        );
    }
}

/// A project's builds, by id, for the gear that deploys them -- and the
/// builds that gear runs itself.
#[async_trait]
pub trait BuildRecords: Send + Sync + 'static {
    /// The build `build_id` of `project_id` (its tenant id); `None` when the
    /// project has none by that id.
    async fn build(
        &self,
        ctx: &toolkit_security::SecurityContext,
        project_id: &str,
        build_id: &str,
    ) -> anyhow::Result<Option<BuildRecord>>;

    /// The project's builds -- not a deploy's runs -- newest first, at most
    /// `limit`: what a project's path to running starts from (#1050). A
    /// deployment that keeps none answers none.
    async fn builds(
        &self,
        _ctx: &toolkit_security::SecurityContext,
        _project_id: &str,
        _limit: usize,
    ) -> anyhow::Result<Vec<BuildRecord>> {
        Ok(Vec::new())
    }

    /// Record a build Studio runs (`where: studio`): its start, then its end.
    async fn record(
        &self,
        ctx: &toolkit_security::SecurityContext,
        project_id: &str,
        outcome: &BuildOutcome,
    ) -> anyhow::Result<()>;
}

/// What a pipeline's manifest published (ADR-0062 §4).
#[derive(Debug, Clone)]
pub struct Published<'a> {
    pub project_id: &'a str,
    pub build_id: &'a str,
    pub commit: Option<&'a str>,
    pub description_revision: Option<i64>,
    pub lock_hash: Option<&'a str>,
    /// `(app, host/repo:tag@digest)`.
    pub images: &'a [(String, String)],
    pub chart_ref: Option<&'a str>,
    pub chart_version: Option<&'a str>,
    /// The subject that reported it.
    pub pushed_by: &'a str,
    /// The core's proof of the project's organization the reporting gear
    /// acts on (ADR-0079 Amendment 3): what the images are recorded
    /// against, and the organization's environments read on.
    pub within: &'a crate::reach::Reached,
}

/// Where a pipeline's published images become the project's image records,
/// beside those of the builds Studio runs, so a project's Images list is the
/// same whichever way it built. Set once by the delivery kit's
/// studio-environments when it registers its routes ([`publish_images_to`]);
/// the gear that reads a pipeline's report hands the images over with
/// [`record_published`], and before that, or without the kit, nothing is
/// recorded.
#[async_trait]
pub trait PublishedImages: Send + Sync + 'static {
    /// Record what a pipeline published. Best effort: a failure is logged.
    async fn record(&self, published: Published<'_>);
}

static SINK: std::sync::OnceLock<std::sync::Arc<dyn PublishedImages>> = std::sync::OnceLock::new();

/// Where [`record_published`] hands a pipeline's images from now on. The
/// first call wins.
pub fn publish_images_to(sink: std::sync::Arc<dyn PublishedImages>) {
    let _ = SINK.set(sink);
}

/// Hand a pipeline's published images to the kit that records them; nothing
/// when no kit set itself up with [`publish_images_to`].
pub async fn record_published(published: Published<'_>) {
    if let Some(sink) = SINK.get() {
        sink.record(published).await;
    }
}
