---
type: design
status: proposed
owner: studio-team
---

# Technical Design — the kit market

- [ ] `p2` - **ID**: `cpt-studio-design-kit-market`

**What this covers.** A market of kits is a service of its own. A Studio
installation registers with it once and reads it as one more source of
shelves. Kits can be paid, and Glasshouse's kits stay in their private
repository. This document gives:

- the market's components;
- an API sketch;
- the install sequence and the licence's lifecycle;
- the data model;
- the threat notes;
- the MCP tools;
- the phases.

**Related documents.**

- The decision is [ADR-0095](../adr/0095-a-kit-market-is-a-service-of-its-own-and-a-source-of-shelves.md).
- The kit model it extends is [studio-kits](studio-kits.md) (§3.9 an
  organization's shelf, §3.12 screens at run time, §3.17 kits from their own
  repository, §3.23 wave 4, §3.25 editions).
- The runtime trust it follows is [kit gears at run time](kit-gears-at-runtime.md).
- The publisher's side of today's path is
  [kits in their own repository](../kits-in-their-own-repository.md).

**Not decided here.** The signature scheme belongs to the record that
ADR-0077 Amendment 2 asks for. The artifact's layout belongs to #1009. This
document only says what the market adds to both.

## Table of Contents

- [1. The short answer](#1-the-short-answer)
- [2. Terms](#2-terms)
- [3. What exists, and what the market builds on](#3-what-exists-and-what-the-market-builds-on)
- [4. Components](#4-components)
- [5. Who may install what](#5-who-may-install-what)
- [6. API sketch](#6-api-sketch)
- [7. The artifact and its two signatures](#7-the-artifact-and-its-two-signatures)
- [8. The install sequence](#8-the-install-sequence)
- [9. The licence](#9-the-licence)
- [10. Paid kits: plans, entitlements, billing, payouts](#10-paid-kits-plans-entitlements-billing-payouts)
- [11. Private catalogues](#11-private-catalogues)
- [12. Air-gapped installations](#12-air-gapped-installations)
- [13. Data model](#13-data-model)
- [14. MCP tools](#14-mcp-tools)
- [15. Threat notes](#15-threat-notes)
- [16. Where the service lives](#16-where-the-service-lives)
- [17. Phases](#17-phases)
- [18. Open questions for the owner](#18-open-questions-for-the-owner)
- [19. Traceability](#19-traceability)

## 1. The short answer

- **The market is a service.** It lists kits, takes them from their
  publishers' CI, stores them as OCI artifacts, countersigns them, entitles
  customers, issues licences, bills, and pays publishers.
- **Studio reads it as one more source of shelves.**
  - Adding a market kit pulls it by digest and verifies the publisher's and
    the market's signatures.
  - For a paid kit, Studio also checks a licence it can verify offline.
  - An administrator approves what the kit declares, and the kit goes onto
    the organization's or the platform's shelf.
  - From the shelf on, nothing in Studio's install path is new.
- **The strong control is the market's registry.** It serves bytes only
  against an entitlement. Studio's own licence check is real on a hosted
  installation, and contractual on a self-managed one whose code is public.

## 2. Terms

| Term | Meaning here |
|---|---|
| Hosted installation | A Studio installation Constructor runs for many organizations |
| Self-managed installation | A Studio installation a customer runs for itself |
| Air-gapped installation | A self-managed installation with no route to the market |
| Listing | A kit in the market: its slug, publisher, page, plans and versions |
| Customer | Who holds entitlements: an organization of a hosted installation, or a self-managed installation |
| Entitlement | A customer's right to a listing under a plan, for a period. It decides whether the registry serves the kit's bytes |
| Licence | A signed token that states an entitlement, verified offline by Studio and by a kit's gear |
| Listing statement | The market's countersignature: a signed statement about one digest (§7) |
| Revocation list | The market's signed list of yanked and blocked digests and revoked publisher keys |
| Kit mirror | Where an installation keeps the artifacts it installed: a registry it names, or its database |
| Suspended | A paid kit installed without a valid licence: kept, not served (§9) |

## 3. What exists, and what the market builds on

| Need | On main | Missing |
|---|---|---|
| Shelves | The organization's shelf and the platform's shelf. Each reads a repository through a connection and pins a `kit-dist` commit. Both have MCP tools and `STUDIO_KIT_PLATFORM_SOURCES` (studio-kits §3.9, §3.17) | An origin that is an artifact by digest rather than a commit |
| Compatibility | `studio` range (`KIT_STUDIO_INCOMPATIBLE`), `kit_api`, shared-module ranges at pack and at load, editions (`KIT_NOT_IN_EDITION`), one slug per kit (`KIT_SLUG_TAKEN`) | None. The market checks the same things at ingest |
| Registry client | `studio_kit_ports::registry`: login to a registry, list it, copy by digest (ADR-0048, ADR-0062) | Pulling a kit artifact and its referrers |
| Signatures | None. Recommended: cosign with listed keys (studio-kits §3.23 decision 12) | The signature record; verification at add, upgrade and rollback (`KIT_SIGNATURE_INVALID`) |
| Consent | `permissions` in `kit.json`, checked against claims and Inbox sources | A record of what an administrator approved |
| Dormant types | `DOMAIN_TYPE_DORMANT`, read-only types kept after a kit leaves (ADR-0070) | Their use for a suspended kit |
| Connections | Provider kinds with drivers; credentials in credstore; sign-in for compute connections (studio-connector) | The `kit-market` kind |
| Kit gears | Designed (ADR-0077), pilot pending (#1202) | Everything of wave 4 |
| Billing | The platform's BSS: `rate-provider` published, orders, products and pricing as crates; subscriptions, entitlements and rating design only (ADR-0085) | Everything a market sells with |

## 4. Components

```mermaid
flowchart LR
    subgraph pub["Publisher"]
        CI["the kit's CI<br/>(OIDC identity)"]
    end
    subgraph market["Kit market (its own service)"]
        ING["Ingest<br/>checks, review"]
        CAT["Catalogue API"]
        REG["OCI registry<br/>+ token service"]
        SIG["Countersigner<br/>(key in a KMS)"]
        ENT["Entitlements<br/>+ licences"]
        BIL["Billing"]
        PAY["Payouts"]
        TEL["Publisher telemetry"]
        ACC["Publisher and<br/>customer accounts"]
    end
    subgraph studio["A Studio installation"]
        MK["market kit<br/>(gear studio-market)"]
        KR["kit registry (core)<br/>verify, consent, licence"]
        SH["shelves + installer"]
        MIR["kit mirror<br/>(registry or DB)"]
    end
    BP["billing provider"]
    PP["payout provider"]
    CI -->|"OIDC → upload token,<br/>push, submit"| ING
    ING --> REG
    ING --> SIG
    SIG --> CAT
    MK -->|"search, describe"| CAT
    MK -->|"entitle"| ENT
    MK -->|"pull by digest"| REG
    ENT --> REG
    ENT --> BIL
    BIL -->|"OAGW"| BP
    PAY -->|"OAGW"| PP
    MK --> KR
    KR --> MIR
    KR --> SH
    MK -.->|"opt-in counts"| TEL
```

### 4.1 The market's components

| Component | Responsibility | Notes |
|---|---|---|
| Catalogue API | Search, a kit's page, versions, compatibility with a `studio` version, plans | Public for public listings. An installation's token adds private listings and its entitlement state |
| Accounts | Publishers' and customers' tenants, people, roles (owner, developer, billing) | Account management of the platform |
| Publisher verification | Levels `constructor`, `partner`, `verified`, `unverified`. A proven domain for `verified`; a legal entity to sell, checked by the payout provider | |
| Ingest | OIDC trust per publisher (issuer, repository, workflow, ref); upload tokens; submissions; automated checks; the review queue | §6.6 |
| Registry | OCI distribution: one repository per kit, gear images beside it, referrers for signatures and attestations | Pulls only with a token the market issues against an entitlement |
| Countersigner | Signs the listing statement of each approved digest, and the revocation list | Its key is in a key-management service; key set rotation is signed by an offline root |
| Entitlements and licences | Customers' rights by plan and period; licence tokens; trials once per kit and customer | §9, §10 |
| Billing | Checkout, invoices, subscription state, webhooks from the provider | The provider is open (§18) |
| Payouts | Statements per publisher and period, transfers through the payout provider | Revenue share is open (§18) |
| Publisher telemetry | Aggregated installs, versions, Studio versions, states, trials and conversions | Small counts are not shown (§15) |

### 4.2 Studio's side

The split follows ADR-0079: the core keeps what any shelf needs, and a kit
brings the market.

- **The core's kit registry** (needed by #1159 for any artifact by digest):
  - **Origins.** A shelf entry gains an origin of kind `market` or `bundle`,
    beside `repository`, with a version and a digest.
  - **Verification.** Signatures against the installation's trust
    configuration: the publisher keys the platform lists, the market's key
    set and its pinned root.
  - **The kit mirror.** The core copies the artifact there by digest and
    serves the bundle files from there.
  - **Consent.** It records the hash of what an administrator approved, and
    refuses an install that has none (`KIT_CONSENT_REQUIRED`).
  - **Licences.** It stores licences and checks them when a kit is added,
    installed, upgraded and served.
  - **Bundle import.**
- **The `market` kit** (a platform kit, its gear `studio-market`, optional in
  the `studio` edition and absent from `glasshouse`):
  - the `kit-market` connection's driver;
  - registration;
  - search and describe;
  - entitlements;
  - the pull;
  - the licence refresh schedule;
  - reading the revocation list;
  - the platform's market policy;
  - the library's Market section;
  - two Inbox sources, `licence-expiring` and `update-available`;
  - the MCP tools.

The browser never talks to the market. Studio's backend proxies every call,
so it can apply the policy, the edition and the `studio` range. The
installation's credential stays in credstore, and the portal's future CSP
keeps `connect-src 'self'`.

## 5. Who may install what

What a kit contains decides who may install it, and the platform's policy
narrows that further. This follows the trust table of
[kit gears at run time](kit-gears-at-runtime.md) §4 and ADR-0077's
amendments.

| Kit contains | Runs as | Who may install it from the market | On condition that |
|---|---|---|---|
| Model overlay, rules, agent functions, Inbox queries, working material, MCP tools over Studio's routes | no code; the kit's principal through the PDP, or the caller | an organization's kit administrator | the policy admits the publisher |
| Screens (FrontX bundles) | **code in the portal's origin with the member's session** (studio-kits §3.12) | an organization's kit administrator | the policy admits the publisher *for screens* (default: `constructor`, `partner`) |
| WebAssembly functions | a sandbox in the backend, host functions through the egress check | an organization's kit administrator | the runtime exists (#1008), and ADR-0068 Amendment 1 lifts its hold on an organization's code |
| A backend gear (`run_gears`) | a joined gear holding people's tokens (ADR-0077) | platform administrators only | the publisher is trusted by the platform; the image comes from the market's registry by digest; the egress check is in place |

A kit is placed in the row of its heaviest part. The listing statement states
that row (`contents`), and Studio derives it again from the manifest at add
time. If the two disagree, the kit is refused.

**The platform's policy** lives on the platform root's document, and a
platform administrator sets it through `kit_market_policy_set`:

```json
{
  "enabled": true,
  "organization_install": ["declarative", "screens"],
  "publishers": { "min_verification": "partner", "allow": [], "deny": [] },
  "screens_publishers": { "min_verification": "partner" },
  "organizations_may_buy": true,
  "listings": null
}
```

- `organization_install` names the rows an organization administrator may use.
- `listings`, when set, is an allowlist of slugs.
- A deployment's edition can switch the market off; the policy cannot switch
  it back on (§11).

**Why screens are a row of their own.**

- A bundle can call every route the member can call.
- The kit's `permissions` bind its rules, functions and gear, not its screens.
- The portal sets no Content Security Policy today, so a screen can also send
  what it reads elsewhere.

The consent screen therefore says "this kit's screens act as you". Before
the first screen from a publisher outside Constructor and its partners:

- the portal sets `connect-src 'self'` (studio-kits §3.12 already lists what
  a CSP must keep);
- the owner decides whether such screens run framed on another origin
  (ADR-0021) instead (§18, question 7).

## 6. API sketch

All the market's routes are under `/v1`. Paths only; the market's address is
the connection's.

### 6.1 Catalogue

| Method | Path | What it does |
|---|---|---|
| `GET` | `/v1/kits?q=&level=&contains=&pricing=&publisher=&studio=&edition=&cursor=` | Search. `studio` is the caller's version, and `compatible` is answered per kit. An installation's token adds its private listings and its entitlement state |
| `GET` | `/v1/kits/{slug}` | A kit's page: publisher and verification, description, `contents`, the latest version's permissions, plans, documentation and support |
| `GET` | `/v1/kits/{slug}/versions?studio=` | Versions: `version`, `digest`, `studio`, `kit_api`, `contents`, `permissions_hash`, `channel`, `released_at`, `yanked`, `compatible` |
| `GET` | `/v1/kits/{slug}/versions/{version}` | One version, with the references of its signatures and statement, and its release notes |
| `GET` | `/v1/revocations?since=` | The signed revocation list, with a sequence number |
| `GET` | `/v1/keys` | The market's key set, signed by its root |

### 6.2 Installations

| Method | Path | What it does |
|---|---|---|
| `POST` | `/v1/installations/sign-in` | Start a device sign-in: the answer holds an address and a code for a person with the customer's account |
| `POST` | `/v1/installations` | Complete it: `{device_code, public_key, kind: hosted\|self-managed, studio_version, edition, label}` → `{installation_id}` |
| `POST` | `/v1/installations/offline` | Register from a request file a person uploads (§12) |
| `POST` | `/v1/oauth/token` | Client credentials with a `private_key_jwt` assertion signed by the installation's key → a short access token (scopes `catalogue`, `entitlements`, `licences`, `pull`) |
| `POST` | `/v1/installations/{id}/keys` | Rotate the installation's key, signed by the current one |
| `POST` | `/v1/installations/{id}/reports` | Opt-in counts per kit, version and state (§15) |

### 6.3 Entitlements

| Method | Path | What it does |
|---|---|---|
| `GET` | `/v1/entitlements?organization=` | The installation's entitlements, or one organization's on a hosted installation |
| `POST` | `/v1/entitlements` | `{slug, plan, scope: installation\|organization, organization?}`. A free plan is `active` at once. A trial is `trial`, at most once per kit and customer. A paid plan is `pending_payment` with a `checkout_url` for a person with the billing role |
| `GET` | `/v1/entitlements/{id}` | State: `trial`, `active`, `past_due`, `cancelled`, `expired`, `revoked` |
| `DELETE` | `/v1/entitlements/{id}` | Cancel at the end of the period |

### 6.4 Licences

| Method | Path | What it does |
|---|---|---|
| `POST` | `/v1/entitlements/{id}/licence` | Issue or renew: `{token, expires_at, refresh_after}`. Refused for an entitlement that is not `trial`, `active` or `past_due` within grace |

### 6.5 Artifacts

| Method | Path | What it does |
|---|---|---|
| `GET` | `/v1/registry/token?scope=repository:kits/{slug}:pull` | A registry bearer token for a kit the caller is entitled to, a few minutes long. A blocked digest is not served, whatever the token |
| `GET` | `/v2/kits/{slug}/manifests/{digest}` and `/v2/kits/{slug}/blobs/{digest}` | OCI distribution, by digest |
| `GET` | `/v2/kits/{slug}/referrers/{digest}` | The publisher's signature, the provenance and the listing statement |

A gear image is at `kits/{slug}/gears/{gear}` under the same token.

### 6.6 Ingest and publishers

| Method | Path | What it does |
|---|---|---|
| `POST` | `/v1/publishers` | Create a publisher (a person becomes its owner) |
| `PUT` | `/v1/publishers/{id}/trusted-ci` | `[{issuer, repository, workflow, ref}]`: the CI identities whose OIDC tokens may upload |
| `POST` | `/v1/ingest/token` | Exchange the CI's OIDC token (audience: the market) for an upload token scoped to the publisher's slugs, a few minutes long |
| `PUT` | `/v1/kits/{slug}` | Create or update a listing: page, categories, visibility, support. The first call reserves the slug |
| `PUT` | `/v1/kits/{slug}/plans/{plan}` | A plan: `free`, `trial` (with days), `subscription` (with its period and limits) |
| `POST` | `/v1/kits/{slug}/versions` | Submit `{digest, channel: stable\|next, notes}` once the CI has pushed it → a submission |
| `GET` | `/v1/submissions/{id}` | Each check's result; the review's state and comments; `listed` once countersigned |
| `POST` | `/v1/kits/{slug}/versions/{version}/yank` | No new installs of that version |
| `GET` | `/v1/publishers/{id}/insights?slug=` | Aggregated counts (§15) |
| `GET` | `/v1/publishers/{id}/payouts` | Statements and transfers |
| `POST` | `/v1/bundles` | A customer exports a bundle for a registered installation (§12) |

### 6.7 Studio's routes

These are the routes in studio-kits (the core) and studio-market (the
kit). Where an existing tool covers a route, it is listed in brackets.

| Method | Path | What it does |
|---|---|---|
| `GET` | `/studio-market/v1/registration` | The connection's state, installation id and kind |
| `POST` | `/studio-market/v1/registration` | Start the sign-in; platform administrators |
| `DELETE` | `/studio-market/v1/registration` | Disconnect. Installed kits stay; licences stop renewing |
| `GET` / `PUT` | `/studio-market/v1/policy` | The platform's market policy (§5) |
| `GET` | `/studio-market/v1/kits?…` | Search, filtered by the policy, the edition and the `studio` range |
| `GET` | `/studio-market/v1/kits/{slug}` | Describe: versions with `compatible`, `contents`, permissions, plans, the entitlement and licence here |
| `POST` | `/studio-market/v1/entitlements` | `{slug, plan, organization_id?}` → `active`, `trial`, or `pending_payment` with the checkout address |
| `POST` | `/studio-market/v1/kits/{slug}/add` | `{version, shelf: organization\|platform, organization_id?, consent?}`. Pulls, verifies, copies to the mirror, fetches the licence, and places the kit on the shelf. Without `consent` it answers `KIT_CONSENT_REQUIRED` with what to approve and its hash |
| `GET` | `/studio-kits/v1/licences?organization_id=` | Licence state per kit: `valid`, `grace`, `expired`, `revoked`, and the dates |
| `PUT` | `/studio-kits/v1/licences/{slug}` | Store a licence token: from the market kit, or by hand for an air-gapped installation |
| `POST` | `/studio-kits/v1/platform-shelf/bundles` | Import a bundle (§12); platform administrators |
| `PUT` | `/studio-kits/v1/{organization,base,project}-kits/{slug}` | As today, with `consent: {permissions_hash}` required for a kit whose origin is `market` or `bundle` |

## 7. The artifact and its two signatures

**The artifact** is #1009's: one OCI artifact holding `kit.json` (or
`kit.gdl`), the model, the bundles and the working material. A kit gear's
image is a separate image whose digest the manifest names in
`run_gears[].image`. The market stores both and changes neither.

**The publisher's signature** is made in the publisher's CI over the
artifact's digest. Under the signature record's scheme, the key is either a
key registered on the publisher's account, or the CI's OIDC identity.

**The listing statement** is the market's countersignature. It is an
attestation over the same digest, attached as a referrer:

```json
{
  "_type": "https://in-toto.io/Statement/v1",
  "subject": [{ "name": "kits/acme-ops", "digest": { "sha256": "…" } }],
  "predicateType": "kit-listing/v1",
  "predicate": {
    "slug": "acme-ops",
    "version": "1.4.0",
    "publisher": { "id": "…", "name": "Acme", "verification": "verified", "signer": "<key id or CI identity>" },
    "contents": ["model", "screens", "mcp"],
    "permissions_hash": "sha256:…",
    "studio": ">=0.4.0, <0.6.0",
    "kit_api": 1,
    "licence": "required",
    "gear_images": [{ "gear": "kit-acme-ops", "digest": "sha256:…" }],
    "review": { "checks": "passed", "reviewed": true },
    "listed_at": "…"
  }
}
```

**What Studio verifies, in this order.** Any failure is `KIT_SIGNATURE_INVALID`
with the step that failed, except where another code is given.

1. The manifest's digest is the one asked for.
2. The listing statement verifies against the market's current key set,
   which verifies against the root pinned in Studio's release.
3. The publisher's signature verifies against the `signer` the statement
   names.
4. The digest, and the publisher's key, are on no revocation list Studio
   holds (`KIT_BLOCKED`, `KIT_YANKED` for a new install).
5. The platform's policy admits the publisher and the statement's
   `contents` row (`KIT_PUBLISHER_NOT_ADMITTED`, `KIT_TIER_NOT_ALLOWED`).
6. The manifest read from the artifact gives the same `contents`,
   `permissions_hash`, `studio` and gear digests as the statement.
7. Today's checks: edition, `studio` range, `kit_api`, slug, claims.

The publisher's signature is required even though the market signs as well.
A market that is compromised therefore cannot ship a kit in a publisher's
name. A publisher that is compromised cannot ship one without the market's
review.

A kit on the platform shelf from a private repository has no listing
statement. It is verified against the publisher keys the platform lists, as
the signature record decides (§11).

## 8. The install sequence

```mermaid
sequenceDiagram
    autonumber
    actor A as Administrator (or an agent as them)
    participant M as studio-market (kit)
    participant K as studio-kits (core)
    participant T as studio-tasks
    participant C as Market catalogue
    participant E as Market entitlements
    participant R as Market registry
    participant X as Kit mirror
    A->>M: kits_market / kit_market_describe
    M->>C: search, versions?studio=
    C-->>M: listing, compatible versions, plans
    A->>M: kit_market_entitle(slug, plan)
    M->>E: POST /v1/entitlements
    E-->>M: active | trial | pending_payment + checkout
    Note over A,E: a paid plan: a person pays at the checkout,<br/>the market's webhook makes it active
    A->>M: kit_market_add(slug, version, shelf)
    M->>R: token for kits/slug (entitled only)
    M->>R: GET manifest, blobs, referrers by digest
    M->>K: verify(artifact, signatures, statement)
    K-->>M: ok, or KIT_SIGNATURE_INVALID
    M->>E: licence for the entitlement (paid kits)
    M->>K: store licence, check it
    K-->>M: consent needed: what the kit declares, its hash
    M-->>A: KIT_CONSENT_REQUIRED: permissions, screens act as you, hash
    A->>M: kit_market_add(…, consent = hash)
    M->>X: copy by digest (and gear images)
    M->>K: put on shelf (origin market, digest)
    A->>K: kit_organization_install(slug, consent)
    K->>T: install run (and ADR-0077's deploy run for a gear)
    T-->>A: installed (Background work)
```

**Upgrade.**

- The market kit checks for new versions daily. A compatible one that the
  policy admits becomes an `update-available` Inbox item.
- `kit_market_add` with the new version repeats steps 7 to 18 of the
  diagram. Consent (steps 14 to 16) is asked again only if what the kit
  declares widened.
- Installing again at the new digest (steps 19 to 21) is today's upgrade:
  the installation keeps the version it installed until it is installed
  again.

**Rollback.**

- A rollback reinstalls a digest the installation had, from the mirror. It
  needs no market.
- It is refused across a gear's migration (`KIT_ROLLBACK_ACROSS_MIGRATION`,
  ADR-0077 Amendment 2 decision 9).
- It is refused to a blocked digest.
- For a paid kit, it is refused if the licence does not cover that version
  (`updates_until`, §9).

**Uninstall** is today's. Taking the kit off the shelf leaves it in the
mirror until a purge, so the record of what ran stays verifiable.

## 9. The licence

### 9.1 The token

A compact JWS signed with Ed25519, so any JOSE library verifies it without a
network:

```json
{
  "iss": "kit-market",
  "kid": "<market signing key id>",
  "jti": "…",
  "ent": "<entitlement id>",
  "sub": "installation:<id>/organization:<id>",
  "kit": "acme-ops",
  "publisher": "<publisher id>",
  "plan": "team",
  "kind": "subscription",
  "iat": 0, "nbf": 0, "exp": 0,
  "grace": 1209600,
  "updates_until": null,
  "limits": { "organizations": 5 }
}
```

- **`sub`** names the installation, and the organization on a hosted
  installation. Studio refuses a token for another installation or
  organization (`KIT_LICENCE_INVALID`).
- **`grace`** is how long after `exp` the kit still works. It is the market's
  setting per plan, and zero for a trial.
- **`updates_until`**, when set, means versions listed after that date are
  not covered.
- **`limits`** are what Studio can count. An example is how many
  organizations of a self-managed installation install the kit.

A token is not a secret. It is bound to one installation and verifies only
there. Studio keeps it in the kit registry, not in credstore.

### 9.2 Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Valid: issued (trial or active)
    Valid --> Valid: renewed before refresh_after
    Valid --> Grace: exp passed, no renewal
    Grace --> Valid: renewed
    Grace --> Suspended: exp + grace passed
    Suspended --> Valid: renewed (entitlement active again)
    Valid --> Suspended: blocked digest
    Suspended --> [*]: uninstalled
```

- **Renewal.** The market kit's schedule renews each licence when
  `refresh_after` passes, about half its life. It retries with backoff. A
  market outage only uses up grace.
- **In grace.** The kit works fully. The organization's administrators (and
  the platform's, for an installation-wide licence) get a `licence-expiring`
  Inbox item with the date.
- **Suspended.** The kit is installed but not served:
  - its screens show a tile with the reason, as for a kit outside its
    `studio` range;
  - its MCP tools and claimed routes answer `KIT_LICENCE_EXPIRED`;
  - its rules and functions do not run;
  - its types are read-only, as dormant types are (ADR-0070);
  - its data is kept, and administrators can export it.

  A renewal resumes the kit with no reinstall.
- **Cancelled.** The kit runs to the end of the paid period, then follows the
  same path.
- **Revoked** for fraud or abuse: the market refuses renewal. A token already
  issued runs to `exp` plus grace; an offline token cannot be recalled
  sooner. A security block is a separate tool, the revocation list, and it
  suspends at once.

### 9.3 Where it is checked

| Where | What |
|---|---|
| Add, install, upgrade | A paid kit needs a valid licence (`KIT_LICENCE_REQUIRED`) |
| `GET /studio-kits/v1/mfe-manifests` | A suspended kit's packages are listed with no `config` and the refusal as their `error` |
| Claimed routes and MCP tools | `KitGate` answers `KIT_LICENCE_EXPIRED`, as it answers `KIT_NOT_INSTALLED` |
| Rules and functions | Not run for a suspended kit |
| A kit gear | Reads the token from `GET /studio-kits/v1/licences` and verifies it itself, with the market's keys built into the gear |

Verified tokens are cached by `jti`. Serving pays one map lookup and a clock
comparison.

### 9.4 What enforcement can do

| Control | Holds against | Strength |
|---|---|---|
| The registry serves bytes only against an entitlement | anyone not entitled | **strong** |
| Studio's check on a hosted installation | an organization that stopped paying | strong: Constructor runs that Studio |
| Studio's check on a self-managed installation | a customer who patches Studio | **contractual, best effort**: the code is public |
| A gear's own check | a customer who patches Studio, not the gear | as strong as the publisher's binary |
| Screens | a member who saves a bundle | **none** |

The market's terms for publishers say this in these words.

## 10. Paid kits: plans, entitlements, billing, payouts

- **Plans** per listing:
  - `free`;
  - `trial` (a number of days, once per kit and customer);
  - `subscription` (a period, and optionally limits).

  Prices are the publisher's and live in the billing component, never in a
  licence or a statement.
- **Who holds the entitlement:**

  | Installation | Scope | Who buys (recommended, §18 question 2) |
  |---|---|---|
  | hosted | an organization | that organization's administrator, holding the billing role on the market customer the organization links |
  | hosted, for every organization | the installation | Constructor's platform administrators, for a base kit |
  | self-managed | the installation | the customer's platform administrator; organization administrators then install from the platform shelf |

- **A purchase is a person's act.**
  - Through MCP, `kit_market_entitle` with a paid plan answers the checkout
    address and the entitlement in `pending_payment`.
  - The person pays at the provider's page. The market learns the result
    from the provider's webhook. The tool, called again, answers `active`.
  - Card data never reaches the market or Studio.
- **Billing.** The billing component keeps customers, subscriptions,
  invoices and their state, and calls the provider through OAGW. Where the
  platform's BSS gears are ready (orders, products, pricing), the market uses
  them. Subscriptions and entitlements are the market's own tables until the
  BSS ones exist (ADR-0085).
- **Other channels.** A cloud marketplace or a reseller can sell an
  entitlement. Their fulfilment call creates it with `source: external`, and
  the rest is the same.
- **Payouts.** Per publisher and period: sales, refunds, the market's share,
  the transfer. The share and the provider are open (§18, questions 3 and 4).

## 11. Private catalogues

- **Glasshouse.**
  - Its kits come from its private repository and go onto the platform shelf,
    as today (`STUDIO_KIT_PLATFORM_SOURCES`; `kits-in-their-own-repository.md`
    §4). Once #1159 lands, they gain a digest and the publisher's signature,
    which the installation's trusted keys verify.
  - The market is not involved, and its keys are not needed.
- **The market in the `glasshouse` edition.** Recommended: off. The
  edition's file does not list the `market` kit, so the routes, tools and
  Market section do not exist, and a deployment cannot add the kit
  (ADR-0079 Amendment 2). Opening it later takes two steps:
  1. a Studio release that lists `market` as optional in `glasshouse.json`;
  2. a platform policy whose `listings` allowlist names the kits.
- **Private listings (phase 5).** A listing whose `visibility` names
  customers is listed and served only to them. Its version passes the same
  checks and review, and gets the same statement. Its uses:
  - a partner sells to one customer;
  - Constructor ships a customer-specific kit without a private repository
    per customer.

## 12. Air-gapped installations

1. **Register offline.** The platform administrator runs
   `kit_market_register` with `offline: true`. Studio writes a request file:
   the installation's public key, its Studio version and its edition. A
   person uploads it to the market from a connected machine and gets back the
   installation's id, which `kit_market_register` takes to finish.
2. **Export.** A person with the customer's account entitles the kit and
   exports a bundle for that installation (`market_bundle_export`):

   ```text
   acme-ops-1.4.0.kitbundle (tar)
   ├── oci/              OCI image layout: the artifact, gear images, referrers
   ├── licence.jws       for this installation (paid kits)
   ├── keys.json         the market's key set, signed by its root
   └── revocations.json  the latest signed revocation list
   ```

3. **Import.** A platform administrator runs `kit_bundle_import`. Studio
   verifies §7's steps with the bundle's key set and revocation list, takes
   the newer of the two revocation lists by sequence, copies the artifact
   into the mirror, stores the licence, and puts the kit on the platform
   shelf. Consent and install are as in §8.
4. **Renew.** A new `licence.jws` alone, through
   `PUT /studio-kits/v1/licences/{slug}`. Open question 5 asks whether
   self-managed licences are term-long, which makes renewal rare.

## 13. Data model

### 13.1 The market

| Table | Key fields |
|---|---|
| `publisher` | `id`, `name`, `verification`, `status`, `payout_account_ref` |
| `publisher_trusted_ci` | `publisher_id`, `issuer`, `repository`, `workflow`, `ref` |
| `publisher_key` | `publisher_id`, `key_id`, `public_key`, `revoked_at` |
| `listing` | `slug` (unique across the market), `publisher_id`, `name`, `summary`, `visibility` (`public` \| `private`), `categories`, `status` |
| `listing_visibility` | `slug`, `customer_id` (private listings) |
| `version` | `slug`, `version`, `digest`, `channel`, `studio`, `kit_api`, `contents`, `permissions_hash`, `gear_images`, `licence_required`, `state` (`submitted`, `in_review`, `listed`, `rejected`, `yanked`, `blocked`), `listed_at` |
| `submission` | `id`, `slug`, `digest`, `checks` (each result), `review` (`reviewer`, `decision`, `comments`) |
| `plan` | `slug`, `plan`, `kind`, `trial_days`, `period`, `limits`, `billing_ref` |
| `customer` | `id`, `kind` (`organization` \| `installation`), `installation_id`, `organization_ref`, `billing_account_ref` |
| `installation` | `id`, `kind` (`hosted` \| `self-managed`), `public_keys`, `studio_version`, `edition`, `status`, `registered_by` |
| `entitlement` | `id`, `customer_id`, `slug`, `plan`, `state`, `starts_at`, `ends_at`, `updates_until`, `source` (`purchase`, `trial`, `free`, `grant`, `external`) |
| `licence_issue` | `jti`, `entitlement_id`, `issued_at`, `expires_at` |
| `revocation` | `seq`, `kind` (`yank`, `block`, `publisher_key`), `subject`, `reason`, `at` |
| `payout_statement` | `publisher_id`, `period`, `lines`, `transfer_ref` |
| `install_report` | `installation_id`, `slug`, `version`, `state`, `count`, `day` (opt-in) |

### 13.2 Studio

| Record | Where | Fields |
|---|---|---|
| Market connection | the platform root's connections (studio-connector) | kind `kit-market`, address, `installation_id`, `kind`; the installation's private key in credstore |
| Market settings | the platform root's document | the policy (§5); the key set and its root id; the revocation list and its `seq`; the last catalogue sync |
| Shelf entry | the organization's or the platform's shelf, as today | gains `origin: {kind: market\|bundle\|repository, version, digest, mirror_ref, statement_digest, publisher: {id, name, verification}, contents, licence_required}` |
| Installed record | as today (`InstalledRecord`) | gains `digest`, `previous_digests`, `consent: {permissions_hash, by, at}` |
| Licence | the kit registry, per organization or for the installation | `slug`, `scope`, `token`, `jti`, `plan`, `expires_at`, `grace_until`, `state`, `refreshed_at` |
| Kit mirror | a `registry` connection the platform root names, or Studio's database for a kit with no gear | artifacts by digest |

## 14. MCP tools

**Studio** (studio-market and studio-kits). The names follow the existing kit
tools: a list is `kits_…`, and an act is `kit_<thing>_<verb>`.

| Tool | Who | What |
|---|---|---|
| `kit_market_registration` | platform administrators | The connection's state |
| `kit_market_register` | platform administrators | Start the sign-in (answers the address and code), or finish an offline registration |
| `kit_market_unregister` | platform administrators | Disconnect |
| `kit_market_policy` / `kit_market_policy_set` | platform administrators | Read and set the policy (§5) |
| `kits_market` | kit administrators | Search, filtered by policy, edition and range |
| `kit_market_describe` | kit administrators | Versions, compatibility, contents, permissions, plans, entitlement and licence here |
| `kit_market_entitle` | kit administrators | Free, trial, or a purchase (answers a checkout address) |
| `kit_market_add` | kit administrators, platform administrators for the platform shelf | Pull, verify, licence, and the consent to give; with `consent`, put on the shelf |
| `kit_organization_install`, `kit_base_install`, `kit_project_install` | as today | Take `consent` for a market or bundle kit |
| `kits_licences` | kit administrators | Licence states and dates |
| `kit_licence_refresh` | kit administrators | Renew now |
| `kit_bundle_import` | platform administrators | Import an air-gapped bundle |
| `kit_platform_shelf_rollback` (studio-kits §3.23 step 8) and its organization counterpart | as the shelf | Back to a previous digest |

**The market's own MCP endpoint**, for publishers and customers:

| Tool | Who | What |
|---|---|---|
| `market_listing_put` | publisher owners and developers | Create or update a listing |
| `market_plans_put` | publisher owners | Plans |
| `market_version_submit` | publisher developers | Submit a digest the CI pushed |
| `market_submission` | publisher developers | Checks and review state |
| `market_version_yank` | publisher owners | Yank a version |
| `market_insights` | publisher owners | Aggregated telemetry |
| `market_payouts` | publisher owners | Statements |
| `market_entitlements` | customers | Their entitlements and states |
| `market_bundle_export` | customers | A bundle for an air-gapped installation |

Two steps are not tools, on purpose. The upload is the publisher's CI, so
that no key exists outside it; an agent runs the CI. Paying is a person at
the provider's page.

## 15. Threat notes

| Threat | Mitigation | What remains |
|---|---|---|
| A publisher ships a harmful kit | Verification levels; review of first versions, widenings, gears and unverified publishers; the platform's policy; consent; blocking | A reviewed kit can still misuse what it is given |
| A kit's screen misuses the member's session | Screens only from admitted publishers; the consent says they act as the member; `connect-src 'self'` before third-party screens; framing open (§18 question 7) | Same-origin code can call every route the member can |
| A publisher's CI or account is taken over | OIDC bound to repository, workflow and ref; no long-lived keys; provenance; review on any widening; no automatic upgrades; yank and block | A malicious patch that widens nothing passes automated checks; human review of every version from a non-partner publisher limits that |
| The market is compromised, or its signing key stolen | Key in a key-management service; rotation signed by an offline root that Studio's release pins; the publisher's signature still required, so the market alone cannot make a kit | With the key, an attacker can list a digest the publisher signed but never submitted, or withhold revocations. A revocation list carries a sequence and a date, and Studio warns when the one it holds is stale |
| Tampering in transit, or a mirror swaps bytes | Pull and serve by digest only; verify before the shelf | — |
| Slug squatting or confusion | Slugs unique across the market; Studio's built-in slugs reserved; the one-slug rule on the installation (`KIT_SLUG_TAKEN`); review of look-alike names | — |
| Rollback to a vulnerable version | Rollback only to digests this installation had; blocked digests refused; never across a gear's migration | A yanked digest can still be rolled back to, by design |
| A forged or replayed licence | Ed25519; bound to the installation and organization; `exp`; `jti` | Patching Studio on a self-managed installation (§9.4) |
| Bytes reached without an entitlement | Registry tokens per kit and per entitled customer, minutes long; downloads audited per installation; rate limits | An entitled customer can copy the bytes, and only the contract binds them |
| Privacy | The market learns the installation, organization ids (opaque), Studio version, edition and kit states. Telemetry is aggregated, opt-in on self-managed installations, and counts under a threshold are not shown to publishers. No organization data and no personal data beyond the account holders | Billing needs the payer's identity, held by the provider |
| A market outage | Installed kits are served from the mirror; licences run on grace; search, entitlements and upgrades wait | — |
| A backend gear holds people's tokens | Platform administrators only; trusted publishers; ADR-0077's egress check, NetworkPolicy and own database | As ADR-0077 lists |
| Vulnerable dependencies inside a kit | SBOM and scans at ingest; blocking; an `update-available` item for a fixed version | Already-installed bundles until upgraded |
| A hostile kit page (Markdown, images) | Rendered sanitised, images proxied, no script | — |

## 16. Where the service lives

The recommendation is a Gearbox product in its own repository, built on the
same platform as Studio.

| It uses | For |
|---|---|
| gears-rust and Gearbox | The service's gears, built and released like any product Studio makes |
| Account management | Publishers' and customers' tenants, their people and roles |
| The IdP plugins | Sign-in for people; OIDC trust for publishers' CI |
| credstore | Publishers' and customers' secrets, the provider credentials |
| A key-management service | The countersigning key and the licence key; credstore holds only their references |
| OAGW | Every call out: billing and payout providers, webhooks' verification |
| BSS gears | Products, pricing and orders where they are ready; subscriptions and entitlements later (ADR-0085) |
| quota-enforcement | Trials and plan limits, where a count is the market's |
| Its own MCP endpoint | The publisher and customer tools of §14 |

**What it buys:**

- one stack, one operations practice and one release train;
- the platform proved on a product that bills.

**What it costs:**

- the platform's release cadence (ADR-0075);
- a market that has to keep answering every Studio version in the field;
- a BSS that is not ready for subscriptions;
- a production service with on-call duty, tax and legal duties, review staff
  and a key that every connected Studio trusts.

Its API contract and licence format are documented in this repository in
any case, because Studio's client of them is public.

## 17. Phases

| Phase | Market | Studio | Depends on |
|---|---|---|---|
| 1 | Catalogue of Constructor's kits; registry and token service; ingest from Constructor's CI by OIDC; countersigner; revocation list | Origins `market` and `bundle`; verification; mirror; consent; the `market` kit with registration, search, describe, add, policy; MCP tools | #1009, #1159, the signature record. Organization administrators install only once that record is built |
| 2 | Entitlements, plans, trials, licences; billing; bundle export | Licence store and checks; the suspended state; `licence-expiring`; bundle import | 1; the billing provider |
| 3 | Publisher accounts and verification; their CI's ingest; the review queue; payouts; telemetry | The portal's CSP; the decision on framed screens; the publisher policy's screen row | 2; §18 questions 1, 4 and 7 |
| 4 | Gear images in the market's registry; review of every gear | ADR-0077's deploy run from the mirror; platform administrators only | wave 4 (#1202) with its egress check; 3 |
| 5 | Private listings | Nothing new: they are listings an installation's token sees | 3 |

## 18. Open questions for the owner

1. **Who may publish.** Recommended: curated first (Constructor and its
   partners), open to `verified` publishers later.
2. **Who buys and installs:** an organization administrator, the platform
   administrator, or both by tier. Recommended: by §5's tier, with buyers as
   in §10's table.
3. **The billing provider:** a payment processor, or a merchant of record
   that also carries sales tax.
4. **Revenue share and payouts:** the share, the payout provider, and the
   checks a publisher passes before it is paid.
5. **Online licence checks for self-managed installations.** Recommended:
   no; a term-long token with grace, since the check binds there by contract
   only.
6. **The market in the Glasshouse edition:** off (recommended) or an
   allowlist.
7. **Third-party screens:** same-origin from a reviewed, admitted publisher,
   or framed on another origin (ADR-0021).
8. **The service's repository:** public or private. Recommended: private,
   with the contract and licence format documented here.

## 19. Traceability

- **ADR**: [ADR-0095](../adr/0095-a-kit-market-is-a-service-of-its-own-and-a-source-of-shelves.md) (`cpt-studio-adr-kit-market`)
- **PRD**: `cpt-studio-fr-kits`
- **DESIGN**: `cpt-studio-component-kits`, `cpt-studio-design-kits`, `cpt-studio-design-kit-gears-runtime`
- **Issues**: #1009, #1159 (artifact, digest, signatures), #1202 (wave 4), #1155 (shell SDK), #1008 (WebAssembly), epic #1197
