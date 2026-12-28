use std::collections::BTreeMap;

use super::{DEFAULT_GATEWAY_URL, FunctionGears, gear_url, parse};
use crate::kit_gears_host::Host;

fn on(gateway_proxy: bool) -> Host {
    Host::On {
        listen: "0.0.0.0:50051".parse().unwrap(),
        platform_namespaces: vec!["studio".into(), "studio-kits".into()],
        gateway_proxy,
    }
}

fn pairs(list: &[(&str, &str)]) -> BTreeMap<String, String> {
    list.iter()
        .map(|(k, g)| ((*k).to_owned(), (*g).to_owned()))
        .collect()
}

#[test]
fn blank_is_every_function_in_process() {
    assert!(parse("").unwrap().is_empty());
    assert!(parse(" , ").unwrap().is_empty());
    let none = FunctionGears::default();
    assert_eq!(none.gear_of("fx-phases"), None);
    // Nothing to route: the host may be off.
    none.check(&[], &Host::Off).unwrap();
}

#[test]
fn pairs_read_and_each_kit_once() {
    assert_eq!(
        parse("fx-phases=kit-fx-phases, fx-notes = kit-fx-notes-api").unwrap(),
        pairs(&[
            ("fx-notes", "kit-fx-notes-api"),
            ("fx-phases", "kit-fx-phases")
        ])
    );
    assert!(parse("fx-phases").is_err());
    assert!(parse("fx-phases=").is_err());
    assert!(parse("=kit-fx-phases").is_err());
    let twice = parse("fx-phases=kit-fx-phases,fx-phases=kit-fx-phases-b").unwrap_err();
    assert!(twice.contains("twice"), "{twice}");
}

#[test]
fn a_pair_is_served_only_for_a_linked_function_its_own_gear_and_a_proxying_host() {
    let gears = FunctionGears::new(
        pairs(&[("fx-phases", "kit-fx-phases-phase")]),
        DEFAULT_GATEWAY_URL,
    );
    gears.check(&["fx-phases"], &on(true)).unwrap();
    assert_eq!(gears.gear_of("fx-phases"), Some("kit-fx-phases-phase"));

    let unlinked = gears.check(&["fx-notes"], &on(true)).unwrap_err();
    assert!(
        unlinked.to_string().contains("links no function"),
        "{unlinked}"
    );

    let off = gears.check(&["fx-phases"], &Host::Off).unwrap_err();
    assert!(off.to_string().contains("host profile is off"), "{off}");
    let no_proxy = gears.check(&["fx-phases"], &on(false)).unwrap_err();
    assert!(no_proxy.to_string().contains("gateway_proxy"), "{no_proxy}");

    // Another kit's name is refused: a gear's name is its identity.
    let other = FunctionGears::new(pairs(&[("fx-phases", "kit-fx-notes")]), DEFAULT_GATEWAY_URL);
    assert!(other.check(&["fx-phases"], &on(true)).is_err());

    let bad_url = FunctionGears::new(
        pairs(&[("fx-phases", "kit-fx-phases")]),
        "127.0.0.1:8090/cf",
    );
    assert!(bad_url.check(&["fx-phases"], &on(true)).is_err());
    for broken in ["http://[broken", "ftp://backend:8090/cf", "http://:8090/cf"] {
        let gears = FunctionGears::new(pairs(&[("fx-phases", "kit-fx-phases")]), broken);
        assert!(gears.check(&["fx-phases"], &on(true)).is_err(), "{broken}");
    }
    // An unused address does not block an in-process deployment.
    FunctionGears::new(BTreeMap::new(), "http://[broken")
        .check(&[], &Host::Off)
        .unwrap();
}

#[test]
fn a_request_goes_under_the_gears_own_name_with_its_query() {
    let gateway = "http://127.0.0.1:8090/cf";
    assert_eq!(
        gear_url(
            gateway,
            "kit-fx-phases",
            "/studio-kits/v1/project-phase",
            Some("project_id=p1")
        )
        .as_deref(),
        Some("http://127.0.0.1:8090/cf/kit-fx-phases/v1/project-phase?project_id=p1")
    );
    // Behind the gateway's prefix, as the router may see it.
    assert_eq!(
        gear_url(gateway, "kit-fx-phases", "/cf/studio-kits/v1/a/b", None).as_deref(),
        Some("http://127.0.0.1:8090/cf/kit-fx-phases/v1/a/b")
    );
    assert_eq!(
        gear_url(gateway, "kit-fx-phases", "/studio-kits/v1/a", Some("")).as_deref(),
        Some("http://127.0.0.1:8090/cf/kit-fx-phases/v1/a")
    );
    assert_eq!(
        gear_url(gateway, "kit-fx-phases", "/studio-tasks/v1/a", None),
        None
    );
    assert_eq!(
        gear_url(gateway, "kit-fx-phases", "/studio-kits/v1/", None),
        None
    );
}

#[test]
fn the_gateway_url_loses_its_trailing_slash() {
    let gears = FunctionGears::new(BTreeMap::new(), " http://backend:8090/cf/ ");
    assert_eq!(gears.gateway_url(), "http://backend:8090/cf");
}
