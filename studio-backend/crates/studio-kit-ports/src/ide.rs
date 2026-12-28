//! The IDE port (ADR-0079 §4, ADR-0080): the IDE a session runs, as the
//! core launches and reaches it, and the IDE kit's gear that reaches it.
//!
//! - [`IdeRuntime`]: one IDE a session can run, registered with `inventory`
//!   by its kit; its control endpoint ([`IdeControl`], [`CONTROL_V1`],
//!   [`CONTROL_V2`]) and what it can be asked ([`Capability`]).
//! - [`IdeBridge`]: what the core asks of a workspace's IDE (studio-notify,
//!   studio-kits), registered on the ClientHub by the IDE kit's gear, which
//!   its crate declares with [`IdeBridgeGear`] wherever it is compiled in.
//! - [`StudioSessionDiscoveryClientV1`] and [`DesktopSessionsClientV1`]: a
//!   session's control endpoint and its trusted coordinates
//!   ([`SessionIdentity`]), published on the ClientHub by the core's
//!   studio-session, for the IDE kit's gear.
//!
//! The core re-exports each from where it was (`ide_runtime`, `ide_bridge`,
//! `studio_session::sdk`). The runtimes themselves are the IDE kit's
//! (`kits/ide/backend`).

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// How the backend reaches an IDE's control API, and how it proves itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdeControl {
    /// The path prefix under the session's address, e.g. `/internal/ide/v2`.
    pub path: &'static str,
    /// The header the per-session token travels on.
    pub header: &'static str,
    /// The container env the token is handed over in.
    pub token_env: &'static str,
}

/// The control protocol every IDE speaks from v2 on
/// (`kits/ide/bridge/protocol.json`, `control.v2`).
pub const CONTROL_V2: IdeControl = IdeControl {
    path: "/internal/ide/v2",
    header: "X-CFS-Ide-Token",
    token_env: "STUDIO_IDE_CONTROL_TOKEN",
};

/// What an IDE can be asked to do. The core and the portal read these before
/// they ask; a call a runtime has not flagged is answered with
/// [`IdeRuntime::cannot`], a sentence, never a 404 from the IDE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    /// Open a workspace file from the portal.
    OpenFile,
    /// Open a portal document.
    OpenDocument,
    /// Show a notification.
    Notify,
    /// List the repositories the session has checked out.
    Repositories,
    /// The git operation queue and its journal.
    Operations,
    /// Install a kit into a repository of the session.
    InstallKit,
    /// Many people in one session, each as themselves (ADR-0030).
    SharedSession,
    /// Report how long no browser has had the IDE open.
    IdleReport,
    /// A desktop app of the same IDE (ADR-0027).
    Desktop,
    /// The portal's frame `postMessage` channel to the IDE page.
    FrameChannel,
    /// Run the session's AI coding agent for a caller and hand back its
    /// answer, without a browser on the IDE (ADR-0082).
    Agent,
    /// Read one workspace file for the backend, which serves it out of the
    /// session once a reviewer approved the download (#1305).
    Transfers,
}

impl Capability {
    pub const ALL: [Capability; 12] = [
        Capability::OpenFile,
        Capability::OpenDocument,
        Capability::Notify,
        Capability::Repositories,
        Capability::Operations,
        Capability::InstallKit,
        Capability::SharedSession,
        Capability::IdleReport,
        Capability::Desktop,
        Capability::FrameChannel,
        Capability::Agent,
        Capability::Transfers,
    ];

    /// The wire name (`kits/ide/bridge/protocol.json`, `capabilities`).
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenFile => "open_file",
            Self::OpenDocument => "open_document",
            Self::Notify => "notify",
            Self::Repositories => "repositories",
            Self::Operations => "operations",
            Self::InstallKit => "install_kit",
            Self::SharedSession => "shared_session",
            Self::IdleReport => "idle_report",
            Self::Desktop => "desktop",
            Self::FrameChannel => "frame_channel",
            Self::Agent => "agent",
            Self::Transfers => "transfers",
        }
    }

    /// What it is to do it, for "this IDE cannot …".
    fn act(self) -> &'static str {
        match self {
            Self::OpenFile => "open a file from Studio",
            Self::OpenDocument => "open a Studio document",
            Self::Notify => "show a Studio notification",
            Self::Repositories => "list its repositories",
            Self::Operations => "queue git operations",
            Self::InstallKit => "install a kit",
            Self::SharedSession => "share one session among several people",
            Self::IdleReport => "report whether anyone has it open",
            Self::Desktop => "open in a desktop app",
            Self::FrameChannel => "talk to the portal page it is shown in",
            Self::Agent => "run its AI agent for a caller outside the IDE",
            Self::Transfers => "hand a file to Studio for an approved download",
        }
    }
}

