//! The `ide-theia` runtime (ADR-0080 §3): the Theia session image as
//! studio-session launches and reaches it. Today's IDE, unchanged: the image,
//! the gate on 3003, the `theia` container, and the v1 control path and token
//! the image has always answered on (an image from before v2 answers only
//! those, so the backend keeps dialling them, as this kit's gear does).

use studio_kit_ports::ide::{CONTROL_V1, Capability, IdeRuntime, IdeTransferPaths};

inventory::submit! {
    IdeRuntime {
        id: "theia",
        label: "Theia",
        default_image: "ghcr.io/constructorfabric/studio-web/cf-studio-theia:edge",
        container_port: 3003,
        container_name: "theia",
        launch_env: &[],
        control: CONTROL_V1,
        adopt_token_envs: &["STUDIO_THEIA_S2S_TOKEN", "STUDIO_IDE_CONTROL_TOKEN"],
        capabilities: &Capability::ALL,
        default: true,
    }
}

// The paths of Theia's own page that move a file between the session and the
// browser (#1305): `@theia/filesystem`'s download endpoint (`/files`, one
// file by `?uri=`, several as a tar through `/files/download?id=`) and its
// upload endpoint (`/file-upload`, multipart); and the product extension's
// static preview (`/studio-preview/...`, which serves any workspace file).
// Where the edition guarantees reviewed transfers, the core's IDE proxy
// refuses the downloads and records the uploads; a download goes through the
// kit's reviewed route (`/studio-theia/v1/transfers/downloads`) instead.
inventory::submit! {
    IdeTransferPaths {
        runtime: "theia",
        downloads: &["files/", "studio-preview/"],
        uploads: &["file-upload"],
    }
}
