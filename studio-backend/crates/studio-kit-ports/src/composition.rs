//! Which kits run (ADR-0079 §5), as a kit's gear asks it.
//!
//! A kit's gear says which kit it belongs to, and which API domain it serves,
//! in its own module:
//!
//! ```ignore
//! inventory::submit! {
//!     studio_kit_ports::composition::KitGear { gear: "studio-vendor-code", kit: "vendor-code" }
//! }
//! inventory::submit! { studio_kit_ports::composition::ApiDomain("studio-vendor-code") }
//! ```
//!
//! and asks [`gear_on`] / [`stands_down`] at `init` and `register_rest`, and
//! [`kit_on`] where what it offers depends on another kit running. The
//! answer is the deployment's configuration, which only the core reads: the
//! core submits it here ([`Composition`]), at link time, so there is no start
//! order to get wrong. A build with no core submission has every gear on, as
//! the core itself answers before it is configured.

/// A kit's gear, as the kit's module registers it: the gear starts only
/// while its kit is switched on.
///
/// A gear more than one kit brings is registered once per kit, and starts
/// while any of them is on: studio-spec-mapping serves the Spec mapping kit's
/// plan and the Application model kit's capabilities and requirements, so it runs
/// in an edition with Application model and without Spec mapping. What a kit
/// claims of it (its tools, its write routes) still answers only while that
/// kit is on.
pub struct KitGear {
    /// The gear's name (`#[toolkit::gear(name = …)]`).
    pub gear: &'static str,
    /// The kit it belongs to, by slug.
    pub kit: &'static str,
}

inventory::collect!(KitGear);

/// A kit gear's API domain, registered in the gear's own module. The core's
/// domain registry (`api_contract`) reads every one beside its own: "new
/// domain or typo?" is asked where the kit is.
pub struct ApiDomain(pub &'static str);

inventory::collect!(ApiDomain);

/// A cargo feature of a kit's crate that this build was compiled with, and
/// that changes what it links (the IDE kit's `theia-bridge`), submitted by
/// the kit's crate under that feature:
///
/// ```ignore
/// #[cfg(feature = "theia-bridge")]
/// inventory::submit! { studio_kit_ports::composition::LinkedFeature("theia-bridge") }
/// ```
///
/// The core lists these beside its own features in the build's description,
/// without naming any of them itself.
#[derive(Debug)]
pub struct LinkedFeature(pub &'static str);

inventory::collect!(LinkedFeature);

/// A kit's `kit.json`, compiled into the kit's own crate and registered
/// there: what makes it a built-in kit of the Studio that links the crate
/// (#1200). Every kit's crate registers its own, in Studio's tree or in a
/// repository of its own taken as a git dependency pinned to a tag; the core
/// compiles no kit's manifest in.
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::composition::LinkedKit { kit_json: include_str!("../../kit.json") }
/// }
/// ```
///
/// The kit library lists the linked kits in the order the binary that links
/// them registers (Studio's assembly, from its `Cargo.toml`), then the
/// others by slug. A slug registered twice is one kit.
pub struct LinkedKit {
    /// The `kit.json`, as written.
    pub kit_json: &'static str,
}

inventory::collect!(LinkedKit);

/// Every kit manifest this build links ([`LinkedKit`]), in no fixed order.
pub fn linked_kits() -> impl Iterator<Item = &'static str> {
    inventory::iter::<LinkedKit>.into_iter().map(|k| k.kit_json)
}

/// A kit's configuration of its gears in the deployment profiles Studio
/// ships (`studio-backend/config/<profile>.yaml`), which name no kit: the
/// kit keeps its gears' sections for each profile in its own folder,
/// `kits/<slug>/config/<profile>.yaml`, and its crate registers them.
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::composition::KitConfig {
///         kit: "delivery",
///         profiles: &[
///             ("dev", include_str!("../../config/dev.yaml")),
///             ("k8s", include_str!("../../config/k8s.yaml")),
///         ],
///     }
/// }
/// ```
///
/// A file holds `gears:`, the sections, as a profile does. When the core
/// loads a profile it lays, in this order: the linked kits' sections for that
/// profile (by its file's name, `k8s` for `config/k8s.yaml`), the profile,
/// its `APP__` variables, each `--overlay`; a mapping merges key by key, and
/// anything else replaces. A kit's file is expanded and read as the profile
/// is, and a gear's section comes from one kit. A file may also say which of
/// the kit's gears that profile leaves without a database, and why
/// (`without_database:`, gear to reason), which the core's check of the
/// profiles reads and the backend does not. A file may also list `types:`,
/// the tenant types the kit's gears read: the core adds them after the
/// profile's own in types-registry's `config.entities` (a list a section could
/// only replace), and a `$id` seeded twice stops the load. A kit this build
/// does not link configures nothing.
pub struct KitConfig {
    /// The kit, by slug.
    pub kit: &'static str,
    /// Each profile it configures, by name, with its file's text as written.
    pub profiles: &'static [(&'static str, &'static str)],
}

inventory::collect!(KitConfig);

/// Every kit's configuration this build links ([`KitConfig`]), in no fixed
/// order.
pub fn kit_configs() -> impl Iterator<Item = &'static KitConfig> {
    inventory::iter::<KitConfig>.into_iter()
}

/// What the core answers for a gear, submitted once, by the core:
/// `inventory::submit! { Composition { gear_on, stands_down, kit_on, guaranteed } }`.
pub struct Composition {
    /// Whether gear `gear` starts: a core gear always, a kit's gear while any
    /// kit that brings it is switched on.
    pub gear_on: fn(&str) -> bool,
    /// [`Self::gear_on`]'s negation, said in the log when it is `true`.
    pub stands_down: fn(&str) -> bool,
    /// Whether kit `slug` (a built-in kit this build links) runs in this
    /// deployment.
    pub kit_on: fn(&str) -> bool,
    /// Whether the deployment's edition guarantees `word` (its file's
    /// `guarantees`, ADR-0092 D2): `audit`, and `model-guard` (#1223).
    pub guaranteed: fn(&str) -> bool,
}

inventory::collect!(Composition);

/// The core's answer, if this build links one.
fn core() -> Option<&'static Composition> {
    inventory::iter::<Composition>.into_iter().next()
}

