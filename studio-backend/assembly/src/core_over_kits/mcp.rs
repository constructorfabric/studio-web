//! studio-mcp's `instructions` and the `inbox` tool's kinds, as the gears
//! this binary links register them: the core's tests see the core's own
//! only.

use cf_studio_backend::assembly_tests::declared::{inbox_tool_sources, mcp_instructions};

/// The gears' phrases compose the text the server said before they
/// registered them (ADR-0079 §4).
#[test]
fn the_instructions_are_the_gears_phrases_in_order() {
    assert_eq!(
        mcp_instructions(),
        "Constructor Studio: a project's domain model (what its documents say, \
`project_domain_model_*`), the requirements and capabilities its specifications state, the \
spec-quality detectors, and the Studio domain model (Studio's own types and objects, \
`domain_model_*` and `domain_type*`; not a project's). Every call acts as the \
person whose token this is, with exactly what they may do in the Studio portal. A project is \
named by `project_id`, the id in the portal's address of that project. Text you send is checked \
as you send it: nothing is read from your disk or your repository."
    );
}

/// Each kind of the `inbox` tool once, in the sources' order: the kits'
/// among the core's own (`git-space`, `run`). `download` is the IDE kit's
/// review of downloads out of its sessions (Glasshouse transfers).
#[test]
fn every_inbox_source_has_its_own_kind() {
    let kinds: Vec<&str> = inbox_tool_sources().iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        vec![
            "deploy",
            "review",
            "pull",
            "alert",
            "git-space",
            "run",
            "download"
        ]
    );
}
