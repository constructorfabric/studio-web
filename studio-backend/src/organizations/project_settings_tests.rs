//! A project's settings: what a change may ask for, and that writing one
//! keeps every other field of the project's configuration.

use super::*;

fn change(
    name: Option<&str>,
    description: Option<&str>,
    icon: Option<(&str, &str)>,
) -> SettingsChange {
    SettingsChange {
        name: name.map(str::to_owned),
        description: description.map(str::to_owned),
        icon: icon.map(|(g, c)| (g.to_owned(), c.to_owned())),
    }
}

#[test]
fn a_change_is_trimmed_and_checked() {
    let ok = checked(change(
        Some("  Sample project "),
        Some(" What it is for. "),
        Some(("rocket", "blue")),
    ))
    .unwrap();
    assert_eq!(ok.name.as_deref(), Some("Sample project"));
    assert_eq!(ok.description.as_deref(), Some("What it is for."));
    assert_eq!(ok.icon, Some(("rocket".to_owned(), "blue".to_owned())));

    assert!(
        checked(change(Some("   "), None, None))
            .unwrap_err()
            .contains("name")
    );
    let long = "x".repeat(MAX_DESCRIPTION_CHARS + 1);
    assert!(
        checked(change(None, Some(&long), None))
            .unwrap_err()
            .contains("description")
    );
    assert!(
        checked(change(None, None, Some(("unicorn", "blue"))))
            .unwrap_err()
            .contains("icon_glyph")
    );
    assert!(
        checked(change(None, None, Some(("rocket", "#ff0000"))))
            .unwrap_err()
            .contains("icon_color")
    );
    // Both halves empty clears the icon; one half alone is no icon.
    assert_eq!(
        checked(change(None, None, Some(("", "")))).unwrap().icon,
        Some((String::new(), String::new()))
    );
    assert!(checked(change(None, None, Some(("rocket", "")))).is_err());
}

#[test]
fn writing_a_change_keeps_every_other_field() {
    let config = json!({
        "sources": [{"clone_url": "https://git.example.test/sample/api.git"}],
        "status": "active",
        "brief": "old"
    });
    let next = with_change(&config, &change(None, Some("new"), Some(("box", "green")))).unwrap();
    assert_eq!(next["brief"], "new");
    assert_eq!(next["icon"], json!({"glyph": "box", "color": "green"}));
    assert_eq!(next["sources"], config["sources"]);
    assert_eq!(next["status"], "active");

    let cleared = with_change(&next, &change(None, Some(""), Some(("", "")))).unwrap();
    assert!(cleared.get("brief").is_none());
    assert!(cleared.get("icon").is_none());
    assert_eq!(cleared["status"], "active");
}

#[test]
fn nothing_is_written_when_nothing_changes() {
    let config = json!({ "brief": "same", "icon": {"glyph": "box", "color": "green"} });
    assert_eq!(
        with_change(&config, &change(None, Some("same"), Some(("box", "green")))),
        None
    );
    assert_eq!(
        with_change(&config, &change(Some("renamed"), None, None)),
        None
    );
    // A project with no configuration yet, cleared: still nothing to write.
    assert_eq!(with_change(&json!({}), &change(None, Some(""), None)), None);
}

#[test]
fn the_settings_read_from_the_configuration() {
    let config =
        json!({ "brief": "  For the sample team ", "icon": {"glyph": "code", "color": "amber"} });
    assert_eq!(
        from_config(Some(&config)),
        (
            Some("For the sample team".to_owned()),
            Some(("code".to_owned(), "amber".to_owned()))
        )
    );
    assert_eq!(from_config(None), (None, None));
    assert_eq!(
        from_config(Some(&json!({"icon": {"glyph": "code"}}))),
        (None, None)
    );
}
