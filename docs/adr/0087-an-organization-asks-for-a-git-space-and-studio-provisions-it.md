---
type: adr
status: proposed
date: 2026-12-15
---

# ADR-0087: An organization asks for a Git space in the installation Git, and Studio provisions it once a platform administrator approves

**ID**: `cpt-studio-adr-git-space`

Status: **proposed** · Date: 2026-12-15 · Builds on ADR-0079 (the core knows no kit), the connector design (`docs/design/studio-connector.md`, `cpt-studio-constraint-connector-own-connections`) and the Glasshouse plan (`docs/glasshouse-plan.md`, "Decision: Studio does not host Git")

## Context and Problem Statement

A Glasshouse installation runs its own Git (Gitea) beside Studio. Sessions
and an organization's own builds clone only through a connection the
organization holds itself: a connection held at the platform's root is not
the organization's to use (`connectors::ownership`). So every company
organization needed, by hand, a Gitea organization, a bot user, a token and an
organization-level Studio connection (`docs/glasshouse/learn-demo.md`, the
Operator row). That work is repeated per company and easy to get wrong
(scopes, team rights, which organization the token reaches).

The installation Git itself was a connection the operator typed into
Platform › Connections, with a token pasted from Gitea.

## Decision Outcome

### 1. The installation Git comes from the deployment's Secret

The chart's `backend.installationGit` names a Secret (`url`, `token`,
optionally `username`/`password` of a Gitea site administrator, `admin_token`,
`org`). At every start the backend upserts **one** platform connection,
"Installation Git", with a fixed id, from those values; the token is verified
against Gitea and kept in credstore like any connection's. A hash of the
values (never a value) is kept, so an unchanged Secret changes nothing and a
changed one replaces the token and the address. The address passes
`url_guard` as a typed one does; nothing is relaxed for it.

Where no Secret is given, a platform administrator may pick a root Gitea
connection as the installation Git in Admin (`PUT /git-space-settings`). A
seeded one cannot be replaced from Admin.

### 2. Provisioning uses an admin-scoped token of its own

Making users, organizations and teams needs Gitea's admin API, so
`write:admin`. The connection's token (repositories and organizations, not
admin) does not carry it and should not: it is what the vendor snapshots and
the root's own reads use. So provisioning has a token of its own,
**`studio-provisioner`**, kept in credstore at the root
(`studio-installation-git-provisioner`):

- given as `admin_token` in the Secret, it is used as it is;
- otherwise Studio signs in to Gitea **once at start** with the administrator's
  user name and password (basic auth: Gitea makes access tokens only for a
  caller signed in as the user, `reqBasicOrRevProxyAuth` on
  `/users/{username}/tokens`, and an admin token with `Sudo` is refused there)
  and makes the token, replacing one of that name. It is made again only when
  the Secret's values change or the kept token is gone.

The password is never stored by Studio: it stays in the Secret. We chose
minting over "use the password on every provisioning" so that the password is
used once per Secret change, and over "only accept an admin token" so that an
installation whose infrastructure creates only the admin user needs nothing
more.

### 3. A Git space is requested and approved

- An organization's **owner** asks (Organization › Settings › Connections,
  "Request a Git space", shown only while the platform has an installation Git
  and the organization holds no connection to it), or calls
  `git_space_request`.
- The request waits for a **platform administrator**: Admin › Git spaces
  (its own tab since Amendment 1) lists every organization and its request with Approve and Reject (a reason required), and a
  pending one is an item of the administrator's Inbox (the shell's own source
  `git-space-requests`, and `git-space` items of the MCP `inbox` tool).
- A platform setting **approve automatically** (default off) approves at once.
- The organization sees its request's state: pending, provisioning, ready,
  failed (with the reason), rejected (with the reason; it may ask again).

### 4. What Studio makes, through Gitea's API

1. A **private Gitea organization** named after the Studio organization (its
   name as a slug), marked in its description with the Studio organization's
   id.
2. A **restricted service user** (`<org>-studio`), private, never asked to
   change its password, marked in its full name the same way.
3. A **team** in that organization with write on all of its repositories that
   may create repositories, and the user in it. The user is a member of
   nothing else, and not an owner.
