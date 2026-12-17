//! The delivery kit's parts of a project's status and path (the project
//! status port, ADR-0079 §4). Stages 5-9 as Releases says them, and the
//! project's deployments, are read into the status by the core's
//! studio-organizations through this kit's ports on the ClientHub
//! (`studio_kit_ports::path::{ProjectDeliveryStages, ProjectDeployments}`,
//! registered in `init`): the status shapes are the core's.

use studio_kit_ports::project::{PathStage, ProjectKitParts};

// The parts of a project's status and path the delivery kit owns.
inventory::submit! {
    ProjectKitParts {
        kit: "delivery",
        steps: &["build"],
        signals: &["build", "deploy"],
        stages: &[
            PathStage {
                id: "build",
                title: "Build",
                tab: "releases",
            },
            PathStage {
                id: "images",
                title: "Images",
                tab: "releases",
            },
            PathStage {
                id: "environment",
                title: "Environment",
                tab: "releases",
            },
            PathStage {
                id: "deploy",
                title: "Deploy",
                tab: "releases",
            },
        ],
        opens: &[],
    }
}
