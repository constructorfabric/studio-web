# Onboarding a company

How the vendor's administrator brings a company into a Glasshouse
installation: creating its organization with a first owner, inviting its
developers, and granting, changing or revoking each person's access to the
projects shared with it. Issue #1311 (Glasshouse workstream 4). ADR-0051
covers the other direction, a person asking for an organization.

The vendor's administrator is a platform administrator of the installation,
or an administrator of the vendor's own organization when it is flagged a
vendor (`PUT /studio-organizations/v1/vendor`, a platform administrator's
call): such an organization's holders of `organization.onboard` onboard its
customers' organizations themselves. Every step is a REST route of the core, the portal's screens call it, and an
agent calls the same route through Studio's MCP server ([mcp.md](../mcp.md),
"An organization's people").

## The flow

| Step | Portal | MCP tool | Route |
|---|---|---|---|
| 1. Create the company's organization and invite its first owner | Admin › Organizations › New, with the first owner's e-mail | `organization_onboard` | `POST /studio-organizations/v1/organization-onboardings` |
| 2. The first owner accepts | the invitation waits for them when they sign in | `me_invitations`, `invitation_accept` | `POST /studio-user/v1/me/invitations/accept` |
| 3. Invite the developers | Admin › People (or Organization › People) › Invite | `organization_invite` | `POST /studio-user/v1/organizations/{org_id}/invitations` |
| 4. Share the vendor's project with the company, and the company accepts | the project's Shared with tab; the company's invitation block | `project_share_project`, `project_share_accept` | the vendor-code kit's routes (ADR-0086) |
| 5. See who reaches what | Organization › People (matrix), Admin › Access | `organization_access` | `GET /studio-user/v1/organization-access?organization_id=` |
| 6. Grant or change a person's access to a project | Admin › Access (grants), Project › Team | `organization_access_grant_set` | `PUT /studio-organizations/v1/access-grants` |
| 7. Revoke it | the same screens | `organization_access_grant_remove`, `organization_member_set` (suspend), `organization_member_remove` | `DELETE /studio-organizations/v1/access-grants`, `PUT`/`DELETE /studio-user/v1/users/{user_id}/memberships/{org_id}` |

### 1. The organization and its first owner

`organization-onboardings` is a platform administrator's, and a vendor
organization's holder of `organization.onboard` (below), whatever the
installation's `organizations.selfService` says (`off` is the usual setting
for Glasshouse). It creates the organization under the platform root, puts it
on the `roles` access model (the default; `access_model: tenant` keeps the
model where every member reaches every project) with the default role ladder,
and invites `first_owner_email` as its owner. The caller gets no membership.

The first owner is appointed by a platform administrator, as ADR-0011 §4 has
it, but by address, because the person has usually never signed in yet: an
invitation carrying the role `owner`, which only a platform administrator may
send. It is accepted like any invitation, only by a person whose identity
provider verified that address, once, within 14 days; accepting it records
the owner membership and the owner grant. Once the organization has an active
owner, a first owner's invitation is refused.

The token comes back once. The portal shows it with a Copy button until the
administrator closes the card. A failure after the organization exists names
it; a platform administrator calling again with its `organization_id`
finishes the onboarding.

#### By the vendor organization's administrator

With `vendor_organization_id` naming an organization flagged a vendor, the
caller needs `organization.onboard` there: a core privilege the seeded ladder
gives the `admin` role (the owner holds every privilege). An organization
seeded before this privilege existed keeps its ladder, so there its owner
holds it until the owner adds it to a role. Elsewhere the privilege does
nothing. The route answers 403 `VENDOR_ONBOARD_REQUIRED` to anybody else.

What the vendor's administrator gets from it, exactly:

- the organization created (as Studio: the tenant and its access model are
  written by the core, not as the caller), and its id;
- the first owner's invitation, sent with the caller as its inviter, and its
  one-time token in the answer;
