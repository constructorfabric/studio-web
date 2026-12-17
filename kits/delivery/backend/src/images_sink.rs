//! Where a pipeline's published images become image records (ADR-0062 §4).
//!
//! studio-artifact-ingest reads a pipeline's `studio-build.json` and records
//! the build; the images in it are recorded here, beside those of the builds
//! Studio runs, so a project's Images list is the same whichever way it built.
//! The environments' service is set here when the gear registers its routes;
//! before that, and without the gear's tables, nothing is recorded.

use std::sync::{Arc, OnceLock};

use super::service::EnvironmentService;

static SINK: OnceLock<Arc<EnvironmentService>> = OnceLock::new();

pub(super) fn set(service: Arc<EnvironmentService>) {
    let _ = SINK.set(service);
}

/// The environments' service, for a run that goes on into it: a
/// build-and-run's deploy. `None` until the gear registered its routes.
pub(super) fn service() -> Option<&'static Arc<EnvironmentService>> {
    SINK.get()
}

/// What a pipeline's manifest published: the ports' (`studio_kit_ports::
/// builds`), which studio-artifact-ingest fills.
pub use studio_kit_ports::builds::Published;

/// Where studio-artifact-ingest's `record_published` lands: set in `init`
/// with `studio_kit_ports::builds::publish_images_to`.
pub(super) struct ImagesSink;

#[async_trait::async_trait]
impl studio_kit_ports::builds::PublishedImages for ImagesSink {
    /// Record what a pipeline published. Best effort: a failure is logged.
    async fn record(&self, published: Published<'_>) {
        let Some(service) = SINK.get() else {
            return;
        };
        if let Err(e) = service.record_published(&published).await {
            tracing::warn!(
                project = published.project_id,
                build = published.build_id,
                "studio-environments: a pipeline's images could not be recorded ({e:#})"
            );
        }
    }
}