/// The capability a control method needs (`kits/ide/bridge/protocol.json`,
/// `control.methods`). `None`: every IDE answers it, or it is not a method.
pub fn method_capability(method: &str) -> Option<Capability> {
    match method {
        "getRepositories" => Some(Capability::Repositories),
        "enqueueOperation" | "getOperationDeltas" | "retryOperation" => {
            Some(Capability::Operations)
        }
        "openInEditor" => Some(Capability::OpenFile),
        "openDocument" => Some(Capability::OpenDocument),
        "notifyEditor" => Some(Capability::Notify),
        "installKit" => Some(Capability::InstallKit),
        "agentAsk" | "agentRun" => Some(Capability::Agent),
        "readFile" => Some(Capability::Transfers),
        _ => None,
    }
}

/// One IDE a session can run, as its kit registers it.
#[derive(Debug)]
pub struct IdeRuntime {
    /// `theia`, `vscode`: the label value and the config's name for it.
    pub id: &'static str,
    /// What a person calls it, in sentences.
    pub label: &'static str,
    /// The image when the deployment names none.
    pub default_image: &'static str,
    /// The port the session's gate holds inside the container.
    pub container_port: u16,
    /// The container's name in a Kubernetes Pod.
    pub container_name: &'static str,
    /// `KEY=VALUE` pairs the runtime starts with, beside the core's own.
    pub launch_env: &'static [&'static str],
    /// The control endpoint the backend dials for this runtime.
    pub control: IdeControl,
    /// Where adoption reads the control token back from, first found wins: a
    /// session started before a switch keeps its bridge.
    pub adopt_token_envs: &'static [&'static str],
    pub capabilities: &'static [Capability],
    /// The runtime of a session that carries no runtime label (the core's
    /// `ide_runtime::LABEL`), and of a
    /// deployment that names none. Exactly one runtime declares it.
    pub default: bool,
}

inventory::collect!(IdeRuntime);

/// The HTTP paths of an IDE's own page, under the session's gate, that move
/// a file between the session and the browser (#1305), as the runtime's kit
/// registers them. The core's IDE proxy is the only way a browser reaches a
/// proxied session, so it is where they are held: where the edition
/// guarantees reviewed transfers ([`crate::composition::TRANSFERS_REVIEWED`])
/// a download path is refused and an upload path is recorded in the audit.
///
/// A path is matched against the request's path under the session, without
/// the leading `/` and without the query; one ending in `/` matches every
/// path under it as well as itself without the slash.
///
/// ```ignore
/// inventory::submit! {
///     studio_kit_ports::ide::IdeTransferPaths {
///         runtime: "theia",
///         downloads: &["files/"],
///         uploads: &["file-upload"],
///     }
/// }
/// ```
#[derive(Debug)]
pub struct IdeTransferPaths {
    /// The [`IdeRuntime::id`] the paths are of.
    pub runtime: &'static str,
    /// Paths that hand a session's file (or an archive of several) to the
    /// browser.
    pub downloads: &'static [&'static str],
    /// Paths that write a file from the browser into the session.
    pub uploads: &'static [&'static str],
}

inventory::collect!(IdeTransferPaths);

/// Which way a request under an IDE session moves a file, by the paths its
/// runtime registered ([`IdeTransferPaths`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferPath {
    /// Out of the session, to the browser.
    Download,
    /// Into the session, from the browser.
    Upload,
}

/// Whether `path` (under the session, no leading `/`, no query) of a session
/// running `runtime` is one of the runtime's transfer paths.
///
/// The path is compared as a web server would route it: case folded (Express
/// routes ignore case), empty and `.` segments dropped, `..` applied, a
/// trailing `/` kept. So `FILES/`, `./files` and `x/../files` are the download
/// path too.
pub fn transfer_path(runtime: &str, path: &str) -> Option<TransferPath> {
    let path = routed(path);
    let path = path.as_str();
    let matches = |pattern: &&str| match pattern.strip_suffix('/') {
        Some(dir) => path == dir || path.starts_with(*pattern),
        None => path == *pattern,
    };
    inventory::iter::<IdeTransferPaths>
        .into_iter()
        .filter(|p| p.runtime == runtime)
        .find_map(|p| {
            if p.downloads.iter().any(matches) {
                Some(TransferPath::Download)
            } else if p.uploads.iter().any(matches) {
                Some(TransferPath::Upload)
            } else {
                None
            }
        })
}