- the event in both organizations' audit trails (`organization.onboarded`,
  with `vendor_organization_id`), and `invitation.sent` in the new one.

Nothing else: no membership, no grant, no role in the new organization, so
no reading of its people, projects or settings, and no withdrawing of the
invitation they sent. The first owner's invitation is refused once the
organization has anybody in it. A vendor's administrator does not resume:
naming an organization that exists is refused, because otherwise one could
invite an owner into any organization left without one; a half-made
organization is finished by a platform administrator.

The owner is the company's administrator: it accepts the vendor's shares into
its organization (ADR-0086) and manages its people. The vendor's
administrator keeps its platform rights over the organization (it is
managed, not self-managed).

### 3. Developers

An invitation names `member` or `admin`. On the `roles` model a member
reaches no project until it is granted one: membership is not access
(ADR-0019). An `admin` membership carries the admin role's privileges on the
whole organization.

### 5. Who reaches what

`GET /studio-user/v1/organization-access?organization_id=` answers each member with
their role and standing and, for each project of the organization, the role
their grants give them there, how (`organization`: a grant on the whole
organization; `project`: a grant on this project; `membership`: the role an
`admin` or `owner` membership carries; `model`: every member, on the `tenant`
model; `none`), and whether they may open the project's IDE sessions
(`session.open`). The invitations not yet accepted come with it. It needs
`people.view` or a platform administrator. The projects a vendor shared are
the company's projects linked to accepted shares (`project_share_invitations`
lists them with `linked_project_id`).

### 6. Granting and changing

A grant gives a person one role (`editor`, `viewer`, `admin`, or a role the
organization defined) on the whole organization or on one project. `editor`
and up carry `session.open`. On the `roles` model a session of a project
opens, and a running shared session is handed out, only to a person who holds
`session.open` there (studio-session asks `OrgAuthority::may_use_in_project`
before it reuses or launches). On the `tenant` model every member may, as
before.

## Revoking, and running sessions

A session keeps working on its gate token, whatever the person's access says
afterwards, and the IDE's WebSocket stays open. So a change that takes access
away reaches running sessions at once: the person's own sessions end, and
from a shared session only that person is disconnected.

| Change | Sessions reached |
|---|---|
| A grant removed (`DELETE access-grants`) | where the grant applied (that project, or every project of the organization for an organization grant): the person's own sessions end; they are cut off the shared ones |
| A grant's role replaced by another (`PUT access-grants` over an existing grant) | the same |
| The access editor saved (`PUT access-config`) | for each person whose grant was removed or changed, the same |
| A membership suspended, or given a lower role (`PUT memberships`) | in every project of the organization: the person's own sessions end; they are cut off the shared ones |
| A membership ended: removed, or the person left (`DELETE memberships`) | the same |