4. A **token** of that user's, scopes `write:repository`, `write:organization`
   and `read:user`, made as the user with a one-time password that is never
   kept. `write:organization` and not `read:organization`: Gitea checks the
   organization category on `POST /orgs/{org}/repos`, which a vendor snapshot
   needs to make the company's repository; the user, not being an owner,
   still cannot change the organization's settings or teams.
5. The organization's **organization-level Gitea connection** ("Git space"),
   at the installation Git's address, its token in credstore, available to
   everyone in the organization.

Provisioning is a `connector.git_space_provision` run of studio-tasks
(durable, retried on Gitea or network failures, not on refusals). Each step is
recorded on the request when done and checked against Gitea before it is done
again, so approving a failed request continues where it stopped. A name taken
by anybody else (no marker) is skipped for `name-2`, `name-3`, …; a name with
this organization's marker is claimed, so an attempt that died before
recording a step does not make a second one.

### 5. Where it lives: the core's connectors

ADR-0079 §1 puts "connections and secrets storage" in the core. A Git space
is a connection the platform makes for an organization, through a connection
of the platform's; its screens are the core's Connections and Admin screens,
and its Inbox item is the platform administrator's, not a kit's. Putting it in
the vendor-code kit would make the core's Connections screen name a kit, the
direction ADR-0079 §3 forbids. So it is a module of studio-connector,
`connectors/git_space`, and names no kit. Only Gitea is provisioned; another
host is another provisioner behind the same request flow.

The ledger (the settings and every request, one per organization) is one
account-management metadata row on the root,
`cf.studio.connector.git_spaces.v1`, held by studio-connector
(`GearHeldMetadata`): only the gear writes it, as itself, after its rules
decided (owner asks, platform administrator decides and sets).

### 6. Surfaces

| REST (`/studio-connector/v1`) | MCP | Who |
|---|---|---|
| `GET /git-space?organization_id=` | `git_space_status` | anyone who reaches the organization |
| `POST /git-space-requests` | `git_space_request` | the organization's owner; a platform administrator for any organization (Amendment 1) |
| `GET /git-space-requests?status=` | `git_space_requests` | platform administrator |
| `POST /git-space-requests/decide` (`decision`: `approve`, which also retries, or `reject` with a `reason`) | `git_space_decide` | platform administrator |
| `GET /git-space-settings` | `git_space_settings` | platform administrator; `installation.source` is `deployment_secret` when seeded |
| `PUT /git-space-settings` | `git_space_settings_set` | platform administrator |

## Amendment 1: a platform administrator creates a Git space for any organization

2026-12-15. An organization may have no owner yet (a real case on a stand),
so nobody could ask for its space. A platform administrator may now call
`POST /git-space-requests` (MCP `git_space_request` with `organization_id`,
the same route and check) for **any** organization, owned or not, without
reaching it as a member: the request is recorded as asked by that
administrator and approved at once (`decided_by` is them), and provisioning
starts. One already pending or failed is approved (retried) the same way; one
provisioning or ready is answered as it stands. Anybody else is still the
owner only (403 `ORGANIZATION_OWNER_REQUIRED`).

The administrator's surface is its own Admin tab, **Git spaces** (platform
administrators only), instead of a card at the top of Admin › Organizations:
the installation Git and where it came from, approve automatically, and a
table of every organization with its Git space state (none, pending,
provisioning, ready with the Gitea organization, failed with the error,
rejected with the reason) and Create, Approve, Reject (a reason required)
and Retry.

## Consequences

- No hand-made Gitea organization, bot, token or connection per company; the
  operator's part is the Secret.
- **Follow-up (not in this decision's first step):** deprovisioning. Deleting
  a Studio organization does not yet delete its Gitea organization, service
  user and token, nor revoke the token; a platform administrator does that in
  Gitea. Rotating a Git space's token is likewise approving again after
  removing its connection.
- The provisioning token is an administrator's: whoever reads the root's
  credstore reads it. It is kept tenant-private to the root, as the platform's
  other secrets are.

## Confirmation

`connectors/git_space/service_tests.rs` provisions against a fake Gitea: the
happy path, a retry after a failure in the middle, a failed connection made
again with a fresh token, names taken by somebody else, a space claimed after
a lost record, and the permission rules (a platform administrator's ask on
any organization approved at once, a non-owner refused); `seed.rs` tests the Secret's reading
and hash; `studio_authz_plugin` holds the ledger gear-held.
