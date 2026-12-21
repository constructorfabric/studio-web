use std::collections::BTreeSet;

use studio_kit_ports::ide::{CONTROL_V1, CONTROL_V2, Capability, IdeControl, IdeRuntime};

/// The runtimes registered with the port: in this crate's tests, its own.
fn runtimes() -> impl Iterator<Item = &'static IdeRuntime> {
    inventory::iter::<IdeRuntime>.into_iter()
}

fn runtime(id: &str) -> &'static IdeRuntime {
    runtimes()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("the kit registers no runtime `{id}`"))
}

fn protocol() -> serde_json::Value {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../ide-bridge/protocol.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{} is the bridge's one source of names: {e}",
            path.display()
        )
    });
    serde_json::from_str(&text).expect("protocol.json is JSON")
}

fn control_of(protocol: &serde_json::Value, version: &str) -> IdeControl {
    let c = &protocol["control"][version];
    let s = |k: &str| -> &'static str {
        Box::leak(c[k].as_str().expect(k).to_owned().into_boxed_str())
    };
    IdeControl {
        path: s("path"),
        header: s("header"),
        token_env: s("tokenEnv"),
    }
}

#[test]
fn the_kit_registers_theia_and_vscode_and_theia_is_the_default() {
    let ids: Vec<&str> = runtimes().map(|r| r.id).collect();
    let unique: BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len(), "{ids:?}");
    assert_eq!(unique, BTreeSet::from(["theia", "vscode"]));
    let defaults: Vec<&str> = runtimes().filter(|r| r.default).map(|r| r.id).collect();
    assert_eq!(defaults, ["theia"]);
}

#[test]
fn every_runtime_speaks_a_protocol_version_and_names_its_token_for_adoption() {
    let protocol = protocol();
    let known = [control_of(&protocol, "v1"), control_of(&protocol, "v2")];
    for runtime in runtimes() {
        assert!(known.contains(&runtime.control), "{}", runtime.id);
        assert!(
            runtime
                .adopt_token_envs
                .contains(&runtime.control.token_env),
            "{}: adoption must read the token it launched with",
            runtime.id
        );
        for pair in runtime.launch_env {
            assert!(
                pair.contains('='),
                "{}: `{pair}` is not KEY=VALUE",
                runtime.id
            );
        }
    }
}

/// Today's IDE, as studio-session launched it before the port: its image,
/// its gate port and container, the v1 endpoint, and a v2 token read back
/// on adoption after the v1 one.
#[test]
fn theia_is_todays_ide_and_the_default() {
    let theia = runtime("theia");
    assert!(theia.default);
    assert_eq!(theia.label, "Theia");
    assert_eq!(
        theia.default_image,
        "ghcr.io/constructorfabric/studio-web/cf-studio-theia:edge"
    );
    assert_eq!(theia.container_port, 3003);
    assert_eq!(theia.container_name, "theia");
    assert!(theia.launch_env.is_empty());
    assert_eq!(theia.control, CONTROL_V1);
    assert_eq!(theia.control.path, "/internal/theia/v1");
    assert_eq!(theia.control.header, "X-CFS-Theia-Token");
    assert_eq!(theia.control.token_env, "STUDIO_THEIA_S2S_TOKEN");
    assert_eq!(
        theia.adopt_token_envs,
        ["STUDIO_THEIA_S2S_TOKEN", "STUDIO_IDE_CONTROL_TOKEN"]
    );
    assert_eq!(theia.capability_names().len(), Capability::ALL.len());
}

#[test]
fn vscode_is_the_minimal_flavour_on_v2() {
    let vscode = runtime("vscode");
    assert!(!vscode.default);
    assert_eq!(vscode.label, "VS Code");
    assert_eq!(
        vscode.default_image,
        "ghcr.io/constructorfabric/studio-web/cf-studio-vscode:edge"
    );
    assert_eq!(vscode.container_port, 3003);
    assert_eq!(vscode.container_name, "vscode");
    assert_eq!(vscode.launch_env, ["STUDIO_IDE=vscode"]);
    assert_eq!(vscode.control, CONTROL_V2);
    assert_eq!(vscode.adopt_token_envs, ["STUDIO_IDE_CONTROL_TOKEN"]);
    for missing in [
        Capability::Operations,
        Capability::InstallKit,
        Capability::SharedSession,
        Capability::IdleReport,
        Capability::Desktop,
        Capability::FrameChannel,
    ] {
        assert!(!vscode.can(missing), "{}", missing.name());
    }
    assert_eq!(
        vscode.capability_names(),
        ["open_file", "open_document", "notify", "repositories"]
    );
}

#[test]
fn a_call_the_runtime_cannot_answer_is_a_sentence() {
    assert_eq!(
        runtime("vscode").cannot(Capability::InstallKit),
        "this IDE (VS Code) cannot install a kit"
    );
}