A shared session (one for the project's people) has one gate token, held by
everybody it was handed to, so the IDE proxy tells its people apart itself
(`studio_session/persons.rs`). The session's URL, as an authenticated read
hands it to a person holding `session.open` in the project, carries a person
ticket (`studio_person`: the person's id under an HMAC keyed by the session's
gate token); the proxy keeps it in an HttpOnly cookie of its own and serves a
shared session only to a request carrying a good one (403
`PERSON_TICKET_REQUIRED`). Each open WebSocket is kept under its person.
Cutting a person off closes their WebSockets and refuses their ticket on that
session (403 `PERSON_CUT_OFF`), while the others keep working; every
WebSocket upgrade also asks again whether the person reaches the project and
holds `session.open` there, so a reconnect after a backend restart is refused
too. Handing the person a new URL, after their access is given back, admits
them again. A one-person session (a runtime that runs one per person, such as
the VM sessions) ends for its owner.

Granting access, or a higher role, ends nothing. A team grant is not
resolved to people, so changing one ends no sessions; the organization's
access editor does not write team grants. Where sessions do not run (no
studio-session), nothing is ended and nothing is refused. Ending a session
that fails is logged; the change itself stands.

A revoked person's other reach ends on their next request: the PDP reads
memberships and grants per request (ADR-0019).

## The audit

Every step is a gated action (ADR-0092 D5): its attempt is written before the
change, and where the edition guarantees the audit (Glasshouse does) and the
attempt is not kept, nothing changes and the route answers 503
`AUDIT_UNAVAILABLE`. The detail names ids, roles and counts, never an address
or a name.

| Action | Gear | Written by |
|---|---|---|
| `organization.onboarded` | studio-organizations | `POST organization-onboardings`; on a vendor organization's onboarding, in its trail too |
| `organization.created` | studio-organizations | every creation, in the new organization's trail with the caller as actor: `POST organizations` (mode `open`), an approved request (`approved_request`), `POST organization-onboardings` (`onboarding`) |
| `invitation.sent` | studio-user | `POST .../invitations`, and the first owner's invitation |
| `invitation.withdrawn` | studio-user | `DELETE .../invitations/{invitation_id}` |
| `invitation.accepted` | studio-user | `POST /me/invitations/accept` |
| `membership.set` | studio-user | `PUT .../memberships/{org_id}`, with the sessions it ended |
| `membership.ended` | studio-user | `DELETE .../memberships/{org_id}`, `DELETE /me/memberships/{org_id}`, with the sessions it ended |
| `access_grant.set` | studio-organizations | `PUT access-grants`, with the previous role and the sessions it ended |
| `access_grant.removed` | studio-organizations | `DELETE access-grants`, with the sessions it ended |
| `access_config.saved` | studio-organizations | `PUT access-config`, with how many grants it narrowed and the sessions it ended |

The vendor's side of a share (invited, accepted, revoked, the model lists) is
the vendor-code kit's own audit (ADR-0086).

## Code

- `studio-backend/src/organizations/service.rs` (`onboard`),
  `organizations/rest.rs` (the onboarding route, the audited grant routes),
  `organizations/access_audit.rs` (the actions, `narrowed_by`),
  `organizations/mcp.rs`.
- `studio-backend/src/user_profile/people_access.rs` (the audit of
  invitations and memberships, the first owner's invitation, ending sessions,
  the access view), `user_profile/invitations.rs` (`validate_role_for`),
  `user_profile/rest.rs`, `user_profile/people_mcp.rs`.
- `studio-backend/src/studio_session/service.rs` (`end_reached_by`, the
  `session.open` check, `person_ticket`, `person_may_connect`),
  `studio_session/persons.rs` (tickets, the per-person connection registry),
  `studio_session/proxy.rs` (the check on each request), `studio_session/sdk.rs`
  (`ProjectSessionsClientV1::end_sessions_reached_by`).
- `studio-backend/crates/studio-kit-ports/src/org.rs`
  (`OrgAuthority::may_use_in_project`).
- The portal: `studio-frontend/src-app/mfe_packages/admin-mfe/src/screens/admin/OrganizationsSection.tsx`
  (the first owner's address on New).

## Not yet

- The proxy refuses a cut-off person's HTTP requests and new WebSockets,
  and closes their open WebSockets; a request already in flight finishes. A
  shared session the browser opens directly, not through the proxy (a Docker
  session's loopback port, a development setup), is not reached: nobody is
  cut off it.
- Who is cut off is kept in the backend's memory (one replica while sessions
  are on); after a restart only the check on each WebSocket upgrade refuses
  the person, while their plain HTTP requests (static assets) pass until the
  IDE's socket is refused.
- A browser that opened a shared session before this change carries no
  ticket: its next request is refused, and reopening the IDE from Studio
  hands it one.
- The portal has no screen for a vendor organization's administrator to
  onboard (the admin screen is a platform administrator's); REST and MCP have
  it.
- The access view lists every project of the organization; it does not mark
  which came from a share (the vendor-code kit knows, `project_share_invitations`).
