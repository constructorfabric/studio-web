# Documentation

This directory holds the specifications of Constructor Studio Web in the layout
Constructor Studio's own document pipeline reads (`docs/<type>/<slug>.md`, see
[documents-from-a-repository.md](documents-from-a-repository.md)), plus the
notes, contracts and runbooks that are not specifications.

## Specifications

Each file starts with front matter that declares its type (`type: prd`,
`design`, `decomposition`, `feature` or `adr`) and follows the section layout of
that type's built-in template in `studio-backend/src/documents/templates/`, so it
is classified and validated without guessing. The documents are tied together
by `cpt-` ids: the PRD defines actors, requirements and use cases; the design
defines principles, constraints, components, interfaces and tables and cites
the requirements; the decomposition defines one entry per feature area and
cites both; each feature spec cites its entry and requirements; each ADR
defines its own id and cites what it bears on. Every id is defined once.
[`scripts/check-docs.mjs`](../scripts/check-docs.mjs) checks all of this, as well as
that every link resolves and every document is listed here; CI runs it.

| Directory | Type | What is in it |
|---|---|---|
| [`prd/`](prd/) | PRD | [Constructor Studio](prd/constructor-studio.md): the problem, users, requirements and capabilities of the product. Built from [`PRODUCT.md`](../PRODUCT.md), which stays the product brief. |
| [`design/`](design/) | Design | [Constructor Studio](design/constructor-studio.md): the architecture — backend gears, portal, IDE session, storage, interfaces. One gear-level design per backend gear, which the gear's README points to: [studio-artifact-ingest](design/studio-artifact-ingest.md), [studio-assembly](design/studio-assembly.md), [studio-authz-plugin](design/studio-authz-plugin.md), [studio-components-catalog](design/studio-components-catalog.md), [studio-connector](design/studio-connector.md), [studio-credstore-pg](design/studio-credstore-pg.md), [studio-documents](design/studio-documents.md), [studio-domain-model](design/studio-domain-model.md), [studio-events](design/studio-events.md), [studio-gears-matcher](design/studio-gears-matcher.md), [studio-git](design/studio-git.md), [studio-identity-directory](design/studio-identity-directory.md), [studio-insight](design/studio-insight.md), [studio-kits](design/studio-kits.md) (its [M&A due diligence kit](design/mna-kit.md); [kit gears at run time](design/kit-gears-at-runtime.md)), [studio-llm-proxy](design/studio-llm-proxy.md), [studio-notify](design/studio-notify.md), [studio-organizations](design/studio-organizations.md), [studio-presence](design/studio-presence.md), [studio-product](design/studio-product.md) (its [gear matches](design/product-gear-match.md)), [studio-reports](design/studio-reports.md), [studio-scheduler](design/studio-scheduler.md), [studio-secrets-bootstrap](design/studio-secrets-bootstrap.md), [studio-session](design/studio-session.md), [studio-spec-mapping](design/studio-spec-mapping.md), [studio-spec-quality](design/studio-spec-quality.md), [studio-tasks](design/studio-tasks.md), [studio-theia](design/studio-theia.md), [studio-usage](design/studio-usage.md), [studio-user](design/studio-user.md). Analysis: [splitting the Studio domain model into a core and kits](design/domain-model-split.md) (ADR-0070); [gears as packages](design/gears-as-packages.md) (ADR-0078) and [its inventory](design/gears-as-packages-inventory.md); [portal frontend performance, November 2026](design/perf-2026-11-frontend.md). Measurement: [backend read latency on Dev, November 2026](design/perf-2026-11.md). |
| [`decomposition/`](decomposition/) | Decomposition | [Constructor Studio](decomposition/constructor-studio.md): which gears and packages cover which capability, the features, and what comes next. |
| [`feature/`](feature/) | Feature | One spec per portal feature: [shell levels](feature/shell-levels.md), [workspaces in scope](feature/workspace-scope.md), [the organization's workspaces](feature/workspaces-screen.md), [organization overview](feature/organization-overview.md), [create a project](feature/project-create.md), [connect a source](feature/connection-create.md), [project artifacts](feature/project-artifacts.md), [the project's specs](feature/project-specs.md), [the project's sources](feature/project-sources.md), [the organization's people](feature/organization-people.md), [the editor's session](feature/editor-session.md), [the editor's bridge](feature/editor-bridge.md). Moved from `studio-frontend/docs/sdlc/FEATURE/`. |
| [`adr/`](adr/README.md) | ADR | Every architecture decision record in one sequence, with the index and the table of renumbered records. |

