---
type: adr
status: proposed
date: 2026-12-21
---

# ADR-0095: A kit market is a service of its own, and a Studio installation reads it as one more source of shelves

**ID**: `cpt-studio-adr-kit-market`

Status: **proposed** (2026-12-21: the owner decided that the market is a service of its own, that kits can be paid and that Glasshouse's kits stay private; the rest is recommended) · Date: 2026-12-21 · Builds on `cpt-studio-adr-shell-and-kits` (ADR-0068 §4 the library, §10 the OCI artifact, Amendment 1), `cpt-studio-adr-kit-gears-at-runtime` (ADR-0077: a kit gear beside Studio, platform-only, Amendments 1 and 2), `cpt-studio-adr-core-knows-no-kit` (ADR-0079: the ports; Amendment 2, the edition's file) and `cpt-studio-adr-component-tiers` (ADR-0042: the platform tier) · Waits on #1009 and #1159 (install by digest, signatures) and on the signature record ADR-0077 Amendment 2 asks for · Design: [`docs/design/kit-market.md`](../design/kit-market.md)

Numbered 0095 as the next free number on 2026-12-21; it may be renumbered at merge.

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Decision Drivers](#decision-drivers)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [D1. The market is a service of its own, built on the platform](#d1-the-market-is-a-service-of-its-own-built-on-the-platform)
  - [D2. An installation registers once, and the market's client is a kit](#d2-an-installation-registers-once-and-the-markets-client-is-a-kit)
  - [D3. The market is a source of shelves, not a replacement](#d3-the-market-is-a-source-of-shelves-not-a-replacement)
  - [D4. Installing: entitlement, digest, two signatures, licence, consent, shelf, install](#d4-installing-entitlement-digest-two-signatures-licence-consent-shelf-install)
  - [D5. What a kit contains decides who may install it, and the platform narrows it](#d5-what-a-kit-contains-decides-who-may-install-it-and-the-platform-narrows-it)
  - [D6. Paid kits: entitlements, licences, and what enforcement can do](#d6-paid-kits-entitlements-licences-and-what-enforcement-can-do)
  - [D7. Publishing: verified publishers, CI by OIDC, checks, review, countersignature](#d7-publishing-verified-publishers-ci-by-oidc-checks-review-countersignature)
  - [D8. Private catalogues: Glasshouse keeps its own, private listings come later](#d8-private-catalogues-glasshouse-keeps-its-own-private-listings-come-later)
  - [D9. An installation with no route to the market imports a bundle](#d9-an-installation-with-no-route-to-the-market-imports-a-bundle)
  - [D10. Everything through MCP](#d10-everything-through-mcp)
  - [What this changes in earlier records](#what-this-changes-in-earlier-records)
  - [Consequences](#consequences)
  - [Confirmation](#confirmation)
- [More Information](#more-information)
  - [Phases](#phases)
  - [Open questions](#open-questions)
- [Traceability](#traceability)

<!-- /toc -->

## Context and Problem Statement

A kit reaches a Studio installation today in one of three ways:

- **Built in.** It is compiled into Studio's image, or linked as a crate at a
  git tag, and the edition's file says whether it runs (ADR-0079 Amendment 2).
- **From a repository, onto a shelf.** An organization's kit administrators,
  or a platform administrator, name a repository through a connection. Studio
  pins the newest commit of its `kit-dist` branch and keeps the manifest
  (`docs/kits-in-their-own-repository.md` §4). The pinned commit stands in for
  a digest until #1159 and #1009.
- **From the static official catalogue**, for kits that bring only working
  material (`STUDIO_KIT_CATALOGUE`).

Each way assumes the person already knows where the kit is and trusts
whoever can push to it. Four things are missing:

- **Finding a kit.** Nothing lists the kits that exist, what they need or
  which Studio they run in.
- **Selling one.** A repository read through a connection gives its bytes to
  anyone who can read it. A publisher cannot be paid, and a buyer cannot be
  told the kit is licensed to them.
- **Knowing what one is.** Nothing but the repository says who made a kit,
  and nothing says that anyone looked at it.
- **Reaching an installation with no route out.** A shelf reads a repository
  live.

The owner decided three things on 2026-12-21:

1. **The market is a service of its own.** An index in a Git repository was
   considered and rejected.
2. **Kits can be paid.** Licences and entitlements are part of the design.
3. **Glasshouse is a product with private kits from a private repository.**
   Its kits do not come from the public market.

The question: **how does a kit come from the market to an installation, who
may install what, and how is a paid kit held to its licence?**

## Decision Drivers

- **Bytes only against an entitlement.** A paid kit is never served to an
  installation that has not been entitled to it.
- **One way in.** Shelves, levels, editions, the `studio` range and the
  installer stay as they are. The market adds a source; it does not add a
  second installer.
- **Know what you install.** A digest and two signatures, the publisher's and
  the market's, verified without a network, so that an air-gapped
  installation checks the same things.
- **What a kit contains decides who may install it.** This follows ADR-0077's
  amendments and the trust table of `docs/design/kit-gears-at-runtime.md` §4.
- **Glasshouse's kits stay private** (decision 3).
- **Everything through MCP.** An agent registers, finds, adds, installs,
  upgrades and rolls back a kit with the same tools a person's screens call.
- **Say what enforcement can do.** This repository is public, so a licence
  check in Studio binds a self-managed installation only by contract.

## Considered Options

1. **A Git index** *(rejected by the owner, 2026-12-21)*. A repository lists
   kits by slug, version, artifact reference and digest. Studio reads it
   through a connection, as shelves already read repositories; publishers add
   kits by pull request. It is cheap, it is reviewed in the open, and it
   follows the crates.io index and Helm repositories. It cannot sell anything:
   an index only lists, so there is nobody to decide per request whether this
   installation may have these bytes, and nobody to issue a licence.
   Publisher accounts, verification, payouts and telemetry would all have to
   live outside it. A private listing would need a private repository per
   customer. Every installation would need a Git credential to browse.
2. **The OCI registry alone as the catalogue.** A registry stores and serves
   the artifacts. It holds signatures and attestations as referrers, and its
   tokens can scope a pull to one repository. But it has no search
   (`_catalog` is optional and gives names, not kits), no kit page, no
   question about compatibility with a `studio` range, and no publishers,
   plans or licences. Gating pulls per customer is a token service of its own
   anyway. **Kept as the market's storage**, behind its token service (D1).
3. **An existing third-party marketplace.** The clouds' marketplaces, or a
   developer platform's marketplace, bring billing, tax, payouts and buyers.
   They sell to a cloud account or a code host's organization, as machine
   images, containers or SaaS subscriptions. None of those is a kit installed
   into a running Studio's organization. They know nothing of signatures by
   digest, the `studio` range, consent to a kit's permissions or an
   air-gapped bundle, and the relationship with the customer is theirs. They
   remain possible as **sales channels**: an entitlement bought there can be
   honoured by the market (design §10).
4. **A market service of its own, read by Studio as a source of shelves**
   *(chosen)*. The catalogue, publishers, ingest, storage, the
   countersignature, entitlements, licences, billing, payouts and telemetry
   are one service. Studio reads it through a connection and puts what it
   pulls on the shelves it already has.
5. **The market inside a Studio installation.** A hosted installation's
   platform shelf would be opened to other installations. But publishers and
   buyers are not that installation's organizations, billing would live in
   Studio's public code, every Studio release would redeploy the market, and
   one installation's outage would be everyone's.

**Chosen: 4.** It is the only option in which something decides, per
installation and per request, who gets the bytes. That is what paid kits
need. It also leaves Studio's install path as it is.

## Decision Outcome

### D1. The market is a service of its own, built on the platform

- **Decided:** a service of its own, with these parts (design §4):
  - the catalogue (search, a kit's page, its versions, compatibility with the
    `studio` range);
  - publisher accounts and their verification;
  - ingest from the publisher's CI;
  - artifact storage as an OCI registry, with a token service in front;
  - the market's countersignature and its revocation list;
  - entitlements and licences;
  - billing;
  - payouts;
  - telemetry for publishers.
- **Recommended:** a Gearbox product in its own repository, built on the same
  platform as Studio. It uses gears-rust, account management for publishers'
  and customers' tenants, credstore for their secrets, and OAGW for every call
  out (the billing and payout providers). It uses the platform's BSS gears
  where they are ready, and has an MCP endpoint of its own.
  - **What it buys:** one stack, one set of operations and one release train.
    The platform also proves itself on a product that takes money.
  - **What it costs:**
    - The market follows the platform release (ADR-0075), and it has to keep
      serving every Studio version in the field.
    - The BSS chain it would use (subscriptions, entitlements, rating) is
      design only (ADR-0085), so the first entitlements are the market's own
      tables.
    - It is a production service with on-call duty, tax and legal duties that
      Studio has not had.
    - Its signing key belongs in a key-management service, not in credstore
      alone.
- **The contract is public.** Studio's client of the market lives in this
  repository, so the market's API and its licence format are public whatever
  the service's repository is (open question 8).

### D2. An installation registers once, and the market's client is a kit

- **Registration.** A platform administrator registers the installation once:
  - It is a connection of a new provider kind, `kit-market`, held by the
    platform root.
  - The administrator signs in to it, as to a compute connection: a sign-in to
    a market customer account. Through MCP, the tool answers the address a
    person opens, and it completes when they approve.
  - Studio then holds an installation key pair. The private half is in
    credstore. Studio authenticates to the market with signed assertions from
    that key, so no shared secret leaves credstore and nothing long-lived
    travels.
- **The Studio side is split along ADR-0079.**
  - **The core's kit registry** gains what #1159 needs anyway: a shelf
    origin that is an artifact by digest, signature verification, a consent
    record, licence checks and bundle import.
  - **The `market` kit**, a platform kit with a gear of its own
    (`studio-market`), brings the rest: the connection's driver, search,
    entitlements, the pull, licence refresh, the library's Market section and
    the MCP tools.
- **An edition without the `market` kit has no market** (D8).

### D3. The market is a source of shelves, not a replacement

- **Listed as available.** Market kits are listed in the library as
  *available*, beside the kits already on a shelf.
- **Adding puts the kit on a shelf.** It goes on the organization's shelf (an
  organization's kit administrator) or the platform's shelf (a platform
  administrator), with the origin `market`, a version and a digest.
- **From then on it is a shelf kit.** The levels, `requires`, the edition
  (`KIT_NOT_IN_EDITION`), the `studio` range (`KIT_STUDIO_INCOMPATIBLE`), the
  one-slug rule (`KIT_SLUG_TAKEN`) and the installer's runs do not change.
- **Slugs are unique across the market.** The market keeps every slug unique
  across all publishers and reserves Studio's built-in slugs. On an
  installation, a slug names one kit and its GTS namespace
  (`gts.cf.studio.kit.<slug>.…`).
- **Studio keeps the bytes it installs.**
  - It copies the artifact by digest into the registry the platform names for
    kits (a `registry` connection, ADR-0048, with the client that already
    copies by digest).
  - A kit with no gear may be kept in Studio's database instead.
  - An installed kit keeps loading while the market is down. A rollback needs
    no market.
- **What stays outside the market.**
  - Built-in kits and kits linked by git tag are not offered by the market.
  - The repository shelves stay, for an organization's own kits and for
    private catalogues (D8).
  - On a connected installation, the market is where Constructor's official
    kits come from. The static catalogue stays for kits that bring only
    working material.

### D4. Installing: entitlement, digest, two signatures, licence, consent, shelf, install

1. **Entitlement.**
   - A free kit is entitled on its first add.
   - A trial is started.
   - A paid plan is bought by a person (D6).
2. **Pull by digest.** The registry token the market issues covers only kits
   this installation, or this organization, is entitled to.
3. **Verify** these, or refuse with `KIT_SIGNATURE_INVALID`:
   - the digest;
   - the publisher's signature;
   - the market's countersignature. It is a signed statement of the listing:
     the publisher and its verification, what the kit contains, the hash of
     its permissions, its `studio` range, whether it needs a licence, and the
     digests of its gear images;
   - the market's revocation list;
   - the platform's policy (D5).

   The scheme is the signature record's (studio-kits §3.23 decision 12
   recommends cosign with keys the platform lists, which verifies without a
   network). This record adds a second signer to that scheme; it does not
   choose the scheme.
4. **Licence.** A paid kit needs a valid licence (D6).
5. **Consent.**
   - The administrator approves what the kit declares: what it reads, writes
     and listens to, its MCP tools, its Inbox sources, its screens and the
     levels they go on, and its gear's routes.
   - For screens, the consent says they act as the member (D5).
   - The installation records the hash of what was approved. An upgrade that
     widens it asks again.
6. **Shelf.**
7. **The usual install.** It is a run in studio-tasks. A kit gear also gets
   ADR-0077's deploy run.

- **Upgrade and rollback.**
  - An upgrade is a new digest.
  - A rollback is a digest this installation installed before, taken from its
    own copy, under ADR-0077 Amendment 2 decision 9 (not across a gear's
    migration).
  - Updates are never applied by themselves. A new compatible version is an
    Inbox item for the administrators who added the kit.
- **Until the signature record is built**, install by digest is a platform
  administrator's act (ADR-0077 Amendment 2). Organization administrators
  install from the market only after that.

### D5. What a kit contains decides who may install it, and the platform narrows it

| Kit contains | Who may install it from the market | On condition that |
|---|---|---|
| Model, declarative parts (rules, agent functions, Inbox queries, working material), MCP tools over Studio's routes | an organization administrator | the platform's policy admits the publisher |
| Screens (FrontX bundles) | an organization administrator | the platform's policy admits the publisher for screens. The default is Constructor and its partners |
| WebAssembly functions | an organization administrator | the runtime exists (#1008), and ADR-0068 Amendment 1's hold on an organization's code is lifted |
| A backend gear (`run_gears`, wave 4) | platform administrators only | the publisher is one the platform trusts, the image comes from the market's registry by digest, and ADR-0077's egress check is in place |

- **The platform's policy** is set by a platform administrator through MCP.
  It says:
  - whether the market is on (within the edition, D8);
  - which rows an organization administrator may use;
  - which publishers are admitted, by verification level or by name;
  - whether organizations may buy;
  - optionally, a list of the listings it allows.

  Phase 1's default admits Constructor's kits only.
- **Screens are not the light row they look like.**
  - A kit's bundle runs in the portal's origin with the person's session
    (studio-kits §3.12, #1159). It can call every route that person can call.
  - The kit's `permissions` bind its rules, functions and gear, not its
    screens.
  - The portal sets no Content Security Policy today, so a screen could also
    send what it reads to another origin.
  - So screens from a publisher outside Constructor and its partners wait for
    two things: a CSP with `connect-src 'self'` in the portal, and an answer
    to open question 7 (trust the reviewed publisher, or frame its screens on
    another origin as ADR-0021 allows).

### D6. Paid kits: entitlements, licences, and what enforcement can do

- **Entitlements.**
  - On a hosted installation, an entitlement is per organization.
  - On a self-managed installation, it is per installation.
  - A hosted platform may also buy for the whole installation, for a base kit.
  - A plan is free, a trial (once per kit and customer) or a subscription. It
    may carry limits that the licence names.
- **The licence** is a signed token. It names the kit, the installation (and
  the organization, on a hosted installation), the plan, an expiry and a
  grace period. It verifies offline with the market's keys: Studio's release
  pins the market's root key, and the market rotates its signing keys in a
  key set that root signs. The `market` kit renews the token on a schedule, well before it
  expires.
- **Studio refuses** to add, install, upgrade or serve a paid kit without a
  valid licence (`KIT_LICENCE_REQUIRED`, `KIT_LICENCE_EXPIRED`).
  - **In grace,** the kit works, and the Inbox tells its administrators.
  - **After grace, the kit is suspended.** It stays installed but is not
    served. Its MCP tools and claimed routes refuse. Its rules and functions
    do not run. Its types are read-only, as dormant types are (ADR-0070). Its
    data is kept and can be exported.
  - **A renewal resumes it** with no reinstall.
  - **A backend kit gear verifies the licence itself** as well.
- **What enforcement can do:**

  | Control | Strength |
  |---|---|
  | The market's registry serves bytes only against an entitlement | **strong**: the one control a customer cannot change |
  | Studio's licence check on a hosted installation | strong: its operator is not the party the check guards against |
  | Studio's licence check on a self-managed installation | **contractual and best effort**: this repository is public, and a patched Studio skips the check |
  | A backend kit gear's own check | stronger than Studio's, but only as strong as the publisher's binary |
  | Client-side JavaScript | **none**: a member who loads a screen can keep its bundle |

  So the licence protects the publisher's terms, not its code. Publishers are
  told so before they list a paid kit.
- **Open:** the billing provider and the payouts (open questions 3 and 4).

### D7. Publishing: verified publishers, CI by OIDC, checks, review, countersignature

- **Publishers** have accounts and a verification level:
  - `constructor`;
  - `partner`;
  - `verified` (a proven domain and a legal entity, required to sell);
  - `unverified`.
- **Ingest.**
  - The publisher's CI exchanges its OIDC token for a short upload token
    scoped to that publisher's listings. No long-lived key exists.
  - The CI pushes the artifact, the publisher's signature and a provenance
    attestation, then submits the version.
- **Automated checks:**
  - the manifest checks Studio makes;
  - the bundles' shared modules against the shell SDK's contract;
  - sizes;
  - a scan of dependencies and images;
  - the permissions compared with the previous version's.
- **People review:**
  - a kit's first version;
  - any widening of its permissions;
  - every backend gear;
  - every version from a publisher below `verified`.

  Then the market countersigns and lists the version.
- **Yank or block.** The market can yank a version (no new installs) or block
  it (Studio stops serving it). Both go through its signed revocation list,
  which Studio reads with the catalogue and which every bundle carries.
- **Publishers see** aggregated counts: by version, by Studio version, by
  state and by plan. They see no organization's data and no person.
  Telemetry is opt-in on a self-managed installation.

### D8. Private catalogues: Glasshouse keeps its own, private listings come later

- **Glasshouse (decided).**
  - Its private kits come from its private repository and go onto the
    platform shelf, as today (`STUDIO_KIT_PLATFORM_SOURCES`).
  - Once #1159 lands, they gain a digest and the publisher's signature, which
    the installation's trusted keys verify.
  - They never pass through the market.
- **Recommended: the market is off in the `glasshouse` edition.**
  - The edition's file does not list the `market` kit, and a deployment
    cannot add it (ADR-0079 Amendment 2).
  - Opening it later takes a Studio release that lists the kit, plus an
    allowlist of listings in the platform's policy (open question 6).
- **Private listings come later (phase 5).** A private listing is visible only
  to the customers it names. It lets a publisher sell to one customer
  without a repository per customer. This record does not propose moving
  Glasshouse's kits there.

### D9. An installation with no route to the market imports a bundle

- **The bundle.** A person with the customer's market account exports a
  bundle for a registered installation. It holds:
  - the artifact in OCI layout;
  - its signatures and the market's statement;
  - the licence;
  - the market's key set;
  - its revocation list.
- **The import.** A platform administrator imports the bundle
  (`kit_bundle_import`). Studio verifies everything offline, copies the
  artifact into its own store, and puts the kit on the platform shelf.
- **Renewals and registration.** A licence renewal is a smaller bundle. An
  air-gapped installation registers with a request file instead of a sign-in.

### D10. Everything through MCP

Studio's tools, in the style of the kit tools that exist:

- **The registration:** `kit_market_registration`, `kit_market_register`,
  `kit_market_unregister`.
- **The policy:** `kit_market_policy`, `kit_market_policy_set`.
- **Finding and adding:** `kits_market` (search), `kit_market_describe`,
  `kit_market_entitle` and `kit_market_add`. The first answer of
  `kit_market_add` is the consent to give.
- **Installing:** the existing `kit_organization_install`, `kit_base_install`
  and `kit_project_install`, with that consent.
- **Licences and bundles:** `kits_licences`, `kit_licence_refresh` and
  `kit_bundle_import`.
- **Rollback:** the shelf rollback tools of studio-kits §3.23 step 8.

The market's own MCP endpoint serves publishers and customers. Its tools are
`market_listing_put`, `market_plans_put`, `market_version_submit`,
`market_submission`, `market_version_yank`, `market_insights`,
`market_payouts`, `market_entitlements` and `market_bundle_export`.

Two steps need a person:

- **Ingest is the publisher's CI**, by design, so that no key lives anywhere
  else. An agent runs that CI.
- **Paying needs a person.** For a paid plan, `kit_market_entitle` answers a
  checkout address for a person who holds the customer's billing role.

### What this changes in earlier records

Flagged as `docs/agents/domain.md` asks. None of these is rewritten here;
each is amended when its phase lands.

- **ADR-0068 §10** says a kit from outside the organization installs only
  when its publisher's signature is one *the organization* trusts. For market
  kits, trust is the platform's policy plus the market's countersignature,
  not a list of keys in each organization.
- **ADR-0068 Amendment 1, decision 1** keeps WebAssembly functions and kit
  services away from an organization's kits before the first external
  installation, and the runtime does not exist yet. D5's WebAssembly row
  therefore waits for both. ADR-0077 open question 5, whether WebAssembly
  stays at all, is still open.
- **ADR-0077 Amendment 2, decision 4** puts kit gear images in ghcr, under the
  publisher's organization. A public image gives a paid backend kit away and
  goes around the entitlement. So a market kit's gear images live in the
  market's registry, behind the entitlement. ghcr stays for kits that do not
  come from the market.
- **ADR-0077 Amendment 2, future work** and studio-kits §3.23 decision 12
  leave signatures to a record of their own, and limit install by digest to
  platform administrators until it exists. D4 depends on that record. D4
  needs it to admit two signers, and organization administrators wait for it.
- **ADR-0068 Amendment 1, decision 2** ("no registry of its own") is about the
  kit contract: the ports crate by tag, the shell SDK on GitHub Packages. The
  market is a registry of kits, not of the contract, and the SDK does not
  move to it.
- **The PRD's `cpt-studio-fr-kits`** ("the kit bytes stay in their Git
  repositories") does not hold for market kits. Neither do studio-kits'
  `cpt-studio-principle-kits-desired-state-only` ("bytes in Git") and
  `cpt-studio-constraint-kits-static-catalogue` ("the catalogue is the
  deployment's"). These were already behind ADR-0068 §10, and they are
  updated with phase 1.
- **studio-kits §3.12** says installing a kit is trusting its publisher,
  because its screens run with the person's session. D5 keeps that true, and
  makes the platform's policy say which publishers that applies to.

### Consequences

- **Good:**
  - A kit can be found, judged before install (contents, permissions,
    compatibility, publisher) and bought, and a publisher can be paid.
  - Studio's install path does not fork. A market kit is a shelf kit from the
    shelf on, so the levels, editions, ranges, dormant types and runs apply to
    it unchanged.
  - Every installed kit is a digest that two parties signed. A rollback needs
    no network, and an air-gapped installation checks the same signatures.
  - Glasshouse's private path is untouched, and its edition has no market by
    construction.
- **Bad:**
  - The company runs a production service that takes money: billing, tax,
    payouts, publisher verification, review staff and on-call duty.
  - The market's signing key becomes a key every connected Studio trusts. Its
    compromise is a supply-chain incident, contained only by the publisher's
    signature still being required and by the revocation list.
  - On a self-managed installation, a licence binds by contract only, and a
    screen's code cannot be protected at all. A publisher who expects a lock
    will be disappointed.
  - Paid kits make kit compatibility a commercial promise. A Studio upgrade
    that leaves a paid kit's `studio` range suspends something a customer
    paid for.
  - The core gains licence and consent checks on its serving path.

### Confirmation

- An installation with no market connection, and the `glasshouse` edition,
  behave as before. The edition has no market tools in `tools/list` and no
  Market section in the library.
- Through MCP alone, a free market kit goes through register, search,
  describe, add (with its consent), install, upgrade, rollback and uninstall.
  A tampered blob, a missing countersignature and an unknown publisher are
  each refused with `KIT_SIGNATURE_INVALID`.
- The market's registry refuses a pull for a kit the installation is not
  entitled to.
- A paid kit whose licence lapses goes to grace, then to suspended with its
  data kept. A renewal resumes it with no reinstall.
- An air-gapped installation imports a bundle with no network and installs
  the kit it holds.

## More Information

### Phases

| Phase | Delivers | Depends on |
|---|---|---|
| 1 | A read-only catalogue of Constructor's own kits; registration; ingest from Constructor's CI by OIDC; pull by digest, both signatures, consent; the `market` origin on both shelves; free kits only; the MCP tools of D10 | #1009, #1159, the signature record. Organization administrators install only once that record is built |
| 2 | Entitlements, licences, plans and trials; the suspended state; billing; bundles for air-gapped installations | 1; the billing provider (open question 3) |
| 3 | Third-party publishers: accounts, verification, their CI's ingest, review, payouts and their telemetry; the portal's CSP; the decision on framed screens | 2; open questions 1, 4 and 7 |
| 4 | Backend kits: gear images in the market's registry, installed by platform administrators only | wave 4 (#1202), including ADR-0077's egress check; 3 |
| 5 | Private listings | 3 |

### Open questions

1. **Who may publish.** Recommended: curated first (Constructor and its
   partners), open to verified publishers later.
2. **Who buys and installs:** an organization administrator, the platform
   administrator, or both by tier. Recommended: by D5's tier. On a hosted
   installation an organization administrator buys for the organization. On
   a self-managed one the platform administrator buys for the installation,
   and organization administrators install from the platform shelf.
3. **The billing provider:** a payment processor, or a merchant of record that
   also handles sales tax.
4. **Revenue share and payouts:** the share, the payout provider and how a
   publisher is verified for payouts.
5. **Do self-managed installations need online licence checks?** Recommended:
   no. A self-managed installation gets a term-long token with a grace
   period, since the check binds there only by contract anyway. Short tokens
   are for hosted installations.
6. **The market in the Glasshouse edition:** off (recommended) or an
   allowlist.
7. **Third-party screens:** same-origin from a reviewed publisher admitted by
   the platform, or framed on another origin (ADR-0021) once publishing
   opens.
8. **Is the market service's repository public?** Its contract is public in
   any case (D1). Recommended: the contract and the licence format are
   documented in this repository, and the service's repository is private.

## Traceability

- **PRD**: [PRD](../prd/constructor-studio.md)
- **DESIGN**: [the kit market](../design/kit-market.md), [studio-kits](../design/studio-kits.md), [kit gears at run time](../design/kit-gears-at-runtime.md)

This decision directly addresses the following requirements or design elements:

* `cpt-studio-fr-kits`
* `cpt-studio-component-kits`
* `cpt-studio-design-kits`
* `cpt-studio-design-kit-gears-runtime`
* `cpt-studio-design-kit-market`

Code this record reads, and the code its phases would change:

- The shelves: `studio-backend/src/kit_registry/shelf.rs`,
  `platform_sources.rs`, `installed.rs`, `bundles.rs`, `manifest.rs`.
- The registry client: `studio-backend/crates/studio-kit-ports/src/registry.rs`
  and `registry_oci.rs`.
- The editions: `studio-backend/editions/studio.json` and `glasshouse.json`.
- The publish path: `scripts/kit-pack.mjs`, `scripts/kit-publish.sh`,
  `.github/workflows/kit-publish.yml`.
- Related records and guides:
  - [ADR-0021](0021-an-mfe-entry-may-be-a-frame.md)
  - [ADR-0042](0042-platform-and-organization-component-tiers.md)
  - [ADR-0048](0048-a-product-ships-as-images-and-a-chart-in-the-organizations-registry.md)
  - [ADR-0068](0068-studio-is-a-shell-and-everything-inside-it-comes-from-kits.md)
  - [ADR-0070](0070-studio-keeps-a-core-model-and-each-kit-brings-the-types-its-screens-show.md)
  - [ADR-0075](0075-one-platform-release-pins-gears-rust-and-gearbox.md)
  - [ADR-0077](0077-a-kit-gear-runs-beside-studio-and-joins-it-through-the-directory.md)
  - [ADR-0079](0079-core-knows-no-kit-kits-contribute-through-core-ports.md)
  - [ADR-0085](0085-an-organization-runs-within-limits-the-platform-sets.md)
  - [`docs/kits-in-their-own-repository.md`](../kits-in-their-own-repository.md)
