---
type: adr
status: proposed
date: 2026-12-16
---

# ADR-0090: Gitea is a kit, and an organization chooses its CI: Gitea Actions or Studio's own

**ID**: `cpt-studio-adr-gitea-kit-org-ci`

Status: **proposed** · Date: 2026-12-16 · Amends ADR-0087 §5 (the Git space is the core's) and reverses the Glasshouse plan's "Builds are Studio's" (`docs/glasshouse-plan.md`, 2026-11-27) · Builds on ADR-0062 (a project's build is its own), ADR-0068 (Studio is a shell and everything in it comes from kits), ADR-0077 (a kit gear runs beside Studio), ADR-0079 (the core knows no kit), ADR-0088 (a kit read from its own repositories) and ADR-0089 (`build_on`, `publish_to`)

Detailed by [ADR-0097](0097-pull-requests-and-ci-cd-on-gitea.md).

## Context and Problem Statement

Gitea is the installation Git of a Glasshouse instance (ADR-0087): the vendor's
snapshots land in it and each company works in its own Gitea organization.
Today it is not a kit. It is spread over the core:

- the connector driver `studio-backend/src/connectors/gitea.rs`, registered as
  the plugin gear `connectors/plugins/gitea`;
- the Git space (ADR-0087), a module of studio-connector
  (`connectors/git_space`), which provisions one Gitea organization, service
  user, team, token and organization connection per Studio organization;
- Gitea itself, deployed beside Studio by scripts
  (`deploy/glasshouse/gitea/gitea.template.yaml`, `scripts/glasshouse/test-gitea.sh`,
  `scripts/glasshouse/local-cluster.sh gitea`), not by the chart.

The Glasshouse plan recorded on 2026-11-27 that "builds are Studio's": CI runs
as Studio's builds (ADR-0062) in the company's zone, never on the Git server's
runners. A company's own pipelines (tests, lint, matrix jobs), however, are
written for a CI system, and Gitea 28 ships one, Gitea Actions, whose API
copies GitHub's. Gitea's driver reads none of it: it lacks the CI half of the
connector contract that GitHub and GitLab implement.

The product owner (2026-12-16): Gitea becomes a kit. Vendor code depends on
it. With it an organization chooses its CI: Gitea Actions (Gitea's own CI, on
runners) or Studio's own CI on Kubernetes (today's BuildKit build Job). The
choice is the organization's setting.

## Decision Outcome

### 1. Gitea is a kit

The kit `gitea` ("Installation Git: Gitea") is a platform kit: its gear runs
once, beside Studio (ADR-0077), and a platform administrator installs it as a
base kit. An organization administrator may remove it for the organization
alone (`is_organization_removable_base`, ADR-0074); an organization without it
has no Git space and cannot choose Gitea Actions. It carries the editions
`glasshouse` and `studio`: a Studio installation may run a Gitea too.

What moves out of the core into the kit:

| Part | Today | In the kit |
|---|---|---|
| Driver | `connectors/gitea.rs`, plugin gear `connectors/plugins/gitea` | the kit's connector plugin gear (`cf.studio.connector.plugin.v1~`), the same driver, now with its CI half (§6) |
| Git space | `connectors/git_space` in studio-connector (ADR-0087 §5) | the kit's gear, behind a core port `GitSpaceProvider` the Connections and Admin screens ask; the core names no kit (ADR-0079 §3), and another host is another kit behind the same port |
| Gitea deployment | scripts beside the chart | the kit's own chart (`kits/gitea/deploy/`), with the values a Glasshouse install sets today (rootless image, an nginx sub-path sidecar where needed, `REQUIRE_SIGNIN_VIEW`, SSH off, Actions on) |
| Registry | none (images go to the environment's registry) | Gitea Packages as a `publish_to` place, once Gitea has a host where `/v2/` is at the root (§7) |
| Runners | none | per-organization runners the kit provisions (§5) |

The connection record, credstore, `url_guard`, the connector contract
(`ConnectorDriver`) and the install-time "Installation Git" connection seeded
from the deployment's Secret (ADR-0087 §1) stay in the core: they are
"connections and secrets storage" (ADR-0079 §1). Phase 2 departs from this
for the seed: seeding the "Installation Git" connection from the Secret names
Gitea's admin account and API, so it moved into the kit's gear with the rest
of the Git space; the connection record it writes is still the core's.

### 2. Vendor code depends on the Gitea kit

`kits/vendor-code/kit.json` adds `gitea` to `requires`. A vendor's snapshot
lands in the company's repository in the installation Git, and a company's
project is a fork there: without the Gitea kit nothing in Vendor code has a
place to go. Installing Vendor code where Gitea is not installed is refused
by the existing `requires` check.

### 3. An organization chooses its CI

An organization has one setting, `ci`:

| Value | Means | Needs |
|---|---|---|
| `studio` (default) | Studio's own CI on Kubernetes: the BuildKit build Job in the project's build namespace (ADR-0062, `environments/build.rs`) | nothing beyond today |
| `gitea-actions` | Gitea's own CI: the project's workflows run on the organization's Gitea runners | the Gitea kit applies to the organization |

- **Kept** as one account-management metadata row on the organization,
  `cf.studio.organization.ci.v1`, written only by studio-organizations
  (`GearHeldMetadata`), as the vendor flag is.
- **Read** by anyone who reaches the organization. The answer carries the
  stored choice, the effective one, the ADR-0089 `build_on` kind it maps to,
  and every option with whether it is available and the kit it needs.
- **Set** by an administrator of the organization (`environment.manage`) or a
  platform administrator. `gitea-actions` is refused (`KIT_NOT_INSTALLED`)
  unless the Gitea kit applies to the organization (`KitPresence`).
- **When the kit goes away** after `gitea-actions` was chosen, the stored value
  stays and the effective CI is `studio`: builds keep working, and the
  organization sees why.
- The value list is open: another CI kit (GitLab CI on a GitLab installation
  Git, say) adds its value and the kit it needs, nothing else changes.

### 4. How it maps to ADR-0089's `build_on`

ADR-0089 keeps `build_on` per project, "not chosen yet" by default. The
organization's CI is the default a project's build configuration starts from:

| Organization `ci` | A project's `build_on` when not chosen |
|---|---|
| `studio` | `environment`: the project's build environment, as today |
| `gitea-actions` | `ci`: the repository's CI, which for a Git-space repository is Gitea Actions |

A project may still choose otherwise. `build_on: ci` already means "the
repository's CI" for GitHub and GitLab, so Gitea needs no new place kind,
only a driver that can do CI (§6). Starting a build on `ci` (ADR-0089 §7,
"not in this slice") dispatches the project's workflow, keeps the run id
Gitea returns, watches its jobs, streams its job logs into `build_log` and
ingests `studio-build.json` from the run's artifact, as `artifact_ingest`
does for GitHub today.

Tests follow the same pattern: [ADR-0091](0091-testing-is-a-kit-and-tests-run-on-ci-or-in-studios-pods.md) maps the organization's `ci` to a project's `run_on` as this section maps it to `build_on`.

### 5. Runners: per organization, job pods by default

- **One runner set per organization**, registered on the organization's Gitea
  organization (`POST /orgs/{org}/actions/runners/registration-token`), never
  on the instance: an instance runner would run one company's jobs next to
  another's. Provisioning is a new step of the Git space flow (ADR-0087 §4,
  step 6), done with the provisioner's admin token, the registration token
  kept in credstore.
- **Where**: in the organization's zone, a namespace per organization on the
  environment's cluster (the Glasshouse plan's "placement per organization"),
  made under the existing bootstrap policy
  (`deploy/k8s/studio-environments/bootstrap.yaml`).
