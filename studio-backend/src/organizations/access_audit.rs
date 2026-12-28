//! The audit of an organization's access, and what a change takes away
//! (#1311).
//!
//! Every grant put or removed, every save of the access editor and every
//! organization a platform administrator onboards is a gated action
//! (ADR-0092 D5): written ahead of the change, and where the edition
//! guarantees the audit and the attempt is not kept, nothing changes. A
//! change that takes a grant away or replaces its role ends the sessions its
//! holder may still be in where it applied ([`narrowed_by`]): every project
//! for an organization grant, the project for a project grant.

use serde_json::Value;
use uuid::Uuid;

/// The gear these records belong to, as audit events name it.
pub const GEAR: &str = "studio-organizations";

pub const ACCESS_GRANT_SET: &str = "access_grant.set";
pub const ACCESS_GRANT_REMOVED: &str = "access_grant.removed";
pub const ACCESS_CONFIG_SAVED: &str = "access_config.saved";
pub const ORGANIZATION_ONBOARDED: &str = "organization.onboarded";
pub const ORGANIZATION_CREATED: &str = "organization.created";
pub const PROJECT_GRAPH_OFFBOARDED: &str = "project_graph.offboarded";

/// How an organization came to be, as `organization.created` says it.
pub const CREATED_OPEN: &str = "open";
pub const CREATED_APPROVED_REQUEST: &str = "approved_request";
pub const CREATED_ONBOARDING: &str = "onboarding";

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: ACCESS_GRANT_SET,
        gate: crate::audit::Gate::Gated,
        routes: &["PUT /studio-organizations/v1/access-grants"],
        detail: &[
            "subject_type",
            "scope_type",
            "scope_id",
            "role",
            "previous_role",
            "sessions_ended_own",
            "shared_sessions_cut_off",
        ],
        summary: "A person was given a role on an organization or one of its projects, or had it changed.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: ACCESS_GRANT_REMOVED,
        gate: crate::audit::Gate::Gated,
        routes: &["DELETE /studio-organizations/v1/access-grants"],
        detail: &[
            "subject_type",
            "scope_type",
            "scope_id",
            "removed",
            "sessions_ended_own",
            "shared_sessions_cut_off",
        ],
        summary: "A person's role on an organization or one of its projects was taken away.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: ACCESS_CONFIG_SAVED,
        gate: crate::audit::Gate::Gated,
        routes: &["PUT /studio-organizations/v1/access-config"],
        detail: &["model", "grants", "narrowed", "sessions_ended_own", "shared_sessions_cut_off"],
        summary: "An organization's access model, roles and grants were saved from the editor.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: ORGANIZATION_ONBOARDED,
        gate: crate::audit::Gate::Gated,
        routes: &["POST /studio-organizations/v1/organization-onboardings"],
        detail: &["organization_id", "access_model", "invitation_id"],
        summary: "A platform administrator created an organization for somebody else and invited its first owner.",
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: PROJECT_GRAPH_OFFBOARDED,
        gate: crate::audit::Gate::Noted,
        routes: &[
            "DELETE /studio-organizations/v1/projects",
            "DELETE /studio-organizations/v1/workspaces",
            "DELETE /studio-organizations/v1/organizations/{org_id}",
        ],
        detail: &["complete", "nodes", "edges", "types", "rows", "failed_steps"],
        summary: "A deleted project's knowledge graph was handed to graph-storage to remove: what it had removed so far, as counts. Failed when graph-storage could not be asked; deleting the project again finishes it.",
    }
}

fn text<'a>(grant: &'a Value, key: &str) -> Option<&'a str> {
    grant.get(key).and_then(Value::as_str)
}

/// Who loses what between two documents: each member grant of `prior` (not
/// an owner's, which follows the membership) that `next` does not hold with
/// the same role on the same scope, as its subject and the project it was
/// on (`None` for the whole organization).
pub fn narrowed_by(prior: &Value, next: &Value) -> Vec<(String, Option<Uuid>)> {
    let empty = Vec::new();
    let before = prior
        .get("grants")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let after = next
        .get("grants")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let same = |a: &Value, b: &Value| {
        ["subjectType", "subjectId", "scopeType", "roleKey"]
            .iter()
            .all(|k| text(a, k) == text(b, k))
            && (text(a, "scopeType") == Some("org") || text(a, "scopeId") == text(b, "scopeId"))
    };
    let mut out: Vec<(String, Option<Uuid>)> = Vec::new();
    for grant in before {
        if text(grant, "subjectType") != Some("member")
            || text(grant, "roleKey") == Some(crate::access_config::ROLE_OWNER)
            || after.iter().any(|g| same(grant, g))
        {
            continue;
        }
        let Some(subject) = text(grant, "subjectId") else {
            continue;
        };
        let project = match text(grant, "scopeType") {
            Some("project") => {
                text(grant, "scopeId").and_then(|id| Uuid::parse_str(id.trim()).ok())
            }
            _ => None,
        };
        let entry = (subject.to_owned(), project);
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const P: &str = "6f1d3b4e-1111-4c5d-9e8f-000000000001";

    #[test]
    fn a_removed_or_changed_grant_narrows_and_an_added_one_does_not() {
        let prior = json!({ "grants": [
            { "subjectType": "member", "subjectId": "ada", "roleKey": "editor", "scopeType": "project", "scopeId": P },
            { "subjectType": "member", "subjectId": "bob", "roleKey": "editor", "scopeType": "org" },
            { "subjectType": "member", "subjectId": "own", "roleKey": "owner", "scopeType": "org" },
            { "subjectType": "member", "subjectId": "cy", "roleKey": "viewer", "scopeType": "org" }
        ]});
        let next = json!({ "grants": [
            { "subjectType": "member", "subjectId": "bob", "roleKey": "viewer", "scopeType": "org" },
            { "subjectType": "member", "subjectId": "cy", "roleKey": "viewer", "scopeType": "org" },
            { "subjectType": "member", "subjectId": "dee", "roleKey": "editor", "scopeType": "org" }
        ]});
        assert_eq!(
            narrowed_by(&prior, &next),
            vec![
                ("ada".to_owned(), Some(Uuid::parse_str(P).unwrap())),
                ("bob".to_owned(), None)
            ]
        );
    }
}

inventory::submit! {
    crate::audit::AuditAction {
        gear: GEAR,
        action: ORGANIZATION_CREATED,
        gate: crate::audit::Gate::Gated,
        routes: &[
            "POST /studio-organizations/v1/organizations",
            "POST /studio-organizations/v1/organization-requests/{id}/decision",
            "POST /studio-organizations/v1/organization-onboardings",
        ],
        detail: &[
            "mode",
            "organization_id",
            "resumed",
            "requested_by",
            "vendor_organization_id",
        ],
        summary: "An organization was created: by its owner where creation is open, by a platform administrator approving a request, or by an onboarding. Kept in the new organization's trail, the caller its actor.",
    }
}
