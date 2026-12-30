# Studio over MCP

The Studio domain model, a project's domain model, the requirements its specifications state, the
spec-quality detectors and a project's pipeline -- sources, product
description, infra, build, deploy -- as tools in the agent you already work in: Claude
Code, Codex, Cursor or any other MCP client. It is one more way into Studio,
not a replacement for the portal; what you see and decide in the portal stays
there.

Every call acts as you. The server sends each tool's requests to Studio's own
REST API with your token, so a tool can do exactly what you can do in the
portal and nothing more.

Most tools read or check. The ones that change something (the Studio domain model,
a project's sources, its description, secrets, infra, builds and deploys) are
marked so your agent asks you first. Every change to the Studio domain model is a
model version `domain_model_revert` undoes.

| | |
| --- | --- |
| Endpoint (dev) | `https://studio-dev.cfabric.org/cf/studio-mcp/v1/messages` |
| Transport | Streamable HTTP, JSON answers only (no stream) |
| Protocol | 2025-06-18, also 2025-03-26 and 2024-11-05 |
| Sign-in | OAuth through Studio's Keycloak, or `Authorization: Bearer <token>` |
| Resource metadata | `https://studio-dev.cfabric.org/cf/studio-mcp/v1/oauth-protected-resource` |
| Server | `studio-backend/src/mcp/` (gear `studio-mcp`) |

## 1. Sign in

**By the agent itself (OAuth).** An agent that supports MCP's authorization
needs the URL and the client id `studio-mcp`. Without a token the endpoint answers `401` with
`WWW-Authenticate: Bearer resource_metadata="…/oauth-protected-resource"`; the
metadata names Studio's Keycloak realm, and the agent opens your browser there
and keeps the token itself. In Claude Code that is `/mcp`, then *Authenticate*.

The agent signs in as the realm's client `studio-mcp`: public, with PKCE and a
loopback redirect on any port (`keycloak/realm-studio.json`; on dev it exists).
Give the agent that client id. The realm does not let an agent register a
client of its own (anonymous dynamic client registration answers `403`), so an
agent that only knows how to register cannot sign in and takes a token by hand.

**By hand**, when the agent cannot sign in or the realm does not have the
client yet. The server takes the same access token the portal uses; tokens of
the `studio` realm last one hour.

- *From the portal.* Sign in at `https://studio-dev.cfabric.org`, open the
  browser's developer tools, *Network*, pick any request to `/cf/…`, and copy
  the value after `Bearer ` in its `Authorization` header.
- *With a password*, if your account signs in with one (not GitHub, Google or
  Microsoft):

  ```sh
  export STUDIO_TOKEN=$(curl -s https://studio-dev.cfabric.org/auth/realms/studio/protocol/openid-connect/token \
    -d grant_type=password -d client_id=studio-portal \
    --data-urlencode username=you@example.com --data-urlencode password='…' | jq -r .access_token)
  ```

Keep it in an environment variable, `STUDIO_TOKEN` below, never in a file you
commit. When it expires, tool calls answer `401`: take a new one and restart
the agent's MCP connection.

## 2. Register the server

### Claude Code

With OAuth:

```sh
claude mcp add --transport http --scope user --client-id studio-mcp \
  studio https://studio-dev.cfabric.org/cf/studio-mcp/v1/messages
```

then `/mcp`, *studio*, *Authenticate*. With a token by hand:

```sh
claude mcp add --transport http studio \
  https://studio-dev.cfabric.org/cf/studio-mcp/v1/messages \
  --header "Authorization: Bearer $STUDIO_TOKEN"
```

That writes the token into your user settings. To keep it out of every file,
use a project `.mcp.json`, which expands variables when the server starts:

```json
{
  "mcpServers": {
    "studio": {
      "type": "http",
      "url": "https://studio-dev.cfabric.org/cf/studio-mcp/v1/messages",
      "headers": { "Authorization": "Bearer ${STUDIO_TOKEN}" }
    }
  }
}
```

Check it with `/mcp` inside Claude Code: `studio` is *connected* and lists its
tools.

### Codex

`~/.codex/config.toml`:

```toml
[mcp_servers.studio]
url = "https://studio-dev.cfabric.org/cf/studio-mcp/v1/messages"
bearer_token_env_var = "STUDIO_TOKEN"
```

### Cursor

`.cursor/mcp.json` in the project, or `~/.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "studio": {
      "url": "https://studio-dev.cfabric.org/cf/studio-mcp/v1/messages",
      "headers": { "Authorization": "Bearer ${env:STUDIO_TOKEN}" }
    }
  }
}
```

### Anything else

POST one JSON-RPC message to the endpoint with the header; the answer is one
JSON body:

```sh
curl -s https://studio-dev.cfabric.org/cf/studio-mcp/v1/messages \
  -H "Authorization: Bearer $STUDIO_TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
```

## 3. The tools

A project is named by `project_id`: the id in the portal's address of that
project.

| Tool | What it answers |
| --- | --- |
| `domain_model_types` | every type of the Studio domain model (Studio's own objects, not a project's), as stored |
| `domain_type` | one type with everything it inherits |
| `domain_type_conformance` | how stored objects measure up against a type |
| `domain_model_query` | a type's objects: filtered, ordered, with relations |
| `domain_model_graph` | the model as a graph of types |
| `project_capabilities` | the capabilities a project's documents need |
| `project_requirements` | the non-functional statements its documents make |
| `project_plan` | the gears that could provide each capability |
| `project_findings` | where the documents and the code disagree |
| `spec_check` | a detector's verdict on the text you send |
| `spec_check_result` | the verdict of a check that took longer than the wait |
| `domain_model_versions` | the model's change history, with version numbers |
| `domain_type_add_field` | *changes the model:* adds a field to a type |
| `domain_type_edit_field` | *changes the model:* renames or retypes a field |
| `domain_type_remove_field` | *changes the model:* removes a field from a type |
| `domain_model_revert` | *changes the model:* restores an earlier version |

**What to decide.** The project domain model (what a project's documents say;
not the Studio domain model above): the portal's Issues and Project domain
model tabs, read from the
documents Studio holds for the project (studio-documents). The queue, its
order and what stops a build are computed by the server, so an agent and a
person see the same rows.

| Tool | What it answers or does |
| --- | --- |
| `project_domain_model_issues` | what to decide before a build, most blocking first, each row with its `group` (`blocks`, `look`, `decided`) and `actions` |
| `project_domain_model_readiness` | whether anything stops a build: `open`, `blocking`, `ready` |
| `project_domain_model_facts` | the project domain model read from the documents, every fact with its `fact_key` |
| `project_domain_model_build` | *changes:* starts reading the documents into the model, on your own model key; or reads again the ones `path`, `paths` or `glob` select |
| `project_domain_model_build_status` | the running or last build: `documents`, `done`, `current`, `error`, when it started and finished |
| `project_domain_model_coverage` | what is missing to interpret the model: each document's state with its error, facts and dropped facts, the documents not read and why, the open questions |
| `project_domain_model_uploads` | the CSV, JSON and plain-text sources uploaded to the model, each with the `upload:<name>` path a build reads it under |
| `project_domain_model_upload` | *changes:* uploads a CSV, JSON or plain-text source for the model to read, without committing it |
| `project_domain_model_upload_remove` | *changes:* removes an uploaded source, its file and its facts |
| `project_domain_model_fact_review` | *changes:* accepts, rejects, corrects (`corrected` with the new `value`) or puts back facts by `fact_key` |
| `project_domain_model_finding_decide` | *changes:* confirms a problem as real or dismisses it, by `fingerprint` |
| `project_domain_model_doc_quality` | what would make the documentation better (`onlyadr`, `nodefinition`, `onesided`, `norelation`, `twonames`), each row with the change ready to make; none stops a build |
| `project_domain_model_entity_save` | *changes:* writes one entity's section of `docs/domain-model.md` (a `doc_quality` row's `edit`) |
| `project_domain_model_sentence_propose` | *changes:* proposes a sentence after a passage as a pull request (a `doc_quality` row's `sentence`) |

**The project itself.** Where a project stands, as its Overview says it
(studio-organizations).

| Tool | What it answers |
| --- | --- |
| `project_status` | one verdict (`blocked`, `at_risk`, `on_track`) with its reason, the signals behind it worst first, and the path to a build with the next step; `unread` names what could not be read |
| `project_create` | *changes:* creates a project as one background run -- the tenant, its configuration, its sources, a repository for its gears with a starter gear, a PRD from the brief, its kits; checked as you, carried out by Studio; answers `run_id` and `project_id`. The same `idempotency_key` again continues a run that stopped |
| `project_create_status` | where a creation stands: the run's state and each step's |
| `project_activity` | what happened in the project: comments and checks folded by the pull request, issue or document they happened to, most recently active first, with who took part and the latest words; automation accounts left out unless `include_bots`; `document` reads one document's events one by one. A page of the feed at a time: `limit` events (100 by default, at most 200), the feed's `total`, and `next_cursor` while older events follow (not past `since`), passed back as `cursor` |

**The pipeline.** A project goes from its sources to a running product
without the portal; each step is the REST route the portal calls for it.

| Step | Tool | What it answers or does |
| --- | --- | --- |
| Sources | `project_sources` | the repositories the project is made of |
| | `project_sources_set` | *changes:* replaces the list (only `sources`; the rest of the config is kept) |
| | `project_source_detach` | *changes:* takes one repository out of the sources and forgets what was synced from it, as one run (`task_run` reads it) |
| | `pull_request_list` | List pull requests across project sources, one page per source. |
| | `pull_request_get` | Read a pull request, its reviews and head checks. |
| | `pull_request_diff` | Read changed files and a bounded patch with the host URL. |
| | `pull_request_review` | Review the expected head of a pull request. |
| | `pull_request_comment` | Add a pull request discussion comment. |
| | `pull_request_merge` | Merge the expected head when project policy and host protection allow it. |
| | `ci_runner_status` | Read the organization runner registration and readiness. |
| | `ci_runner_provision` | Provision the organization CI runner and mirrored actions as a platform administrator. |
| | `ci_runner_remove` | Remove the organization CI runner and revoke its registrations as a platform administrator. |
| | `ci_runner_settings` | The cluster and images every organization's runner is provisioned with (platform administrators): `source` (`stored`, `environment` or `none`), the cluster URL and CA, both images, and `token_set`, never the token. |
| | `ci_runner_settings_set` | Store them (platform administrators): an https cluster URL, a PEM CA, the bootstrap deployer's token (write-only, omitted keeps the kept one) and both images pinned by digest. Stored settings win over the deployment's `STUDIO_RUNNER_*` variables. |
| | `ci_runner_settings_clear` | Clear the stored settings and the token (platform administrators): the deployment's variables count again. |
| | `pull_request_policy` | Read the project merge policy and whether the caller may change it. |
| | `pull_request_policy_set` | Replace scoped merge rules (principal, effect, conditions) or change a legacy preset. |
| | `project_connections` | the connections the project can read through |
| | `connection_repositories` | the repositories one connection reaches |
| | `connection_providers` | the providers a connection can be made to, and whether each signs in (`sign_in`) or takes a pasted credential (`pasted_key`) |
| | `connection_create` | *changes:* makes a connection with a pasted credential (for Constructor Research, the person's `rk-` key); the credential is never answered |
| | `connection_sign_in_start` | *changes:* starts a connection made by signing in (Constructor Research); answers `authorize_url` for the person to open, and the portal finishes it |
| Product | `product_description` | the latest description revision: text, number, `sources_lock` |
| | `product_description_revisions` | the revisions, newest first, without text |
| | `product_description_revision` | one revision with its text |
| | `product_description_save` | *changes:* a new revision against a base; `stale` when someone saved since |
| | `product_record` | the picked gears and the engine's kept checks per profile |
| | `product_check` | the engine's verdict for one profile, composed from the picks |
| | `product_description_check` | the engine's verdict on a saved revision as written, for one profile: GBX diagnostics |
| | `gdl_file` | a component's `gear.gdl`, `frontx.gdl` or `service.gdl` |
| | `product_description_edit` | *changes:* structured edits of the description (`set_infra`, `put_infra_service`, `remove_infra_service`) saved as the next revision; `dry_run` answers the text only |
| | `product_description_outline` | what a description says without its text: infra services, profiles, home source, which lines say which gear, screen or database |
| | `product_infra` | the infra services as the description says them, merged with the catalogue's passports and the environment's side |
| | `product_kind` | what the product is: Studio's proposal from the specs with its reasons, and the confirmed kind |
| | `product_kind_confirm` | *changes:* keeps the kind in the project's configuration |
| | `product_assembly_strategy` | how the product is assembled: one of the strategies the installed kits provide (`spec_mapping`, `gears_matcher`) or `manual`, whether that is the project's choice, the organization's default or the kits', and why it falls back ([ADR-0072](adr/0072-gears-matcher-is-a-kit-and-a-product-is-assembled-by-a-strategy.md), [ADR-0074](adr/0074-spec-mapping-is-a-kit-and-strategies-come-from-kits.md)) |
| | `project_gear_match` | *changes:* (Gears matcher kit) sends the project's specifications to the gears-matcher service as one background run (paid model calls), or to the service of an organization kit's own `strategy` (ADR-0074); answers `match_id` and `run_id` |
| | `project_gear_match_report` | (Gears matcher kit) a gear match (`latest` or by id): per requirement the verdict, candidate gears with evidence, the passage, and what Studio offers ([design](design/product-gear-match.md)) |
| | `gear_match_usage` | (Gears matcher kit) how the organization's projects use the matcher over `period_days`: per project the strategy and why, the last run's coverage, runs by state, model calls and tokens, decisions, open questions; summed; and whether the service answers now |
| Environments | `deploy_targets` | where the product can deploy, the bindings, the secret keys |
| | `project_environments` | the project's own environments |
| | `environment_set` | *changes:* adds an environment (no `environment_id`) or replaces one whole, of a project's own (`project_id`) or of the organization (`organization_id`, administrators); `kubernetes` or `research` |
| | `environment_test` | asks the environment's cluster (or Research) with its connection what answers; nothing is changed |
| | `open_clusters` | the organization's `kubernetes` connections a project may put an environment of its own on, for a project or the organization (with `may_manage`) |
| | `open_clusters_set` | *changes:* the whole list of the organization's `kubernetes` connections its projects may put an environment of their own on (administrators) |
| | `deploy_bindings_set` | *changes:* which profile each environment runs |
| | `config_secrets` | the secret keys per environment (never values) |
| | `config_secret_keys` | one environment's keys against what the description and infra services need there: `missing` |
| | `config_secret_set` | *changes:* sets a secret; the value is never echoed back |
| | `config_secret_delete` | *changes:* removes a secret |
| Infra | `infra_services` | the infra services the product runs beside its gears |
| | `infra_services_set` | *changes:* replaces the list |
| | `infra_service_public_url_set` | *changes:* sets or removes one service's `public_url`, keeping the rest |
| | `infra_plan` | what a deploy to one environment does with them |
| | `infra_keycloak_realm` | the Keycloak realm a project's Keycloak infra service imports, made from its passport and the latest description; nothing is written (`content` goes in with `infra_services_set`) |
| | `image_import` | *changes:* copies an external image or chart into the project's path |
| | `image_get` | one image: where, by digest, its state |
| | `project_images` | the project's images and charts |
| Path | `project_path` | where the project stands from its product to running: each step's state, why, what is missing, the next action, a failure's cause |
| Build | `build_setup` | what the project builds and where it goes, read from its repositories (ADR-0089): each part's recipe, evidence, toolchain, steps, output and what deploys it, a generated Dockerfile; and the build configuration (`build_on`, `publish_to`, per-part overrides); needs no environment |
| | `build_setup_configure` | *changes:* replaces the build configuration: where builds run and publish, parts left out, answers, an edited generated Dockerfile |
| | `project_build` | how the project builds: `gears` or `own` (images, chart, default-chart `web`, components, cache); with `path`, the build a file of the repository writes (`deploy/studio/project-build.json`), read from the checkout, nothing saved |
| | `project_build_set` | *changes:* replaces how the project builds; send back what `project_build` answers, changed |
| | `organization_ci` | where the organization's builds and pipelines run ([ADR-0090](adr/0090-gitea-is-a-kit-and-an-organization-chooses-its-ci.md)): `studio` (Studio's BuildKit Job, the default) or `gitea-actions` (Gitea's own CI; needs the Gitea kit), what is in force, the `build_on` a project starts from, which values may be chosen |
| | `organization_ci_set` | *changes:* chooses the organization's CI (its build administrators, a platform administrator); `gitea-actions` is refused with `KIT_NOT_INSTALLED` where the Gitea kit is not installed |
| | `build_plan` | what a build would do and why it would be refused: images, build secrets set or missing (keys only), build setup inputs, `next_steps`; starts nothing |
| | `build_start` | *changes:* builds in an environment's cluster |
| | `build_list` | the project's builds, newest first, with status and failure |
| | `build_get` | one build: status, lock hash, images, chart, `built_infra` |
| | `build_wait` | waits up to 25 s for a build to end; `done` and its record |
| | `build_log` | a Studio build's steps with the end of each log |
| Deploy | `deploy_request` | *changes:* deploys a build, redeploys, or uninstalls |
| | `deployments` | deployments with state and outcome |
| | `deployment_get` | one deployment: state, outcome, decision |
| | `deployment_wait` | waits up to 25 s for a deployment to settle; `done` and its record |
| | `deployment_decide` | *changes:* approves or declines (organization administrators) |
| | `deployment_status` | the release as its cluster reports it now |
| | `deployment_logs` | the end of each container's log |
| Ship | `project_build_start` | *changes:* builds a branch (`ref` or `branch`) in an environment; answers `build_id` |
| | `project_build_status` | a build's state, failure and `cause`, its steps, and the end of the failed step's log (40 lines, at most 200) |
| | `project_deploy` | *changes:* deploys a passed build (`build_id`) and nothing else; answers `deployment_id` and its state |
| | `project_deployment_status` | a deployment's state, why it failed, and `url`, where the application answers |
| Research (Constructor Research kit) | `research_projects` | the Constructor Research projects a `research` sign-in may run products in; `KIT_NOT_INSTALLED` without the kit |
| | `research_hardware` | the hardware a Research project's services may run on, trial ones marked |
| | `research_environment_create` | *changes:* adds a `kind: research` environment, of a project (`project_id`) or of the organization (`organization_id`) |
| | `research_environment_update` | *changes:* changes one; the whole environment is sent |
| | `research_environment_test` | asks Research with the environment's connection what answers; a refusal says what to do (sign in again, the licence, the project's owner) |
| Runs | `task_run` | the background run an import, build or deploy started |
| | `task_retry` | *changes:* runs a failed or cancelled run again; a project's creation continues where it stopped |

**Kits.** What Studio has for an organization comes from kits (ADR-0068,
ADR-0069 §4); an agent installs one the way a person does.

**A tool that comes with a kit.** Most tools above belong to a kit, which
claims them (ADR-0071 §4; `kits_describe` lists them under `gears`): the
`project_domain_model_*` tools, `project_capabilities` and
`project_requirements` are the Application model's (`project-domain-model`);
`project_findings` and `project_plan` Spec mapping's (`spec-mapping`, a base kit
an organization may uninstall, ADR-0074); `project_gear_match*` and
`gear_match_usage` the Gears matcher's (`gears-matcher`); `review_requests`, `review_verdict`, `spec_check`
and `spec_check_result` Specs'; `project_phase*` Planning's
(`project-lifecycle`); the `product_*` tools and `gdl_file` Product's
(`project-product`); `build_list` and every environments tool but
`research_*` Delivery' (`delivery`, which
`constructor-research` requires); `research_*` Constructor Research's;
the `mna_*` tools M&A due diligence's (`mna`, studio-web#1024)
(ADR-0071 §6; until step 5 the last three were `product-releases` and
`org-infrastructure`, now aliases of these for one release). `audit_status`
is the Audit kit's (`audit`, ADR-0092); `organization_limits` the Limits
kit's (`quotas`, ADR-0085). The kit library, the Studio domain
model, a project's creation, status and sources, connections, the Inbox and
runs are the shell's and always answer. Where the claiming kit does not apply
to the project (`project_id`) or organization the call acts in, the tool
answers `KIT_NOT_INSTALLED` with the kit's slug, before it calls anything; an
administrator installs the kit under Organization › Kits or Project › Kits.
The tool list itself does not change with the kits.

