use super::*;

fn list(e: &[&str]) -> Vec<String> {
    e.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn a_list_is_kept_trimmed_lower_cased_and_once() {
    assert_eq!(
        checked(list(&[
            " Claude-* ",
            "claude-*",
            "anthropic/claude-sonnet-4-5"
        ]))
        .unwrap(),
        list(&["claude-*", "anthropic/claude-sonnet-4-5"])
    );
    assert!(checked(Vec::new()).unwrap().is_empty());
}

#[test]
fn a_bad_entry_refuses_the_list() {
    for bad in [
        "",
        "gpt 4",
        "a/b/c",
        "/claude",
        "anthropic/",
        "*/claude",
        "cl*ude",
        "claude-**",
    ] {
        assert!(checked(list(&[bad])).is_err(), "{bad:?}");
    }
    assert!(checked(vec!["x".to_owned(); MAX_ENTRIES + 1]).is_err());
    assert!(checked(vec!["x".repeat(MAX_ENTRY + 1)]).is_err());
}

#[test]
fn an_entry_names_a_model_a_prefix_or_a_provider_s_models() {
    assert!(matches(
        "claude-sonnet-4-5",
        "anthropic",
        "Claude-Sonnet-4-5"
    ));
    assert!(!matches(
        "claude-sonnet-4-5",
        "anthropic",
        "claude-sonnet-4-5-x"
    ));
    assert!(matches("claude-*", "openai", "claude-opus"));
    assert!(!matches("claude-*", "openai", "gpt-5"));
    assert!(matches("anthropic/claude-*", "Anthropic", "claude-opus"));
    assert!(!matches(
        "anthropic/claude-*",
        "token-factory",
        "claude-opus"
    ));
    assert!(matches("token-factory/*", "token-factory", "anything"));
}

#[test]
fn the_company_narrows_and_never_widens() {
    let vendor = list(&["claude-*"]);
    let company = list(&["claude-sonnet-*", "gpt-*"]);
    let rule = ShareRule::of(Some(&vendor), Some(&company), &[]);
    assert!(rule.allows("anthropic", "claude-sonnet-4-5"));
    // On the company's list only: the vendor never allowed it.
    assert!(!rule.allows("openai", "gpt-5"));
    // On the vendor's only: the company took it away.
    assert!(!rule.allows("anthropic", "claude-opus"));
    // No narrowing: the vendor's list.
    assert!(ShareRule::of(Some(&vendor), None, &[]).allows("anthropic", "claude-opus"));
}

#[test]
fn a_share_without_a_list_takes_the_installation_s_default_and_none_is_nothing() {
    let default = default_from(Some("anthropic/claude-*, gpt 4o"));
    assert_eq!(default, list(&["anthropic/claude-*", "gpt", "4o"]));
    assert!(ShareRule::of(None, None, &default).allows("anthropic", "claude-opus"));
    assert!(!ShareRule::of(None, None, &default_from(None)).allows("anthropic", "claude-opus"));
    // A bad default entry is left out, so a typo narrows.
    assert_eq!(default_from(Some("cl*ude, claude-x")), list(&["claude-x"]));
    // An empty vendor list allows nothing, whatever the default.
    assert!(!ShareRule::of(Some(&Vec::new()), None, &default).allows("anthropic", "claude-opus"));
}