## Not specifications

These documents are contracts, notes, reports and runbooks. They are read by
people and linked from the specifications, but they are not written against a
document type and should be marked "Not a doc" when Studio ingests the
repository.

**Contracts and catalogues** — the rules the code is held to:

- [glossary.md](glossary.md) — the project's terms, one row per term, with the other names each goes by.
- [api-conventions.md](api-conventions.md) — the REST and event contract (ADR-0020).
- [errors-catalog.md](errors-catalog.md) — the canonical error categories.
- [events-catalog.md](../studio-backend/docs/events-catalog.md) — the `studio-events` vocabulary.
- [theia-bridge-contract-v1.md](theia-bridge-contract-v1.md) — the wire surface of the Theia bridge (ADR-0022).
- [graph-storage-api.md](graph-storage-api.md) — the graph-storage API as Studio consumes it.

**Notes and explanations:**

- [documents-from-a-repository.md](documents-from-a-repository.md) — how documents already in a repository are classified and validated.
- [background-work.md](background-work.md) — studio-tasks and studio-scheduler together: what was there before and how work moves between them.
- [queued-notifications.md](queued-notifications.md) — why notifications are a queue in PostgreSQL and not Redis.
- [notification-connectors.md](notification-connectors.md) — Slack, Zulip and Discord as notification destinations.
- [theia-bridge-architecture.md](theia-bridge-architecture.md) — the backend ↔ Theia bridge end to end (ADR-0022).
- [graph-storage-handover.md](graph-storage-handover.md) — graph-storage as a dependency, for whoever maintains it here.
- [backend-handover.md](backend-handover.md) — how the backend works, for someone taking it over.
- [frontend-handover-hardcode.md](frontend-handover-hardcode.md) — what the prototype knows that the contract does not tell it.
- [concept-v2-project-is-the-unit.md](concept-v2-project-is-the-unit.md) — an exploration, not accepted.
- [domain-alignment.md](domain-alignment.md) — the portal against the Studio product domain model.
- [domain-query-migration.md](domain-query-migration.md) — moving the portal onto the domain-model query, step by step, and what each step waits on in graph-storage.
- [roadmap-alignment.md](roadmap-alignment.md) — the Q3 roadmap against what the prototype has de-risked.
- [gear-intelligence-sync.md](gear-intelligence-sync.md) — importing delivery evidence for the gear catalogue.
- [kit-registry-prototype.md](kit-registry-prototype.md) — the kit registry's prototype slice.
- [kits-in-their-own-repository.md](kits-in-their-own-repository.md) — a kit kept in its own repository: the SDK, build, pack and publish to `kit-dist`, the organization and platform shelves, editions (#1153).
- [rendered-markdown-diff.md](rendered-markdown-diff.md) — two versions of a document rendered side by side: where it opens from, how it compares, how other extensions call it.
- [project-and-product.md](project-and-product.md) — a proposal: a project, the product it makes, the links between them, and the documents checked against the product.
- [project-domain-model.md](project-domain-model.md) — a proposal: the project domain model (what a project's documents say; not the Studio domain model), and where the documents disagree about it.
- [glasshouse-plan.md](glasshouse-plan.md) — a proposal: Glasshouse (a vendor opens its code to partner companies) as a Studio installation with partnership kits, and what the core is missing for it.
- [glasshouse/run.md](glasshouse/run.md) — the runbook: the Glasshouse demo locally (compose stand + kind cluster, local registry, traefik, `scripts/glasshouse/local-cluster.sh` and `local-setup.sh`) and in the cluster (`install.sh`), one build-and-deploy path, the same demo steps, the checklist still to run.
- [glasshouse/test-rollout.md](glasshouse/test-rollout.md) — TEST switched to edition `glasshouse`: what TEST runs, Gitea beside it, the upgrade, connections, the frontx-showcase demo, rollback and the cluster-admin request.
- [glasshouse/demo-b.md](glasshouse/demo-b.md) — Glasshouse demo B in our cluster: session sizing and Cargo cache, the deploy through the delivery kit, what a cluster administrator does, rehearsal and reset.
- [glasshouse/construct-browser.md](glasshouse/construct-browser.md) — the IDE only in Construct Browser: the setting, what the backend and the portal check, and whether Construct's Glasshouse panel sends `Construct/<version>` on iframes, fetch and WebSockets.
- [glasshouse/token-factory.md](glasshouse/token-factory.md) — Token Factory as Glasshouse's LLM provider: a `backend.llmGateways` entry (the installation's OpenAI-compatible gateway) or a model-gateway connection, and what we need from the Token Factory team (base URL, API flavour, auth header, model names, rate limits, usage in the answer).
- [glasshouse/admin-request.md](glasshouse/admin-request.md) — the request to the cluster administrator for a Glasshouse installation on `webstudio`: namespace, capacity, DNS, RBAC, Postgres, Secrets, and the build namespace where the gear is compiled; `scripts/glasshouse/install.sh` checks each item.
- [glasshouse/learn-demo.md](glasshouse/learn-demo.md) — the Glasshouse Learn track: Learn's `learner-app` fragment and playground built from the fork's own Dockerfile (in the cluster or with `learn-demo-local` on one host), served against `dev-constructor.dev`, the demo change (My progress M5), and the verification checklist.
- [glasshouse/showcase-demo.md](glasshouse/showcase-demo.md) — FrontX showcase built and deployed with Studio's default chart (an own build that names no chart): the chart, the build's `web` section, the project build and binding, and the build size on TEST.
- [spec-findings.md](spec-findings.md) — a proposal: what Studio reports about a specification, where in the text, and what a person can do with it.
- [probe-calibration.md](probe-calibration.md) — measuring a findings producer against the fixes maintainers made after a snapshot (PROBE).
- [mcp.md](mcp.md) — Studio over MCP: its domain model, requirements and spec-quality detectors as tools in an MCP client, with sign-in from the agent.
- [desktop-studio.md](desktop-studio.md) — the desktop Studio: how it works and how to run it (ADR-0027).
- [desktop-release-notes.md](desktop-release-notes.md) — what a member notices in each desktop release, and what does not work yet.
- [sharing-documents-without-git.md](sharing-documents-without-git.md) — *Share with the team*, saves that change only what was edited, and why the assistant panel no longer opens on its own.

**For coding agents** — what the engineering skills (`CLAUDE.md`, "Agent skills") read:

- [agents/issue-tracker.md](agents/issue-tracker.md) — issues live in GitHub, through the `gh` CLI.
- [agents/triage-labels.md](agents/triage-labels.md) — the five triage roles and the labels they map to.
- [agents/domain.md](agents/domain.md) — where the domain docs are, and which to read before exploring.

**Requests to the platform** — [upstream/](upstream/README.md): what Studio asks
of graph-storage, account-management, gears-rust and the spec-quality service,
kept current.

**Inbox** — [inbox/](inbox/README.md): reports and sent drafts that are kept but
not maintained.

**Runbooks:**

- [theia-bridge-local-docker.md](theia-bridge-local-docker.md) — running the Theia bridge locally in Docker.
- [graph-storage-quickstart.md](graph-storage-quickstart.md) — local graph-storage experiments with docker compose.
- [insight-quickstart.md](insight-quickstart.md) — integrating with Constructor Insight.
- [glasshouse/demo-a.md](glasshouse/demo-a.md) — the Glasshouse demo on one host: the Rust IDE image, pre-warm, `gear-demo-deploy`, fallback and reset.
- [research-emulator.md](research-emulator.md) — a stand-in for Constructor Research (ADR-0049) until a stand can reach a real one: what it answers, the gateway check, running it in compose and on Kubernetes.
- [desktop-contributing.md](desktop-contributing.md) — the rules for changing the desktop Studio.
- [deploy/editions.md](deploy/editions.md) — deploying edition `studio` or `glasshouse` to DEV or TEST from GitHub Actions: the edition overlays, the glasshouse session image build, the registry variables, the guardrails, and the same by hand.
- [deploy-k8s-cicd.md](deploy-k8s-cicd.md) — an earlier Kubernetes and CI/CD proposal; the current procedure is [`deploy/README.md`](../deploy/README.md) and [`deploy/PIPELINES.md`](../deploy/PIPELINES.md).
- [verifying-the-collaboration-work.md](verifying-the-collaboration-work.md) — how to check the collaborative editing work end to end.

Elsewhere in the repository, the READMEs (the root, `studio-backend/`, each core
gear under `studio-backend/src/`, each kit's crate under `kits/<kit>/backend/`,
`theia/` and its packages, `deploy/`, `keycloak/`),
`studio-backend/docs/` (the API contract, its baseline, the GTS type inventory
and the backend architecture diagram, all read by tests or tools),
`studio-frontend/docs/`, `PRODUCT.md` and `TASKS.md` are likewise not
specifications.
