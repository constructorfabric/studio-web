//! The IDE a session runs, as the core launches and reaches it (ADR-0080 §2).
//!
//! studio-session keeps everything that is the same whatever the IDE is: the
//! lifecycle, the drivers, the gate, the checkout, the brokers. What differs
//! is a runtime's: its image, the port and container name the gate holds, the
//! env it starts with, the path and token the backend reaches it on, and what
//! it can do. An IDE kit registers one [`IdeRuntime`] with `inventory`; the
//! core never names one. [`crate::ide_bridge::IdeBridge`] stays the control
//! half: the calls the core makes over the endpoint described here.
//!
//! A session records the runtime it started with (the container label
//! [`LABEL`]) and keeps it for its life, whatever the deployment chooses
//! later. A session that carries no label predates the port and is the
//! runtime that declares itself [`IdeRuntime::default`].

/// The container label a session's runtime id is recorded under.
pub const LABEL: &str = "cf.studio/ide";

// The runtime's description, its control endpoint and its capabilities are
// the IDE port (`studio_kit_ports::ide`), which an IDE kit's crate names.
#[cfg(test)]
pub use studio_kit_ports::ide::{CONTROL_V1, CONTROL_V2, method_capability};
pub use studio_kit_ports::ide::{Capability, IdeControl, IdeRuntime};

/// Every runtime this build registers. The core's own tests see only theirs
/// ([`testing`]), whichever IDE kit the test binary links, so none of them
/// needs one.
pub fn all() -> impl Iterator<Item = &'static IdeRuntime> {
    inventory::iter::<IdeRuntime>
        .into_iter()
        .filter(|r| seen(r))
}

/// Whether the core sees a registered runtime: always, outside its tests.
#[cfg(not(test))]
fn seen(_: &IdeRuntime) -> bool {
    true
}

#[cfg(test)]
fn seen(runtime: &IdeRuntime) -> bool {
    testing::is_fake(runtime)
}

pub fn by_id(id: &str) -> Option<&'static IdeRuntime> {
    all().find(|r| r.id == id)
}

/// The runtime that declares itself the default.
pub fn default_runtime() -> Option<&'static IdeRuntime> {
    all().find(|r| r.default)
}

/// The runtime a deployment named, or the default when it named none.
pub fn resolve(named: Option<&str>) -> anyhow::Result<&'static IdeRuntime> {
    match named.map(str::trim).filter(|n| !n.is_empty()) {
        Some(id) => by_id(id).ok_or_else(|| {
            let known: Vec<&str> = all().map(|r| r.id).collect();
            anyhow::anyhow!(
                "no IDE called `{id}` is in this build (it has: {})",
                known.join(", ")
            )
        }),
        None => default_runtime().ok_or_else(|| anyhow::anyhow!("this build has no IDE")),
    }
}

/// The runtime a session recorded, from its [`LABEL`]: none is the default
/// runtime's; one this build no longer has is `None`.
pub fn of_label(label: Option<&str>) -> Option<&'static IdeRuntime> {
    match label.map(str::trim).filter(|l| !l.is_empty()) {
        Some(id) => by_id(id),
        None => default_runtime(),
    }
}

/// The core's tests' own IDE runtimes. No kit ships them, and in its tests
/// the core sees no other ([`all`]): a test that launches a session, adopts
/// one or resolves a deployment's IDE needs no IDE kit, linked or not.
#[cfg(test)]
pub mod testing {
    use super::{CONTROL_V2, Capability, IdeControl, IdeRuntime};

    /// The id prefix of a test's own runtime; a test may register more.
    pub const PREFIX: &str = "fake-";

    pub fn is_fake(runtime: &IdeRuntime) -> bool {
        runtime.id.starts_with(PREFIX)
    }

    /// The default runtime's control endpoint: a protocol of its own, so a
    /// launch shows which runtime each name came from.
    pub const FAKE_V1: IdeControl = IdeControl {
        path: "/fake/v1",
        header: "X-Fake-V1-Token",
        token_env: "FAKE_V1_TOKEN",
    };

    /// What a deployment that names no IDE launches, and what a session
    /// without a label runs: it can do everything, and adoption reads its own
    /// token first and the v2 one after it.
    pub const DEFAULT: &str = "fake-default";

    /// A minimal IDE on v2: files, documents, notifications and
    /// repositories; one person per session, no idle report, no kit install.
    pub const MINIMAL: &str = "fake-minimal";

    inventory::submit! {
        IdeRuntime {
            id: DEFAULT,
            label: "Fake default IDE",
            default_image: "example.test/fake-default:1",
            container_port: 4400,
            container_name: "fake-default",
            launch_env: &[],
            control: FAKE_V1,
            adopt_token_envs: &["FAKE_V1_TOKEN", "STUDIO_IDE_CONTROL_TOKEN"],
            capabilities: &Capability::ALL,
            default: true,
        }
    }

    inventory::submit! {
        IdeRuntime {
            id: MINIMAL,
            label: "Fake minimal IDE",
            default_image: "example.test/fake-minimal:1",
            container_port: 4401,
            container_name: "fake-minimal",
            launch_env: &["FAKE_IDE=minimal"],
            control: CONTROL_V2,
            adopt_token_envs: &["STUDIO_IDE_CONTROL_TOKEN"],
            capabilities: &[
                Capability::OpenFile,
                Capability::OpenDocument,
                Capability::Notify,
                Capability::Repositories,
            ],
            default: false,
        }
    }
}

#[cfg(test)]
#[path = "ide_runtime_tests.rs"]
mod tests;
