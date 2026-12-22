---
type: adr
status: proposed
date: 2026-12-07
---

# ADR-0085: An organization runs within limits the platform sets, counted by quota-enforcement, and BSS becomes their source later

**ID**: `cpt-studio-adr-organization-limits`

Status: **proposed** · Date: 2026-12-07 · Extends ADR-0079 (the core knows no kit), ADR-0081 (the platform grants resources to an organization) and the organization costs design (`docs/design/studio-usage.md`, issue #781) · Uses the platform's `quota-enforcement` and `quota-resolver` gears and, later, the BSS `entitlements` gear

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [1. Who sets a limit](#1-who-sets-a-limit)
  - [2. What a limit counts](#2-what-a-limit-counts)
  - [3. What happens at the limit](#3-what-happens-at-the-limit)
  - [4. The level a limit is on](#4-the-level-a-limit-is-on)
  - [5. Which spending counts](#5-which-spending-counts)
  - [6. When quota-enforcement cannot answer](#6-when-quota-enforcement-cannot-answer)
  - [7. Seats](#7-seats)
  - [8. The admission port and the `quotas` kit](#8-the-admission-port-and-the-quotas-kit)
  - [9. Where limits are set and seen](#9-where-limits-are-set-and-seen)
  - [10. A new organization's limits](#10-a-new-organizations-limits)
  - [11. Where Studio asks](#11-where-studio-asks)
  - [12. Phases](#12-phases)
- [Consequences](#consequences)
- [More Information](#more-information)
- [Traceability](#traceability)

<!-- /toc -->

## Context and Problem Statement

Studio meters what an organization spends — LLM tokens and IDE session time —
and prices it into costs and monthly budgets (issue #781). A budget only warns:
at 100% its status turns `over` and nothing is refused. What actually stops
work today is a handful of constants (a session's hours, CPU and memory), the
number of organizations an owner may create (`max_owned`) and the Kubernetes
ResourceQuota of the sessions' namespace, which surfaces as a bare 503.

Nothing bounds how many sessions, environments, previews, projects or members
an organization has, nor how many tokens it burns through the platform's
gateway. A cloud that sells Studio needs those bounds, and wants them to follow
from what the customer bought.

The platform's BSS gears are where purchases live, but the chain that turns a
purchase into a limit — subscriptions, entitlements, rating — is design only;
of BSS only `rate-provider` is published. The counting half exists:
`quota-enforcement` (published, experimental) keeps allocation and
consumption quotas per subject with debit, credit and leases, and
`quota-resolver` is the entry point gears call. No gear calls it yet. It has
no hierarchy: a quota on a tenant does not cover the tenant's children.

## Considered Options

1. **Studio counts and refuses on its own.** A kit keeps a plan per
   organization in tenant metadata and compares usage against it. Quick, but
   its counters race, and the work is thrown away when BSS arrives.
2. **Wait for BSS.** Limits come only from subscriptions. Nothing stops until
   a backlog outside Studio is done; its first release covers allocation
   quotas (vCPU, RAM) and not token consumption.
3. **Studio asks quota-enforcement now; the platform administrator sets the
   limits until BSS sets them.** The core gets an admission port; a kit fills
   it with a `quota-resolver` client; BSS later writes the same quotas
   through its entitlements adapter.

Option 3 is chosen. The admission port is the same under all three, so
option 1 stays possible as a stopgap implementation if quota-enforcement
cannot be deployed.

## Decision Outcome

### 1. Who sets a limit

The platform administrator, or an `account_manager` (ADR-0081), sets an
organization's limits as quota-enforcement policies. When BSS entitlements
exist, they write the same policies through their quota-enforcement adapter
and become a second source; Studio does not change, because Studio only ever
asks quota-enforcement.

### 2. What a limit counts

Quantities: tokens, session hours, CPU-seconds, sessions, environments,
previews, projects, members. Money is not a limit: the monthly budgets of
issue #781 stay as they are, warnings an administrator draws. quota-enforcement
and BSS both count quantities, and a price list changes without a limit
changing meaning.

### 3. What happens at the limit

- **Something countable** — a session, an environment, a preview, a project,
  a member: it is not created. The answer is `429` with the code
  `ORGANIZATION_LIMIT_EXHAUSTED`, the resource, the limit and the words
  "ask your administrator".
- **LLM tokens**: a request already running finishes — its tokens are known
  only once it answers — and is debited afterwards; the next request after the
  quota is spent is refused with the same `429`.

### 4. The level a limit is on

The organization, only. All its workspaces and projects draw on one counter,
and every call names the organization's tenant, not the workspace's.
quota-enforcement has no hierarchy, so a per-project limit would be Studio's
own bookkeeping on top of it. A workspace or project limit may come later as
an extra quota next to the organization's, never instead of it.

### 5. Which spending counts

Only what the platform pays for: LLM calls through the platform's gateway.
Calls on the organization's own provider key or a person's personal key are
metered and priced as today and are never refused by a limit. Sessions,
environments and projects have no such split: they always count.

### 6. When quota-enforcement cannot answer

- **Creating** a session, environment, preview, project or member: refused
  with `503` and the code `ORGANIZATION_LIMITS_UNAVAILABLE` (fail closed). An
  outage must not let an organization create without bound.
- **An LLM call**: allowed (fail open), logged, and counted in a metric; the
  call is metered anyway. Metering never blocks, and an outage must not stop
  someone mid-task in the IDE.

### 7. Seats

The number of members is an allocation quota in quota-enforcement like any
other count: taken when an invitation is accepted, returned when a member is
removed. Named or typed seats, or seats handed to a child tenant, are
`license-enforcement`'s job and wait until there are paid seat types.

### 8. The admission port and the `quotas` kit

- **The core** gets one port, `AdmissionPort`: `reserve(org, resource,
  amount) → lease | refused | unavailable`, `commit(lease)`, `release(lease)`,
  `debit(org, resource, amount)` for spending known after the fact, and
  `state(org)` for the screens. With no kit filling it, the port admits
  everything — an installation without the kit behaves as today. The core
  knows no quota-enforcement type (ADR-0079).
- **The `quotas` kit** — new, opt-in, requires `org-costs` — fills the port
  with a `quota-resolver` client, registers Studio's resources as quota
  metrics, brings the screens of §9 and the templates of §10, and pulls in the
  `quota-resolver` and `quota-enforcement` gears. An edition that tracks costs
  without hard limits runs `org-costs` without `quotas`.
- Allocation resources (sessions, environments, members) are reconciled: a
  sweep compares what quota-enforcement holds with what exists and returns
  the difference, so a crash between create and commit does not leak quota.
- **Giving back is its own operation** (amended in phase 1). `release` lets
  go of a lease that was never committed; a committed allocation is returned
  by `give_back(allocation)` -- quota-enforcement's `return-amount` against
  the commit's charge. The removal happens elsewhere and later (a reaper,
  another replica), so the creating gear keeps the allocation's org,
  resource, amount and key with what it created (for a session: the
  `cf.studio.limit_org` label beside its launch id), and the kit derives
  every idempotency key from the allocation's key. quota-enforcement keeps an
  allocation charge on an active quota for as long as it holds an amount
  (its ADR-0011), so a long-lived allocation can still be returned.
- **Opt-in per organization.** The kit is a built-in kit that applies only
  where installed (`OPT_IN_BUILTIN`); elsewhere the port admits without
  asking. `NoApplicableQuota` from the resolver admits uncounted unless the
  kit's `admit_without_quota` is off (§10).

### 9. Where limits are set and seen

Both ways work, and quota-enforcement is the only place limits are stored:

- **In Studio**: Platform › Organizations › an organization › Limits — a table
  of resource, limit, used — where the platform administrator edits limits;
  the kit writes them as quota-enforcement policies.
- **Directly**: quota-enforcement's REST (`policies`, `bulk`). Studio keeps no
  copy, so a limit set there shows on the next read.
- The organization's administrator sees the same table read-only, with "ask
  your platform administrator to raise it".

Buying or changing a plan in Studio waits for BSS orders and subscriptions.

### 10. A new organization's limits

The `quotas` kit keeps a limit template per organization type (an ordinary
organization, a Learning one — project types and org presets, PR #867),
whose numbers the platform administrator sets. When an organization is
created, the kit writes its template's policies to quota-enforcement. With no
template for its type an organization is unlimited, so rolling the kit out
stops no one already working. A template is what a BSS plan replaces later.

### 11. Where Studio asks

| Resource | Quota | Where |
|---|---|---|
| LLM tokens through the gateway | consumption, monthly | `llm_proxy/providers.rs` `forward`, `chat`, `complete_with`: refuse when spent, debit after the answer |
| IDE sessions running; session hours, CPU-seconds | allocation; consumption | `studio_session/service.rs` `create`, right before the launch — after the reuse of a running session, so reopening one never meets the limit; given back on stop, by the reaper and on replacing a dead session |
| Environments, previews | allocation | `environments/service.rs` `put_environment`, preview creation; returned on removal and by the preview sweep |
| Deploys, builds | consumption | `environments/service.rs` `request_deploy`, `request_build` |
| Projects | allocation | `organizations/project_create_rest.rs` `create_project`, before approval |
| Workspaces | allocation | a Studio endpoint in front of account-management's (the portal calls account-management directly today) |
| Members | allocation | `user_profile/service.rs` `invite`, taken on acceptance |
| Organizations per owner | — | stays `max_owned` |

Storage has no single place to ask and is left for later.

### 12. Phases

1. The admission port, the `quotas` kit with a `quota-resolver` client, IDE
   sessions as the first resource, limits set through quota-enforcement's
   REST.
2. The other resources of §11, reconciliation, the Limits screens of §9, the
   templates of §10.
3. LLM tokens through the gateway.
4. BSS entitlements as a source; plans in the portal once BSS subscriptions
   exist.

**Phase 1 as built (2026-12-07).** The core port (`studio-backend/src/admission.rs`,
default admits), the `quotas` kit (built-in, opt-in, requires `org-costs`,
gear `studio-quotas` in `src/quotas/`) and IDE sessions as the first
resource: `studio_session/service.rs` `create` reserves one
`studio.sessions.running` right before the launch (after the reuse check, so
reopening a running session is never refused), commits once it runs,
releases when the launch fails or loses a race, and `stop`, `end_all_of`,
the reaper and a dead session's replacement give it back. 429 and 503 as in
§3 and §6 (`docs/errors-catalog.md`). Session hours as consumption,
reconciliation and screens are phase 2.

**Phase 1b as built (2026-12-21, #1179): the client.** The kit asks the
platform's quota-resolver through `cf-gears-quota-resolver-sdk` =0.1.0 and
its REST client (`rest-client`), the last release on toolkit 0.16.0 and
toolkit-security 0.16.0 that Studio pins (0.1.1 needs toolkit-security 0.17):
`POST {resolver_url}/quota-resolver/v1/platform/{acquire-lease,commit-lease,
release-lease,return-amount,debit,quota-state}` (`quotas/remote.rs`), the
organization's tenant as the tenant and as its one quota subject
(`gts.cf.core.quota.subj.v1~cf.core.quota.tenant.v1~`). The credential is
the deployment's platform-plane one, which the client attaches as
`X-ToolKit-Internal-Token`: a projected ServiceAccount token
(`resolver_token_path`, re-read as it rotates, the same `kube` `present`
credential the gateway uses for the kit-gears directory) or a shared secret
in the variable `resolver_token_env` names; neither is ever in the YAML.
Every profile carries `gears.studio-quotas.config` with `enforce:
${STUDIO_QUOTAS_ENFORCE:-false}`, `resolver_url`, `resolver_token_path` and
`resolver_token_env`; enforcing with no `resolver_url` keeps
`resolver::NotConnected` (503), and a credential that cannot be built stops
the boot. The client was preferred to linking the gears in process (that
would bring quota-enforcement's storage and engines into Studio's binary)
and to `#[toolkit::consumes]`, which takes the endpoint from Studio's own
service directory, where a platform quota-resolver does not register, and
the credential from the host's `oop_http.internal_auth`, which Studio's
profiles do not set.

- **Lost releases are found again.** A lease never committed nor released
  expires in quota-enforcement after `lease_ttl_secs` (300). A give-back
  quota-enforcement did not take (down, overloaded, a timeout) is kept in
  the kit and retried every `give_back_retry_secs` (60) for up to
  `give_back_for_secs` (a day), with the same idempotency key, so one that
  did land is not returned twice; one the resolver refused as such (`4xx`)
  is not retried. The owed list is in the process: a restart loses it, and
  phase 2's sweep (§8) finds those.
- **Read through MCP.** `GET /studio-quotas/v1/limits?organization_id=` and
  its tool `organization_limits`: per limited resource the tightest cap and
  its use, whether the kit applies and whether the deployment enforces, for
  anyone who reaches the organization (a 429 tells them the same numbers);
  503 `ORGANIZATION_LIMITS_UNAVAILABLE` when quota-enforcement cannot
  answer. There is no tool to set a limit yet: limits are set in
  quota-enforcement's REST (§9), and Studio writing them is phase 2 with the
  Limits screens.
- **Still to check on a running deployment.** Studio's metric
  `gts.cf.core.quota.metric.v1~cf.studio.session.running.v1~` (a gauge,
  tenant subjects only) must be registered in that deployment's
  types-registry, which Studio's in-process registry is not, and the
  credential must be one its quota-resolver accepts.

**The gear in its kit's crate (2026-12-21).** The port moved to the crate
kits implement, `studio_kit_ports::admission` (the core's `admission`
re-exports it), and the gear, its manifest and its tests to the kit's crate,
`kits/quotas/backend` (`quotas-kit`, linked as every `*-kit` dependency is)
and `kits/quotas/kit.json`. A reservation, a debit and a read of the limits
take the core's proof of the organization (`Reached`): studio-session
vouches for the organization of a workspace its caller reaches, the delivery
kit reserves a preview (`studio.previews.running`) on the proof its deploy
already holds, and the kit counts nothing for another organization. The
gear's name, its configuration, its route and tool, the error codes and the
metrics are unchanged; the core and the delivery kit ask only the port, and
without the kit, or with it stood down, everything is admitted and nothing
is counted.

## Consequences

- An installation decides whether anything stops by including the `quotas`
  kit; without it Studio is unchanged.
- Studio is quota-enforcement's first consumer; its API is experimental and
  has broken recently, so the kit pins it and absorbs the breaks.
- Every create path in §11 gains a reserve and a commit or release, and a
  failure path that must release.
- Limits on the organization only: a single project can use up its
  organization's whole quota until per-project quotas arrive.
- A quota-enforcement outage stops creation everywhere; its availability
  becomes Studio's.

## More Information

- Design discussion: the decisions of 2026-12-07 are §1–§10; issue #1151.
- BSS state as of 2026-12-02 (`gears-rust` main): products, pricing, orders
  (draft only), ledger, approvals are code in preview; subscriptions,
  entitlements, rating, contracts, accounts are design; BSS commercial quotas
  (`gears/bss/docs/quotas`) are a proposed design whose first profile is
  allocation quotas.
- quota-enforcement P1 counts per subject with no walk up the tenant tree.

## Traceability

- Code: `studio-backend/crates/studio-kit-ports/src/admission.rs` (the port,
  re-exported by `studio-backend/src/admission.rs`), `kits/quotas/backend/`
  (the kit's gear; `remote.rs` the quota-resolver client, `rest.rs` the limits
  read), `studio-backend/src/studio_session/service.rs` (the first call
  site); later `studio-backend/src/` (`llm_proxy/`,
  `studio_session/`, `environments/`, `organizations/`, `user_profile/` call
  sites), the `quotas` kit, `studio-frontend` Platform › Organizations
- Extends: ADR-0079, ADR-0081; `docs/design/studio-usage.md`
