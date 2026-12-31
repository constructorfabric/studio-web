//! The engine names nothing of Studio, so it can run linked into the backend
//! or in a kit gear beside it.

#[test]
fn the_engine_depends_on_no_gear_and_no_studio_crate() {
    let manifest = include_str!("../Cargo.toml");
    let dependencies = manifest
        .split("[dependencies]")
        .nth(1)
        .expect("a [dependencies] table");
    let named: Vec<&str> = dependencies
        .lines()
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('=').map(|(name, _)| name.trim()))
        .collect();
    assert!(!named.is_empty());
    for name in named {
        let studio = ["cf-", "studio-", "constructor-"]
            .iter()
            .any(|p| name.starts_with(p));
        assert!(
            !studio,
            "{name} ties the engine to Studio; give it through a trait"
        );
    }
}