/// Whether gear `gear` starts in this deployment; `true` in a build that
/// links no core answer.
pub fn gear_on(gear: &str) -> bool {
    core().is_none_or(|c| (c.gear_on)(gear))
}

/// What a kit's gear asks first at `init`: `true` when its kit is switched
/// off and the gear starts nothing. `false` in a build that links no core
/// answer.
pub fn stands_down(gear: &str) -> bool {
    core().is_some_and(|c| (c.stands_down)(gear))
}

/// Whether kit `slug` runs in this deployment: what a kit's gear asks before
/// it offers something another kit serves. `true` in a build that links no
/// core answer.
pub fn kit_on(slug: &str) -> bool {
    core().is_none_or(|c| (c.kit_on)(slug))
}

/// Whether this deployment's edition guarantees `word`
/// ([`crate::audit::GUARANTEE`]: a gated action whose audit event is not kept
/// is refused). `false` in a build that links no core answer.
pub fn guaranteed(word: &str) -> bool {
    core().is_some_and(|c| (c.guaranteed)(word))
}

/// The word an edition's file says, in `guarantees`, when only OpenCode runs
/// as the session's agent there (ADR-0094 amendment, 2026-12-23): no other
/// harness is driven from Studio, and a door that would start one (the IDE
/// kit's agent runs, which run Codex) is refused.
pub const OPENCODE_ONLY: &str = "opencode-only";

/// The word an edition's file says, in `guarantees`, when every session gets
/// a boundary policy from the server (#1146): a session whose policy is owed
/// and cannot be read (none configured, an unreadable one, an organization's
/// narrowing that cannot be read) gets the strictest one, never none.
pub const IDE_BOUNDARY: &str = "ide-boundary";

/// The word an edition's file says, in `guarantees`, when the code a build
/// reads is protected on its way out (#1306): a build's log is masked before
/// it is shown, an image that carries the project's source or a source map is
/// refused, and a deploy that would turn on a debugger, a source map or a
/// directory listing is refused. Where it is not said, builds run as before.
pub const BUILD_PROTECTION: &str = "build-protection";

/// The word an edition's file says, in `guarantees`, when files leave an IDE
/// session only as a reviewer approved (#1305): the core's IDE proxy refuses
/// the IDE's own download paths and records its upload paths in the audit
/// ([`crate::ide::IdeTransferPaths`]), and the IDE kit serves a download
/// only once, after an organization's reviewer approved it.
pub const TRANSFERS_REVIEWED: &str = "transfers-reviewed";