| Tool | What it answers or does |
| --- | --- |
| `kits_catalog` | the kit library, each kit with its shelf (`builtin`, `official`, `organization`) and its type, `kind` (`runtime`, `gears`, `model`, `material`) with every tier it `brings`, and `required_by_edition` (the edition that cannot run without it, or null) |
| `kits_describe` | one kit and what is inside it before install: screens, types, rules, functions, services, inbox, MCP tools (with descriptions), gear claims, the gears a platform kit runs beside Studio (`run_gears`: package, image digest, routes, MCP tools, resources, database; ADR-0077 §3), permissions, material, kinds, docs, its `kind`, and the manifest it was read from |
| `kit_gdl` | one kit's manifest as `kit.gdl` text (GDL 1.7, ADR-0068 §3): authored, or rendered by Studio from the manifest it read, which its first line says |
| `kits_installed` | an organization's kits, or a project's with `project_id`: `base`, the organization's, the project's, and `effective`; each entry's `required_by_edition` names the edition that requires the kit |
| `kits_edition` | the edition this deployment runs and its kit set from the edition's file: each kit's `level` (`required`: never removed or switched off, with its `reason`; `default`: a base kit a deployment may switch off; `optional`: installed only where somebody asks), and whether the deployment `runs` it; and its `guarantees`: `audit` where a gated action whose audit event is not kept is refused (`AUDIT_UNAVAILABLE`, ADR-0092), `model-guard` where the start needs a model request guard and a request no guard checks is refused (`MODEL_GUARD_MISSING`, #1223) |
| `kit_base_install` | *changes:* installs a kit for every organization (platform administrators); a kit whose required kits (`requires`, ADR-0071 §5) are not base kits is refused (`KIT_REQUIRES_KIT`) |
| `kit_base_uninstall` | *changes:* stops a kit being a base kit (platform administrators); refused while another base kit requires it (`KIT_REQUIRED_BY`), and for a kit the deployment's edition requires (`KIT_REQUIRED_BY_EDITION`) |
| `kit_organization_install` | *changes:* installs a kit for one organization (its administrators); refused where a kit it requires does not apply (`KIT_REQUIRES_KIT`, naming it) |
| `kit_organization_uninstall` | *changes:* uninstalls the organization's own kit; a base kit is refused, and so is a kit another applying kit requires (`KIT_REQUIRED_BY`) or the deployment's edition requires (`KIT_REQUIRED_BY_EDITION`) |
| `kit_project_install` | *changes:* installs a kit for one project (the organization's kit administrators); only a kit whose levels include `project`, and only where what it requires applies (`KIT_REQUIRES_KIT`) |
| `kit_project_uninstall` | *changes:* uninstalls the project's own kit; a base or organization kit is refused, and so is one another of the project's kits requires (`KIT_REQUIRED_BY`) |
| `kits_shelf` | the kits an organization added from its own repositories, each with its `origin` (connection, repository, directory, ref, pinned commit) |
| `kit_shelf_preview` | reads a kit from a repository through the organization's connection without adding it (kit administrators); a kit that brings code of its own to run (`run_gears`, a `wasm` function, `services`) is refused (`KIT_RUN_GEARS_NOT_ALLOWED`) |
| `kit_shelf_add` | *changes:* adds a kit from a repository to the organization's shelf, pinned to a commit (kit administrators); a slug Studio's library or the platform shelf has is refused (`KIT_SLUG_TAKEN`), and so is a kit that brings code of its own to run (`KIT_RUN_GEARS_NOT_ALLOWED`: only a platform shelf kit runs code, ADR-0077 Amendment 1) |
| `kit_shelf_refresh` | *changes:* reads a shelf kit again at its ref and re-pins it |
| `kit_shelf_remove` | *changes:* takes a kit off the shelf; refused while the organization has it installed (`KIT_INSTALLED`) |
| `kits_platform_shelf` | the kits the platform added from repositories for every organization (`shelf` = `platform`), each with its `origin` |
| `kit_platform_shelf_preview` | reads a kit from a repository through a platform connection without adding it (platform administrators), with `contents.run_gears`, the gears it would run beside Studio as read and checked; a gear another kit already runs is refused (`KIT_GEAR_TAKEN`) |
| `kit_platform_shelf_add` | *changes:* adds a kit to the platform's shelf, offered to every organization (platform administrators); a slug Studio's library or an organization's own shelf has is refused (`KIT_SLUG_TAKEN`, naming the organizations), `KIT_NOT_IN_EDITION`, `KIT_GEAR_TAKEN` |
| `kit_platform_shelf_refresh` | *changes:* reads a platform shelf kit again at its ref and re-pins it |
| `kit_platform_shelf_remove` | *changes:* takes a kit off the platform's shelf; refused while it is a base kit (`KIT_INSTALLED`) |
| `project_phase` | a project's phase (Project lifecycle): the phase, its owner, since when, and the moves open |
| `project_phase_set` | *changes:* moves a project to a phase along the declared lifecycle (`NO_SUCH_TRANSITION` otherwise) |
| `project_phases` | an organization's projects with their phases |
| `mna_deal` | a deal of the M&A due diligence kit (a project of the M&A type): target, thesis, phase, IC date, recommendation and conditions, sign-off, the deal lead, and the evidence summary, each fact with its source (`available: false` with the reason where it has none) |
| `mna_deal_update` | *changes:* a deal's fields; `sign_off: true` signs the recommendation off, the deal lead only (`DEAL_LEAD_REQUIRED`) |
| `mna_findings` | a deal's findings |
| `mna_finding_upsert` | *changes:* records a finding, or replaces one by `finding_id` |
| `mna_risks` | a deal's risk ledger |
| `mna_risk_upsert` | *changes:* records a risk, or replaces one by `risk_id` |
| `audit_status` | whether the audit keeps what the gears give it (platform administrators): `recording` (an audit recorder runs), the `store` (`ok`, `unavailable`, `none`), whether the edition `guaranteed` it, the buffer's noted events (`buffered` of `buffer_capacity`), `kept_total`, `dropped_total` (each organization's in its trail as `audit.events_dropped`), `not_kept_total`, `last_kept_at` and `last_error` (ADR-0092) |
| `organization_limits` | an organization's limits and their use, read from the platform's quota-enforcement: one entry per limited resource (`studio.sessions.running`, the IDE sessions running at once) with the tightest `limit` and what is `used`; `applies` (the Limits kit is installed for it) and `enforced` (this deployment counts). Anyone who reaches the organization. At a limit a creation answers 429 `ORGANIZATION_LIMIT_EXHAUSTED`; 503 `ORGANIZATION_LIMITS_UNAVAILABLE` when quota-enforcement cannot answer. Limits are set in quota-enforcement (ADR-0085) |
| `kits_inbox_sources` | the Inbox sources of the kits installed for an organization: each query over a kit's objects that says what waits on whom |
| `kit_gears` | platform administrators: whether this Studio hosts kit gears (`host`: `off`, or `on` with the `kit-gears` host profile, its `platform_namespaces` and `gateway_proxy`), and each kit gear instance its directory holds with its `reported_state` (`registered`, `ready`, `healthy`, `quarantined`, `draining`, `unknown`) and whether it is `routable` (studio-kits §3.23) |

**The inbox.** Everything that waits for you in one organization, as the
portal's Inbox lists it, and how to act on each item.

| Tool | What it answers or does |
| --- | --- |
| `inbox` | deploys awaiting approval, reviews asked of you, pull requests whose next move is yours, your failed background work (an undelivered notification among it); each item's `act` names the tool that answers it |
| `inbox_mark` | *changes:* marks an item done, snoozes it, or opens it again; the portal shows the same marks |
| `me_inbox` | the Inbox the server composes (`GET /studio-user/v1/me/inbox`, ADR-0068 §6): review requests, pull requests and the installed kits' items (each with its `kit`) waiting on you across every workspace, overdue first, each naming its `source`; `view: hidden` for what you marked away |
| `review_requests` | a project's or workspace's review requests; `waiting_on: "me"` for yours |
| `review_verdict` | *changes:* approves a review request or asks for changes |

A deploy is answered with `deployment_decide`, a failed run read with
`task_run`, a pull request on its provider. Each kind of item is one source
in `src/user_profile/mcp.rs`; a new kind is one more source there and one in
the portal's `inbox-sources.ts`.

**Search and People.** What the kits that apply to an organization find and
know, as the portal's Search and People read it: the same routes, as you,
within the same limits.

| Tool | What it answers |
| --- | --- |
| `me_search` | what the kits' searches find for `text` in an organization (`GET /studio-user/v1/me/search`): every search provider whose kit applies is asked, and each hit names its `provider`, `kind`, `title`, `url`, and the `project_id` and `path` where it opens; fewer than two letters asks nobody, so a call without `text` names the providers that apply (`providers`); `unread` names one that could not be read |
| `me_work_signals` | for each of up to 50 `project_ids`, its open pull requests and what happened in it (checks, comments), from every work-signals registration whose kit applies (`GET /studio-user/v1/me/work-signals`); more than 50 is refused; without `project_ids` only `providers`; a part that could not be read is in the project's `unread` |

**An organization's people.** Onboarding a company, its people and what each
of them reaches ([glasshouse/onboarding.md](glasshouse/onboarding.md),
#1311). A change that takes access away ends the person's own running IDE
sessions where it applied and disconnects them from the shared ones there,
which run on for the others; every change is audited.

| Tool | What it answers or does |
| --- | --- |
| `organization_onboard` | *changes:* a platform administrator, or a vendor organization's holder of `organization.onboard` (`vendor_organization_id`), creates an organization for a company, on role-based access by default, and invites its first owner by e-mail; answers the invitation's one-time `token`. Whatever the installation's self-service says; the caller gets no membership |
| `organization_access` | who reaches what: each member's role and standing and, per project, the role their grants give them, how (`organization`, `project`, `membership`, `model`, `none`) and whether they may open its IDE sessions; the invitations not yet accepted |
| `organization_members` | the members, active and suspended, with role, how they joined, name and e-mail |
| `organization_invite` | *changes:* invites an address as `member` or `admin` (`owner` only from a platform administrator); answers the one-time `token` |
| `organization_invitations` | the organization's invitations, never their tokens |
| `organization_invitation_revoke` | *changes:* withdraws an invitation nobody accepted |
| `organization_access_grant_set` | *changes:* gives a person a role on the organization or one project, or changes it; a replaced role ends their sessions where it applied |
| `organization_access_grant_remove` | *changes:* takes a person's role on the organization or one project away; their sessions there end |
| `organization_member_set` | *changes:* sets a person's role, or suspends or resumes them; a suspension or a lower role ends their sessions in the organization |
| `organization_member_remove` | *changes:* removes a person from the organization; their sessions there end |
| `me_invitations` | the invitations waiting for an address your identity provider verified |
| `invitation_accept` | *changes:* accepts an invitation by `token` or `invitation_id`; an owner's makes you the owner |

**The platform's administrators.** Granted and revoked inside Studio, so an
installation needs no change to its configuration to add one (ADR-0018
Amendment 1). A platform administrator's; every grant and revoke, refusals
included, is audited.

| Tool | What it answers or does |
| --- | --- |
| `platform_admins_list` | the platform administrators: name, e-mail, sign-in subjects, and `source` — `installation` (named in the installation's configuration, seeded at every start, not revocable here) or `granted` (with who granted it and when) |
| `platform_admin_grant` | *changes:* makes a person a platform administrator, named by `person_id`, `subject` (a user of Studio's identity provider) or `email` (verified, for somebody who has signed in at least once) |
| `platform_admin_revoke` | *changes:* stops a granted administrator being one; refused for the installation's (`PLATFORM_ADMIN_FROM_INSTALLATION`) and for the last one (`LAST_PLATFORM_ADMIN`) |

Without a kit that brings one, `providers` is empty: Search finds places
only and People draws from what the core knows. Both are the core's
(`src/user_profile/kit_ports.rs`) and name no kit.

`product_check` composes the description from the picked gears and keeps its
verdict in `product_record`; `product_description_check` checks a revision
already saved, as a build lays it down, and keeps nothing.

**Waiting.** A build takes minutes, a deploy less. `build_wait` and
`deployment_wait` answer as soon as it ends, or after 25 seconds with
`done: false` and the record as it is: call again until `done`. One call
waits no longer because the gateway in front of Studio gives up on a request
after 30 seconds. A deploy `awaiting_approval` counts as settled: nothing
moves it but an administrator's `deployment_decide`.

**Secrets.** `config_secret_keys` names what one environment needs: each
`${NAME}` of the latest description outside every profile (a gear's
configuration) or in the profile the environment runs, and each capability an
infra service leaves to the project. One the database step or an infra
service writes is marked so; `missing` is what a deploy would run without.
Set each with `config_secret_set`: the value goes in through the tool's input
and no tool ever answers it.

Each of these steps has its own route: `GET /studio-environments/v1/builds/{build_id}`,
`GET …/deployments/{deployment_id}`, `GET …/config-secrets` (all with
`?project_id=`) and `POST /studio-product/v1/product-description-checks?project_id=`.

**Which build is this?** `studio_versions` answers what About this Studio in
the portal shows: the backend's commit, ref, build time and version; the Helm
chart and release revision; the edition and the kits it runs, with versions;
every image by name and tag, without its registry; and the platform release's
pins. Paste it into a bug report. The portal's own build is its `/version.json`.

**Changes.** Every tool that changes something (marked *changes* above) is
annotated for your agent (`readOnlyHint: false`, and `destructiveHint` for one
that replaces or removes), so it asks you before calling it, and is marked
experimental. A change to the Studio domain model is a model version with its inverse: `domain_model_versions` shows it
and `domain_model_revert` undoes it. Objects, relations and documents are not
offered for writing: nothing records a version of them, and a specification
changes through your own commit, which people review.

**Experimental** tools say so first in their description. They may change
shape or go away without notice.

**Limits.** `spec_check` is limited to 60 calls an hour per person, and
`ide_agent_ask` to 30, against an agent that calls in a loop. The kit that
serves a tool registers its limit (`studio_kit_ports::mcp::ToolLimit`); a
deployment sets another number with `tool_calls_per_hour`. Past it the tool
says when to try again.

The agent reads each tool's own description from `tools/list`; that text is
the reference, and this table only orients you.

**Where text comes from.** `spec_check` checks the text the agent sends, saved
or not, so a draft is checked before you commit it. The `project_*` tools read
the documents Studio holds for the project, its repositories as last synced,
not your working copy.

**A check takes time.** A detector runs from seconds to minutes. `spec_check`
waits up to `wait_seconds` (60 by default, 600 at most); if the detector is not
done by then it answers `running` with the ids to pass to `spec_check_result`.

Things to ask:

- "Check docs/PRD.md with the purpose detector before I commit it."
- "Which fields does the `project` type have, including inherited ones?"
- "What does project `<id>` need that its code does not provide?"

## Ship from Claude Code

From your own Claude Code, next to your working copy, you can ask Studio to
build a branch you pushed and deploy it, and read the specs, findings and
domain model while you work. Every call acts as you, through the same REST
routes and checks as the portal's Build and Deploy buttons: what you may not
do in the portal, the tool refuses with the same `403` or refusal code.

1. **Connect.** Register the server once (section 2):

   ```sh
   claude mcp add --transport http --scope user --client-id studio-mcp \
     studio https://studio-dev.cfabric.org/cf/studio-mcp/v1/messages
   ```

2. **Sign in.** In Claude Code, `/mcp`, *studio*, *Authenticate*: your
   browser opens Studio's sign-in, and the agent keeps the token. When it
   expires, *Authenticate* again.
3. **Ask.** Name the project by the id in its portal address, then say what
   you want, for example:

   - "Which environments can project `<id>` deploy to?" (`deploy_targets`)
   - "Build branch `feature/checkout` of project `<id>` in `dev` and tell me
     when it is done." (`project_build_start`, then `project_build_status`
     until `ended`; a failed build answers its `cause` and the end of the
     failed step's log)
   - "Deploy that build to `dev` and give me the URL." (`project_deploy`,
     then `project_deployment_status` until `succeeded`; `url` is where the
     application answers)
   - "What do the specs require of checkout, and which findings are open?"
     (`project_requirements`, `project_domain_model_issues`,
     `spec_graph_findings`)

A deploy to a protected environment stops at `awaiting_approval` until an
organization administrator decides; `project_deploy` deploys a passed build
only (a rollback, a promotion or an uninstall is `deploy_request`). The four
`project_*` ship tools are the Delivery kit's
(`delivery`), so a project without it answers `KIT_NOT_INSTALLED`.

**In Glasshouse** (`STUDIO_EDITION=glasshouse`) the vendor's code never
leaves the installation: the agent gets the specs, the findings, the project
domain model, builds and deploys, and no tool answers a file of the
repository. The tools that would (`product_description*`, `gdl_file`) are
Product's (`project-product`), which Glasshouse does not run, so they are not
listed. You push your branch with Git as usual; Studio builds it in the
environment's cluster. `project_build_status` answers the end of a build's
log, which can quote a compiler's message about a line of code.

In the glasshouse edition every answer, and every error, also passes a check
before it leaves (`safe_answers` below, `enforce` by default): what reads as
code (a fenced block, a diff, a line of code in the usual shapes, a numbered
line, a YAML block, a quoted statement), secrets and the middle of a long
stack trace are taken out, the explanation stays, and a note tells the agent
what went and that the code can be seen in the Glasshouse IDE. For the tools
that read only the named project's own sources (`pull_request_diff`,
`pull_request_get`, `pull_request_list`), the check reads the answer against
the project's protected code, the index build protection masks a build's log
with. In a diff of a code file the index covers, other than a brand-new file
(nothing in a new file shows whose code it is), only the vendor's lines are
taken out (`[vendor code withheld: …]`), and the company's own code may leave,
but only when no diff in the answer touches the vendor's code (a removed or
context line the index holds): a pull request that changes the vendor's code
brings new vendor lines the index has not synced yet, so all its diffs go
whole. This is decided once for the whole answer, and a patch the host cut
short, or an index that had to leave a code file out (too large, too many
files), always takes the safe side. A hunk header keeps only its range, not
the function line git adds after it. A renamed or copied file is held to the
index only when both its names are code the index covers, and the lines of a
hunk are counted from its header, so a removed or added line that reads like a
header is still checked as a line. Diffs of documents and configuration, and text outside a diff, go by
the rule below, plus any line the index holds. Where that index cannot be read (a source
never synced, a checkout that cannot be read), and for every other tool, the
check reads only the answer's text and takes out everything that reads as
code. Either way it is a net, not a guarantee: code retold in words, or a line
too short for the index to keep, passes it. The session's own answers filter, which knows the vendor's
lines, is what holds for `ide_agent_ask` (ADR-0094 D6); there the IDE also
refuses `sandbox: workspace-write` from an outside caller.

Each answer the check sees is recorded in the organization's audit before it
leaves (`mcp.answer_checked`, ADR-0092): the tool, the project or workspace the
call named, the mode, the rule it read code by (`vendor_index` or
`all_code`), whether the answer was `sent` as it was, `cut`, or
`counted` (under `count`), how many lines of code, secrets and trace lines were
taken out or would have been, and the answer's length. Never the answer. An
answer with nothing taken out is recorded too. Where the edition guarantees the
audit and the event cannot be kept, the answer is not given: the tool answers
`AUDIT_UNAVAILABLE` as an error. The tool has run by then, so a change it made
stands, and calling it again could make the change twice.

## 4. When something is wrong

| What you see | Why |
| --- | --- |
| `401` when connecting | the token expired or is not sent; check the variable the config reads |
| a tool answers `Studio answered 403: …` | you may not do that in the portal either |
| a tool answers `AUDIT_UNAVAILABLE: …` (glasshouse) | the audit could not record the answer, so it was not given; the tool did run, so a change it made (a build started, a file written) stands: check with a read tool whether it took effect before calling a tool that changes something again, and tell an administrator if it goes on |
| `Studio answered 503: … is not part of this deployment` | the gear the tool needs is not running here |
| a tool answers `KIT_NOT_INSTALLED (kit …)` | the tool comes with that kit, which does not apply to the project or organization the call names; install the kit, or ask an administrator to |
| `spec_check` fails with `upstream not configured` | the spec-quality service has no key on this deployment |
| `you have reached the limit of 60 spec_check calls an hour` | the per-person limit; wait the minutes it names |
| the agent's sign-in page says the client is unknown | the agent was not given `--client-id studio-mcp`, or the realm has no such client; see *Sign in* |
| the agent says the authorization server's metadata is not JSON | something in front answers `/.well-known/…` with a page; the portal's nginx returns 404 there |

## 5. Next to Constructor Research's MCP

Constructor Research has an MCP of its own,
[constructor-research-mcp](https://github.com/NRGGIT/constructor-research-mcp):
a local server that uploads a folder to a Research desk, builds its images
and runs them as an application. Both servers can sit in the same agent:

```sh
claude mcp add --scope user constructor-research -- npx -y constructor-research-mcp@latest
```

It needs Node.js 22 or later. On first use the agent calls its `sign_in` tool,
which opens a browser window at Research's sign-in; that session belongs to
the agent, apart from Studio's.

Which one deploys:

| | Studio | Research's MCP |
| --- | --- | --- |
| What | a product of a Studio project, through its environments | any folder with Dockerfiles |
| Where | the organization's clusters or Research, one release ladder (ADR-0056) | a Research desk and project the person names |
| Sign-in to Research | each member's own, made in Studio's *Connections* (ADR-0049) | the agent's own browser session |
| Studio knows of it | yes: environments, releases, logs | no |

So a product goes to Research through Studio. Research's MCP is for
something Studio does not hold, or for a quick run from a laptop when
Studio's deployment cannot reach Research.

Studio's Research path builds and deploys the way Research's MCP found
Research to behave on live runs: names of Dockerfiles, a pause after the
upload, a build error counted when seen twice, a running service changed
stopped, a minute of readiness and restart watching after the start. The
list is in ADR-0049 §6.

## Setting it up on a deployment

| Setting (`gears.studio-mcp.config`) | Variable | Default |
| --- | --- | --- |
| `api_url`: where tools send requests | `STUDIO_MCP_API_URL` | `http://127.0.0.1:8090/cf` |
| `authorization_server`: the issuer in the metadata | `STUDIO_OIDC_ISSUER` (the Helm chart sets it) | empty: no issuer is named, and a token is given by hand (Compose) |
| `public_url`: the endpoint's base as seen from outside | `STUDIO_MCP_PUBLIC_URL` | the request's forwarded host and scheme |
| `tool_calls_per_hour`: calls of a tool per person and hour, by the tool's name, in place of the limit its kit registers (`spec_check: 60`, `ide_agent_ask: 30`, ADR-0082) | | empty: each kit's limit (0: no limit) |
| `safe_answers`: in the glasshouse edition, `enforce`, `count` (a trial: log what the check would take out, change nothing) or `off`; an unknown word is `enforce`; other editions ignore it | `STUDIO_MCP_SAFE_ANSWERS` | `enforce` |

A realm imported before this change has no `studio-mcp` client: the realm
file is read on Keycloak's first boot only. Create it from the definition in
`keycloak/realm-studio.json` (public, standard flow, PKCE S256, redirects
`http://127.0.0.1/*` and `http://localhost/*`, the `tenant-id` mapper), with
the admin from the `studio-web-keycloak-admin` Secret:

```sh
# the client's JSON, from the repository
python -c "import json;r=json.load(open('keycloak/realm-studio.json',encoding='utf-8'));print(json.dumps(next(c for c in r['clients'] if c['clientId']=='studio-mcp')))" > mcp-client.json
NS=studio-dev; K="kubectl -n $NS"
U=$($K get secret studio-web-keycloak-admin -o jsonpath='{.data.username}' | base64 -d)
P=$($K get secret studio-web-keycloak-admin -o jsonpath='{.data.password}' | base64 -d)
$K exec -i deploy/studio-studio-web-keycloak -- env U="$U" P="$P" sh -c '
  cat > /tmp/c.json; K=/opt/keycloak/bin/kcadm.sh; C="--config /tmp/kc"
  $K config credentials $C --server http://localhost:8080/auth --realm master --user "$U" --password "$P"
  $K create clients $C -r studio -f /tmp/c.json; rm -f /tmp/c.json /tmp/kc' < mcp-client.json
```

Dev has it (created 2026-11-03). A redirect to `127.0.0.1` or `localhost` on
any port is accepted; any other host is refused.

The portal's nginx answers `/.well-known/` with 404 rather than the portal's
page, because an MCP client asks
`/.well-known/oauth-authorization-server/auth/realms/studio` on the portal's
host before Keycloak's own discovery document.

Every tool call is logged as `studio-mcp: tool call` with the tool, the
caller's subject id, whether it answered and how long it took; the requests a
tool made appear in the metrics of the routes they reached.

## Adding a tool

A tool lives with the gear whose routes it calls, in that gear's `mcp.rs`
(`src/domain_model/mcp.rs` is the pattern). The gear registers its tools
itself with `inventory::submit!` of a `crate::mcp::sdk::ToolSet` (its gear
name, an `order` in `tools/list`, its `tools` function) in its own module;
studio-mcp names no gear (ADR-0079). `tools/list` gives the sets by their
`order`, each set's tools in the order its `tools` function gives them. A new
tool of the core's gears also takes its line in
`studio-backend/src/mcp/tools_order.txt`, which lists the core's tools only;
a kit's tool is claimed instead in the kit's `kit.json`
(`gears[].mcp_tools`, on the gear that serves it), and the core's test holds
each kit's served tools to those claims. A tool is a route and a description: `Run::Get` and
`Run::Post`, `Run::Put`, `Run::Patch` and `Run::Delete` send the arguments to one route; `Run::Custom` is for more than one
request, as `spec_check` submits and then waits. Write the description for the
agent: what the tool answers, when to call it, what it does not do. That text
is all the agent knows about it. Set `effect` to what the call does to Studio,
and mark a tool that changes anything `experimental` (a test holds that).