/// `path` as a router sees it: lower case, no leading `/`, no empty or `.`
/// segment, `..` applied (never above the root), a trailing `/` kept.
fn routed(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    let mut segments: Vec<&str> = Vec::new();
    for segment in lower.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            s => segments.push(s),
        }
    }
    let mut out = segments.join("/");
    if lower.ends_with('/') && !out.is_empty() {
        out.push('/');
    }
    out
}

#[cfg(test)]
mod transfer_path_tests {
    use super::*;

    inventory::submit! {
        IdeTransferPaths {
            runtime: "test-ide",
            downloads: &["files/"],
            uploads: &["file-upload"],
        }
    }

    #[test]
    fn a_transfer_path_is_matched_as_a_router_would_route_it() {
        let at = |p| transfer_path("test-ide", p);
        assert_eq!(at("files"), Some(TransferPath::Download));
        assert_eq!(at("files/download"), Some(TransferPath::Download));
        assert_eq!(at("/FILES/"), Some(TransferPath::Download));
        assert_eq!(at("x/../files"), Some(TransferPath::Download));
        assert_eq!(at(".//files"), Some(TransferPath::Download));
        assert_eq!(at("file-upload"), Some(TransferPath::Upload));
        assert_eq!(at("filesystem"), None);
        assert_eq!(at("index.html"), None);
        assert_eq!(transfer_path("other-ide", "files"), None);
    }
}

impl IdeRuntime {
    pub fn can(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    /// "this IDE (VS Code) cannot install a kit".
    pub fn cannot(&self, capability: Capability) -> String {
        format!("this IDE ({}) cannot {}", self.label, capability.act())
    }

    /// The flagged capabilities' wire names, in [`Capability::ALL`]'s order.
    pub fn capability_names(&self) -> Vec<&'static str> {
        Capability::ALL
            .into_iter()
            .filter(|c| self.can(*c))
            .map(Capability::name)
            .collect()
    }
}

/// v1 (`kits/ide/bridge/protocol.json`, `control.v1`).
pub const CONTROL_V1: IdeControl = IdeControl {
    path: "/internal/theia/v1",
    header: "X-CFS-Theia-Token",
    token_env: "STUDIO_THEIA_S2S_TOKEN",
};

/// Whether a workspace's IDE session can show something now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdeStatus {
    pub ready: bool,
    /// What the session is doing, for a message while it is not ready.
    pub workspace_mode: String,
}

/// A notification for the IDE to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorNote {
    /// `info`, `warning` or `error`.
    pub level: String,
    /// The headline.
    pub message: String,
    /// The line beneath it.
    pub detail: Option<String>,
    pub link: Option<String>,
    /// Who it is from.
    pub source: Option<String>,
}

/// One repository the IDE session has checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdeRepository {
    pub repository_id: String,
    pub label: String,
    /// `"project"` or `"source"`.
    pub kind: String,
    pub git_mode: Option<String>,
}

/// One file of a kit's IDE sources, as it travels to the IDE.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct IdeKitFile {
    pub path: String,
    /// Base64 keeps the exact bytes of text and binary files.
    pub content: String,
}

/// A kit to install into a repository of the IDE session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdeKitInstall {
    pub kit_slug: String,
    pub version: String,
    /// `None`: the IDE picks.
    pub repository_id: Option<String>,
    /// The kit's files, when they come from the organization's shelf.
    pub shelf_files: Option<Vec<IdeKitFile>>,
}

/// Where the IDE installed a kit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdeKitInstalled {
    pub repository_id: String,
    pub repository_label: String,
}

/// The IDE of a workspace, as the IDE kit's gear reaches it.
#[async_trait]
pub trait IdeBridge: Send + Sync {
    async fn status(&self, ctx: &SecurityContext, workspace_id: Uuid) -> anyhow::Result<IdeStatus>;

    /// `true` when an editor showed it; `false` when the session took it and
    /// no editor was open.
    async fn notify(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        note: &EditorNote,
    ) -> anyhow::Result<bool>;

