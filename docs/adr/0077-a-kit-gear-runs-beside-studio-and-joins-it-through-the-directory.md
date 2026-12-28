---
type: adr
status: accepted
date: 2026-11-23
---

# ADR-0077: A kit's gear runs beside Studio and joins it through the directory; an organization's kit code runs as its own service

**ID**: `cpt-studio-adr-kit-gears-at-runtime`

Status: **accepted** (2026-12-16, Amendment 1; amended 2026-12-17, Amendment 2; amended 2026-12-21, Amendments 3 and 4; amended 2026-12-25, Amendment 6) · Date: 2026-11-23 · Builds on `cpt-studio-adr-shell-and-kits` (ADR-0068 §8–§10: a kit service, WebAssembly functions, kits as OCI artifacts), `cpt-studio-adr-spec-mapping-kit` (ADR-0074 amendment C: a kit's strategy run by a service the organization connects), `cpt-studio-adr-component-tiers` (ADR-0042: platform and organization tiers), `cpt-studio-adr-one-platform-release` (ADR-0075) · Design: `cpt-studio-design-kit-gears-runtime`

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [1. Who publishes the kit decides how its code runs](#1-who-publishes-the-kit-decides-how-its-code-runs)
  - [2. The host is configured, not rebuilt](#2-the-host-is-configured-not-rebuilt)
  - [3. A kit names the gears it runs](#3-a-kit-names-the-gears-it-runs)
  - [4. Studio builds and deploys the gear, and the gear registers itself](#4-studio-builds-and-deploys-the-gear-and-the-gear-registers-itself)
  - [5. Every hop authenticates, and Studio holds the gear to the kit's permissions](#5-every-hop-authenticates-and-studio-holds-the-gear-to-the-kits-permissions)
  - [6. The contribution points take a kit gear](#6-the-contribution-points-take-a-kit-gear)
  - [7. An organization's kit runs code as its own service, by contract](#7-an-organizations-kit-runs-code-as-its-own-service-by-contract)
  - [8. WebAssembly and rebuilding keep their place](#8-webassembly-and-rebuilding-keep-their-place)
- [Phases](#phases)
- [Amendment 1: accepted for platform kits only; organizations' backends deferred](#amendment-1-accepted-for-platform-kits-only-organizations-backends-deferred)
- [Amendment 2: wave 4's decisions; the kit's CI builds the gear's image](#amendment-2-wave-4s-decisions-the-kits-ci-builds-the-gears-image)
- [Amendment 3: the pilot runs on Dev](#amendment-3-the-pilot-runs-on-dev)
- [Amendment 4: a kit gear's proofs and credentials out of process](#amendment-4-a-kit-gears-proofs-and-credentials-out-of-process)
- [Amendment 6: platform-only, and a linked kit's function answered by its gear at the deployment's choice](#amendment-6-platform-only-and-a-linked-kits-function-answered-by-its-gear-at-the-deployments-choice)
- [Consequences](#consequences)
- [Confirmation](#confirmation)
- [Open questions](#open-questions)

<!-- /toc -->

## Context and Problem Statement

Kits already bring types, screens, rules and claims without a redeploy
(ADR-0068, ADR-0070, ADR-0071), and micro-frontends load at run time. Code is
the exception. A manifest may declare `functions` (`wasm` | `agent`) and
`services`, but nothing runs them; Project lifecycle's one function is compiled
into studio-kits. Every gear is linked into one backend binary
(`studio-backend/src/registered_gears.rs`), so a kit that needs a gear today
needs a Studio release.

The owner asks: **can a kit's gear start up and work with Studio's backend,
without rebuilding the backend binary?**

The platform's answer, read from gears-rust at `36e51d81` and from the crates
Studio pins (toolkit 0.13.1, api-gateway 0.7.4, service-discovery 0.4.2), is
yes. A gear runs out of process with its own HTTP server, probes and drain. It
registers its REST endpoint and OpenAPI with the directory (service-discovery,
formerly gear-orchestrator) and heartbeats. The embedded api-gateway
reverse-proxies its exposed routes with the route auth policy applied. The PDP
answers over `/authz-resolver/v1/evaluate`, and types-registry takes GTS
publications over REST. Studio has none of it switched on: grpc-hub listens on
a Unix socket, the gateway proxy is off, and no kit can say "run this gear".

Two platform gaps decide who may use this. A remote gear acts only with the
caller's bearer token, because there is no service identity per tenant and no
token exchange. A remote gear cannot be a plugin of an in-process host
(remote plugins are P2). The evidence, file by file, is §2 of the design.

## Considered Options

1. **Kit gear as a joined service.** Studio builds the gear's image via
   Gearbox and deploys it beside the backend. The gear registers itself in
   Studio's directory and is routed by the gateway.
2. **WebAssembly functions in process** (wasmtime) for small logic
   (ADR-0068 §9).
3. **External service by contract.** The organization connects an endpoint,
   as for assembly strategies (ADR-0074 C).
4. **Rebuild Studio with the kit's gears.** Studio is a Gearbox product.

The comparison covers security, tenancy, cost, and operations on Dev, Test,
the stand and the Desktop. It is in §4 of the design.

## Decision Outcome

Chosen: **1 for kits whose publisher the platform trusts, 3 for an
organization's own kits**. 2 comes after the pilot under the same capability
model, and 4 stays the promotion path.

### 1. Who publishes the kit decides how its code runs

A joined gear holds the person's token on every call, so where kit code runs
follows the publisher:

| Publisher | Kit code runs as |
|---|---|
| Constructor, or a kit the platform curated (ADR-0042 platform tier) | a **joined kit gear**: one shared instance per platform, beside the backend |
| An organization, for itself | **its own service by contract**, an endpoint the organization binds; later also WebAssembly functions |

```mermaid
flowchart LR
    subgraph platform["Platform-tier kit"]
        KG["kit gear pod"] -->|"registers"| D["Studio's directory"]
        W["api-gateway"] -->|"proxies /cf/kit-…"| KG
    end
    subgraph org["Organization's kit"]
        SK["studio-kits"] -->|"scoped token,<br/>url_guard"| X["the organization's service"]
    end
    P["Person"] --> W
    P --> SK
```

### 2. The host is configured, not rebuilt

The backend binary does not change. Its configuration gains, behind a
profile:

- grpc-hub on a TCP address with platform-plane auth enforced (`kube` SA tokens
  on Dev/Test, `shared_secret` on the stand);
- service-discovery limited to Studio's namespace, so each gear registers
  under its own name only;
- `api-gateway.gateway_proxy` on.

Without enforced platform auth the directory accepts any registration under
any name, so the TCP listener never opens without it.

### 3. A kit names the gears it runs

A new manifest section, `run_gears` (`kit_gear(...)` in `kit.gdl`), names
each gear the kit runs. Each entry has the gear id `kit-<slug>-<name>` (`kit-<slug>`
for a kit's only gear, Amendment 2), the
package and version (a gear is a published package, ADR-0078),
an optional image digest, its routes (all under `/<gear>/v1/`), the MCP tools
mapped to those routes, resources and whether it needs a database. Only a
platform-tier kit may carry the section. It is separate from `gears` (claims
on Studio's gears) and `services` (infra services, ADR-0065).

### 4. Studio builds and deploys the gear, and the gear registers itself

> Amended (Amendment 2): the kit's CI builds the image and Studio only pulls it by
> digest; a build through Gearbox remains only for organizations' code, deferred.

Installing the kit on the platform starts a run in studio-tasks, shown in
Background work. studio-environments builds or pulls the image. The build is
Gearbox's one-gear application: the kit package plus authn-resolver and the
deployment's authn plugin, at the platform release's versions. The image goes
into the platform's registry, pinned by digest.

studio-environments then deploys a release into Studio's own namespace, or a
compose service on the stand. The release has a service account named after
the gear, a NetworkPolicy, limits, and a database and role of the gear's own.

The gear registers itself and publishes its GTS types. Studio needs no
bridge. The run waits until the directory says the gear is ready, then turns
on the kit's claims, MCP tools and Inbox sources.

- An upgrade is a new digest.
- Uninstall stops the release once no organization has the kit, and keeps the
  data until a purge.
- An organization's install switches what the kit contributes on or off. It
  never starts a process.

### 5. Every hop authenticates, and Studio holds the gear to the kit's permissions

Each hop checks the request:

1. The gateway authenticates the person.
2. The kit gear re-validates the token with its linked authn-resolver.
3. The kit gear asks Studio's PDP about its own resources over REST.

The PDP gives a kit's resource type the tenant clamp from the first call.

The gear can replay the person's token to any Studio route, and the platform
cannot narrow it. Studio therefore adds a **kit egress check** on its own
routes. A call from a kit gear carries the gear's platform-plane identity;
Studio maps that identity to the kit and refuses every route the kit's
approved `permissions` do not list. WebAssembly host functions will go
through the same check.

Until the check exists, a joined gear's publisher is trusted, which is why
§1 limits joined gears to the platform tier.

### 6. The contribution points take a kit gear

- **Routes** are served at `/cf/<kit gear>/v1/…`. In-process routes win a
  clash, and the name rule keeps the two apart.
- **MCP tools** of `run_gears` are added by studio-kits, with schemas from
  the gear's OpenAPI in the directory. A tool call goes through the gateway
  as the person.
- **Inbox `endpoint` sources** may name a `GET` route of the kit's own gear
  that `permissions.reads` lists.
- **Claims and the model overlay** stay the manifest's (ADR-0070, ADR-0071).

### 7. An organization's kit runs code as its own service, by contract

ADR-0074 C is generalised from strategies to any kit route:

- **The contract.** `kit-service/v1` is `GET /v1/info` plus the routes the
  manifest declares, each with a schema.
- **The binding.** The organization binds the endpoint and secret as a
  `kit-service` connection, and the address passes `url_guard`.
- **The call.** studio-kits calls the service as the person, with a token
  Studio mints for that service: audience the service, the organization, the
  kit's scopes, five minutes. The person's IdP token never leaves Studio.
- **Deployment.** studio-environments may deploy the service into the
  organization's own environment.

### 8. WebAssembly and rebuilding keep their place

- **WebAssembly.** ADR-0068 §9 stands, built after the pilot. Its host
  functions go through the kit egress check, so a kit's `permissions` bind
  both kinds of code the same way.
- **Rebuilding.** Rebuilding Studio with a kit's gear is how a kit gear
  becomes core. It is also the fallback for a gear that has to be an
  in-process plugin until the platform has remote plugins.

## Phases

| Phase | Delivers | Depends on |
|---|---|---|
| 1 | Pilot on Dev (Amendment 3; first planned on the stand): Project lifecycle's phase function as the kit gear `kit-project-lifecycle-phase` (design §9) | 2, 3 |
| 2 | Dev/Test: `kube` platform auth, the kit gear chart, NetworkPolicy, deploy into the kits' namespace beside Studio's (Amendment 2, decision 8) | 3 |
| 3 | The kit egress check on Studio's routes | — |
| 4 | `kit-service/v1` for organizations' kits, optionally deployed by studio-environments | 3 |
| 5 | WebAssembly functions behind the same check (ADR-0068 phase 8) | 3 |
| 6 | Remote plugins and token exchange, when the platform has them | upstream |

## Amendment 1: accepted for platform kits only; organizations' backends deferred

Date: 2026-12-16 · Epic #1197 (decision 1 of 2026-12-15) · #1202 · Accepts this record
for §1's platform row, answers open questions 1 and 2, and defers §7 and phase 4.

Before the first external installation, the scope is:

- **Only the platform runs a kit's backend gear.** A platform administrator installs it,
  and one shared instance serves the whole installation (§1's first row, §4). This
  answers open question 1 (platform-tier kits only) and open question 2 (one shared
  instance). An organization's install switches what the kit contributes on or off and
  never starts a process, as §4 says.
- **An organization's kit has no backend of its own.** It ships micro-frontends, a model
  overlay, MCP tools and declarative parts only. A kit an organization adds that declares
  a backend (`run_gears`, or code of its own to run) is refused.
- **Per-organization backends are deferred.** §1's second row and §7 (`kit-service/v1`,
  an organization's code as its own service) are not built before the first external
  installation; phase 4 waits. They are deferred, not dropped.
- The platform kits planned on this scope: Gitea (ADR-0090 §1) and Tests (ADR-0091),
  each a gear run once beside Studio and installed by a platform administrator.

**Implemented** (2026-12-16): nothing of the joined gear yet. A kit's backend runs only
at platform level, linked into Studio's build (§8's rebuilding path): `kits/vendor-code`,
`kits/spec-graph`, `kits/mna` and `kits/dependency-map` are crates on `studio-kit-ports`
(ADR-0079 Amendment 1), which is what a kit gear beside Studio will build against.

**Pending (#1202):** phase 1, the pilot `kit-project-lifecycle-phase`; phase 2, Dev/Test;
phase 3, the kit egress check; a platform administrator installing and removing a kit
gear, and an organization's kit with a backend refused; upgrade and rollback with trust
from #1159 and #1009. Open questions 3 to 7 stay open.

## Amendment 2: wave 4's decisions; the kit's CI builds the gear's image

Date: 2026-12-17 · #1202 (wave 4 of #1197, step 0 of studio-kits §3.23) · Records
decisions 1 to 11 of studio-kits §3.23 as recommended there, changes §3 (the gear id) and
§4 (who builds the image), and answers open questions 3, 4 and 6.

1. **The pilot is the platform kit `project-lifecycle-phase`, with one gear
   `kit-project-lifecycle-phase`.** §3's id rule becomes `kit-<slug>` for a kit's only
   gear and `kit-<slug>-<name>` when a kit runs several; routes stay under
   `/<gear>/v1/`, so the pilot answers at `/cf/kit-project-lifecycle-phase/v1/…`. The
   built-in `project-lifecycle` keeps its in-process path for comparison. *Why:* the
   one-slug rule refuses a second kit named `project-lifecycle`, and a lone gear needs no
   second name. *Consequence:* the manifest check (step 1) accepts both forms and nothing
   else.
2. **The pilot lives in a public repository of the organization**, made from the layout
   of `docs/kits-in-their-own-repository.md` and naming `studio-kit-ports` by tag. *Why:*
   the first runs need no fetch or pull credential. *Consequence:* a private kit
   repository, and the credential it needs, comes after the pilot.
3. **The kit's CI builds the gear's image; Studio only pulls it by digest.** This
   **changes §4**: Studio no longer builds a platform kit's gear through Gearbox's one-gear
   application. A reusable workflow beside `kit-publish.yml` builds and pushes the image,
   and `run_gears[].image` carries its `sha256:` digest. studio-environments pulls that
   digest and deploys it; the rest of §4 (the run in studio-tasks, the release, the
   registration, the wait for `ready`) stands. A Studio-side build through Gearbox remains
   only for an organization's code, which Amendment 1 defers. *Why:* the publisher already
   builds and tests the gear, a build inside Studio needs a builder with rights in the
   platform's cluster, and the digest is what signatures (below) will vouch for.
   *Consequence:* the platform release no longer builds kit gears; each gear's CI does,
   against the versions of decision 6.
4. **Images live in ghcr**, under the publisher's organization, pulled by digest.
   This answers open question 4. *Why:* the kit's CI pushes there with no credential of
   Studio's, and a public pilot needs no pull secret. *Consequence:* a registry mirror in
   the cluster is a deployment's choice, not the kit's.
5. **The person's token before the egress check** (open question 3): accepted on the
   stand for the pilot only. The kit egress check (§5, phase 3) merges before any kit gear
   runs on Dev or Test. *Why:* the pilot proves the mechanism on Constructor's own code;
   Dev and Test hold real people's tokens. *Consequence:* the Dev/Test step depends on the
   egress check.
6. **Version coupling** (open question 6): a kit gear pins the gears-rust versions of the
   Studio release its `studio` range starts at. The range is checked at install and again
   when the gear registers (a label in its registration); a gear outside it is not routed.
   *Why:* the directory and contract versions must agree with the backend's, and the
   `studio` range already says which releases a kit supports. *Consequence:* a platform
   release that leaves a gear's range means a new gear release, not a rebuild by Studio.
7. **Deployment goes through a deployer port in studio-environments** with two drivers:
   `kubernetes` (a Helm release by the platform's own connection) and `external` (Studio
   records the desired digest and waits for the registration; the stand's compose script
   reads the desired state and starts the container). Studio never runs compose. *Why:*
   one run model for the cluster and the stand, without giving the backend a container
   runtime. *Consequence:* the pilot uses `external` first; `kubernetes` comes with
   Dev/Test.
8. **On Dev and Test, kit gears run in a namespace of their own beside Studio's**
   (`<studio>-kits`), outside the GitOps application, named in service-discovery's
   `platform_namespaces` with Studio's. *Why:* a namespace kept by GitOps prunes a release
   that is not in Git. *Consequence:* the deployer's grant covers that namespace only,
   which keeps it narrow.
9. **A gear's migrations are expand-only within a kit minor.** A rollback is offered to a
   digest of the same minor and refused across minors (`KIT_ROLLBACK_ACROSS_MIGRATION`).
   *Why:* a gear's migrations (`toolkit-db`) run forward only. *Consequence:* a kit that
   needs a breaking schema change ships it in a new minor.
10. **A gear's identity on the stand.** `shared_secret` gives every peer the same
    identity, so the egress check cannot tell gears apart there. It is enforced with
    `kube` identities only; on the stand it runs in report mode, unless the toolkit takes a
    secret per peer (a pilot check). *Consequence:* the check's enforcement is proved on
    Dev, its mapping on the stand.
11. **Ports a kit answers on the ClientHub** (`ProjectPhases`, metering,
    `GitSpaceProvider`) are out of wave 4. A kit that fills a hub port stays linked into
    Studio's build until the port has a REST projection the core calls through the
    directory. The pilot fills none. *Why:* a gear out of process cannot fill a ClientHub
    port. *Consequence:* wave 4 proves the mechanism on one gear rather than moving kits.

**Future work.** Signatures for gear images and `kit-dist` bundles (decision 12 of
§3.23, #1159, #1009) need an ADR of their own and are not decided here. Until it lands,
install by digest stays limited to platform administrators, as Amendment 1 requires.

**Implemented** (2026-12-17): nothing new; this amendment is step 0, docs only.

**Pending (#1202):** steps 1 to 9 of studio-kits §3.23. Open questions 5 and 7 stay open.

## Amendment 3: the pilot runs on Dev

Date: 2026-12-21 · #1202 (wave 4 of #1197) · Decided by the owner. Moves the pilot from the
local stand to Dev: supersedes decision 5 of Amendment 2, changes decisions 7 and 10, and
reorders the steps of studio-kits §3.23.

Amendment 2 placed the pilot on a local stand. That stand is retired and is not coming back,
so the pilot runs on Dev. What that changes:

- **Decision 5 is superseded.** No person's token reaches a kit gear before the kit egress
  check (§5, phase 3): the rule Amendment 2 set for Dev and Test now holds wherever a gear
  runs. The egress check (step 6) therefore merges before the pilot gear runs anywhere, and
  no kit gear ever holds a person's token unchecked.
- **Decision 7.** The deployer port comes with its `kubernetes` driver first, with the
  pilot. The `external` driver, there for the stand's compose script, is deferred, and
  dropped unless a future stand needs it. Studio still never runs compose.
- **Decision 10.** The gear's identity is a `kube` platform-plane identity from the start.
  The egress check is enforced on Dev; there is no report-mode phase. `shared_secret` (§2's
  setting for the stand) is not used for kit gears.
- **Decision 2 stands**: the pilot lives in a public repository of the organization. The
  repository is not created yet; creating it is the owner's call, and it stays pending.
- **The step order** of studio-kits §3.23 becomes: 1, 2 and 3 in parallel; 4, the pilot
  repository; 6, the egress check; 7, Dev: `kube` platform-plane auth and the `kubernetes`
  deployer, the gear run in the `<studio>-kits` namespace (decision 8); 5, install and
  remove, on Dev; 8, upgrade and rollback; 9, signatures. The steps keep their numbers.
- **Phases and confirmation.** Phase 1, the pilot, follows phases 2 and 3 (the table above),
  and the confirmation list below is proved on Dev. §4's compose service on the stand goes
  with the stand.

*Why:* the stand was the one place a person's token in a kit gear was to be accepted before
the check; without it, the check comes first. *Consequence:* the pilot's first run is on
Dev, with its `kube` identity and the check enforced, and the steps of §3.23 that named the
stand or compose (2, 4, 5, 6, 7) are rewritten.

**Implemented** (2026-12-21): this amendment; and step 1 of studio-kits §3.23, `run_gears`
read and checked (§3 and decision 1's id rule), refused on an organization's shelf with
`KIT_RUN_GEARS_NOT_ALLOWED` (as is a `wasm` function or `services`, Amendment 1), a gear
another platform kit runs refused with `KIT_GEAR_TAKEN`, and the parsed section in
`kits_describe` and the shelf previews.

**Pending (#1202):** steps 2 to 9 of studio-kits §3.23 in the order above; the pilot's
repository (decision 2), at the owner's call. Open questions 5 and 7 stay open.

## Amendment 4: a kit gear's proofs and credentials out of process

Date: 2026-12-21 · #1202 (wave 4 of #1197), step 3 of studio-kits §3.23 · Adds to §5, and
to ADR-0079 Amendment 3 for a gear beside Studio.

Inside Studio a kit's function acts in a tenant on the core's proof (ADR-0079 Amendment 3):
a `Reached` that only the core makes, with the process's one `Voucher`. A gear in a process
of its own cannot hold a value Studio's core made. Decided:

- **A gear's proof comes from Studio's answer, and from nothing else.** The gear's process
  has a voucher of its own. `studio_kit_ports::oop::run`, the gear's start, takes it before
  any of the kit's code runs and does not start when something took it first, so the
  kit's code makes no proof, as inside Studio. It hands the voucher to the port's remote
  implementations (`studio_kit_ports::remote`, feature `remote`). `RemoteAccess` asks
  Studio, as the caller, whether the caller reaches a tenant
  (`GET /studio-kits/v1/kit-runtime/reach`). Studio checks it as a kit function's route
  does (`ProjectAccess::reach`) and answers the tenant and the subject. The gear makes the
  proof only when the answer names the tenant and the subject it asked about; a refusal, or
  an answer about anything else, makes none. A kit's scope in a project
  (`RemoteObjects::applies`) is made the same way, from Studio's answer about that project.
- **The proof is the gear's convenience; Studio stays the authority.** The kit-runtime
  port's REST routes (`/studio-kits/v1/kit-runtime/…`, `studio_kit_ports::runtime_api`)
  take ids and the caller's token, never a proof or a scope. Each proves again that the
  caller reaches the tenant (404 when not) and acts as the caller acting there, so a write
  goes to the PDP as a kit function's does inside Studio. A gear that forged a proof, or
  replayed its caller's token with ids of its own choosing, reaches nothing its caller
  does not reach.
- **Two credentials on every call.** The person's token travels in `Authorization`, and the
  gateway validates it as for any route. The gear's platform-plane token travels in Studio's
  own header, `x-studio-kit-gear-token`. The toolkit's platform-plane header cannot carry
  it: api-gateway (0.7.7) and the toolkit's HTTP middleware (0.3.9) refuse a request that
  presents both a bearer and `x-toolkit-internal-token` (`MIXED_CREDENTIALS`, one plane
  per request). Each route checks the gear's token and holds the route's `kit` to the
  gear's own kit: 403 `KIT_GEAR_UNVERIFIED` or `KIT_GEAR_OTHER_KIT`. Mapping a token to its
  kit is the kit egress check's work (§5; studio-kits §3.23 step 6), which reads the same
  header. Until that check exists, Studio refuses every such call with
  `KIT_GEAR_UNVERIFIED`. Nothing is lost by this: no gear runs beside Studio before the
  check (Amendment 3).
- **The gear reads its token from a file.** The token is the projected service-account
  token at `/var/run/secrets/studio/platform-plane/token`, or a file or variable the gear's
  environment names, and the gear reads it again as the kubelet rotates it. Reading a file
  needs no Kubernetes client, so `studio-kit-ports` does not link the toolkit's `k8s-auth`.
  A gear whose `oop_http.internal_auth` is `kube` verifies inbound platform-plane tokens
  with a TokenReview, which needs `k8s-auth`. The gear's own binary turns that feature on;
  the ports crate does not.
- **ClientHub-only ports stay in process** (Amendment 2, decision 11). The remote side
  implements `KitObjects` and `ProjectAccess` and nothing else.

*Where the `k8s-auth` blocker still applies.* Studio verifies no `kube` token yet.
grpc-hub and api-gateway need `k8s-auth` for it (studio-kits §3.23 step 2), and so does
Studio's check of a gear's token (step 6), unless Studio runs the TokenReview with a
Kubernetes client of its own. A gear's binary that turns `k8s-auth` on builds, provided
nothing else in it pins another `k8s-openapi` API version. The ports crate and the remote
path need none of it.

**Implemented** (2026-12-21): step 3 of studio-kits §3.23. `studio-kit-ports` 0.3.0 (not
yet tagged) has `runtime_api`, the routes and their check (`KitGearCheck`), and, behind the
feature `remote`, `remote` and `oop`. studio-kits serves the routes over its in-process
ports, with the fail-closed gear check above. The Project lifecycle kit's tests run over
both implementations (`remote-tests`).

## Amendment 6: platform-only, and a linked kit's function answered by its gear at the deployment's choice

Date: 2026-12-25 · #1202 (wave 4 of #1197) · Makes Amendment 1's scope (decision 1 of
2026-12-15) the record's standing scope, changes Amendment 2, decision 1 (what the pilot
is), and adds how a deployment chooses where a linked kit's function runs. Independent of
Amendment 5, which is about the deployer: nothing here depends on it or changes it, and
the number 5 is left to it.

**The scope, in force wherever this record says otherwise.** §1 and §7 were written for
two publishers; before the first external installation there is one runtime for a kit's
backend, the platform's:

- **Only the platform runs a kit's backend gear.** A platform administrator installs it
  from the platform shelf or as a base kit, and one shared instance serves every
  organization of the installation (§1's first row, §4).
- **An organization's kit has no backend.** It ships micro-frontends, a model overlay, MCP
  tools and declarative parts. An organization's shelf refuses a kit that brings code to
  run (`run_gears`, a `wasm` function, `services`) with `KIT_RUN_GEARS_NOT_ALLOWED`, on
  preview, add and refresh; this is enforced since Amendment 3.
- **Per-organization gears are deferred**: §1's second row, §7 (`kit-service/v1`) and
  phase 4 are not built before the first external installation. Deferred, not dropped:
  reopening them takes an amendment that answers open question 7 first.

**1. The pilot is the built-in kit's own gear.** Amendment 2, decision 1 made the pilot a
second platform kit, `project-lifecycle-phase`. It is instead the built-in kit
`project-lifecycle`'s gear `phase`, with the same id, `kit-project-lifecycle-phase`, the
`kit-<slug>-<name>` form decision 1 already allows. The gear is built from the kit's own
crate (`kits/project-lifecycle/backend`) and serves its handlers under its own name
(`kits/project-lifecycle/gear`). *Why:* the function acts for its kit, and Studio holds a
gear to its own kit (Amendment 4, `KIT_GEAR_OTHER_KIT`), so a second kit's gear could not
act for `project-lifecycle`; a second kit would also bring the same model overlay twice.
*Consequence:* the comparison decision 1 wanted, in process against out of process, is
the same kit under the two modes below, not two kits.

**2. The deployment chooses where a linked kit's function runs; in process stays the
default.** A kit linked into Studio's build (§8's rebuilding path) may have its routes
answered by its gear beside Studio:

- **The choice** is the deployment's, kit by kit: `STUDIO_KIT_FUNCTION_GEARS`, `kit=gear`
  pairs (the chart's `backend.kitGears.functions`). Unset, every linked kit's function
  answers in process, as before. The core names no kit: the pairs are configuration.
- **Studio's routes stay.** studio-kits still mounts the function's routes, so the API
  contract, the claimed-route gate (`KIT_NOT_INSTALLED`) and every client are the same in
  both modes. Their handlers do not run: studio-kits forwards each request as it came,
  with the caller's token and without any platform-plane header, to the gateway's route of
  the gear, `/cf/<gear>/v1/<the rest of the path>`, which the gateway proxies to a ready
  instance (§6). A gear that is not running answers 503.
- **MCP tools follow.** A kit's tools call its Studio routes, so they reach the gear with
  nothing of their own changed.
- **ClientHub ports stay in process** (Amendment 2, decision 11): the function is still
  started inside Studio for the ports it fills, read-only for Project lifecycle (a
  project's phase on the rollups' rows).
- **At start** Studio refuses a pair whose kit links no function this deployment runs,
  whose gear is not one of the kit's names (decision 1's rule), or any pair while the
  `kit-gears` host profile is off or its gateway does not proxy.

*Why:* the pilot proves the mechanism on code that already runs in process, and a
deployment can switch back by configuration, without a backend release either way.
*Consequence:* switching a kit to its gear is a configuration change plus the gear's
deployment; `GET /studio-kits/v1/kit-gears` (MCP `kit_gears`) answers the pairs beside
the directory's instances.

**3. Nothing about trust changes.** Amendment 3 stands: no person's token reaches a kit
gear before the kit egress check (§5, phase 3), so no deployment names a pair before it
merges. Until then Studio's kit-runtime routes refuse every gear's call
(`KIT_GEAR_UNVERIFIED`, Amendment 4), so a gear answers nothing on its own even if
deployed. When the check maps a verified `kube` identity to a gear, a linked kit's gear is
the deployment's pair, and a platform kit's gear its `run_gears` entry; either way one
gear is one kit.

**Implemented** (2026-12-25): this amendment; the gear `kit-project-lifecycle-phase`
(`kits/project-lifecycle/gear`, a binary on `studio_kit_ports::oop::run` and the remote
ports, with an example configuration); the deployment's choice, the forwarding and its
start-time checks in studio-kits (`kit_registry/function_gears.rs`), the pairs in
`kit_gears`, and the chart's `backend.kitGears.functions`.

**Pending (#1202):** the kit egress check and Studio's verification of a gear's `kube`
token (studio-kits §3.23 step 6, blocked on `k8s-auth` as Amendment 4 says); the gear's
image, built by its CI and pushed by digest (step 4, with the kit's own repository at the
owner's call); its deployment on Dev (step 7); a platform administrator installing and
removing a platform kit's gear through the deployer (step 5); upgrade and rollback (step
8) and signatures (step 9).

## Consequences

- Good: a platform kit's gear ships, upgrades and rolls back without a
  backend release. Its failure stops its own routes, not Studio.
- Good: nothing in the platform has to change for the pilot. The host side is
  configuration in versions Studio already pins.
- Good: an organization's code never holds a person's IdP token and never
  runs inside Studio's trust boundary.
- Bad: a pod per kit gear, a database per gear, and a TCP directory to secure
  and operate.
- Bad: a joined gear sees every organization that installed the kit. Its
  tenant isolation is its own code's and the PDP's, as for any gear, and
  until the egress check it can call any Studio route as the person.
- Bad: a kit gear builds against the platform release, so a platform bump is
  a rebuild of every kit gear.

## Confirmation

The pilot's exit criteria (design §9), all on Dev (Amendment 3; first written for the
stand), with the backend's image digest the same before install, after install and after
uninstall:

- the kit gear's routes behave as the in-process ones, including the PDP's
  403;
- nothing answers without a token, and a registration under another gear's
  name is refused;
- MCP tools and an Inbox endpoint source work through Studio;
- the gear's type is in types-registry;
- a killed gear turns to 503 within its lease and comes back by itself;
- uninstall removes its routes within one proxy sync;
- proxied p95 overhead is under 10 ms.

## Open questions

1. ~~Only platform-tier kits may run a joined gear (recommended), or also
   organizations?~~ Platform-tier kits only: Amendment 1.
2. ~~One shared instance per platform (recommended), or per organization?~~ One shared
   instance: Amendment 1.
3. ~~Accept the person's token in Constructor's kit gears until the egress check
   (phase 3), or build the check first?~~ Accepted on the stand for the pilot only; the
   check merges before Dev/Test: Amendment 2. The check first, before any kit gear runs:
   Amendment 3.
4. ~~Where platform kit gear images live: the cluster's registry or ghcr.~~ ghcr:
   Amendment 2.
5. WebAssembly after the pilot, as ADR-0068 §9 says, or dropped for agent
   functions plus `kit-service/v1`?
6. ~~Does a platform release bump rebuild every kit gear, or may a kit gear
   keep its toolkit within a compatible minor?~~ A gear pins the gears-rust versions of
   the Studio release its `studio` range starts at, checked at install and at
   registration: Amendment 2.
7. May an organization's service call back into Studio (a Studio-signed,
   kit-scoped token), or return results only?
