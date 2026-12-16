---
type: adr
status: proposed
date: 2026-12-16
---

# ADR-0091: Testing is a kit, and tests run on CI or in Studio's pods

**ID**: `cpt-studio-adr-testing-kit-runs-on-ci-or-pods`

Status: **proposed** · Date: 2026-12-16 · Builds on ADR-0089 (a build plan derived from the repositories, a build configuration chosen, `build_on`), ADR-0090 (Gitea is a kit; an organization chooses its CI, `ci`), ADR-0071 (a kit claims its gear types; `project-tests`), ADR-0077 (a kit gear runs beside Studio), ADR-0079 (the core knows no kit), ADR-0062 (a project's build namespace), ADR-0055 (previews) and ADR-0085 (limits) · Same pattern as ADR-0089 and ADR-0090: ADR-0089 points here; ADR-0090, still in pull request #1246, gets the same one-line cross-reference once merged

## Context and Problem Statement

Studio has a Tests tab: the built-in kit `project-tests` (ADR-0071, the fifth
of the kits cut by function). It reads what the repositories' CI already did
(`GET /studio-artifact-ingest/v1/runs`: runs, their jobs, the step a failed
job failed at), the open pull requests and their document checks, and spec to
code conformance. A "test" there is a CI job. Its model says so: "Test cases
out of the jobs' reports (JUnit and the like) are a later phase: they need the
workflow artifacts the sync does not read yet" (`tests-mfe/src/model/tests.ts`).

That covers a project whose repositories already run their tests on GitHub or
GitLab. It does not cover:

- an organization on `ci: studio` (ADR-0090 §3): its builds are Studio's
  BuildKit Job, it has no runners, and nothing runs its tests at all;
- a vendor's product in Glasshouse, whose pipelines were written for another
  CI, or for none;
- a question an agent asks: "do the tests pass on this commit, which ones
  fail, may this build go to staging" -- Studio holds no test case, no result
  and no gate.

ADR-0089 answered the same gap for builds: the plan is read from the
repositories, the configuration is chosen, and `build_on` says where a build
runs. ADR-0090 made the organization's `ci` the default of `build_on`.

The product owner (2026-12-16): tests work the same way as builds. Testing is
a kit, and test runs execute either on CI/CD (the organization's CI -- Gitea
Actions -- or the project's GitHub or GitLab CI) or in pods that Studio runs on
Kubernetes. The choice follows the same organization CI setting, overridable
per project like `build_on`.

## Considered Options

1. **Tests stay on CI only** (today). Nothing to build, but an organization on
   `ci: studio` -- every Glasshouse organization until ADR-0090's runners
   exist -- has no place to run tests, and Studio still holds no results.
2. **Tests become steps of the build Job.** One Job, one cluster round trip.
   Rejected: the build namespace is PSA `privileged` for rootless BuildKit and
   holds the repository and push tokens (ADR-0062), while a test is the
   repository's own arbitrary code; the build Job runs only the pinned builder
   image, a test needs the project's toolchain; and tests could not be run, or
   re-run, without a build.
3. **Testing is a kit with a derived plan, a chosen configuration and
   `run_on`, mirroring ADR-0089; a run goes to CI or to a Kubernetes Job of its
   own.** Chosen.

For the pod's namespace, the project's build namespace was weighed and
rejected for the reasons in option 2; a test namespace of its own is chosen
(§6).

## Decision Outcome

### 1. The testing kit is `project-tests`, grown

The kit keeps its slug, name ("Tests") and installs: an organization that has
it keeps it. It grows from a reader of CI jobs into the owner of testing:

| The kit owns | Where |
|---|---|
| the **test plan**: suites read from the repositories (§2) | its gear |
| the **test configuration**: what the members chose (§3) | its gear's metadata row |
| **test runs** and their **results** (§5) | its gear |
| **quality gates** and their verdicts (§7) | its gear |
| the Tests tab, its cards and the MCP tools (§9) | `tests-mfe`, its gear |

It gets a gear of its own, `studio-tests`, as a kit gear beside Studio
(ADR-0077), in its own folder `kits/tests/` (`kit.json`, `backend/`, `mfe/`),
as `kits/dependency-map/` is (ADR-0088). Its claims on `ci-run` and `ci-job`
(studio-artifact-ingest) stay: a repository without readable reports still
shows its jobs as today.

What it does not own: cluster credentials, namespaces and Jobs (the
`delivery` kit's `studio-environments`, §6), the connector drivers (the core,
or the Gitea kit's plugin, ADR-0090 §1), the organization's `ci` (studio-organizations,
ADR-0090 §3), credstore (the core).

**Dependencies.** `requires: ["project-git", "project-specs"]` as today, and
nothing more: reading CI results needs only repositories. The other kits are
optional and widen what is offered, as ADR-0090 §3 lists options with the kit
each needs:

| Without | Not offered |
|---|---|
| `delivery` | `run_on: studio`; tests against a built image or a preview (§4); gates on a promotion (§7) |
| `gitea` | runs on Gitea Actions; a project whose repositories are on GitHub or GitLab still runs on their CI |

### 2. The test plan is derived, never saved

Like ADR-0089's build plan, the test plan is read from the project's
repositories every time it is asked for, from each source's checkout at its
synced commit (never the provider), by pure functions (`test_plan.rs` in the
kit's gear, golden tests over fixture trees, as `build_recipe.rs`). The same
files give the same plan.

A **suite** is one command that runs tests in one directory of one
repository. Its id is stable across readings: `<repository>:<path>#<framework>`
(`acme/storefront:apps/shop#vitest`, `acme/platform:tests/Api.Tests#dotnet`).

| Framework | Found by | Command | Report |
|---|---|---|---|
| Vitest, Jest, Mocha | `package.json` `test` script; `vitest.config.*`, `jest.config.*`, `.mocharc*`; the dependency | the workspace's package manager running the script (as ADR-0089 §3 picks it) | JUnit (`--reporter=junit`, `jest-junit`, `mocha-junit-reporter`) |
| Playwright, Cypress | `playwright.config.*`, `cypress.config.*` | `playwright test`, `cypress run` | JUnit |
| .NET | a project referencing `Microsoft.NET.Test.Sdk`, or `IsTestProject` | `dotnet test <project>` | TRX (`--logger trx`) |
| Go | `*_test.go` under a module | `go test ./... -json` | `go test -json` |
| Rust | a crate with tests; `.config/nextest.toml` | `cargo nextest run` when configured, else `cargo test` | JUnit (nextest), else exit code |
| Python | `pytest.ini`, `[tool.pytest.ini_options]`, `conftest.py` | `pytest` | JUnit (`--junitxml`) |
| Java, Kotlin | Maven Surefire, Gradle `test` | `mvn test`, `./gradlew test` | JUnit (Surefire reports) |

- **What the repository declares wins**: a `test` script, a Makefile `test`
  target, or a CI job that already runs a suite is the command; Studio adds
  only the reporter flag. A CI workflow that runs tests is listed as evidence,
  and `run_on: ci` uses it (§4).
- **Kind**: `unit` by default; `integration` when the suite needs services (a
  compose file it names, Testcontainers in its dependencies, a `services:`
  block of the CI job that runs it); `e2e` for Playwright and Cypress, which
  need a running application (§4).
- **Evidence, confidence, questions** as in ADR-0089 §2: every fact with the
  file it came from; `high`, `medium`, `low`; Studio asks only what it cannot
  tell (an environment variable the tests read without a default, the base URL
  an e2e suite targets, the services an integration suite needs).
- **`supported: false` with the reason** where Studio's pods cannot run it: a
  suite that needs a Docker daemon (Testcontainers, `docker compose up` in the
  test) runs only on CI runners that have one (§6).

The scanner shares manifest parsing with `build_recipe.rs` and the dependency
map. As ADR-0089 §5 says, when two want the same scanner it moves into a pure
crate they all depend on, never into one of them.

### 3. The test configuration is chosen

What the members choose, kept per project as one metadata row held by the
kit's gear (`cf.studio.tests.configuration.v1~`, `GearHeldMetadata`), apart
from the build configuration (which is delivery's, in the bindings row):

- **`run_on`**: `ci`, `studio`, or "not chosen yet" (§4);
- **per-suite overrides**: leave a suite out, its command, environment, the
  test secrets it reads (§8), a resource class, a timeout, the services it
  needs, its kind;
- **triggers**: a push to the mainline, a pull request, a finished build, a
  schedule, by hand (the default: by hand and after a build);
- **gates** (§7).

A new reading of the repositories updates the plan and keeps the choices; a
choice about a suite no longer found is kept and reported (`stale_suites`),
never applied to another suite; a required question left open is reported
(`open_questions`). Each slot may stay "not chosen yet": the plan is shown
without any of it.

### 4. `run_on` follows the organization's `ci`, a project may override

| Organization `ci` (ADR-0090) | A project's `run_on` when not chosen |
|---|---|
| `studio` | `studio`: a Kubernetes Job Studio runs (§6) |
| `gitea-actions` | `ci`: the repository's CI, which for a Git-space repository is Gitea Actions |

A project may choose otherwise, independently of its `build_on`: a project
whose repositories are on GitHub may build in Studio and test on GitHub
Actions, or the reverse. When the kit an effective choice needs goes away
(`gitea`, `delivery`), the stored value stays and the effective one falls
back -- to `studio` when delivery applies, else to `ci` -- and the answer says
why, as ADR-0090 §3 does for `ci`. The read carries the stored choice, the
effective one and every option with whether it is available and the kit it
needs.

A run tests one of three things, `against`:

| `against` | Means | Needs |
|---|---|---|
| `source` (default) | a checkout of the repository at a commit | nothing beyond `run_on` |
| `image` | an image a build made (ADR-0062: by digest) | delivery |
| `preview` | a preview of a build (ADR-0055), its URL given to the suite (`BASE_URL`, `PLAYWRIGHT_BASE_URL`, `CYPRESS_BASE_URL`) | delivery; an environment that allows previews |

**`run_on: ci`.**

1. If the repository has a workflow that runs the suites and can be
   dispatched, Studio dispatches it (`workflow_dispatch` on GitHub and Gitea,
   a pipeline trigger on GitLab) and keeps the run id the host returns.
2. Otherwise Studio proposes one as a pull request, generated from the plan
   as `environments/workflow.rs` generates the build workflow (ADR-0048 §5):
   `.github/workflows/studio-tests.yml`, `.gitea/workflows/studio-tests.yml`,
   or a `.gitlab-ci.yml` include. Every value written into it is checked
   first, as `workflow.rs` checks its own. It runs the suites with the
   reporter flags and uploads one artifact, `studio-test-results`: the
   reports and a manifest `studio-tests.json` (run, commit, suite per report
   file, format). A repository the company may not write to cannot take the
   pull request; its existing workflows' results are still read.
3. **Results** come in through the sync, as `studio-build.json` does
   (`artifact_ingest::builds`): the run's artifacts are listed
   (`list_build_artifacts`), `studio-test-results` is downloaded through the
   driver with a size cap and a timeout, and its reports are parsed. Without
   the manifest, artifacts named `*junit*`, `*test-results*`, `*.trx` are read
   as best effort. Where the host parses reports itself (GitLab's pipeline
   `test_report`), the driver gives that instead. A connector driver without
   CI contributes no results (the contract's defaults, as today).

**`run_on: studio`.** One Kubernetes Job per suite of a run (§6), started by
`test_run_start` or a trigger, watched like a build Job (a watch task a few
minutes at a time, so a run outlives the queue's lease and a restart), its
results collected by Studio.

### 5. Results

- A **test run**: the project, the commit and branch, `run_on`, `against`, the
  suites, the trigger and who or what started it (ADR-0059: a run names its
  cause), status (`queued`, `running`, `passed`, `failed`, `error`,
  `cancelled`), timings, counts per status, and the CI run it came from
  (`ci`) or the Jobs it ran (`studio`). A run is a node of the kit's type
  `test-run` in the project's scope, linked to its build when it tested one.
- A **case result**: suite, name, class or file, status (`passed`, `failed`,
  `skipped`, `error`), duration, the failure message and the head of its
  output. Case results are many: they live in the gear's own table, not in
  the graph, kept for the last runs of each branch and 90 days (both
  configurable by the platform administrator).
- **Formats**: JUnit XML (most frameworks), TRX (.NET), `go test -json`, and
  CTRF JSON, normalized into the same case results. A suite without a report
  is one result: its exit code.
- **Flakiness**: a case that failed and passed on the same commit is marked
  flaky; the tab lists them over the last runs.
- The existing `check` type (ADR-0070) is how a gate verdict appears in the
  project's model (§7); case results do not become checks.

### 6. A test run in Studio's pods

The kit gear holds no cluster credentials. It asks delivery's gear for a Job
through a service-to-service route (`POST /studio-environments/v1/test-jobs`,
`GET`, `DELETE` by id), naming a constrained spec: the image, the command, the
environment, the test secrets by name, a resource class, a deadline. The pod
spec is written by studio-environments, never by the kit, so no field of the
pod's security comes from a repository or a request.

- **Where**: the cluster of the project's build environment, in a **test
  namespace** of the project, `<slug>-test`, recorded like the build
  namespace (ADR-0062 §7) and made under the existing bootstrap policy, which
  gains the role `studio.constructor.tech/namespace-role=test` with
  `pod-security.kubernetes.io/enforce=restricted` (a bootstrap version 4;
  the policy keeps refusing `privileged` on anything but a build namespace).
  The build namespace's tokens are never in it.
- **The pod**: an init container (the builder image, by digest, as the build
  Job's `prepare`) clones the repository at the commit with a read-only token
  and copies a small static entry program into a shared volume; the test
  container (the suite's toolchain image from the plan -- `node`, the .NET
  SDK, `golang`, `rust`, `python`, `maven` -- or the built image for
  `against: image`, or the Playwright and Cypress images for e2e) runs the
  suite's command through that entry, which records the exit code, normalizes
  the reports, writes the counts to the termination message and the reports,
  framed and capped (8 MiB), to its log. Studio reads them with the
  `pods/log` right the build watch already uses: no new RBAC, no egress from
  the cluster to Studio.
- **Security**: `runAsNonRoot` with the image's user (`node` 1000, .NET 1654)
  or 1000, every capability dropped, no privilege escalation, seccomp
  `RuntimeDefault`, `automountServiceAccountToken: false`, a writable
  `emptyDir` for the home and caches, `backoffLimit: 0`,
  `activeDeadlineSeconds` (30 minutes by default, at most the build's hour),
  `ttlSecondsAfterFinished`. A NetworkPolicy denies all ingress; egress is
  allowed so dependencies install, and a platform administrator may limit it
  to the package proxy. No Docker daemon and no privileged pod, ever: a suite
  that needs one is `supported: false` here (§2).
- **Images**: from public registries by default; a cluster that admits only
  its own registry's images gets them through that registry's proxy, as
  `STUDIO_BUILDKIT_IMAGE` does.
- **Integration and e2e**: services a suite needs run as sidecars of its pod
  (images the plan read from the compose file or the CI job's `services:`);
  an e2e suite targets a preview's URL (§4).
- **Clean-up**: the repository token and the test-secret Secret exist for the
  Job's lifetime and are removed when the run is recorded, as the build's
  tokens are.

### 7. Quality gates

A gate is a rule over a run's results, set in the test configuration:
`all_pass` (no failed or error case in the suites it names), `max_failed`,
`min_pass_rate`, `no_new_failures` (against the mainline's latest finished
run), `required_suites`; coverage thresholds (Cobertura, lcov) come later.

- **Verdict**: each finished run gets one per gate (`passed`, `failed`,
  `not_evaluated` with the reason), recorded as a `check` of the project's
  model (ADR-0070) and published, when the project allows it, as a commit
  status on the host through the driver, as the document checks are
  published today (`POST /studio-documents/v1/pull-request-checks`).
- **On a promotion**: the core gets a port, `PromotionGate` (ADR-0079: the core
  knows no kit). studio-environments asks it before a deploy or an image
  promotion into an environment that requires gates; the tests kit fills it
  with the verdict for that build's commit. Without the kit, nothing fills
  the port and no gate applies. A refused promotion names the gate and the
  failed run (`QUALITY_GATE_FAILED`).

### 8. Secrets

- **Test secrets** are named values of the project kept in credstore, written
  by a member who may write the project's settings and never read back
  (as environment config secrets are). A suite names which it reads.
- **`studio`**: written as a Secret in the test namespace for the Job's
  lifetime and passed as environment variables to the test container only.
- **`ci`**: written as the repository's (or the Gitea organization's) Actions
  secrets, or GitLab CI variables, as ADR-0090 §7 writes the registry
  credential: Studio's credstore stays the source, the host's copy is written,
  never read back.
- A run on a branch from a fork, or on a pull request from outside the
  project, gets no test secrets.
- The entry program masks the values of the secrets it was given in the log
  excerpts Studio keeps.

### 9. Everything through MCP

Gear `studio-tests`, claimed by `project-tests`; `KIT_NOT_INSTALLED` where the
kit does not apply.

| MCP tool | REST | Who |
|---|---|---|
| `test_plan` | `GET /studio-tests/v1/plan?project_id=`: the plan with the configuration on it, `stale_suites`, `open_questions`, the effective `run_on` and its options | a member |
| `test_plan_configure` | `PUT /studio-tests/v1/configuration?project_id=` | a member who may write the project's settings |
| `test_run_start` | `POST /studio-tests/v1/runs`: project, commit or branch, suites (default all included), `run_on` (default the effective one), `against` | a member who may build |
| `test_run_status`, `test_run_wait` | `GET /studio-tests/v1/runs/{id}` (`wait` long-polls, as `build_wait`) | a member |
| `test_run_list` | `GET /studio-tests/v1/runs?project_id=&branch=` | a member |
| `test_run_log` | `GET /studio-tests/v1/runs/{id}/log?suite=` | a member |
| `test_run_cancel` | `DELETE /studio-tests/v1/runs/{id}` | who started it, a member who may build |
| `test_results` | `GET /studio-tests/v1/runs/{id}/results?status=`: case results | a member |
| `test_gate` | `GET /studio-tests/v1/gate?project_id=&commit=`: each gate's verdict | a member |
| `test_workflow_propose` | `POST /studio-tests/v1/workflows`: the generated CI workflow as a pull request (§4) | a member who may write the project's settings |
| `test_secret_set` | `PUT /studio-tests/v1/secrets/{key}?project_id=` (a value or none to remove) | a member who may write the project's settings |

The Tests tab shows the same: a **Test plan** card (per repository and suite:
framework, kind, command, report, evidence, questions, supported), the **Test
configuration** (Run on, triggers, gates, "Not chosen yet"), the runs with
their cases, failures and flaky cases, and the existing Mainline, pull request
and conformance cards.

### 10. Metering and limits

- **`studio`**: a run reserves through ADR-0085's `AdmissionPort` before its
  Jobs start (the number of concurrent test pods is a counted resource;
  refused with `ORGANIZATION_LIMIT_EXHAUSTED`), and debits its pods'
  CPU-seconds afterwards, read from the Jobs' start and end and their
  resource requests. Test minutes appear in the organization's costs beside
  build minutes.
- **`ci`**: Gitea runner minutes are counted as ADR-0090 §5 counts them (the
  platform runs those runners); GitHub's and GitLab's minutes are the host's
  bill: shown, never counted against a limit.

## Consequences

- An organization on `ci: studio` gets tests at all: Studio runs them in its
  cluster, with no runner to provision.
- Studio holds test cases and results, so an agent can answer "what fails on
  this commit" and a promotion can be gated, through MCP alone.
- A test pod runs the repository's arbitrary code in the organization's
  cluster. It is bounded by the `restricted` level, a namespace without the
  build's tokens, a deadline, a NetworkPolicy and the admission limits; it is
  not bounded in what it reaches on the network unless the platform
  administrator limits egress.
- Suites that need a Docker daemon cannot run in Studio's pods; they need CI
  runners that have one.
- The plan costs reads of each repository on every request of the Tests tab,
  like ADR-0089's; the scanners should share one listing when both run.
- Toolchain images come from outside the perimeter unless proxied; a
  Glasshouse installation has to proxy or mirror them.
- The Tests tab no longer only mirrors CI: with `run_on: studio` its results
  are Studio's own, and the CI cards are one of two sources.

## More Information

### Phases

1. **This record.**
2. **The plan, read-only**: `kits/tests/` with the `studio-tests` gear; the
   detection (`test_plan.rs`, pure, golden tests); `test_plan`; the Test plan
   card. The configuration stored, `run_on` effective from the organization's
   `ci`.
3. **Results from CI**: the sync reads `studio-test-results` and named report
   artifacts, GitLab's `test_report`; runs and case results; `test_results`,
   `test_run_list`; the tab shows cases and flaky ones.
4. **Run on CI**: dispatch, the generated workflow for GitHub, GitLab and
   Gitea (with ADR-0090's runners), `test_run_start` with `run_on: ci`,
   `test_workflow_propose`, test secrets on the host.
5. **Run in Studio's pods**: bootstrap version 4 with the test namespace
   role, the `test-jobs` route in studio-environments, the entry program,
   collection, admission and metering; `against: image`.
6. **Gates and e2e**: gate verdicts, commit statuses, the `PromotionGate`
   port; `against: preview`; service sidecars.

### Cross-references to add

- ADR-0089: a line under its title, "Tests follow the same pattern",
  added with this record.
- ADR-0090: one line in §4, "`run_on` of tests follows `ci` the same way:
  ADR-0091", once pull request #1246 is merged.

## Traceability

- Today's kit: `studio-backend/src/kit_registry/builtin/project-tests.kit.json`,
  `studio-frontend/src-app/mfe_packages/tests-mfe/`.
- The patterns reused: `studio-backend/src/environments/build_recipe.rs`
  (derived plan), `environments/build.rs` (Job, watch, tokens' lifetime),
  `environments/workflow.rs` (a generated workflow), `artifact_ingest/builds`
  (an artifact read from a CI run), `connectors/driver.rs`
  (`list_workflow_runs`, `list_build_artifacts`, `download`),
  `deploy/k8s/studio-environments/bootstrap.yaml` (namespace roles and
  pod-security levels).
