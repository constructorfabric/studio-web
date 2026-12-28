# The error contract

What the backend answers with when a call does not succeed, and what a screen is
allowed to read from it. The companion to [`events-catalog.md`](../studio-backend/docs/events-catalog.md):
that one is the vocabulary of announcements, this one the vocabulary of refusals.

Every failing response in this assembly is
[RFC 9457](https://www.rfc-editor.org/rfc/rfc9457) `application/problem+json`,
produced by `toolkit-canonical-errors`. No gear writes its own error body — rule
[B5](api-conventions.md).

```http
HTTP/1.1 401 Unauthorized
content-type: application/problem+json
x-request-id: 74TP-bn2lkDhrMcp_7Qj9

{
  "type": "gts://gts.cf.core.errors.err.v1~cf.core.err.unauthenticated.v1~",
  "title": "Unauthenticated",
  "status": 401,
  "detail": "Authentication required",
  "instance": "/studio-tasks/v1/runs",
  "trace_id": "74TP-bn2lkDhrMcp_7Qj9",
  "context": { "reason": "MISSING_BEARER" }
}
```

## The fields

| Field | Always present | What it is for |
| --- | --- | --- |
| `type` | yes | The **stable identity** of the failure, as a GTS URI. This is what a client branches on. |
| `title` | yes | The category's fixed English name. Not a sentence and not localised. |
| `status` | yes | The HTTP status, repeated in the body. |
| `detail` | yes | The backend's own sentence about this occurrence. The thing to show a person. |
| `instance` | usually | The path that failed, without the `/cf` prefix. |
| `trace_id` | usually | Matches the `x-request-id` header. The handle for support. |
| `context` | yes | Category-specific, and the only part whose shape varies. `{}` when the category carries nothing. |

## Branch on `type`, never on `status`

The status code does not identify the failure, because the mapping is not
one-to-one:

* `400` is `invalid_argument` **or** `failed_precondition` **or** `out_of_range`
* `409` is `already_exists` **or** `aborted`
* `500` is `internal` **or** `unknown` **or** `data_loss`

"Did this fail because the thing is missing, or because I may not see it?" is
`not_found` versus `permission_denied` — two different statuses, so that one
happens to work. "Did this fail because my input is malformed, or because the
resource is in the wrong state?" is one status and two very different screens.
A client that reads `status` alone cannot tell them apart, and will eventually
tell somebody to fix their input when the answer is "publish it first".

## The categories

Sixteen, fixed by `toolkit-canonical-errors`, and a gear picks one rather than
inventing anything. `type` is `gts://gts.cf.core.errors.err.v1~cf.core.err.<name>.v1~`.

| `<name>` | HTTP | `context` | When |
| --- | ---: | --- | --- |
| `invalid_argument` | 400 | one of `{field_violations[]}`, `{format}`, `{constraint}` | The request itself is wrong, independent of any state. |
| `failed_precondition` | 400 | `{violations[]}` — each `{type_, subject, description}` | The request is well-formed but the system is in the wrong state for it. |
| `out_of_range` | 400 | `{field_violations[]}` | A value is outside its allowed range — paging past the end, a bad window. |
| `unauthenticated` | 401 | `{reason?}` | No credential, or one that did not verify. |
| `permission_denied` | 403 | `{reason}` | Authenticated, and still not allowed. |
| `not_found` | 404 | `{}` | Also the answer when a caller may not know the thing exists. |
| `already_exists` | 409 | `{}` | A create whose identity is taken. |
| `aborted` | 409 | `{reason}` | A concurrency conflict — a lost write, a failed CAS. Retrying may work. |
| `resource_exhausted` | 429 | `{violations[]}` — each `{subject, description, retry_after_seconds?}` | A quota or a rate limit. |
| `cancelled` | 499 | `{}` | The caller went away. |
| `unknown` | 500 | `{description}` | An error that could not be categorised. |
| `internal` | 500 | `{description}` | A defect. Nothing the caller did causes this. |
| `data_loss` | 500 | `{}` | Unrecoverable corruption. |
| `unimplemented` | 501 | `{}` | The route exists, this operation does not do that yet. |
| `service_unavailable` | 503 | `{retry_after_seconds?}` | A dependency is down. Retryable. |
| `deadline_exceeded` | 504 | `{}` | Upstream ran out of time. |

`field_violations[]` entries are `{field, description, reason}`: `field` is the
path to the offending member, `description` is the sentence, `reason` is a stable
machine-readable token.

## Rules for a screen

**Show `detail`.** It is the backend's own sentence and it is the only field
written for a person. `title` alone is the name of a category — showing it is how
a reader ends up with "Failed Precondition" and no idea what to do.

**Read `context` where the category puts the answer there.** Two categories
carry the reason somewhere other than `detail`: `failed_precondition` says
"Operation precondition not met" in `detail` and the reason in
`context.violations[].description`, and `invalid_argument` may put it in
`context.constraint`. A screen that ignores `context` on those two shows a
person the name of a category instead of the answer.

**Show `trace_id` when the category is a defect** — `internal`, `unknown`,
`data_loss`, `service_unavailable`, `deadline_exceeded`. Nothing the person does
will fix those, and the id is what makes the report actionable.

**Do not parse `detail`.** It is prose and it changes. Anything a screen
branches on is `type`, or a named field of `context`.

**A `401` is the session, not the screen.** It is handled once, centrally, by
dropping the session — never by each caller.

## Adding one

A new category is not ours to add: the sixteen come from
`toolkit-canonical-errors` and adding a seventeenth is an upstream change.

What a gear does add is `context`, and that is a contract too.

### Precondition kinds a screen branches on

A `failed_precondition` names its kind in `context.violations[].type_`. These
are stable; a screen may branch on them.

| Gear | Kind | When |
| --- | --- | --- |
| `studio-kits` | `BASE_KIT` | An organization or a project uninstalls a kit the platform installed for every organization. |
| `studio-kits` | `ORGANIZATION_KIT` | A project uninstalls a kit its organization installed. |
| `studio-kits` | `NOT_A_PROJECT_KIT` | A kit whose `levels` do not name `project` is installed in a project. |
| `studio-kits` | `KIT_SLUG_TAKEN` | An organization adds to its shelf a kit whose slug a built-in or official kit already has. |
| `studio-kits` | `KIT_INSTALLED` | An organization takes off its shelf a kit it has installed, or a platform administrator takes off the platform's shelf a kit installed as a base kit. |
| `studio-kits` | `KIT_NOT_IN_EDITION` | A shelf kit whose `editions` do not name this Studio's edition (`STUDIO_EDITION`) is added to a shelf or installed (#1157). |
| `studio-kits` | `KIT_STUDIO_INCOMPATIBLE` | A shelf kit whose `studio` range (`kit.json`) does not admit this Studio's version is added to a shelf or installed (#1200). |
| `studio-kits` | `KIT_RUN_GEARS_NOT_ALLOWED` | A kit that brings code of its own to run (`run_gears`, a `wasm` function or `services` in its `kit.json`) is previewed, added to or refreshed on an organization's shelf: only a platform shelf kit or a built-in kit runs code (ADR-0077 Amendment 1). The description names each gear, function or service. Nothing is added. |
| `studio-kits` | `KIT_GEAR_TAKEN` | A platform shelf kit's `run_gears` names a gear another platform shelf kit or a built-in kit already runs (`kit-a-b` is both kit `a`'s gear `b` and kit `a-b`'s only gear): a gear's name is its identity in Studio's directory (ADR-0077 §3). Nothing is added. |
| `studio-kits` | `KIT_MODEL_CONFLICT` | A kit's model overlay would add a type, field, relation, tab or lifecycle the organization's model already has from somebody else. Nothing is installed. |
| `studio-kits` | `KIT_REQUIRES_KIT` | A kit is installed where a kit it `requires` (ADR-0071 §5) would not apply: a base kit's requirement is not a base kit, an organization's does not apply to the organization, a project's not to the project. One violation per missing kit, its slug as the `subject`, so a client can offer to install both. Nothing is installed. |
| `studio-kits` | `KIT_REQUIRED_BY` | A kit is uninstalled while a kit that still applies on that level `requires` it (ADR-0071 §5). One violation per requiring kit, its slug as the `subject`. Nothing is uninstalled. |
| `studio-kits` | `KIT_REQUIRED_BY_EDITION` | A kit the deployment's edition requires (`kits.required` in `studio-backend/editions/<edition>.json`, #1222) is uninstalled as a base kit, or by an organization where it would stop applying. One violation, the edition as the `subject`, its description naming the kit and the edition's reason. Nothing is uninstalled; no other uninstall lifts it. |
| `studio-kits` | `MODEL_KIT_NOT_FOR_PROJECT` | A kit that brings a model is installed for one project; the model is the organization's. |
| any gear (one shared check, `kit_registry/port.rs`) | `KIT_NOT_INSTALLED` | Something a kit brings is used where the kit does not apply to the project or organization the call acts in: a write route or MCP tool the kit claims (ADR-0071 §4), a kit's function (a project's phase), or Constructor Research in studio-environments. The violation's `subject` is the kit's slug; `description` names the kit and where to install it. Reads are never refused for a kit. An MCP tool answers it as its error text, `KIT_NOT_INSTALLED (kit <slug>): …`. |
| any gear (one shared check, `kit_registry/gate.rs`) | `PROJECT_ARCHIVED` | A write (`POST`, `PUT`, `PATCH`, `DELETE`) names an archived project -- `project_id` in its query or top-level JSON body, or a `/projects/{id}` path segment -- or an MCP tool that is not a read is called with its `project_id`. The violation's `subject` is the project's id. Restoring it (`PUT /studio-organizations/v1/project-archive`, `project_archive_set`) and deleting it are not refused. An MCP tool answers it as its error text, `PROJECT_ARCHIVED: …`. |
| `studio-kits` | `NO_SUCH_TRANSITION` | A project's phase is moved along a transition its lifecycle does not declare. |
| `studio-user` | `LAST_PLATFORM_ADMIN` | `DELETE /studio-user/v1/platform/administrators/{person_id}` would leave the installation with no platform administrator (the caller revoking themselves included). Nothing changed. |
| `studio-user` | `PLATFORM_ADMIN_FROM_INSTALLATION` | The same revoke names an administrator the installation's configuration names (`STUDIO_PLATFORM_ADMINS`): the next start would make them one again, so the configuration is where they are removed. Nothing changed. |
| `studio-user`, `studio-identity-directory` | `PLATFORM_ADMINS_MANAGED_SEPARATELY` | A generic membership route (`PUT`/`DELETE /studio-user/v1/users/{user_id}/memberships/{org_id}`, `DELETE /studio-user/v1/me/memberships/{org_id}`) or the directory's assignment names the platform root: its members are its platform administrators, granted and revoked through `/studio-user/v1/platform/administrators`. |