- **Mode**: Gitea Runner in **job-pod mode** (`kubernetes://<image>` labels):
  one ordinary, unprivileged pod per job, a Role on pods, `pods/exec`,
  `pods/log` and secrets in its own namespace, `pod_templates` for resource
  classes. Ephemeral runners when Gitea's `workflow_job` events drive them.
  Docker-in-Docker runners are not offered: they need `privileged: true`,
  which the admission policy forbids and must keep forbidding.
- **Actions inside the perimeter**: the `actions/*` a workflow uses are
  mirrored into Gitea and `DEFAULT_ACTIONS_URL=self`, so no job fetches from
  github.com.
- **Metering**: runner minutes come from Gitea's runs API (`started_at`,
  `completed_at` per job) into the organization's CI runner-minutes
  (`docs/glasshouse-plan.md`, "Limits are in units").

### 6. Image builds and pod security

A job pod cannot build an image with `docker build`: there is no daemon. An
image built under `gitea-actions` takes one of two paths, the organization's
runner configuration says which:

1. **Studio's BuildKit Job** (the default): the workflow asks Studio to build
   (the generated workflow calls `build_start` through a scoped token), and
   the image is built exactly as under `studio`. The workflow runs the tests
   and lint; the image stays Studio's. No new privilege.
2. **Runner-side rootless BuildKit**: the job runs `buildctl-daemonless.sh` in
   a `moby/buildkit:rootless` job image. It needs seccomp and AppArmor
   `Unconfined`, so the runner's namespace is PSA `enforce=privileged` and
   labelled `namespace-role=build`, the same exception today's build
   namespaces have, now on a namespace that runs the organization's own
   workflow code. Offered only where the platform administrator allows it.

Where a cluster allows no PSA-`privileged` namespace at all, neither today's
build nor path 2 runs; only a remote builder would.

### 7. Secrets and registry

