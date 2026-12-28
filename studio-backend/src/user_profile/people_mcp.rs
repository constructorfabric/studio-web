//! An organization's people as MCP tools (`crate::mcp`, #1311): who is in
//! it and what they reach, inviting and withdrawing, a person's role and
//! standing, and the invited person's acceptance; and the platform's
//! administrators, granted and revoked inside Studio (ADR-0018 Amendment 1). Each sends the portal's
//! request as the caller, so an agent may what the person may.

use serde_json::json;

use crate::mcp::sdk::{Effect, Run, Tool, object};

fn org() -> serde_json::Value {
    json!({ "type": "string", "format": "uuid", "description": "The organization." })
}

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "organization_access",
            description: "Who reaches what in an organization (#1311): each member with their \
                role and standing and, per project, the role their grants give them there, how \
                (`organization`, `project`, `membership`, `model`, `none`) and whether they may \
                open its IDE sessions; and the invitations not yet accepted. On the `tenant` \
                model every active member reaches every project; on `roles` grants decide. \
                Change it with `organization_access_grant_set` / `_remove`, or a person's role \
                and standing with `organization_member_set`.",
            input_schema: || object(json!({ "organization_id": org() }), &["organization_id"]),
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-user/v1/organization-access"),
        },
        Tool {
            name: "organization_members",
            description: "An organization's members, active and suspended: role, how they \
                joined, name and e-mail where the profile is readable.",
            input_schema: || object(json!({ "org_id": org() }), &["org_id"]),
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-user/v1/organizations/{org_id}/members"),
        },
        Tool {
            name: "organization_invite",
            description: "Invite somebody into an organization by e-mail, as `member` or \
                `admin` (`owner` only from a platform administrator, for a first owner). \
                Answers the invitation and its one-time `token`, never shown again: hand it to \
                the person, who accepts it signed in with that address verified \
                (`invitation_accept`); it expires in 14 days. On the `roles` model a member \
                reaches no project until granted one (`organization_access_grant_set`). \
                Audited. Ask your person first.",
            input_schema: || {
                object(
                    json!({
                        "org_id": org(),
                        "email": { "type": "string", "format": "email" },
                        "role": { "type": "string", "enum": ["member", "admin", "owner"] }
                    }),
                    &["org_id", "email", "role"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-user/v1/organizations/{org_id}/invitations",
                query: &[],
            },
        },
        Tool {
            name: "organization_invitations",
            description: "An organization's invitations, accepted or not; never their tokens.",
            input_schema: || object(json!({ "org_id": org() }), &["org_id"]),
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-user/v1/organizations/{org_id}/invitations"),
        },
        Tool {
            name: "organization_invitation_revoke",
            description: "Withdraw an invitation nobody accepted yet; its token stops working. \
                Audited.",
            input_schema: || {
                object(
                    json!({ "org_id": org(), "invitation_id": { "type": "string" } }),
                    &["org_id", "invitation_id"],
                )
            },
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-user/v1/organizations/{org_id}/invitations/{invitation_id}"),
        },
        Tool {
            name: "organization_member_set",
            description: "Set a person's role in an organization (`owner`, `admin`, `member`) or \
                suspend them (`status: suspended`) or take them back (`active`). A suspension \
                or a lower role ends their own running IDE sessions in the organization's \
                projects and disconnects them from the shared ones there (#1311). Refused where it would leave the \
                organization with no owner who can act. Audited. Ask your person first.",
            input_schema: || {
                object(
                    json!({
                        "org_id": org(),
                        "user_id": { "type": "string" },
                        "role": { "type": "string", "enum": ["owner", "admin", "member"] },
                        "status": { "type": "string", "enum": ["active", "suspended"] }
                    }),
                    &["org_id", "user_id", "role"],
                )
            },
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Put {
                path: "/studio-user/v1/users/{user_id}/memberships/{org_id}",
                query: &[],
            },
        },
        Tool {
            name: "organization_member_remove",
            description: "Remove a person from an organization: the membership, its role, their \
                personal connections there; their own running IDE sessions in its projects \
                end, and they are disconnected from the shared ones there (#1311). Their other organizations are untouched. \
                Audited. Ask your person first.",
            input_schema: || {
                object(
                    json!({ "org_id": org(), "user_id": { "type": "string" } }),
                    &["org_id", "user_id"],
                )
            },
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-user/v1/users/{user_id}/memberships/{org_id}"),
        },
        Tool {
            name: "platform_admins_list",
            description: "The platform administrators: each person with their name, e-mail, \
                sign-in subjects and `source` — `installation` (named in the installation's \
                configuration and made one again at every start, so not revocable here) or \
                `granted` (made one inside Studio, with who granted it and when). For a \
                platform administrator.",
            input_schema: || object(json!({}), &[]),
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-user/v1/platform/administrators"),
        },
        Tool {
            name: "platform_admin_grant",
            description: "Make a person a platform administrator, named by exactly one of \
                `person_id`, `subject` (a user of Studio's identity provider, as \
                `GET /studio-identity/v1/users` lists them) or `email` (an address the identity \
                provider verified for somebody who has signed in at least once). They can then \
                do everything on the platform. For a platform administrator. Audited. Ask your \
                person first.",
            input_schema: || {
                object(
                    json!({
                        "person_id": { "type": "string" },
                        "subject": { "type": "string" },
                        "email": { "type": "string", "format": "email" }
                    }),
                    &[],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-user/v1/platform/administrators",
                query: &[],
            },
        },
        Tool {
            name: "platform_admin_revoke",
            description: "Stop a person being a platform administrator. Refused for one the \
                installation's configuration names (`PLATFORM_ADMIN_FROM_INSTALLATION`: take \
                them out of the configuration, restart, then revoke) and for the last one (`LAST_PLATFORM_ADMIN`), you \
                included. For a platform administrator. Audited. Ask your person first.",
            input_schema: || object(json!({ "person_id": { "type": "string" } }), &["person_id"]),
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-user/v1/platform/administrators/{person_id}"),
        },
        Tool {
            name: "me_invitations",
            description: "The invitations waiting for you: those to an address your identity \
                provider verified for you.",
            input_schema: || object(json!({}), &[]),
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-user/v1/me/invitations"),
        },
        Tool {
            name: "invitation_accept",
            description: "Accept an invitation and join its organization: by the `token` you \
                were handed, or by the `invitation_id` `me_invitations` lists (one of the \
                two). Only for an address your identity provider verified. An owner's \
                invitation makes you the organization's owner. Audited.",
            input_schema: || {
                object(
                    json!({
                        "token": { "type": "string" },
                        "invitation_id": { "type": "string" }
                    }),
                    &[],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-user/v1/me/invitations/accept",
                query: &[],
            },
        },
    ]
}
