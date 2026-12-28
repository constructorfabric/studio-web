# The studio-events vocabulary

Everything published on the assembly's one push channel
(`GET /cf/studio-events/v1/stream`, ADR-0026). This file is the registry rule E3
refers to: a new `subject_type` or a new `kind` lands here in the PR that starts
publishing it, and a consumer may rely on nothing that is not on this page.

The frame is always
`{ seq, at_ms, kind, subject_type, subject_id, source, payload }` — `seq` and
`at_ms` are assigned by the channel, the rest by the producer. How to consume it
is [`studio-frontend/docs/studio-events.md`](../../studio-frontend/docs/studio-events.md).

## Subject types

| `subject_type` | `subject_id` is | Read it back with |
| --- | --- | --- |
| `task_run` | the run id | `GET /studio-tasks/v1/runs/{id}` |
| `workspace` | the workspace (root project) id | `GET /studio-theia/v1/workspaces/{id}/status` |
| `review_request` | the review request id | `GET /studio-documents/v1/review-requests?project_id=` |
| `desktop_session` | the desktop session (lease) id | `GET /studio-session/v1/desktop-sessions?project_id=` |
| `domain_type` | the domain type whose objects changed | `POST /studio-domain-model/v1/query` with that `type` |
| `domain_model` | the model version the change made | `GET /studio-domain-model/v1/types` |
| `tenant` | the organization or workspace id | `GET /studio-organizations/v1/rollups?organization_id=` (names), `GET /studio-organizations/v1/logo?tenant_id=` |
| `kit` | the kit's slug | `GET /studio-kits/v1/installed-kits?organization_id=` (or `?project_id=`) |

## `task_run` — background work

Published by `studio-tasks` (`source: "studio-tasks"`) from one place: the
dispatcher's `record` and its progress sink. Every background job in the
assembly — imports, catalogue syncs, notification deliveries, scheduled runs —
is announced here without the gear that owns the work knowing the channel
exists.

| `kind` | When | Payload fields |
| --- | --- | --- |
| `task.queued` | a run is enqueued, or put back after a failed attempt | `run_id`, `task_type`, `state`, `error` |
| `task.running` | the worker picked it up | `run_id`, `task_type`, `state`, `attempts`, `error` |
| `task.progress` | the handler reported a phase | `run_id`, `state`, `phase`, `result` |
| `task.succeeded` | terminal | `run_id`, `task_type`, `state`, `summary`, `result`, `asked_by_person` |
| `task.failed` | terminal | `run_id`, `task_type`, `state`, `error`, `asked_by_person` |
| `task.cancelled` | terminal, cancelled by a caller | `run_id`, `task_type`, `state`, `asked_by_person` |

The payload is a `StudioRunEvent`: the fields `GET /studio-tasks/v1/runs/{id}`
answers with (rule E4), so a view can be fed by either without a second
mapping. `asked_by_person` is the one addition, on the endings only: whether a
person started the run, which decides whether its ending is news to anyone.

**A field that is absent means unchanged, not cleared.** Each transition puts
only what it actually set into the payload, so a consumer merges into the run it
is holding rather than replacing it. Sending `null` for the fields a patch left
alone would tell a client the run had just lost its summary.