The `permission_denied` reasons of the same gear are `PLATFORM_ADMIN_REQUIRED`,
`KIT_ADMIN_REQUIRED` and `DOMAIN_EDIT_REQUIRED` (the PDP refused the
project's write) (`context.reason`). The kit-runtime port's routes for a kit
gear beside Studio (`/studio-kits/v1/kit-runtime/…`, ADR-0077 Amendment 4) add
`KIT_GEAR_UNVERIFIED` (the request carries no gear token Studio verified in
`x-studio-kit-gear-token`; until the kit egress check, every request) and
`KIT_GEAR_OTHER_KIT` (the gear acts for a kit it does not run for).

### Organization limits (ADR-0085)

A creation the organization's limits stop, through the core's admission port
(`studio_kit_ports::admission`, re-exported by `studio-backend/src/admission.rs`;
IDE sessions so far, `POST /studio-session/v1/sessions`):

| Category | Code | Where | When |
| --- | --- | --- | --- |
| `resource_exhausted` (429) | `ORGANIZATION_LIMIT_EXHAUSTED` | `context.violations[0]`: `subject` is the resource (`studio.sessions.running`); `description` starts with the code, then `(limit N, used M)` (`unknown` when the kit could not read them) and "ask your administrator to raise it" | The organization has reached a limit the platform set in quota-enforcement. Nothing was created. |
| `service_unavailable` (503) | `ORGANIZATION_LIMITS_UNAVAILABLE` | `detail` starts with the code | The limits could not be read (quota-enforcement down or refusing Studio's credential, or enforcement on with no `resolver_url`). `GET /studio-quotas/v1/limits` answers the same. Nothing was created: creation fails closed. |

A screen branches on `type` and the violation's `subject`; the code and the
numbers in `description` are for the person and for support.

### The audit (ADR-0092)

A gated action (ADR-0092 D5: access, kits, terms, connections and secrets,
organizations, shares and snapshots, protected deploys, model calls) writes
its audit event ahead of the change, through `studio_kit_ports::audit::Audit`.
Where the deployment's edition guarantees the audit (`"guarantees":
["audit"]` in `studio-backend/editions/<edition>.json`) and that event is not
kept, the action is refused. So far: kits installed and removed
(`studio-kits`), platform roles, grants and terms and platform administrators
(`studio-user`), and a
project share started, published, revoked or accepted
(`studio-vendor-code`).

| Category | Code | Where | When |
| --- | --- | --- | --- |
| `service_unavailable` (503) | `AUDIT_UNAVAILABLE` | `detail` starts with the code, then why | The audit did not keep the action's event within two seconds: no audit recorder (the audit kit is not running), its store is down, or it timed out. Nothing was changed: the action fails closed. Without the guarantee the action goes on and the event is logged and counted as not kept. |
| `failed_precondition` (400) | `NOT_A_SIEM_CONNECTION` | precondition violation `type` | `POST /studio-audit/v1/exports` names a connection that is not the organization's own `siem-webhook` or `siem-syslog` connection (ADR-0092 D13). |
| `already_exists` (409) | `EXPORT_EXISTS` | `detail` starts with the code | The organization already exports its audit to that connection; switch the existing export on instead. |
| `failed_precondition` (400) | `ALERT_NOT_OPEN` | precondition violation `type` | `POST /studio-audit/v1/alerts/{alert_id}/resolve` on an alert already marked reviewed (ADR-0092 D18). |

### Context fields A new field in a
`context` shape that a screen is expected to read lands in this file in the same
PR. A field nobody may read does not need to be here — but then no screen may
read it either.
