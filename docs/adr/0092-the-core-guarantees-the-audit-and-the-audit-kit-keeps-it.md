---
type: adr
status: accepted
date: 2026-12-17
---

# ADR-0092: The core guarantees the audit, and the `audit` kit keeps, reads and exports it

**ID**: `cpt-studio-adr-audit-core-guarantee-kit-keeps`

Status: **accepted** (2026-12-17: D1 decided; D2 to D17 approved by the owner, each on its own; 2026-12-24: D13 as built, D18 added for #1310; 2026-12-25: Amendment 1, file paths in events) · Date: 2026-12-17 · Builds on ADR-0079 (the core knows no kit; the audit port of §4), ADR-0081 (platform roles, grants and accepted terms: "every change is audited"), ADR-0086 (a vendor shares a project with a company; both sides see the share's events), ADR-0025 (the person is the key), ADR-0039 (one way out to model providers), ADR-0042 (the PDP reasons inside one tenant subtree), ADR-0077 (a kit gear beside Studio; Amendment 2 decision 11) and ADR-0090 (a kit brings a connection's driver) · Design: [`docs/design/studio-kits.md`](../design/studio-kits.md) §3.26

Numbered 0092 as the next free number on 2026-12-17; it may be renumbered at merge.

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Decision Drivers](#decision-drivers)
- [Considered Options (D1)](#considered-options-d1)
- [Decision Outcome](#decision-outcome)
  - [D1. Core or kit: split (decided 2026-12-17)](#d1-core-or-kit-split-decided-2026-12-17)
  - [D2. The guarantee: the edition says it, the core enforces it](#d2-the-guarantee-the-edition-says-it-the-core-enforces-it)
  - [D3. The event gains what a trail needs](#d3-the-event-gains-what-a-trail-needs)
  - [D4. Actions are catalogued in code, per gear](#d4-actions-are-catalogued-in-code-per-gear)
  - [D5. Gated or noted: the catalogue says, the writer obeys](#d5-gated-or-noted-the-catalogue-says-the-writer-obeys)
  - [D6. One handle; gated actions write ahead, noted ones are buffered](#d6-one-handle-gated-actions-write-ahead-noted-ones-are-buffered)
  - [D7. The store: the kit's own Postgres database, append-only, partitioned by month](#d7-the-store-the-kits-own-postgres-database-append-only-partitioned-by-month)
  - [D8. Tamper evidence: a hash chain per organization](#d8-tamper-evidence-a-hash-chain-per-organization)
  - [D9. Retention per organization, within the platform's bounds; legal hold](#d9-retention-per-organization-within-the-platforms-bounds-legal-hold)
  - [D10. Beyond the gears' own actions](#d10-beyond-the-gears-own-actions)
  - [D11. AI conversations: metadata in the trail, transcripts in a separate, restricted store](#d11-ai-conversations-metadata-in-the-trail-transcripts-in-a-separate-restricted-store)
  - [D12. Who reads what](#d12-who-reads-what)
  - [D13. Export: a SIEM is a connection; the kit pushes, a SIEM may pull](#d13-export-a-siem-is-a-connection-the-kit-pushes-a-siem-may-pull)
  - [D14. API, MCP and screens](#d14-api-mcp-and-screens)
  - [D15. Personal data](#d15-personal-data)
  - [D16. Coverage: every mutating route records an event or is listed exempt](#d16-coverage-every-mutating-route-records-an-event-or-is-listed-exempt)
  - [D17. The kit: `kits/audit`, a crate of its own, required in Glasshouse](#d17-the-kit-kitsaudit-a-crate-of-its-own-required-in-glasshouse)
  - [D18. Alerts: rules over the trail tell the organization's reviewers (added 2026-12-24, #1310)](#d18-alerts-rules-over-the-trail-tell-the-organizations-reviewers-added-2026-12-24-1310)
- [Amendment 1: file paths in an event's detail](#amendment-1-file-paths-in-an-events-detail)
- [Consequences](#consequences)
- [More Information](#more-information)
- [Traceability](#traceability)

<!-- /toc -->

## Context and Problem Statement

Glasshouse (`docs/glasshouse-plan.md`) needs "an append-only trail of actions and
AI conversations per company; SIEM export": the `audit` kit, for stories AM-5,
AM-6 and CA-15 and the audit criterion of most P1 stories. Viewing the trail is
P2. The plan left open whether `audit` runs in the `studio` edition too.

What exists, read off the code on 2026-12-17:

- **The port.** `studio-backend/crates/studio-kit-ports/src/audit.rs`:
  `AuditEvent` (`at`, `actor`, `tenant`, `gear`, `action` as `<object>.<verb>`
  in the past tense, `subject`, `detail`; never code, never a secret) and the
  trait `AuditRecorder`, which the audit kit is to register on the ClientHub.
- **The core's handle.** `studio-backend/src/audit.rs`: `Audit::record` returns
  the recorder's error; `Audit::note` logs it and goes on. With no recorder on
  the ClientHub nothing is kept, and the call succeeds.
- **The writers.** The kit installer (`kit_registry/installed.rs`:
  `kit.installed`, `kit.uninstalled`); platform access
  (`user_profile/platform_access.rs`: `platform_role.set`,
  `platform_grant.made`, `platform_grant.removed`, `terms.published`,
  `terms.accepted`); the IDE kit (`kits/ide/backend/src/rest.rs`:
  `ide_agent.asked`, through its own copy of the handle in `audit.rs`); Vendor
  code (`kits/vendor-code/backend/src/service.rs`: six `project_share.*` steps,
  through a recorder it looks up itself in `share_rest.rs`).
- **No recorder.** Nothing registers an `AuditRecorder`, so no event is kept
  anywhere.

Five things in that code do not fit a trail a company or a SIEM can rely on:

1. Every writer writes after the change, and goes on when the event is not
   kept (`note`, or the same by hand). Nothing fails for want of an audit, so
   ADR-0081's "every change is audited" holds only while a recorder exists and
   answers.
2. `actor` is the sign-in subject (`ctx.subject_id()`), not the person
   ADR-0025 makes the key.
3. `tenant` is an organization, a workspace or a project, as the writer acts.
   Nothing resolves the organization, so "a company's trail" cannot be read.
4. An event has one tenant, while ADR-0086 says both the vendor and the
   company see a share's events.
5. The IDE session's own audit entries (its commits and pushes, with a
   sequence and a backfill, `docs/theia-bridge-contract-v1.md`) are
   republished on the push channel as `theia.audit` and `ide.audit`
   (`kits/ide/backend/src/sink.rs`) and kept nowhere.

Of the about 330 mutating REST operations the assembly declares
(`studio-backend/docs/api-contract.json`), 18 write an event today.

## Decision Drivers

- The core knows no kit (ADR-0079 §3): it may name the audit port, never the
  kit.
- The audited cannot remove their audit: not an organization's administrator,
  and in Glasshouse not the deployment either.
- An event that cannot be kept must not let an action that Glasshouse requires
  to be audited happen unrecorded.
- Never code and never a secret, in an event or in an export.
- Volume: one AI conversation is many model calls. A company's trail is
  millions of rows a year.
- Everything through MCP: setting up, reading and exporting the audit each has
  a tool, and a screen shows the same.

## Considered Options (D1)

1. **Audit is core.** The core keeps the store, retention, the read and the
   export. For: everything writes to it, the core included; nothing can remove
   it; one place for compliance. Against: every Studio deployment carries
   Glasshouse's compliance machinery (a partitioned store, retention, legal
   hold, SIEM drivers, a screen); ADR-0079 §1 keeps the core an empty Studio;
   the export's drivers and formats would be the core's to change for each
   SIEM.
2. **Audit is fully a kit** (today). The port is the core's; whether anything
   is kept is the kit's. Against: without the kit, or with its store down,
   every event is dropped and every action goes on; an organization could
   remove its own audit; nothing guarantees anything.
3. **Split** (chosen). The core owns the contract and the guarantee; the
   `audit` kit owns keeping, reading and export.

## Decision Outcome

Each decision says what is chosen, the main alternatives and why. D1 was
decided on 2026-12-17; D2 to D17 were approved by the owner on 2026-12-17,
one by one.

### D1. Core or kit: split (decided 2026-12-17)

**The core owns** the contract and the guarantee:

- the port and the event's shape (`studio_kit_ports::audit`, D3), and the one
  handle every writer uses (D6);
- the rule that, in an edition that requires the audit, an event that cannot
  be kept fails a gated action instead of being dropped (D2, D5);
- who may read an audit: a PDP rule (D12).

**The `audit` kit owns** keeping, reading and export: the append-only store
(D7, D8), retention and legal hold (D9), the read through REST, MCP and its
screen (D14), the SIEM drivers (D13) and the transcript store (D11).

**Editions.** `glasshouse`: required. `studio`: default. The kit is not
`organization_removable`, so in `studio` only the deployment can switch it off,
never an organization's administrator; in `glasshouse` nobody can
(`KIT_REQUIRED_BY_EDITION`; the boot stops on a deployment that switches it
off).

*Why the split.* The guarantee does not rest on trusting the kit to be there:
the core enforces it with the kit or without it. The heavy, edition-specific
parts stay out of the empty core and change without a core change. "Not
removable by the audited" comes from the edition's required level and
`organization_removable: false`, which exist already
(`docs/design/studio-kits.md` §3.25). *Against option 1:* the guarantee is all
the core has to hold; holding the store as well buys nothing a required kit
does not. *Against option 2:* it is today's silent drop.

*`studio` default rather than optional.* An audit that starts when somebody
asks for it has no history before that day, and an organization finds out it
needed one after the fact. Default costs one database and an insert per
action, and a deployment that does not want it switches it off
(`STUDIO_KITS_DISABLED`). *Alternative:* optional, installed per organization
(ADR-0068 §7): nothing spent where unused, no history where needed.

### D2. The guarantee: the edition says it, the core enforces it

- The edition file (`studio-backend/editions/<edition>.json`) gains
  `"guarantees": ["audit"]`, a word of the core, not a kit's slug. `glasshouse`
  has it; `studio` does not. It is read and checked with the rest of the file
  (`composition_editions.rs`), answered by
  `studio_kit_ports::composition::guaranteed("audit")`, and shown by `GET
  /studio-kits/v1/edition` (`kits_edition`, the read #1222 adds).
- **At boot**, with the guarantee, the start fails when no `AuditRecorder` is
  on the ClientHub once every gear has initialised. The deploy job sees it at
  once, as with §3.25's required kits.
- **At run time**, with the guarantee, a gated action whose event is not kept
  (no recorder, the store down, a timeout) is refused: `service_unavailable`
  (503) with the code `AUDIT_UNAVAILABLE`, as `ORGANIZATION_LIMITS_UNAVAILABLE`
  fails closed (`docs/errors-catalog.md`), and nothing is changed. A noted action
  goes on (D5, D6).
- **Without the guarantee** (`studio`): what the kit is given is kept; what is
  not kept is logged and counted, and the action goes on, as today.

*Alternatives:* derive the guarantee from the required kits listing `audit`
(the core would name a kit, ADR-0079 §3); a Helm value (a deployment could drop
it, which §3.25 rejects for the same reason); a per-organization switch (the
audited could turn it off).

### D3. The event gains what a trail needs

`AuditEvent` becomes `#[non_exhaustive]` in `studio-kit-ports` 0.3.0 (the minor
already planned) and gains:

| Field | Set by | Means |
|---|---|---|
| `id` | the handle | a UUIDv7, made once: the dedup key, and what an outcome refers to |
| `outcome` | the writer | `attempted`, `done`, `refused` or `failed` |
| `refers_to` | the handle | the attempt an outcome closes (D6) |
| `channel` | the handle, from the request | `ui`, `mcp` (with the tool's name), `agent`, `ide`, `service`, `token` or `unknown` |
| `on_behalf_of` | the writer, for service work | the person a background run acts for (the run's `requested_by`) |
| `correlation` | the handle, from the request | the request's id, or the run's: one request's events read together |
| `parties` | the writer | the other organizations the event concerns (a share's company); their readers see it |
| `schema` | the handle | the event's version: 1 is today's shape, 2 this one |

The recorder adds two fields when it keeps the event:

- `organization`, resolved from `tenant` (a project or workspace to its
  organization, the platform root as itself) through a new core port,
  `org::OrganizationOf`. Resolved when written, so a deleted project's events
  still belong to their company.
- `person`, the canonical person (ADR-0025), through a new port over
  `PersonResolver::resolve_caller`. `actor` stays the sign-in subject the token
  proves.

`channel` is what the request says, not proof; the actor is what the token
proves. Nothing reads `channel` to decide access.

An event's `detail` carries ids, counts and codes, never a name or an address
(D15); the one exception, file paths, is
[Amendment 1](#amendment-1-file-paths-in-an-events-detail).

*Alternative:* keep the event as it is and resolve organization and person
when read: a deleted project or person then has nothing to resolve to, and a
company's trail costs a lookup per row.

### D4. Actions are catalogued in code, per gear

A writer declares each action where it writes it:

```rust
inventory::submit! {
    studio_kit_ports::audit::AuditAction {
        gear: "studio-vendor-code",
        action: "project_share.revoked",
        gate: Gate::Gated,
        routes: &["POST /studio-vendor-code/v1/shares/{share_id}/revoke"],
        detail: &["share_id", "project_id", "vendor_organization_id",
                  "company_organization_id", "version"],
        summary: "A vendor revoked a project share.",
    }
}
```

- In tests the handle refuses an action the catalogue lacks, a detail key the
  action does not declare, and a gated action written as noted, or the
  reverse.
- The kit serves the catalogue (`GET /studio-audit/v1/actions`,
  `audit_actions`) for the filters and for the SIEM mapping (D13).
- `routes` feed the coverage test (D16).

*Alternatives:* in `kit.json` (the core's gears have no `kit.json`, and the
gated flag would drift from the code that obeys it; a `kit.json` section comes
back for a kit gear out of process once one can write events); free strings,
as today (no filters, no coverage, no gate).

### D5. Gated or noted: the catalogue says, the writer obeys

**Gated**, failing closed under the guarantee: an action that changes who may
do or see what, or that moves code or data across a boundary.

- memberships, invitations accepted, roles and access configuration, platform
  roles, grants;
- kits installed or removed, at every level, and shelves changed;
- terms published and accepted;
- connections and secrets created, changed or removed (never the secret's
  value);
- an organization created or deleted, the vendor flag, a Git space decided;
- a project share started, published, revoked or accepted, and a vendor
  snapshot published;
- a deploy or promotion into a protected environment, and its decision;
- model calls (D11);
- the audit's settings, legal holds and exports, and every read of the audit
  or a transcript (D12).

**Noted**, everything else: documents edited, builds started, sessions opened,
the IDE agent asked, a session's commits and pushes.

The writer says which by the method it calls (D6): `attempt` for a gated
action, `note` for a noted one. The catalogue's `gate` must match, which the
tests hold (D4).

*Alternatives:* everything gated (any hiccup of the store stops all work);
everything noted (today: the guarantee would guarantee nothing); the writer
choosing per call with no catalogue (no review point, nothing to test).

### D6. One handle; gated actions write ahead, noted ones are buffered

- **One handle** in `studio_kit_ports::audit` (`Audit`), used by the core and
  by kits alike. The IDE kit's copy (`kits/ide/backend/src/audit.rs`) and
  Vendor code's own lookup of the recorder go; the core's `crate::audit`
  re-exports the handle.
- **Gated actions write ahead.** `audit.attempt(ctx, event).await?` keeps an
  `attempted` event before the change, synchronously, with a 2-second
  deadline. Not kept under the guarantee: `AUDIT_UNAVAILABLE`, and the writer
  changes nothing. After the change, `attempt.done(detail)` or
  `attempt.failed(reason)` writes the outcome as a noted event that refers to
  the attempt. A process that dies in between leaves an attempt with no
  outcome; the read shows it as "outcome unknown", and the changed record says
  whether it happened.
- **Noted actions are buffered.** `audit.note(ctx, event)` puts the event in a
  bounded queue (10 000 events) flushed in batches; a failed batch is retried
  for up to 15 minutes. What is dropped is counted
  (`studio_audit_dropped_total`), and once the store answers again the kit
  writes one `audit.events_dropped` event per organization with the count, so
  the gap is in the trail itself.
- **At least once.** A retry sends the same `id`; the store ignores an `id` it
  has (D7).
- **While the kit is not there.** The recorder registers in its gear's `init`,
  before any route is served, so there is no window at start. A kit switched
  off (possible in `studio` only) means no recorder: nothing kept, and
  `kits_edition` says `runs: false`. The kit stays linked into the backend: it
  fills a ClientHub port, which ADR-0077 Amendment 2 decision 11 keeps in
  process.
- **The request's facts.** The layer every gear's router already passes
  through (`studio_kit_ports::gate::gate_api`, the installation's device gate,
  put on by every core and kit gear) also sets the facts the handle reads: the
  correlation id, the channel and MCP tool (from headers the MCP endpoint and
  the portal set on their calls), the client's address, the route and the
  method. studio-tasks sets them for a run: channel `service`, the run's id,
  and `on_behalf_of` the person who asked.

*Alternatives:* a transactional outbox per gear (most writers keep no
transaction of their own: account-management metadata, graph storage, kit
records, the identity provider, so the event could not share one); every event
through the buffer (a crash loses gated events, which the guarantee forbids);
every event synchronous (each action pays a round trip and stops on any
hiccup).

### D7. The store: the kit's own Postgres database, append-only, partitioned by month

- A database of the gear's own (`dbname: studio_audit` on the shared server,
  as every gear has one), PostgreSQL only.
- `audit_events`, range-partitioned by month on `at`, indexed by organization
  and time, by organization and action, by person, and by `parties`. Unique on
  the event's `id` (with `at`, the partition key), so a resent event is
  absorbed.
- **Append-only.** The gear's role at run time has `INSERT` and `SELECT` on
  the events and nothing else, and a trigger refuses `UPDATE` and `DELETE`
  from any role. Only the retention task removes rows (D9). Whether toolkit-db
  gives one gear two roles (one for migrations and retention, one at run time)
  is checked when the store is built; until it does, the trigger and the chain
  (D8) carry it.
- **Not graph storage.** The graph holds domain objects and their relations,
  mirrored into Postgres for reading (ADR-0066). An audit is a time series:
  100 developers with a few hundred model calls and some dozens of actions a
  day each is about 9 million rows a year for one company, read by time window
  and removed by age. A node per row, with nothing to relate, is the wrong
  cost.

*Alternatives:* graph storage (above); the platform's usage collector (built
for quantities, not records with detail); files in object storage (no query;
it becomes the export's third driver, D13).

### D8. Tamper evidence: a hash chain per organization

- Each organization's events carry a gapless `seq` and `hash = SHA-256(the
  previous hash ‖ the event's canonical JSON)`. The platform's own events have
  a chain of their own.
- `audit_verify` (`GET /studio-audit/v1/verify`) recomputes a chain and names
  the first event where it breaks.
- The export (D13) carries `seq` and `hash`, so a copy outside Studio fixes the
  past: an edit inside Studio no longer matches it.
- A write takes the organization's head row in its transaction: one writer per
  organization at a time, enough for tens of events a second.

*Alternatives:* signed batches (a key to keep and rotate; deferred to the
signing ADR that studio-kits §3.23 decision 12 waits for, and added then on top
of the same chain); nothing beyond the append-only role (a database
administrator's edit goes unseen).

### D9. Retention per organization, within the platform's bounds; legal hold

- Defaults: 365 days in `glasshouse`, 180 days in `studio` (ADR-0067's journal
  keeps 180). A platform administrator or an `operator` sets an organization's
  retention, between 30 days and 10 years. Transcripts have a shorter one of
  their own (D11).
- **Legal hold.** A platform administrator or an `operator` puts an
  organization, or one person in it, on hold with a reason; nothing held is
  removed. Setting and lifting a hold are gated events.
- A daily retention task removes what is past retention and not held, then
  writes `audit.retention_applied` with the last removed `seq` and its `hash`,
  so the chain verifies from there. A month's partition left empty is dropped.

*Alternatives:* one retention for everyone (simpler, but companies'
obligations differ); keep everything and leave age to the SIEM (the database
grows without bound; ADR-0067's open question 2 already points long retention
at an export).

### D10. Beyond the gears' own actions

- **Refused calls.** The request layer (D6) writes `request.refused`, noted,
  for a mutating call refused with 403: the route, the method and the error's
  reason. A refused call runs no writer's code, and it is what a security
  review asks for first.
- **No log of every call.** The gateway's access log stays in observability.
  It names a route, not what was done to what, and would double the store; the
  coverage test (D16) makes the gears' own events complete instead.
- **MCP.** No event of its own per tool call: the route's event carries
  `channel: mcp` and the tool's name. Reads are not audited, except reads of
  the audit and of transcripts (D12).
- **The IDE session's entries** (commits and pushes, with their sequence and
  backfill) are recorded by the IDE kit's sink through the port as
  `git.committed` and `git.pushed`, noted, channel `ide`; they are still
  republished on the push channel.
- **Sign-ins** are the identity provider's to log. The audit records Studio's
  side: memberships, roles, terms.
- **Session recordings** stay with `proctoring`. The audit records that a
  recording started and stopped, with the recording's id, never its content.

*Alternative:* a log of every mutating call as audit events, at the gateway:
blind to the object, duplicate, and the toolkit owns the router (ADR-0025
records that there is no global middleware seam; the per-gear layer of D6 is
what there is).

### D11. AI conversations: metadata in the trail, transcripts in a separate, restricted store

- **Every model call is a gated event**, `model.called`, written by the
  assistant kit's gear (studio-llm-proxy, the one way out of ADR-0039) on
  every route: the agents' provider passthrough, the IDE chat, Studio's own
  completions. The attempt carries the person, the organization, the workspace
  or project, the provider, the model, the route, the session and the
  conversation's id when the client sends one, and the request's size; the
  outcome carries the status, the tokens (as `usage_tap` reads them) and the
  duration. Never the prompt, never the answer. Under the guarantee a call
  whose attempt is not kept is refused: Glasshouse's "every AI conversation
  audited" becomes a precondition of the call.
- **Transcripts** (prompts and answers, which may quote code) never enter an
  event. The assistant's gear hands them to a second port,
  `audit::Transcripts`, which the audit kit fills, when the organization's
  transcript setting is on. They are kept in a table of their own, encrypted
  per organization with a key in credstore, capped per call, kept 30 days by
  default, and never exported. The event carries the transcript's id and hash.
- **The setting.** On by default in `glasshouse`, set per organization by a
  platform administrator or an `operator`; off by default in `studio`, switched
  on by the organization's owner.
- **Who reads a transcript:** holders of the privilege `audit.transcripts` in
  the organization (no system role carries it; an owner grants it), and the
  platform's people only under a legal hold on that organization. Every read is
  a gated event.
- The guardrail keeps the request hook (#1223): it needs the content to
  decide. The audit does not need the hook: the gear that makes the call writes
  its event, as every writer does.

*Alternatives:* metadata only (simplest, and no way left to check what was
sent); full transcripts in the event (breaks "never code", and the SIEM export
would carry the vendor's code out of the perimeter); the audit kit listening on
the request hook (two kits coupled to see what the calling gear can write
itself).

### D12. Who reads what

| Reader | Reads | How the PDP knows |
|---|---|---|
| An organization's owners and administrators, and any role given `audit.read` | the events whose organization or `parties` include theirs | the privilege `audit.read`, deliberately not a `.view`: the system viewer role carries every `.view` (`access_config.rs`) |
| A platform administrator, an `operator` | every organization's events and the platform's | their platform role (ADR-0081) |
| An `account_manager` | the events of every organization that holds at least one grant: the companies the platform opened something to | their platform role and the grants (ADR-0081) |
| A vendor organization (ADR-0086) | its own events, its shares' among them | as any organization |
| A person | their own events, in every organization | the person (ADR-0025) |

- The rule is the core's (D1): `studio_authz_plugin` answers the resource type
  `cf.studio.audit.trail.v1~` with the actions `read`, `export`,
  `transcripts.read` and `settings`, and the kit asks it.
- Every read is recorded: `audit.read`, gated, with the filter used and never
  the results.

*Alternatives for the account manager:* an assignment of companies to the
person (an amendment to ADR-0081: a grant kind that names the person), or no
access (the operator reads). ADR-0081 has no assignment today, so "the companies
this account manager looks after" cannot be said yet.

### D13. Export: a SIEM is a connection; the kit pushes, a SIEM may pull

- **A connection kind `siem`** in the core's connections (credstore keeps its
  secret), with drivers from the audit kit through the connector-driver port,
  as the Gitea kit brings its own: `webhook` (HTTPS, batches of JSON lines, a
  signed body) and `syslog` (RFC 5424 over TLS).
- **Formats:** `ocsf` (OCSF 1.x: API Activity by default, Account Change or
  Entity Management where the catalogue maps an action there), `json` (Studio's
  own event, versioned by `schema`) and `cef` over syslog. Default: OCSF over
  the webhook.
- **Push** by the kit: a task per export connection reads each organization's
  chain by `seq` from the position it stored, at least once (the receiver
  deduplicates by `id`), with backoff; the lag is shown.
- **Pull** for a SIEM that polls: `GET
  /studio-audit/v1/export?organization_id=&after=<seq>&limit=`. `after` is a
  position in the chain, not an opaque cursor, so B2's reason against cursors
  (`docs/api-conventions.md`) does not apply; it is the one deviation, and it
  is recorded here.
- **Scope.** An organization's export, set up by a holder of `audit.export`,
  carries its own events, `parties` included. The platform's export, set up by
  a platform administrator or an `operator`, carries every organization's and
  the platform's: in Glasshouse it is the vendor's security operations feed,
  which the terms a company accepts (ADR-0081) must state.
- Transcripts are never exported.

*Alternatives:* pull only (no outbound connection, but most SIEMs expect a push
and a company's zone may refuse inbound calls); syslog and CEF only (lossy, no
batches); files in object storage (a third driver later).

**As built (2026-12-24, #1309).** The organization's export, step 8:

- The connection category `siem` (`studio_kit_ports::connectors::
  ConnectorCategory::Siem`, held by the organization) and two providers from
  the kit's plugin gear `siem-connector-plugin`: `siem-webhook` (HTTPS POST of
  JSON lines, `x-studio-signature: sha256=<HMAC of the body under the
  connection's token>`, the token as `Authorization: Bearer`, or wrapped for a
  Splunk HTTP Event Collector with the connection's option `auth: splunk`) and
  `siem-syslog` (RFC 5424 frames, octet-counted over TLS as RFC 5425 says,
  port 6514 by default; the server checked against the system's roots). The
  connection's option `format` is `ocsf` (default), `json` or, on syslog,
  `cef`. Testing the connection sends one synthetic event
  (`audit_export.tested`). The token is the connection's credential, in the
  credstore; the export keeps no secret.
- An export (`audit_exports`) ties one SIEM connection to the organization's
  chain and stores its position. A task delivers batches of 200 in the
  chain's order, at least once; a receiver deduplicates by the event's `id`.
  A failure is tried again after 2^n seconds, at most five minutes, and shows
  as `failures`, `last_error` and `lag`. A refusal of the payload itself (400,
  413, 415, 422) is retried event by event: one the receiver refuses on its
  own is set aside (`audit_export_dead_letters`, counted in `dead_letters`,
  recorded as `audit_export.dead_lettered`) and the export goes on; a
  refused token or a server error is never set aside. Each event is sent as
  the chain keeps it, with its `seq` and chain hash (OCSF carries both in
  `metadata.sequence` and `unmapped.chain_hash`).
- Delivery is a core task, `audit.siem_export`, on the organization's own
  schedule (every minute, kept for the organization when an export is made
  there, disabled when none is enabled). A run delivers the organization's due
  exports and opens each connection on the run's proof, the core's (ADR-0079
  Amendment 3): the kit makes no identity of its own, and the audit's own
  events (`audit_export.dead_lettered`, `audit_alert.raised`) go straight into
  the chain as the buffer's do. The caller's privilege is checked when the
  export is made.
- Routes and their privileges (D12): `GET`, `POST /exports`, `PATCH`, `DELETE
  /exports/{export_id}` and `GET /export` need `audit.export`. The
  organization is `?organization_id=`, the caller's home when absent, as the
  other kits' routes take it; it is a query parameter, not a path segment.
  Making, switching and removing an export are gated events
  (`audit_export.created`, `.changed`, `.deleted`); each pull is noted
  (`audit_export.pulled`).
- Not yet: the platform's export (every organization at once), OCSF classes
  other than API Activity, and `audit_status` showing the exports' lag.

### D14. API, MCP and screens

The gear `studio-audit` serves `/studio-audit/v1/` (its API domain, registered
by the kit). Every route has its tool, and the screens call the same routes.

| MCP tool | REST (under `/studio-audit/v1`) | Who |
|---|---|---|
| `audit_status` | `GET /status`: the guarantee, the recorder, the store, the buffer, the exports' lag | a platform administrator, an `operator` |
| `audit_events` | `GET /events?organization_id=&from=&to=&person=&action=&gear=&outcome=&channel=&subject=&project_id=&offset=&limit=` | D12 |
| `audit_event` | `GET /events/{id}`, with its outcome | D12 |
| `audit_my_events` | `GET /me/events` | anyone, their own |
| `audit_actions` | `GET /actions`: the catalogue | anyone signed in |
| `audit_verify` | `GET /verify?organization_id=&from_seq=` | a platform administrator, an `operator` |
| `audit_settings`, `audit_settings_set` | `GET`, `PUT /settings?organization_id=`: retention, transcripts | read: D12; set: D9, D11 |
| `audit_legal_hold_set`, `audit_legal_hold_remove` | `PUT`, `DELETE /legal-holds?organization_id=` | a platform administrator, an `operator` |
| `audit_export_status` | `GET /exports`: each export connection's position, lag and last error | `audit.export`; the platform for its own |
| `audit_export_read` | `GET /export?organization_id=&after=&limit=` | `audit.export`; the platform |
| `audit_transcript` | `GET /transcripts/{id}` | D11 |
| `connection_create` (exists) | `POST /studio-connector/v1/connections` with kind `siem` | `audit.export`; the platform |

- A list follows B1 and B2: `items` and `total`, `offset` and `limit`, newest
  first. A window (`from`, `to`) is required and spans at most 31 days, which
  bounds what `total` counts.
- Screens (P2): Organization › Audit, the kit's organization tab (`audit-mfe`:
  the list, an event, settings, exports), and Platform › Audit (every
  organization, verify, holds). The vendor console's view comes with
  `partnership`.

*Alternative:* an opaque cursor for the list (B2 refuses it; the window keeps
offsets cheap).

**Added (2026-12-24, #1309, #1310).** Tools and routes beyond the table:
`audit_export_create`, `audit_export_patch`, `audit_export_delete` (`POST
/exports`, `PATCH`, `DELETE /exports/{export_id}`); and the alerts of D18:
`audit_alerts` (`GET /alerts?state=`), `audit_alert_resolve` (`POST
/alerts/{alert_id}/resolve`), `audit_alert_rules`, `audit_alert_rules_set`
(`GET`, `PUT /alert-rules`), and the Inbox source `GET /inbox/alerts`.

### D15. Personal data

- An event names people by id only: no names, no e-mail addresses, no free
  text about a person. The catalogue's `detail` keys are reviewed with the
  action (D4). File paths are the one exception to "no name in the detail"
  ([Amendment 1](#amendment-1-file-paths-in-an-events-detail)).
- Names are resolved when read (`OrganizationRoster::display_names`). A person
  who left keeps their id in the trail (ADR-0025); once studio-user no longer
  holds them, the read shows "former member" and a short form of the id.
- An erasure request deletes the person's directory record, which leaves their
  events pseudonymous; the events stay for their retention, and the terms say
  why. Their transcripts are deleted unless held.
- The client's address is kept with the event, and exported (a SIEM needs it);
  it goes with the event's retention.

*Alternatives:* delete a person's events on request (breaks the chain and the
point of an audit); names in events (a name changed or erased stays wrong in
every copy, the SIEM's included); a truncated address (of less use to a SIEM).

### D16. Coverage: every mutating route records an event or is listed exempt

- The inventory of today's mutating operations per gear is in the design
  (§3.26).
- A test reads the operations (the textual scan of `OperationBuilder` chains
  that `operation_docs_tests` already does, over the same `REST_MODULES`) and
  requires every `POST`, `PUT`, `PATCH` and `DELETE` to be named in an
  `AuditAction`'s `routes`, or listed with a reason in
  `studio-backend/src/audit_exempt.txt`: a read sent as a `POST` (a preview, a
  plan, a probe, a test, a lookup, the MCP endpoint itself). A listed route the
  code no longer has fails as well.
- Until every gear is done, the rest are listed in `audit_pending.txt`, which
  only shrinks.
- At run time the request layer counts the events a request recorded. A
  successful mutating call on a catalogued route that recorded none logs
  `audit.missing` with the route, and fails the test that made the call.

*Alternative:* review alone (18 of about 330 is what review produced).

### D17. The kit: `kits/audit`, a crate of its own, required in Glasshouse

- `kits/audit/kit.json`: slug `audit`, name "Audit", level `organization`,
  `organization_removable: false`, no `requires` (a required kit's
  requirements must be required too, §3.25), its screen and its claimed
  routes.
- `kits/audit/backend/`: the crate `audit-kit`, on `studio-kit-ports` only
  (wave 3, `docs/kits-in-their-own-repository.md`). Its gear `studio-audit`
  (capabilities `db` and `rest`) registers `AuditRecorder` and `Transcripts` on
  the ClientHub in `init`, and brings its migrations, the retention and export
  tasks, the SIEM drivers, its tools, its `KitGear` and its `ApiDomain`. Linked
  by path, as the other kit crates are.
- `kits/audit/mfe/audit-mfe` (P2).
- The editions: `glasshouse` lists it as required, with its reason, and has
  `"guarantees": ["audit"]`; `studio` lists it as default. These are the
  levels of the edition file #1222 introduces (`kits.required`,
  `kits.default`); on today's first-slice file, `glasshouse` names it in
  `required_kits` and the kit's `editions` lists both.

### D18. Alerts: rules over the trail tell the organization's reviewers (added 2026-12-24, #1310)

- **Rules, declarative, per organization.** Three kinds: `threshold` (events
  whose action, outcome and channel match the rule's patterns, `*` a
  wildcard, counted per person or per session within a window), `off_hours`
  (activity outside the working day in the organization's UTC offset,
  weekends optionally) and `new_client` (a client label not seen for that
  person in the last N days). The defaults, until an organization sets its
  own: a burst of file reads (200 in 10 minutes), repeated downloads and
  exports (20 in an hour), refusals in a row (10 in 10 minutes: the model
  guard's, the agent's, the PDP's), an agent session reading far more than a
  task (300 in 30 minutes), off-hours activity and a new client; the last two
  off by default. `GET`, `PUT /alert-rules` (`audit.read`,
  `audit.settings`); a change is the gated event `audit_alert_rules.changed`.
- **A watcher in the kit** reads each organization's chain from its own
  position (from the head the first time, never its history) and evaluates
  the rules. It never counts the kit's own events. One alert per rule and
  key per window.
- **An alert** (`audit_alerts`) names its rule, its key, the events that
  tripped it (their `seq` and `id`, at most fifty) and a summary; raising it
  is the noted event `audit_alert.raised`. A reviewer (`audit.read`) lists
  them (`GET /alerts`) and marks one reviewed with a note (`POST
  /alerts/{alert_id}/resolve`, the noted event `audit_alert.resolved`).
- **Reviewers are told through the Inbox**: the kit's Inbox source (`GET
  /inbox/alerts`, and the MCP `inbox` tool's `alert` items) lists the open
  alerts for whoever holds `audit.read` in the organization. A message to a
  notification connection waits for a kit port to the core's notifications.

*Alternatives:* a SIEM's own correlation only (many companies have none for
Studio's events, and the vendor's reviewers need it inside Studio); rules as
code (no organization could tune them); a separate gear (the rules read only
the kit's store).

## Amendment 1: file paths in an event's detail

Date: 2026-12-25 · Owner's decision, #1308 and #1310 · Amends D3 and D15

A reviewer who sees that a session's agent read 300 files needs to know which
ones, and a rule over file reads (D18) is only as useful as what it can point
at. So the detail may carry **file paths**, as the one exception to "no name
or address in an event's detail":

- **Which paths.** The full paths of files a session's agent read or touched
  (`file.read`, `ide_agent.tool_called`, through the session's relay), and of
  files transferred across a boundary (a download, an export, a share) when
  their writer records them. Nothing else: no other input of a tool call, no
  command, no URL.
- **Never content**, and never a personal address: a path is the file's place
  in a workspace or a repository, never an e-mail or network address, never a
  person's name standing for one.
- **Bounded.** A path is at most 1024 characters, with no control
  characters. An event that folds several calls (the relay folds a minute of
  one tool's calls into one) lists at most 20 distinct paths and says
  `paths_truncated` when there were more; its `count` stays the number of
  calls.
- **Like any other event.** Paths are kept in the chain, read under D12 and
  sent to the organization's SIEM by its exports (D13), with the event's
  retention (D9). An organization whose file names are themselves sensitive
  decides what its SIEM receives as it does for every other event.

The writers declare `paths` (and `paths_truncated`) among their actions'
`detail` keys (D4), so each new use is reviewed with its action.

*Alternatives:* counts only (a reviewer cannot tell what was read); a hash of
each path (comparable, but a reviewer cannot read it without the workspace);
paths only outside vendor code (the reads that matter most would be the ones
hidden).

## Consequences

- Good: in Glasshouse no gated action and no model call happens without its
  event kept, and the boot refuses an installation that could not keep one.
- Good: one handle and one catalogue for every writer. A new route is audited
  or exempt by name, and a test says which.
- Good: a company reads its trail by organization, including what happened in
  its projects and what a vendor did that concerns it.
- Bad: in Glasshouse the audit's database gates administration and every model
  call. A short outage stops those with `AUDIT_UNAVAILABLE`.
- Bad: a gated action writes twice (attempt and outcome), and a model call
  waits for one insert before it leaves.
- Bad: the chain serialises one organization's writes. Tens a second is enough
  today; a far busier company needs the chain split.
- Bad: transcripts hold code, by design, in Studio's database: a second store
  to protect, with its own key, readers and retention.
- Neutral: a `studio` deployment keeps an audit by default, at the cost of a
  database and an insert per action.

## More Information

### Phases

The step plan, one pull request per step with its tests and tools, is
`docs/design/studio-kits.md` §3.26. In order:

1. The event, the one handle and the catalogue (ports 0.3.0); today's writers
   moved onto them.
2. The guarantee: the edition's `guarantees`, the boot check,
   `AUDIT_UNAVAILABLE`, today's gated writers writing ahead.
3. The kit and its store: the recorder, the chain, the buffer, `audit_status`;
   Glasshouse requires the kit.
4. Coverage: the test, the core's gated actions, refused calls.
5. Model calls and the IDE session's entries.
6. Retention, legal hold, verify.
7. Reading through REST and MCP, and the PDP rule.
8. Export.
9. Screens (P2).
10. Transcripts.

### Open questions

1. Is the IDE agent's question (`ide_agent.asked`) noted or gated? Noted
   today; under D11 the model calls it makes are gated in any case.
2. The account manager's scope (D12): every company with a grant, or an
   assignment ADR-0081 would have to add.
3. Does the platform-wide export (D13) need a clause in the terms of its own,
   or is ADR-0081's `organization_admin` audience enough?
4. The retention defaults (365 and 180 days) are a first proposal.

## Traceability

- The port, the one handle and the catalogue:
  `studio-backend/crates/studio-kit-ports/src/audit.rs`, `audit_tests.rs`;
  the core re-exports them from `studio-backend/src/audit.rs`.
- Today's writers: `studio-backend/src/kit_registry/installed.rs`,
  `studio-backend/src/user_profile/platform_access.rs`,
  `kits/ide/backend/src/rest.rs` (its copy of the handle, `audit.rs`, is
  gone),
  `kits/vendor-code/backend/src/service.rs` and `share_rest.rs`.
- The IDE session's entries: `kits/ide/backend/src/sink.rs`;
  `studio-backend/docs/events-catalog.md` (`theia.audit`, `ide.audit`).
- The editions: `studio-backend/editions/*.json`; `docs/design/studio-kits.md`
  §3.25.
- The guarantee: `guarantees` read and checked in
  `studio-backend/src/composition_editions.rs` (`composition_editions_tests.rs`),
  answered through `studio_kit_ports::composition::guaranteed`, shown by
  `studio-backend/src/kit_registry/edition.rs`; the start's check,
  `boot_check` in `studio-backend/src/audit.rs` (`audit_tests.rs`), asked by
  studio-kits' `register_rest`; `AUDIT_UNAVAILABLE` in
  `docs/errors-catalog.md`.
- The kit: `kits/audit/kit.json` and its crate `kits/audit/backend`
  (`audit-kit`, the gear `studio-audit`): the store and its schema
  (`store.rs`, `migrations.rs`; `store_tests.rs` on PostgreSQL), the chain
  (`chain.rs`), the recorder (`recorder.rs`), the buffer and
  `audit.events_dropped` (`buffer.rs`), `GET /studio-audit/v1/status` and
  `audit_status` (`rest.rs`, `mcp.rs`); its database `studio_audit` in each
  `studio-backend/config/*.yaml`; Glasshouse's requirement and guarantee in
  `studio-backend/editions/glasshouse.json`.
- The layer the request's facts ride on:
  `studio-backend/crates/studio-kit-ports/src/gate.rs`,
  `studio-backend/src/studio_session/device.rs`.
- Pagination: `studio-backend/crates/studio-kit-ports/src/pagination.rs`,
  `docs/api-conventions.md` (B1, B2).
- Plan: `docs/glasshouse-plan.md` (A5, WP10).
- The export (D13): the SIEM category in
  `studio-backend/crates/studio-kit-ports/src/connectors.rs`; the formats,
  framing and senders `kits/audit/backend/src/siem.rs` (`siem_tests.rs`), the
  drivers `siem_drivers.rs` and their plugin gear `plugins/siem/`, the
  exports' store and task `export.rs`, the routes `trail_rest.rs`, the tables
  in `migrations.rs` (m0002); the category in the admin screen,
  `studio-frontend/src-app/mfe_packages/admin-mfe/src/model/connections.ts`.
  Summary for Glasshouse: `docs/glasshouse/audit-siem-and-alerts.md`.
- The alerts (D18): `kits/audit/backend/src/alerts.rs` (`alerts_tests.rs`),
  the routes `trail_rest.rs`, the Inbox `inbox.rs`, the tools `mcp.rs`.