`task.progress` is as frequent as a handler reports — several a second for a
busy import. A consumer that reloads on it coalesces (300 ms is what the
prototype's run list uses).

## `review_request` — reviews of a project's documents

Published by `studio-documents` (`source: "studio-documents"`) when somebody asks
for a review, gives a verdict, or withdraws a request. The tenant is the
caller's, so everybody in the organization who is listening hears it; a client
keeps only what concerns its person (`reviewers`, `requested_by`) and reads
`GET /studio-documents/v1/review-requests` again — the event is a prompt (E5).

| `kind` | When | Payload fields |
| --- | --- | --- |
| `review_request.created` | a review was asked for | the request: `id`, `project_id`, `subject_id`, `title`, `state`, `requested_by`, `reviewers` (person ids), `outstanding`, `due_at` |
| `review_request.decided` | a reviewer gave a verdict | the same, as the request stands after it: `id`, `project_id`, `subject_id`, `title`, `state`, `requested_by`, `reviewers`, `outstanding`, `due_at` |
| `review_request.cancelled` | the person who asked withdrew it | the same: `id`, `project_id`, `subject_id`, `title`, `state`, `requested_by`, `reviewers`, `outstanding`, `due_at` |

## `domain_type` — domain objects changed

Published by `studio-domain-model` (`source: "studio-domain-model"`) whenever
objects of a type are written, deleted or related — by a person through
`/objects` or `/mutate`, or by a gear keeping its records (ADR-0066 §8a), a
sync included. A screen showing objects of that type queries them again; the
event is a prompt (E5) and names no object: everybody listening in the tenant
hears it, so it says which type changed and how many, never which objects.
A caller may listen to an organization other than its home tenant with
`?organization_id=` on the stream and the replay, as on the gears' own routes.

| `kind` | When | Payload fields |
| --- | --- | --- |
| `domain.objects_changed` | objects of the type changed | `entity`, `op`, `count` |

## `domain_model` — the model changed

Published by `studio-domain-model` (`source: "studio-domain-model"`) when a
version of the model is recorded: a type, a field or a relation added, edited
or removed, a gear's type taken in, an import, a revert. Screens drawn from the
model read it again, so a field an administrator adds shows at once.

| `kind` | When | Payload fields |
| --- | --- | --- |
| `domain.model_changed` | a model version was recorded | `version`, `op` |

## `kit` — a kit started or stopped applying

Published by `studio-kits` (`source: "studio-kits"`) when the installer records
an install or an uninstall: for an organization, for one project of it
(heard on the organization's channel, `project_id` set) or as a base kit
(heard on the platform's channel only; an organization reads its kits again
when it next opens). The shell reads the installed kits and the kits'
micro-frontends again and registers or unloads their screens, so another
person's install shows without a reload, also for a kit that brings no model.
`version` is the version installed, `null` on an uninstall; `level` is `base`,
`organization` or `project`.

| `kind` | When | Payload fields |
| --- | --- | --- |
| `kit.installed` | a kit was installed, or installed at another version | `kit_slug`, `version`, `level`, `organization_id`, `project_id` |
| `kit.uninstalled` | a kit stopped applying where it was installed | `kit_slug`, `version`, `level`, `organization_id`, `project_id` |

## `tenant` — an organization or a workspace changed

Published by `studio-organizations` (`source: "studio-organizations"`) on the
organization's channel when one of its tenants changes through the gear: a
rename (`PUT /name`), a logo set or removed, the organization deleted, a grant
of its access config changed (`PUT`/`DELETE /access-grants`). The path bar
reads names and logos again; the Team and People screens read the grants
again. A rename made straight in account-management publishes nothing.

| `kind` | When | Payload fields |
| --- | --- | --- |
| `tenant.renamed` | an organization or a workspace was renamed | `tenant_id`, `organization_id`, `name`, `tenant_type` |
| `tenant.logo_changed` | a tenant's logo was set or removed | `tenant_id`, `organization_id`, `has_logo` |
| `tenant.deleted` | an organization, a workspace or a project was deleted (one event each, the cascade included) | `tenant_id`, `organization_id`, `tenant_type` |
| `tenant.access_changed` | a grant of the organization's access config changed | `tenant_id`, `organization_id` |

## `workspace` — the IDE bridge

Published by `studio-theia` (`source: "studio-theia"`) when a session's Theia
container forwards an event. The bridge's own vocabulary stops at this
boundary — ADR-0026 §3 exists so that one producer's protocol does not become
the portal's contract.

| `kind` | Meaning | Payload fields |
| --- | --- | --- |
| `theia.operation` | an operation the IDE ran | `workspace_id`, `session_id`, `runtime`, `sequence`, `event` |
| `theia.audit` | an audit record from the session | `workspace_id`, `session_id`, `runtime`, `sequence`, `event` |
| `theia.repositories-changed` | the workspace's repository set changed | `workspace_id`, `session_id`, `runtime`, `sequence`, `event` |
| `theia.workspace-snapshot-changed` | the workspace snapshot changed | `workspace_id`, `session_id`, `runtime`, `sequence`, `event` |
| `theia.workspace-activity` | activity heartbeat | `workspace_id`, `session_id`, `runtime`, `sequence`, `event` |
| `ide.operation` | an operation the IDE ran | `workspace_id`, `session_id`, `runtime`, `ide`, `sequence`, `event` |
| `ide.audit` | an audit record from the session | `workspace_id`, `session_id`, `runtime`, `ide`, `sequence`, `event` |
| `ide.repositories-changed` | the workspace's repository set changed | `workspace_id`, `session_id`, `runtime`, `ide`, `sequence`, `event` |
| `ide.workspace-snapshot-changed` | the workspace snapshot changed | `workspace_id`, `session_id`, `runtime`, `ide`, `sequence`, `event` |
| `ide.workspace-activity` | activity heartbeat | `workspace_id`, `session_id`, `runtime`, `ide`, `sequence`, `event` |
| `ide.open-artifact` | the IDE asks the portal to open an artifact (`event` is `{ kind, ref }`) | `workspace_id`, `session_id`, `runtime`, `ide`, `sequence`, `event` |

`event` is the forwarded callback argument verbatim; `sequence` is `null` for
the kinds the bridge does not order. `runtime` is `container` for a session the
backend launched (`session_id` is that session) and `desktop` for a desktop
Studio (ADR-0027 phase 4: `session_id` is its desktop session). A kind the bridge forwards that is not in
this table is not republished (`studio_theia::sink::REPUBLISHED_KINDS`).

`theia.*` and `ide.*` are the same events in the bridge protocol's two
versions (ADR-0080 §4, `kits/ide/bridge/protocol.json`): an IDE posting on
`X-CFS-Theia-Token` (Theia, v1) is republished as `theia.<kind>`, one posting
on `X-CFS-Ide-Token` (v2, VS Code) as `ide.<kind>`, with `ide` naming the
session's IDE runtime. A subscriber reads both for one release, after which v1
goes. `ide.open-artifact` has no v1 row: a Theia frame asks the portal for that
over `postMessage` instead.

**These kinds break rule E2** — hyphens rather than snake_case, and a noun
(`theia.operation`) rather than a past-tense verb. They are pass-through from
the bridge and are the first thing to normalise when the Theia contract is
revisited; they are listed here so nobody copies the shape.

## `desktop_session` — commands for a desktop Studio

Published by `studio-theia` (`source: "studio-theia"`) when the portal sends a
command to a desktop session (ADR-0027 phase 5). Nothing dials a member's
laptop, so the desktop listens here for the events about its own session and
runs each through its operation queue; what came of it comes back as that
session's `theia.*` events. The channel is the tenant's, so a command names
what to do and never carries a secret.

| `kind` | When | Payload fields |
| --- | --- | --- |
| `desktop_session.command_sent` | the portal sent the desktop a command | `workspace_id`, `command_id`, `command`, `params` |

`command` is `open_in_editor`, `enqueue_operation` or `retry_operation`, and
`params` are that control call's own (`studio_theia::commands`).

## This page is checked

`cargo test` reads this page, so its shape is part of it: a section about a
subject names its `subject_type` in backticks in its `## ` heading, and every
table whose first column is `kind` has a `Payload fields` column with the field
names in backticks. A section's line that starts `Published by` names the gear
that publishes its kinds, in backticks: `GET /studio-events/v1/catalog` serves
the page as the backend was built with it, and the Architecture page lists each
gear's kinds from it.

- **Against the producers.** Each producer's tests compare the kinds it can
  publish with the rows here for its prefix (`task.`, `review_request.`,
  `theia.`): a kind cannot ship undocumented, and a documented kind cannot
  quietly stop being sent.
- **Against itself, over time** (rule G4 in
  [`api-conventions.md`](../../docs/api-conventions.md#g-versioning)). Every subject type,
  kind and payload field listed here is recorded as accepted in
  `studio-backend/docs/api-contract-accepted.txt`. Adding one is accepted by
  regenerating that file; removing or renaming one, or moving a kind to another
  subject type, is a break that fails until it is recorded, with a reason, in
  `studio-backend/docs/api-contract-breaks.txt`. A rename is therefore done as
  an addition first: publish both kinds, then retire the old one with a
  recorded break once no consumer reads it.

## Adding a kind

1. Publish it — a `StudioEvent::new(...)` call, not an endpoint (rule E1).
2. Add the row here, and the `subject_type` row above if it is new, then run
   `cargo run --quiet -- api-contract --accept` in `studio-backend/`.
3. Give the payload a named DTO on the backend and an exported interface on the
   frontend; if the event is about a resource, its fields are that resource's
   `GET` fields (rule E4).
4. If a screen is to react to it, say so in that resource's page under
   `studio-frontend/docs/`.

A consumer must tolerate a `kind` it does not know: filter by `subject_type`
first, then by `kind`, and ignore the rest.
