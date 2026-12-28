//! studio-session — Studio's first own gear.
//!
//! Launches, tracks and reaps per-workspace Theia IDE sessions (kits/ide/theia/ image).
//! The runtime lives behind a [`driver::SessionDriver`]: [`docker::DockerDriver`]
//! runs containers on the local daemon (the MVP), the Kubernetes driver runs
//! Pods behind the backend's proxy — same REST contract either way. See
//! docs/adr/0003-theia-sessions.md for the architecture and the k8s path.

pub mod access;
pub mod config;
pub mod desktop;
pub mod desktop_rest;
pub mod device;
pub mod docker;
pub mod driver;
pub mod gear;
pub mod k8s;
pub mod launch_sources;
pub mod metering;
pub mod persons;
pub mod presence;
pub mod proxy;
pub mod ready_task;
pub mod reap_task;
pub mod rest;
pub mod routing;
pub mod sdk;
pub mod service;
pub mod session_api;
pub mod transfers;

// The Construct Browser whole-Studio gate (`STUDIO_REQUIRES_CONSTRUCT`) is
// `device::gate_api`; every other gear, core or kit, reaches it through the
// port `studio_kit_ports::gate::gate_api`, which `device` answers.

// Contributed through studio-tasks' background-work port (ADR-0079 §4).
inventory::submit! {
    crate::tasks::sdk::ScheduleSet {
        gear: "studio-session",
        order: 10,
        schedules: platform_schedules,
    }
}

/// The schedules this gear asks for.
///
/// Read by `studio-scheduler` at its `start` phase, alongside `studio-tasks`'
/// own — see [`crate::tasks::PlatformSchedule`]. `ensure` does not overwrite,
/// so an operator who slowed this down or switched it off keeps that across
/// restarts.
///
/// Asked for unconditionally, and dropped for us where it makes no sense: a
/// gear that stood down — sessions switched off, or no container runtime to
/// reach — registered no `session.reap` handler, and the scheduler skips a
/// schedule whose task type nothing can run.
pub fn platform_schedules() -> Vec<crate::tasks::sdk::PlatformSchedule> {
    vec![crate::tasks::sdk::PlatformSchedule {
        name: "session-reaper",
        task_type: reap_task::TASK_TYPE,
        cron: reap_task::CRON,
        payload: serde_json::json!({}),
    }]
}

// A session counted against its organization's limits (ADR-0085).
#[cfg(test)]
mod limits_tests;