- A workflow reads its registry credential and Studio's scoped push token as
  Gitea Actions secrets of the organization (`PUT
  /orgs/{org}/actions/secrets/{name}`), set by the kit at provisioning and
  rotated with the token. Studio's own credstore stays the source; Gitea's copy
  is written, never read back. `GITEA_TOKEN` cannot push packages, so it is
  not used for that.
- `publish_to` stays an environment's registry. Gitea Packages becomes a
  second place kind once Gitea is served where `/v2/` is at a host's root;
  per-organization isolation then comes free (the Gitea organization is the
  Studio organization), with a `write:package` token minted at provisioning
  and a pull secret for the runtime namespace.

### 8. Everything through MCP

| MCP tool | REST | Who |
|---|---|---|
| `organization_ci` | `GET /studio-organizations/v1/ci?organization_id=` | anyone who reaches the organization |
| `organization_ci_set` | `PUT /studio-organizations/v1/ci?organization_id=` | an administrator of the organization, a platform administrator |
| `ci_runner_status` | `GET /studio-gitea/v1/runners?organization_id=` | an administrator of the organization |
| `ci_runner_provision`, `ci_runner_remove` | `POST`, `DELETE /studio-gitea/v1/runners` | a platform administrator |
| `build_setup_configure`, `build_start`, `build_get`, `build_wait`, `build_log`, `build_list` | as today | as today, backed by the Gitea driver for `build_on: ci` |

The organization's CI is shown and set in Organization › Settings, beside the
Git space, with the same rules; the runner state in Admin › Git spaces.
Gitea's scoped workflows are not used: registering a source has no API in
Gitea 28.4, so it could not be done through MCP.

### 9. Migration from today

- Every organization reads as `ci: studio`; nothing is stored until somebody
  chooses. Builds are unchanged.
- The kit's slug is `gitea`. Moving the driver and the Git space into it keeps
  the plugin's GTS id (`cf.studio.connector.plugin.v1~...gitea...`), the
  connection records, credstore keys, the Git spaces ledger row
  (`cf.studio.connector.git_spaces.v1`) and every REST path and MCP tool name
  of ADR-0087: only the gear that serves them changes. Installations that run
  Gitea get the kit as a base kit at upgrade; one that does not run Gitea does
  not.
- Gitea installed by `scripts/glasshouse/test-gitea.sh` keeps running; the
  kit's chart adopts the same Deployment, claim and Service names, so a
  `helm upgrade --install` takes the existing objects over.

### 10. Phases

1. **This change**: this ADR; the Gitea driver's CI half (runs, jobs, job
   logs, artifacts and their download, workflow dispatch, `put_file`) against
   the Gitea 28 API; the organization's `ci` setting stored, read and set
   through REST and MCP, validated against the installed kits.
2. **The kit**: `kits/gitea/` with its manifest, the plugin gear and the Git
   space moved behind `GitSpaceProvider`; Vendor code `requires: gitea`; the
   Organization › Settings switch; a project's `build_on` default read from the
   organization's `ci`.
3. **Runners**: the provisioning step, the job-pod runner in the
   organization's namespace, mirrored actions, the `ci_runner_*` tools,
   metering; a generated `.gitea/workflows` variant of
   `environments/workflow.rs` that builds through Studio's Job (§6, path 1).
4. **Start a build on `ci`** (ADR-0089 §7) for every CI host, and Gitea
   Packages as `publish_to` where Gitea has a root host.

## Amendment 1: the runner settings are stored in Studio

2026-12-22. §5 placed the runners on the environment's cluster but did not
say where Studio learns which cluster. Until now it came from the
deployment's variables only, and no chart set them. A platform
administrator now stores the runner settings in Studio: the cluster's API
server, its CA, the bootstrap deployer's token and the two images. They
are set in Admin › Git spaces, with `ci_runner_settings_set` or with
`PUT /studio-gitea/v1/runner-settings`. `ci_runner_settings` reads them and
`ci_runner_settings_clear` clears them. The three tools extend §8, and only
a platform administrator may call them. The token is kept in credstore,
write-only. The rest is kept in the Git space ledger. Stored settings win,
as a whole, over the variables. The variables still apply while nothing is stored. A cluster
administrator still applies the bootstrap policy and gives the token. The
settings are the kit's own, not a reference to a Kubernetes connection: such
a connection is one organization's, and runners for every organization
need the platform's credential. The details are in
`docs/design/gitea-pull-requests-ci-cd.md`, "Runner deployment".

## Consequences

- An organization whose pipelines exist (tests, lint, matrix) runs them inside
  the perimeter, and Studio shows their runs like GitHub's and GitLab's.
- Runners are one more system per organization to provision, upgrade, patch
  and scan, and their idle cost is per organization. Job-pod mode keeps it to
  one small controller pod; the jobs cost what they ask.
