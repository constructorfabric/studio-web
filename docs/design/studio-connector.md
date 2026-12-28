---
type: design
status: accepted
owner: studio-team
---

# Technical Design — studio-connector

- [x] `p3` - **ID**: `cpt-studio-design-connector`

The gear-level design of `cpt-studio-component-connector` and its fifteen
provider plugin gears. The product-level view, and how this gear sits among
the others, is in [Constructor Studio's design](constructor-studio.md). The
code is [`studio-backend/src/connectors/`](../../studio-backend/src/connectors/).

## Table of Contents

- [1. Architecture Overview](#1-architecture-overview)
- [2. Principles & Constraints](#2-principles--constraints)
- [3. Technical Architecture](#3-technical-architecture)
- [4. Additional context](#4-additional-context)
- [5. Traceability](#5-traceability)

## 1. Architecture Overview

### 1.1 Architectural Vision

The providers Studio talks to, and the credentials it talks with. A connection
is configured once per tenant; everything else — repositories, model keys,
chat channels — is picked from a list.

The portal used to ask for a clone URL, a branch and a `token_ref` for every
repository, in every workspace. That put a secret in the browser's hands on
every launch and made "which repositories do we have" a question nobody could
answer. A connection replaces all of it, and because the API returns the
credstore reference rather than the token, launching a session with private
repositories needs no secret handling in the browser.

There are three kinds of provider and one contract. **Source hosts** (GitHub,
GitLab, Bitbucket) bring repositories in; **model providers** (Anthropic,
OpenAI) hold the key the IDE agents authenticate with; **chat platforms**
(Slack, Zulip, Discord, each with a bot-token and an incoming-webhook variant)
are where notifications are delivered; **clusters** (Kubernetes) are where
products are deployed; **gear repositories** (ADR-0046) are where a tier's gears
come from; **compute platforms** (Constructor Research, ADR-0049) are where a
member's products are built and run on hardware the platform allocates. The
difference between them is only which capabilities of the driver contract a
driver implements.

A compute connection is not pasted but **signed in to** (`signs_in()`, `sign_in`
in `GET /providers`). `POST /oauth/start` keeps the PKCE verifier and the
connection-to-be in credstore under the `state`, private to the caller, for ten
minutes, and answers the identity provider's address; the portal's callback
page sends `state` and `code` to `POST /oauth/complete`, which trades the code
for tokens, verifies them with the driver's `test()`, and stores the refresh
token as the connection's secret. The pending sign-in is spent on the first
attempt, and nobody but its creator can read it. On every use the service
trades the refresh token for an access token (`access_token()`) and stores the
replacement when the provider rotates it. A pasted credential for a signed-in
provider is refused. The generic half (PKCE, the authorize address, the
token endpoint) is the connector-driver port's (`studio_kit_ports::oauth`,
re-exported as `oauth.rs`), so a kit's driver signs in through it as the
core's would; `ProviderDriver` carries the sign-in methods. The Research
driver is the Constructor Research kit's (`constructor-research-kit`,
`kits/constructor-research/backend/src/driver.rs`): its address is Research's
own public API and its `test()` is its `GET /auth/session`. Its plugin
registers nothing until Research's `api_url` is configured, and nothing
while its kit is off.

A gear repository connection is one repository, not a host: its address is
`https://github.com/<owner>/<repo>`, and its `options` say which ref to read
(`ref`, the default branch when absent) and the name the Gearbox engine and
`product.gdl` know it by (`source_id`, kebab-case, the repository's name by
default, unique among the tenant's gear repositories). Its token is optional
(`token_optional` on the provider): a public repository is stored without one,
and then no credstore secret is written and `secret_ref` is empty. The test
reads the repository and the ref and counts its `gear.gdl` files ("59 gear.gdl files at
main"). The platform's gear repositories are the root tenant's, an
organization's own are the organization's (ADR-0046 phase 3); studio-product
lists a tenant's (`ConnectorService::gear_repositories`) and checks them out
for the engine. One of an organization's may be marked where Create a gear
writes (`create_target: "true"`); marking one unmarks the others. A
connection also reads and writes its own repository -- files, branches, pull
requests, for Create a gear, the registry walk and Publish -- through GitHub's
driver with the API root in place of its address, and refuses any other
repository: its token is not lent. Options are a driver's to check
(`ConnectorDriver::check_options`); a driver that takes none refuses any.

A model-provider driver does not call its provider. `studio-llm-proxy` is
Studio's one way out to a model provider (ADR-0039): the Anthropic and OpenAI
drivers test a key through its `ModelProviders` port, and what stays here is
where the key is stored, which hosts it may be sent to, and the test's verdict.
The proxy in turn asks this gear for the key a member's agents and IDE chat run
on when the member keeps none in their profile: their personal AI connection,
the workspace's, or the organization's (`ConnectorService::model_key_for`).

### 1.2 Architecture Drivers

#### Functional Drivers

| Requirement | Design Response |
|-------------|------------------|
| `cpt-studio-fr-connections` | A catalogue of connections in tenant metadata, the token in credstore, one plugin gear per provider, and routes for repositories, targets, messages and files through a connection. |
| `cpt-studio-fr-chat-notifications` | `NotificationSender` gives `cpt-studio-component-notify` `preflight` and `deliver` and nothing else. |

#### NFR Allocation

| NFR ID | NFR Summary | Allocated To | Design Response | Verification Approach |
|--------|-------------|--------------|-----------------|----------------------|
| `cpt-studio-nfr-credential-isolation` | No token in a response | `cpt-studio-component-connector-catalogue` | Tokens are write-only: they arrive on create or patch, go to credstore, and only the reference is kept; a webhook URL is treated as a credential too | `service.rs` and `rest.rs` unit tests; `test-backend` in `studio-delivery.yml` |
| `cpt-studio-nfr-tenant-isolation` | A connection is seen only where it belongs | `cpt-studio-component-connector-catalogue` | The catalogue is tenant metadata read through account-management's inheritance, which stops at self-managed barriers; visibility of the token is credstore's sharing mode | `service.rs` unit tests |

#### Key ADRs

| ADR ID | Decision Summary |
|--------|------------------|
| `cpt-studio-adr-self-service-identity-resolution` | A `personal` connection that passed the provider's test is a proof that its creator controls `account`, which is why it records `created_by` and only its creator may edit it (ADR-0012). |
| `cpt-studio-adr-the-person-is-the-key-not-the-login` | The edit guard compares people, not sign-in subjects (ADR-0025). |

### 1.3 Architecture Layers

| Layer | Responsibility | Technology |
|-------|---------------|------------|
| REST | Catalogue, probe, and each provider capability through a connection | `OperationBuilder` routes in `rest.rs` |
| Service | The catalogue, credstore, driver dispatch, the write composition | `service.rs` |
| Drivers | One provider's API each | `ConnectorDriver` in `driver.rs`; `github.rs`, `github_write.rs`, `gitlab.rs`, `bitbucket.rs`, `slack.rs`, `zulip.rs`, `discord.rs` |
| SDK | What other gears use: a repository bound to a connection, a git checkout | `sdk.rs`, `repository.rs` (`Repository`), `clone.rs` (`git_checkout`) |
| Plugins | Make a driver present in the assembly | `plugin.rs`, one gear per provider |
| Background | Repository import into the knowledge graph | `graph_sync.rs`, `graph_sync_task.rs` (`graph` feature) |
| Storage | None of its own: account-management tenant metadata and credstore | `account-management-sdk`, `credstore-sdk` |

## 2. Principles & Constraints

### 2.1 Design Principles

`cpt-studio-principle-credentials-by-reference` is this gear's first rule.

#### A provider is a plugin

- [x] `p2` - **ID**: `cpt-studio-principle-connector-provider-is-plugin`

Adding a provider means adding a plugin gear, not editing this one. A driver
registers a `PluginV1` instance under `cf.studio.connector.plugin.v1~` and
publishes itself as a ClientHub client scoped to the same GTS instance id; the
connector gear looks up each id it knows, and a provider is present exactly
when its plugin gear is linked. This mirrors the IdP, authn and authz plugin
families.

#### A driver implements only what its provider can do

- [x] `p2` - **ID**: `cpt-studio-principle-connector-refuse-in-own-words`

Every capability past `test()` is a defaulted method that refuses in the
provider's own words. A Slack driver never learns what a repository is, and a
route asked of the wrong kind of connection answers with that refusal as a 4xx
("Slack has no repositories"), not an empty list. Everything tenant-shaped —
which connections exist, who may see them, where the token is kept — belongs
to the service, so adding a provider stays a small, local job.

#### Verify before writing

- [x] `p2` - **ID**: `cpt-studio-principle-connector-verify-first`

A create calls the provider with the credential before anything is stored, so
a typo leaves no dead entry. A patch is verified too, with the new token or
the stored one, so relocating an installation cannot leave a connection that
has never been proven to work; the verified `account` is re-stamped, since a
rotated token may belong to someone else. `POST /probe` verifies without
writing anything.

#### Scope is credstore's sharing mode

- [x] `p2` - **ID**: `cpt-studio-principle-connector-scope-is-sharing`

`personal` maps to credstore `Private`, `workspace` to `Tenant`,
`organization` to `Shared`. Scope needs no enforcement of its own here, and
for the same reason it is not editable: changing who may read a secret is a
delete and a recreate.

#### Moving a connection needs its token

- [x] `p2` - **ID**: `cpt-studio-principle-connector-address-needs-token`

The token is never returned, but it is used: a sync clones from
the git host the driver derives from `base_url` (`ConnectorDriver::clone_url`:
`api.github.com` → `github.com`, `<host>/api/v3` → `<host>`), and git hands the credential to whatever host that
names. A patch that changes `base_url` is refused unless the token comes with
it, so a tenant member cannot point an organization's connection at a host of
their own and read the token out of their access log. Whoever supplies the
credential already holds it, so the move discloses nothing.

### 2.2 Constraints

#### A URL from configuration is checked, not resolved

- [x] `p2` - **ID**: `cpt-studio-constraint-connector-url-guard`

A connection stores an address a person typed, and the backend then calls it
with the connection's credential: a request-forgery primitive. Every address
passes `url_guard::check_url` before use: HTTPS only, no loopback or
private-range literal, no obviously internal name, and for a provider with no
self-hosted form, only that provider's hosts (`HostRule::OneOf`). It is a host
check, not a network policy: a public name that resolves to a private address
still passes, because resolution happens later in `reqwest`. Closing that is an
egress policy on the deployment.

A self-hosted source host on a private network (a GitLab at
`gitlab.corp.internal` or `10.20.0.5`) is reached only when the deployment's
operator names it in studio-connector's configuration:

```yaml
studio-connector:
  config:
    private_hosts: [gitlab.corp.internal, 10.20.0.5]
```

Each entry is one exact host name or IP literal: no wildcards, no subdomains,
no ports. A URL on one of them skips the private-address and internal-name
checks and nothing else, so HTTPS is still required and a provider pinned to
its own hosts stays pinned. The list is read at boot and is the operator's,
never a tenant's: a member can point a connection only where an administrator
already decided the backend may go. A GitLab token for such a host, like any
GitLab token, needs `read_api` and `read_repository`.

#### A tenant uses only a connection its organization owns

- [x] `p1` - **ID**: `cpt-studio-constraint-connector-own-connections`

Connections are inherited downwards: a project sees its workspace's, its
organization's and the platform root's, because the catalogue is tenant
metadata with `inheritance_policy: inherit`. Seeing one is not owning it.
**An organization -- and anything under it -- uses only a connection held by
itself, one of its workspaces or one of its projects**; never one held above
it (the platform's root, whose token would read or write the organization's
possibly private repositories with the platform's rights) and never another
organization's. The root acting for itself -- the platform's own catalogue
sync, publishing to the platform's gear repository -- uses the root's
connections: there the root is the organization.

"Held" is the row's `owner_tenant_id`, not where a lookup found it: catalogues
are inherited whole, so a project or organization without a catalogue of its
own lists the root's connections as if they were its own, and
`ConnectorService::locate` answers the project.

The rule lives here, with the connections, so every gear asks the same
question through `connectors::sdk` without reaching into another gear:

- `sdk::ownership` -- the pure rule (`within`, `connection_is_owned`, the
  `Tree`/`Holders` it asks, `NotOwned`, `CONNECTION_NOT_OWNED`), tested with
  tables; it fails closed when the tree cannot be read.
- `ConnectorService::holder_of` / `ensure_owned` and `sdk::check_owned` --
  the same rule over account-management's tree and the real catalogue; the
  organization is the scope's (`organizations::sdk::organization_of`), or the
  scope itself when it has none (the root).
- `ConnectorService::ensure_secret_owned` -- the same rule for a use that
  names a token reference instead of a connection: the connection holding it,
  found from the tenant the use is for, must be the organization's. No
  connection holding it at all is reported, and its reader refuses it:
  credstore would still lend the token.

Where it is applied: the components catalogue
(`cpt-studio-constraint-catalog-own-connections`), studio-product's writes
(`cpt-studio-constraint-product-own-connections`) and studio-git's upstream
token (`cpt-studio-constraint-git-own-connections`) and artifact-ingest's
repository sync (`cpt-studio-component-artifact-ingest`). A refused write is a 400
`failed_precondition` `CONNECTION_NOT_OWNED`; a refused read is skipped and
reported.

#### GitHub and GitLab read and write; Bitbucket only lists

- [x] `p2` - **ID**: `cpt-studio-constraint-connector-github-depth`

The Bitbucket driver implements `test` and `list_repositories` only, so a
scaffold or a file publish through it answers with that driver's refusal, and
a Bitbucket project has no pull requests in the artifact graph and nothing
waiting on anybody. GitHub's pull-request listing carries `draft`, the
reviewers and teams still owed a review, and the assignees, as `/pulls`
returns them; each reviewer's last word comes from the same GraphQL query as
the unresolved review threads, so neither costs a call of its own.

The GitLab driver (`connectors/gitlab/`, after Insight's GitLab connector)
reads the identity with its avatar, the paged project listing, issues, merge
requests, their notes as comments, commits, changed files, contributors, the
keyset-paged tree, raw files, branches, tags, path history, the clone URL
(`oauth2` as the clone username), each reviewer's last word and the
unresolved discussions of open merge requests (from GitLab's system notes,
with `/approvals` as an optional extra that may answer 402), CI pipelines and
jobs through GraphQL, releases and job artifacts. It writes what publishing
and sharing need: multi-file commits (`POST /repository/commits`, one atomic
call, creating the branch from its base), single files, branches, tags, merge
requests, issues, commit statuses and pipelines (`dispatch_workflow` starts a
pipeline on the ref with the workflow's name in the `STUDIO_WORKFLOW`
variable). Every write is safe to ask for twice: a new branch that already
holds exactly the files is the answer, a file already holding the content is
not committed again, a tag already at the commit is the answer, an open merge
request for the branch is reused, a status GitLab already holds is not an
error. A write is never resent after a 5xx. Refusals keep GitLab's words and
a kind: 403 a protected branch or a read-only token, 409 a conflict, 400/422 a
request GitLab will not take.

Its token is a personal, group or project access token with `read_api` and
`read_repository` to read, and `api` to write. It follows `Link` only on the
installation's own origin, waits out 429 by `Retry-After` and backs off on
5xx, and classifies refusals: on a project's own listing they fail, on one
item (a merge request's notes, an unlicensed feature) they skip it. GitLab
numbers issues (`#5`) and merge requests (`!5`) separately, so a comment and
a mention say which kind they name, and the artifact ingest keeps the two
number spaces apart.

A GitLab release has no number, only its tag; its id in Studio is the first
eight bytes of the SHA-256 of the tag, big-endian, sign bit cleared, and its
files are its asset links, by the link's id. A job that kept an artifacts
archive is one build artifact, by the job's id and name. A download is the
signed link GitLab answers when its artifacts are on object storage; a GitLab
that serves the file itself gives none (`DownloadNeedsProxy`), and the output
download then answers Studio's own `…/outputs/{output_id}/content`, which
streams the file through the connection so the token never reaches the
browser.

## 3. Technical Architecture

### 3.1 Domain Model

- [x] `p2` - **ID**: `cpt-studio-entity-connection`

A **connection** is configuration: `id`, `owner_tenant_id`, `provider` (the
driver key), `label`, `account` (whom the credential resolved to at
verification), `base_url`, `secret_ref` (`studio-connection-<id>`, never
returned), `scope` (`personal` | `workspace` | `organization`), `created_by`
and `created_at_epoch_secs`. A tenant's connections are one row of tenant
metadata of type `gts.cf.core.am.tenant_metadata.v1~cf.studio.connector.catalogue.v1~`,
whose schema declares `inheritance_policy: inherit`. Per account-management's
contract the nearest row wins whole: a workspace with a catalogue of its own
shadows its organization's rather than merging with it, and `locate` walks the
levels when a project needs a connection held higher up. `owner_tenant_id` is
recorded because an inherited row does not say whose it was, and both the UI
and `delete` need to know.

A **provider** is a linked driver: key, display name, default base URL,
category (`source_code` | `ai` | `notification`), credential label and hint,
and for a chat provider whether the credential fixes the channel (an incoming
webhook).

### 3.2 Component Model

#### Connection catalogue

- [x] `p2` - **ID**: `cpt-studio-component-connector-catalogue`

##### Why this component exists

One place owns which connections exist, where their tokens are, and how a
driver call is assembled from them.

##### Responsibility scope

`service.rs` (`ConnectorService`): create, list, locate, patch, test, delete;
read a token from credstore per call and hand the driver a `ConnectionAuth`,
never cached; list repositories and targets; send a message; publish a file
(default branch, branch head, create branch, put file, open or reuse a pull
request, composed here so the order is provider-independent);
`delivery_preflight`; `delete_personal_of`, which `cpt-studio-component-user`
calls to remove a leaver's personal connections; and `model_key_for`, which
`cpt-studio-component-llm-proxy` calls for a member's model-provider key. That
one collects the provider's connections from the named workspace (or the
caller's own tenant) and its ancestors, nearest first, and tries them personal,
then workspace (only when a workspace is named), then organization — the
opposite of `named_or_default`, which puts shared connections first for a
background job. Each token is read as the caller; one they cannot read is
skipped, never fatal. A `personal` connection is
edited only by the person who created it, resolved through studio-user's
`PersonResolver`; without that gear the guard falls back to comparing subjects,
which can refuse an edit that should be allowed, never allow one that should
not. A delete removes the token too, best-effort.

##### Responsibility boundaries

Returns credstore references, never tokens. Does not queue notifications
(`cpt-studio-component-notify` does). Does not decide reach beyond credstore's
sharing mode and account-management's inheritance.

##### Related components (by ID)

- `cpt-studio-component-platform-feature-gears` — stores tokens in credstore
- `cpt-studio-component-account-management` — stores the catalogue as tenant metadata
- `cpt-studio-component-user` — resolves people through

#### Driver plugins

- [x] `p2` - **ID**: `cpt-studio-component-connector-drivers`

##### Why this component exists

Each provider's API is its own small job, and a deployment should carry only
the providers it links.

##### Responsibility scope

`plugin.rs`, one gear per provider, each in a child module because two gears
in one module that both depend on `types_registry` emit the same alias and
fail to compile: `github-connector-plugin`, `gitlab-connector-plugin`,
`bitbucket-connector-plugin`, `gitea-connector-plugin` (the Gitea kit's, in
its own crate `gitea-kit`, `kits/gitea/backend/src/plugin/`, ADR-0090 §1),
`slack-connector-plugin`,
`slack-webhook-connector-plugin`, `zulip-connector-plugin`,
`zulip-webhook-connector-plugin`, `discord-connector-plugin`,
`discord-webhook-connector-plugin`, `kubernetes-connector-plugin` and
`registry-connector-plugin` (the delivery kit's, in its own crate
`delivery-kit`, `kits/delivery/backend/src/plugins/`; the registry's since
ADR-0079 wave 11), `gear-repository-connector-plugin`,
`research-connector-plugin` (the Constructor Research kit's, in its own crate
`constructor-research-kit`, `kits/constructor-research/backend/src/plugin/`,
ADR-0049), `assembly-service-connector-plugin` (the service
an organization kit's assembly strategy runs on: its address and secret, one
option `strategy`, verified with `GET /v1/info`; ADR-0074; the product kit's,
in `project-product-kit`, `kits/project-product/backend/src/plugins/`, since
ADR-0079 wave 11). A kit's plugin stands down with its kit, so a deployment
that does not run the kit offers its provider nowhere. Each registers its instance (vendor
`constructorfabric`, priority 100 by default) and publishes its
`ConnectorDriver`. A profile that does not declare the connector contract
skips the scoped registration instead of failing the boot. A kit brings a
driver of its own through the connector-driver port (`sdk::drivers`,
ADR-0079): it implements `ConnectorDriver`, registers it with
`register_driver` and submits its instance id as a `DriverSlot`, which this
gear looks for beside its own; a slot marked `source_host` is a Git host's,
which the repository reads look up too (`source_driver_ids`). The model providers' drivers
(`anthropic-connector-plugin`, `openai-connector-plugin`) are the assistant
kit's, in its own crate (`kits/assistant/backend/`): it reaches this gear
through `studio_kit_ports::connectors` (a `ProviderDriver`, registered with
`register_drivers`, which `plugin.rs` answers as one of its own drivers; a
member's AI connection keys through `ModelKeys`). The Gitea kit's crate
brings a source host the same way, through `studio_kit_ports::git_host` (a
`GitHostDriver`, a `ProviderDriver` that also reads and writes
repositories, registered with `register_git_host`, which `plugin.rs`
answers as `KitGitHost`). The model providers have no account endpoint, so their `test()` lists
models and reports what the key can reach. Every driver also describes the
form a connection is made with (`form_fields`, `holder`, `holder_fixed`),
which `GET /providers` returns as `fields`, `holder` and `holder_fixed`, so a
client draws the form with no code per provider. The three chat drivers share rendering in `notify.rs`. The Kubernetes driver
(`kubernetes.rs`) is a cluster an organization's environments deploy into
(ADR-0043): its credential is a service-account token or a kubeconfig with
inline data only, and `ClusterAccess` is what `studio-environments` reaches the
cluster with. Its test also asks the cluster, with one SelfSubjectAccessReview
each, whether the connection holds the rights the cluster's bootstrap manifest
gives (`BOOTSTRAP_RIGHTS`), and reports them in the answer's `checks` without
failing (ADR-0059). `cluster_readiness` tells a bootstrapped cluster from a
namespace-limited and a partial one: those rights, a dry-run namespace without
Studio's label that the admission policy must refuse, and the bootstrap
version label on the manifest's ClusterRole (ADR-0062 §6). The registry driver (`registry.rs`, category `registry`) is an
OCI registry a product's images and chart are published to (ADR-0048): its
credential is `username:token` (a token alone logs in as `studio`), its test
logs in to `/v2/` and follows the registry's bearer challenge, its token
service passing the same URL guard, and `RegistryAccess` gives
`studio-environments` the namespace's pull secret and helm's registry login.
Its test also reports the token's scopes (GHCR: GitHub's `X-OAuth-Scopes`),
marking those that reach past pushing and pulling, which a server build
refuses. `RegistryCatalog` (`registry_oci.rs`) reads what a registry holds --
GHCR through the GitHub Packages API, Harbor through `/api/v2.0`, any other
through the distribution API -- and `Oci` copies an image by digest between
registries without Docker (ADR-0062 §4, §5).

##### Responsibility boundaries

Never see the catalogue and never cache a credential.

##### Related components (by ID)

- `cpt-studio-component-connector-catalogue` — is dispatched to by

#### Repository import

- [x] `p2` - **ID**: `cpt-studio-component-connector-graph-sync`

##### Why this component exists

Walking a repository is provider work: the tree and the contributor list come
through the same driver and credential as every other call. The knowledge
graph is only where the result is written.

##### Responsibility scope

`graph_sync.rs` and `graph_sync_task.rs`, task type `connector.graph_sync`,
built only with the `graph` feature. Writes `project ─includes→ repository
─contains→ directory ─contains→ file` and `person ─contributed_to→
repository`, in batches of 500, through `GraphStorageClientV1` in the caller's
tenant. Node keys are derived and carry the repository's full path, so a
re-run converges and two repositories' `src/main.rs` stay two nodes. Progress
crosses from the walk's synchronous callback into the run's phase through a
reporter task. The import used to keep its state in a
`Mutex<HashMap<String, TaskRecord>>` that died with the process; it is a run
now, durable, retried, cancellable.

##### Responsibility boundaries

Truncates rather than refuses a large repository (`max_entries`,
`max_contributors`) and says so in the outcome. The route checks the
connection before enqueuing, so an unusable one is a 400 at once.

##### Related components (by ID)

- `cpt-studio-component-tasks` — runs as a run in
- `cpt-studio-component-graph-storage` — writes to
- `cpt-studio-component-user` — resolves contributor aliases through

### 3.3 API Contracts

- [x] `p2` - **ID**: `cpt-studio-interface-connector-rest`

- **Contracts**: `cpt-studio-interface-rest-api`
- **Technology**: REST/OpenAPI through `api_gateway`
- **Location**: [`studio-backend/docs/api-contract.json`](../../studio-backend/docs/api-contract.json)

**Endpoints Overview**:

| Method | Path | Description | Stability |
|--------|------|-------------|-----------|
| `GET` | `/studio-connector/v1/providers` | The drivers linked into this deployment | unstable |
| `GET` | `/studio-connector/v1/connections` | The caller's tenant catalogue, or the nearest ancestor's. `with_ancestors=true`: the tenant's own together with those held above it up to its organization (never the platform root's, unless the root is asked), each once, nearest first; every row says `inherited` when it is held above the tenant asked for (#1043) | unstable |
| `POST` | `/studio-connector/v1/connections` | Verify, store the token, add; 201 with the account the credential belongs to | unstable |
| `PATCH` | `/studio-connector/v1/connections/{id}` | Relabel, move or rotate; verified before written; id and reference preserved | unstable |
| `DELETE` | `/studio-connector/v1/connections/{id}` | Remove the connection and its token; 204 | unstable |
| `POST` | `/studio-connector/v1/probe` | Verify a credential without storing it | unstable |
| `POST` | `/studio-connector/v1/connections/{id}/test` | Re-verify the stored credential | unstable |
| `GET` | `/studio-connector/v1/connections/{id}/repositories` | Repositories reachable through a source host | unstable |
| `GET` | `/studio-connector/v1/connections/{id}/targets` | Channels a bot-token chat connection can post to | unstable |
| `POST` | `/studio-connector/v1/connections/{id}/messages` | Post once, now, and answer with what the platform said | unstable |
| `POST` | `/studio-connector/v1/connections/{id}/files` | Publish one file as one commit, optionally opening or reusing a pull request | unstable |
| `POST` | `/studio-connector/v1/connections/{id}/graph-sync` | Enqueue a repository import and return the run id; `wait: true` runs it inline (`graph` feature only) | unstable |

Without any driver plugin every route stays mounted and answers 503 with the
reason; `graph-sync` also answers 503 without graph-storage or the task queue.

- [x] `p2` - **ID**: `cpt-studio-interface-connector-notification-sender`

- **Contracts**: none external
- **Technology**: `dyn NotificationSender` in the ClientHub, scope `cf.studio._.notification_sender.v1~` (a hub key, not a types-registry instance)
- **Location**: [`connectors/mod.rs`](../../studio-backend/src/connectors/mod.rs)

Two methods: `preflight` (can this connection deliver, what is its scope, is
its channel fixed) and `deliver`. A consumer may not enumerate connections,
read credentials or reach a driver.

- [x] `p2` - **ID**: `cpt-studio-interface-connector-repository`

- **Contracts**: none external
- **Technology**: in-crate SDK, `connectors::sdk` (`Connectors`, `Repository`, `create_repository`, `git_checkout`)
- **Location**: [`connectors/repository.rs`](../../studio-backend/src/connectors/repository.rs), [`studio_kit_ports::git_checkout`](../../studio-backend/crates/studio-kit-ports/src/git_checkout.rs) (the working copy on disk, a port since the sync moved into the Project Git kit, #1201)

A gear that reads or writes a repository does not speak a provider's API. It
opens a `Repository`: the connection's driver bound to one `owner/name` and
ref, through the connection named or the tenant's first one of that provider
(`named_or_default`). It offers the tree, one file, a path's history, tags, a
multi-file commit on a branch, opening or reusing a pull request, and
`clone_source` (URL plus credential pair). `git_checkout` makes a shallow,
fast-forwarded working copy and walks it; the token reaches `git` only through
a one-shot credential helper. Readers: the catalogue scan and corpus source,
the reports plan file, the product's scaffold and `product.gdl` writes;
artifact ingest and Gearbox use `git_checkout`. Only the GitHub driver
implements these today.

### 3.4 Internal Dependencies

| Dependency Gear | Interface Used | Purpose |
|-------------------|----------------|----------|
| `types_registry` | `TypesRegistryClient` | Catalog the knowledge-graph types; each plugin registers its instance |
| `account_management` | `AccountManagementClient` | The catalogue as tenant metadata, with inheritance |
| `credstore` | `CredStoreClientV1` | Store, read and delete tokens under the scope's sharing mode |
| `cpt-studio-component-tasks` | `TaskQueue`, `sdk::register` | The `connector.graph_sync` run |
| `graph_storage` | `GraphStorageClientV1`, resolved in the REST phase | The import's destination |
| `cpt-studio-component-user` | `PersonResolver`, `AliasResolver` (scope `IDENTITY_INSTANCE_ID`) | The personal-connection edit guard; contributor aliases |
| `cpt-studio-component-llm-proxy` | `studio_kit_ports::models::ModelProviders`, resolved when a key is tested | The Anthropic and OpenAI drivers' key test (ADR-0039) |
| `cpt-studio-component-organizations` | `organizations::sdk::organization_of` | The organization a use of a connection is for (`cpt-studio-constraint-connector-own-connections`) |

There is one `ConnectorService` in the process: this gear builds it at `init`
and publishes it on the ClientHub. `cpt-studio-component-components-catalog`,
`cpt-studio-component-product`, `cpt-studio-component-user` and the reports
gear hold a `connectors::sdk::Connectors` handle and resolve it per use
(studio-git, the Project Git kit's crate, reads the catalogue through
`studio_kit_ports::git::ProjectRemotes`). A gear that reads or writes a repository opens
a `connectors::sdk::Repository`. `cpt-studio-component-artifact-ingest`
resolves source drivers through `source_driver_ids()` and checks out with
`connectors::sdk::git_checkout`. Project sources resolve a connection with
`service::connection_by_id`.
`cpt-studio-component-llm-proxy` reads AI connections back through the same
handle, `ConnectorService::model_key_for` resolved per call, for the key a
member's agents and IDE chat run on.

### 3.5 External Dependencies

#### Source hosts, model providers and chat platforms

The contract is `cpt-studio-contract-provider-apis`, defined in the product design.

| Dependency Gear | Interface Used | Purpose |
|-------------------|---------------|---------|
| the nine source-host and chat-platform driver plugins | Each provider's REST API (GitHub also GraphQL), HTTPS only | Credential tests, repositories, files, pull requests, channels, messages |

The Anthropic and OpenAI plugins reach their provider only through
`cpt-studio-component-llm-proxy`.

### 3.6 Interactions & Sequences

Adding a connection is `cpt-studio-seq-connect-source`.

#### Import a repository into the graph

**ID**: `cpt-studio-seq-connector-graph-sync`

**Actors**: `cpt-studio-actor-member`, `cpt-studio-actor-provider`

```mermaid
sequenceDiagram
    participant M as Member
    participant C as studio-connector
    participant T as studio-tasks
    participant P as Provider
    participant G as graph-storage
    M->>C: POST /connections/{id}/graph-sync
    C->>C: resolve driver and token as the caller
    C->>T: enqueue connector.graph_sync (partition = connection:repo)
    C-->>M: task_id
    T->>C: run(ctx)
    C->>P: repository tree, contributors
    C->>G: ingest nodes and edges, 500 per batch
    C-->>T: counts in result
```

**Description**: The run's lifecycle is `cpt-studio-seq-tasks-run`. The caller
polls `GET /studio-tasks/v1/runs/{task_id}` or follows it on `studio-events`.

### 3.7 Database schemas & tables

None. The catalogue is account-management tenant metadata
(`cpt-studio-entity-connection`) and the tokens are credstore secrets, so the
gear has no database and no `database:` block.

Git spaces ([ADR-0087](../adr/0087-an-organization-asks-for-a-git-space-and-studio-provisions-it.md))
keep their ledger the same way: one gear-held metadata row on the platform
root, `cf.studio.connector.git_spaces.v1` (the installation Git, whether to
approve automatically, every organization's request and its provisioning
progress), and the `studio-provisioner` admin token in credstore. An
organization's owner asks for its space; a platform administrator may create
one for any organization, owned or not, approved at once (ADR-0087
Amendment 1), from Admin › Git spaces or `git_space_request`.

Since ADR-0090 phase 2 the space itself is a kit's: this gear keeps the
routes (`/studio-connector/v1/git-space*`), the `git_space_*` MCP tools, the
Inbox item and the catalogue the space's connection is written to, and asks
`studio_kit_ports::git_space::GitSpaceProvider` on the ClientHub for
everything else. The Gitea kit (`kits/gitea/`) provides it: the ledger,
provisioning through Gitea's admin API, and the seed of the installation Git
from the deployment's Secret, all written through this gear's catalogue and
identity (`studio_kit_ports::git_space::SpaceCatalogue`, which `kit_git.rs`
publishes), so the ledger row, the task type and the credstore keys are the
ones ADR-0087 made. Without a provider (the kit switched off) the status
answers `available: false`; where the kit does not apply to an organization
the status says so too and a request is refused with `KIT_NOT_INSTALLED`.

### 3.8 Deployment Topology

In-process in the one `studio-backend` binary: gear `studio-connector`,
capabilities `[rest]`, deps `types_registry`, `account_management`,
`credstore`, config section `gears.studio-connector` (empty). Each plugin gear
has deps `types_registry` and config section
`gears.<provider>-connector-plugin` (`vendor`, `priority`). The plugins are
not named anywhere: compiling the module submits them to the link-time
`inventory` registry.

## 4. Additional context

[`docs/notification-connectors.md`](../../docs/notification-connectors.md)
covers the chat drivers: the two credentials per platform and how to choose,
getting each one, sending, and what the drivers do not do.

## 5. Traceability

- **PRD**: [Constructor Studio](../prd/constructor-studio.md)
- **Design**: [Constructor Studio](constructor-studio.md)
- **ADRs**: [ADR-0012](../adr/0012-self-service-identity-resolution.md), [ADR-0025](../adr/0025-the-person-is-the-key-not-the-login.md), [ADR-0087](../adr/0087-an-organization-asks-for-a-git-space-and-studio-provisions-it.md)
- **Code**: [`studio-backend/src/connectors/`](../../studio-backend/src/connectors/)
