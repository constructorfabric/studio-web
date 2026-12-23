//! ADR-0097. Submit principal kinds and conditions with inventory::submit!.
//! A principal declaration never authenticates a caller. Only the server does.
use serde_json::Value;
pub struct PrincipalKind(pub &'static str);
pub struct MergeFacts<'a> {
    pub pull: &'a Value,
    pub merger: Option<&'a str>,
}
/// Return None on invalid configuration or missing evidence. This refuses
/// the entire decision, including when evaluating a deny rule.
pub struct MergeCondition {
    pub name: &'static str,
    pub matches: fn(&Value, &MergeFacts<'_>) -> Option<bool>,
}
inventory::collect!(PrincipalKind);
inventory::collect!(MergeCondition);