- A workflow is arbitrary code: under `gitea-actions` the organization's
  repository decides what runs, not Studio's pinned builder. The runner's
  namespace, network rules and secrets are what bound it.
- The core loses its last provider-specific module (the Git space): the
  Connections and Admin screens ask a port, as ADR-0079 wants.
- Until phase 2 lands, `gitea-actions` cannot be chosen anywhere: no
  installation has the Gitea kit yet. The setting, its validation and its
  tools exist so the kit only has to be installed. Phase 2 makes it a base
  kit everywhere, so `gitea-actions` can be chosen wherever the kit applies,
  before runners exist (phase 3): a build on `ci` is still not started
  (ADR-0089 §7), so choosing it changes only the default a project's build
  configuration shows.
- The Glasshouse plan's "Builds are Studio's" no longer holds as written:
  builds are Studio's by default (`ci: studio`), and an organization may
  choose its Git server's CI.

## Traceability

- Code (phase 1): the Gitea driver's CI half, now
  `kits/gitea/backend/src/driver.rs` (was `connectors/gitea.rs`), its
  `driver_tests.rs` and `testdata/` (Gitea 28 replies);
  `studio-backend/src/organizations/ci.rs` (the setting and its rules),
  `ci_tests.rs`, `rest.rs` (`/studio-organizations/v1/ci`), `mcp.rs`
  (`organization_ci`, `organization_ci_set`), `studio_authz_plugin`
  (`GearHeldMetadata`), `config/*.yaml` (the metadata type).
- Code (phase 2, the kit):
  - `kits/gitea/kit.json`: the kit `gitea`, a base kit in both editions at
    organization level, `organization_removable` (§1); compiled in with the
    built-in kits (`kit_registry::manifest::BUILTIN_MANIFESTS`).
    `kits/vendor-code/kit.json` requires it (§2): the existing `requires`
    rules refuse Vendor code where it does not apply (`KIT_REQUIRES_KIT`)
    and its removal where Vendor code still applies (`KIT_REQUIRED_BY`).
  - `kits/gitea/backend/`: the kit's crate `gitea-kit` (#1201; a gear
    module declared by `#[path]` in phase 2, its own crate since), on
    `studio-kit-ports` only. `src/plugin/` is the plugin gear
    `gitea-connector-plugin` (a `KitGear` of `gitea`, the same GTS id, §9),
    which registers the driver and starts Git spaces; `git_space/` is the
    Git space on Gitea moved out of studio-connector (ledger, provisioning
    task, Gitea admin calls, the seed from the deployment's Secret), its
    ledger row, task type and credstore keys unchanged (§9);
    `git_space/provider.rs` publishes it as the port. `lib.rs` submits
    `CiKit { ci: "gitea-actions", kit: "gitea" }`, so `organizations::ci`
    names no kit.
  - The ports the crate reaches the core through
    (`studio-backend/crates/studio-kit-ports/`, 0.2.0): `git_host.rs`, the
    Git-host driver port (`GitHostDriver`, `register_git_host`, and what a
    source host answers, moved from `connectors/driver.rs`), which
    `connectors/plugin.rs` answers as `KitGitHost`, so the connector
    contract (`ConnectorDriver`) stays the core's; `git_space.rs`'s
    `SpaceCatalogue`, the catalogue the kit writes the ledger and its
    connections through as studio-connector (`connectors/kit_git.rs`), so
    the connection records stay the core's (§1); and
    `org::OrgAuthority::may_administer_platform`.
  - `studio-backend/crates/studio-kit-ports/src/git_space.rs`: the port
    `GitSpaceProvider` the core's Git space routes and tools ask
    (`connectors/git_space/rest.rs`; `available: false` without a provider
    or where its kit does not apply, `KIT_NOT_INSTALLED` on a request), and
    `connectors/kit_git.rs` (`GitSpaces` over the same port).
    `org.rs`: `OrganizationCi` (filled by `organizations::ci::CiReader`) and
    `CiKit`.
  - §4: `environments::service::build_on_default`, one function, read by
    the Build tab's `build_setup` and its save; the route answers it as
    `build_on_default` (`GET /studio-environments/v1/build-setup`).
  - Organization › Settings: the CI row (`organization-mfe`,
    `screens/settings/SettingsScreen.tsx` `CiControl`, `model.ts` `ciRow`),
    offered only where a kit brings another CI or one was chosen; the same
    as `organization_ci` and `organization_ci_set` (§8).
  - Not in phase 2: the kit's own chart (`kits/gitea/deploy/`, §1). The
    crate of its own for the kit's backend came after it (#1201), once the
    driver and the connection catalogue had ports. The Connections and
    Admin screens read the port through the core's unchanged routes; the
    progress field the screens show keeps its ADR-0087 wire name,
    `gitea_org`.
- Plan: `docs/glasshouse-plan.md` ("Decision: Studio does not host Git").
