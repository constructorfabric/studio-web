//! The parts of a project's status and path the Project Git kit owns
//! (ADR-0071 §6, ADR-0079 §5). What its synced repositories say of a
//! project's status (the last build, the open pull requests) is read by the
//! core through the artifacts port (`organizations::git_status`, #1201).

// The parts of a project's status the Git kit owns: its pull requests and
// its activity (ADR-0071 §6).
inventory::submit! {
    studio_kit_ports::project::ProjectKitParts {
        kit: super::overview_block::GIT_KIT,
        steps: &[],
        signals: &["stuck", "nobody", "threads", "quiet"],
        stages: &[],
        opens: &[],
    }
}

// The project's path is drawn by the Git kit (activity-mfe `overviewPath`):
// without it a project's status has no path (ADR-0079 §5).
inventory::submit! {
    studio_kit_ports::project::ProjectPathOwner {
        kit: super::overview_block::GIT_KIT,
    }
}