    async fn repositories(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> anyhow::Result<Vec<IdeRepository>>;

    async fn install_kit(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
        kit: IdeKitInstall,
    ) -> anyhow::Result<IdeKitInstalled>;
}

/// A gear that registers an [`IdeBridge`] on the ClientHub when it is wired,
/// submitted with `inventory` by its kit's crate wherever the gear is
/// compiled in:
///
/// ```ignore
/// inventory::submit! { studio_kit_ports::ide::IdeBridgeGear { gear: "studio-theia" } }
/// ```
///
/// The core asks [`bridge_linked`] before it looks on the hub: a build
/// without such a gear can never reach an IDE, while a deployment that
/// switched the gear off could.
#[derive(Debug)]
pub struct IdeBridgeGear {
    /// The gear's name (`#[toolkit::gear(name = …)]`).
    pub gear: &'static str,
}

inventory::collect!(IdeBridgeGear);

/// Whether this build links a gear that registers an [`IdeBridge`]
/// ([`IdeBridgeGear`]).
pub fn bridge_linked() -> bool {
    inventory::iter::<IdeBridgeGear>
        .into_iter()
        .next()
        .is_some()
}

/// Error returned by discovery lookups.
pub type StudioSessionError = toolkit_canonical_errors::CanonicalError;

/// The internal IDE control endpoint for one live session (ADR-0022).
#[derive(Debug, Clone)]
pub struct IdeControlEndpoint {
    /// The studio-session id backing this endpoint.
    pub session_id: Uuid,
    /// Base URL studio-backend dials, e.g. `http://127.0.0.1:41007`.
    pub base_url: String,
    /// Per-session S2S token to present on the runtime's control header.
    pub token: String,
    /// The IDE the session runs (ADR-0080): the control path under
    /// `base_url`, the header `token` goes on, and what it can be asked.
    pub runtime: &'static IdeRuntime,
}

/// Trusted session coordinates recovered from a per-session S2S control
/// token. The token is the credential (256 random bits, minted per session),
/// so this is the primitive the bridge's event ingress uses to MINT a
/// tenant-scoped identity instead of trusting the forwarded request body.
#[derive(Debug, Clone, Copy)]
pub struct SessionIdentity {
    pub session_id: Uuid,
    pub tenant_id: Uuid,
    pub workspace_id: Uuid,
    /// The session's IDE runtime id (ADR-0080); `None` for a desktop lease,
    /// which is the desktop app's, and for a runtime this build lacks.
    pub ide: Option<&'static str>,
}

/// Object-safe discovery client (version 1): resolve a workspace to its live
/// session's IDE control endpoint under the caller's identity.
#[async_trait]
pub trait StudioSessionDiscoveryClientV1: Send + Sync {
    /// Resolve the IDE control endpoint for the caller's live session on
    /// `workspace_id`. `Ok(None)` when the bridge is disabled or there is no
    /// live session for that `(tenant, workspace)`.
    async fn resolve_ide_control(
        &self,
        ctx: &SecurityContext,
        workspace_id: Uuid,
    ) -> Result<Option<IdeControlEndpoint>, StudioSessionError>;

    /// Reverse-resolve a per-session S2S control token to its owning session's
    /// trusted coordinates. Unauthenticated by design — the token IS the
    /// credential. `Ok(None)` when no live session carries that token
    /// (rotated, stopped, forged, or the bridge is disabled).
    async fn resolve_control_token(
        &self,
        token: &str,
    ) -> Result<Option<SessionIdentity>, StudioSessionError>;

    /// [`Self::resolve_control_token`], with the core's proof of the
    /// session's tenant (ADR-0079 Amendment 3): reached by the session's own
    /// subject, which the core runs the session as. What a kit acts in that
    /// tenant on for the session's events (`reach::as_gear`), so the tenant
    /// is the one the token proved, never one a body names. Provided as
    /// `Ok(None)`: a client that cannot prove it answers no session.
    async fn reach_control_token(
        &self,
        token: &str,
    ) -> Result<Option<(SessionIdentity, crate::reach::Reached)>, StudioSessionError> {
        let _ = token;
        Ok(None)
    }
}

/// The desktop sessions (ADR-0027 §4–5), for the bridge: a desktop posts its
/// events, and the portal sends it commands, under the member's own token and
/// the lease's id — no S2S token exists for a session the backend never
/// launched. Registered whether or not container sessions are enabled, since a
/// lease needs no driver.
#[async_trait]
pub trait DesktopSessionsClientV1: Send + Sync {
    /// The trusted coordinates of the live desktop session `id`, when the
    /// caller holds it. `None` for an ended lease and for somebody else's.
    async fn resolve_own_desktop_session(
        &self,
        ctx: &SecurityContext,
        id: Uuid,
    ) -> Option<SessionIdentity>;
}
