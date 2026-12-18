# studio-connector

The providers Studio talks to, and the credentials it talks with. One
connection is configured once per tenant; everything else — repositories, model
keys, chat channels — is picked from a list.

The design — why a connection replaces per-repository URLs and tokens, the
driver / connection / gear split, why a provider is a plugin, how scope maps
onto credstore, the guards on editing and moving a connection, the repository
import and the routes — is
[`docs/design/studio-connector.md`](../../../docs/design/studio-connector.md).
This README is what you need to work in the directory.

## REST

| Method + path | Does |
|---|---|
| `GET /providers` | which drivers this deployment has |
| `GET`/`POST /connections` | the tenant's connections; add one |
| `PATCH`/`DELETE /connections/{id}` | relabel, move, rotate; remove |
| `POST /connections/{id}/test` | prove the credential still works |
| `GET /connections/{id}/repositories` | pick a repository instead of typing a URL |
| `GET /connections/{id}/targets` | chat channels this connection can reach |
| `POST /connections/{id}/messages` | send one now (the synchronous path) |
| `POST /connections/{id}/files` | publish one file, optionally as a pull request |
| `POST /connections/{id}/graph-sync` → `GET /studio-tasks/v1/runs/{id}` | mirror the provider into the graph |
| `POST /probe` | check a credential before storing it |
| `GET /sources/{source}/sharing?project_id=&head=` | how a project's repository shares edits |
| `POST /sources/{source}/pull-requests?project_id=` | open or reuse a pull request for it |

## Whose connection

A project sees its ancestors' connections, the platform root's included; it
may use only its organization's own. Ask `sdk::ownership` (the pure rule) or
`ConnectorService::ensure_owned` / `sdk::check_owned` (over the real tree)
before acting through one for an organization, and take the holder from
`holder_of` / `holder_of_row` (the row's `owner_tenant_id`), never from
`locate`, which answers wherever an inherited catalogue listed it. The rule:
`cpt-studio-constraint-connector-own-connections` in the design.

## Git spaces (ADR-0087)

`git_space/`: an organization's own place in the installation Git, asked
for by its owner and made once a platform administrator approves. This gear
keeps the routes, the MCP tools and the Inbox item; what a space is on the
host and how it is made is the providing kit's, asked through
`studio_kit_ports::git_space::GitSpaceProvider` (ADR-0090 §1). The Gitea kit
provides it (its crate `gitea-kit`, `kits/gitea/backend/src/git_space/`),
and with it the Gitea driver and its plugin gear (`kits/gitea/backend/src/`),
through the ports: the driver as a `studio_kit_ports::git_host::GitHostDriver`,
what it writes into this gear's catalogue through
`studio_kit_ports::git_space::SpaceCatalogue` (`kit_git.rs`). A
platform administrator may also create one for any organization, owned or
not: their ask is approved at once (ADR-0087 Amendment 1). Admin › Git spaces
is the administrator's tab.

- **The installation Git** is one root connection, seeded at every start
  from the deployment's Secret (the Gitea kit's `git_space/seed.rs`, env
  `STUDIO_INSTALLATION_GIT_{KIND,URL,TOKEN,USERNAME,PASSWORD,ADMIN_TOKEN,ORG}`,
  the chart's `backend.installationGit`), or picked in Admin where none is
  seeded. Provisioning calls Gitea's admin API with `studio-provisioner`, an
  admin-scoped token kept in credstore (given as `admin_token`, or made once
  with the administrator's password, which is never stored).
- **The ledger** (settings and every request) is one gear-held metadata row
  on the root, `cf.studio.connector.git_spaces.v1`.
- **Provisioning** is the `connector.git_space_provision` task: a private
  Gitea organization, a restricted service user, a team with write on every
  repository, the user's token (`write:repository`, `write:organization`,
  `read:user`) and the organization's organization-level `gitea` connection.
  Each step is recorded when done and checked before it is done again.

| Method + path | Does | Who |
|---|---|---|
| `GET /git-space?organization_id=` | the organization's status and request | who reaches it |
| `POST /git-space-requests` | ask for a Git space | its owner; a platform administrator for any organization (approved at once) |
| `GET /git-space-requests?status=` | every request | platform administrator |
| `POST /git-space-requests/decide` | `approve` (or retry) or `reject` with a reason | platform administrator |
| `GET`/`PUT /git-space-settings` | installation Git, approve automatically | platform administrator |

MCP: `git_space_status`, `git_space_request`, `git_space_requests`,
`git_space_decide`, `git_space_settings`,
`git_space_settings_set`. A pending request is an Inbox item of the platform
administrator's (`git-space-requests`).

## Sharing from the IDE

"Share with the team" in the IDE commits a person's edited documents. Each
repository of a project says how, in its `project.config` `sources[]` entry:
`"share_mode": "branch"` commits and pushes to the working branch, and
`"share_mode": "pull_request"` pushes to the person's own branch and opens a
pull request into the working branch. An entry without the field is `branch`.
The portal sets it when the repository is picked.

The IDE knows a repository by its checkout directory, not by a connection, and
it has no provider token. So the two `sources/{source}` routes take that
directory and `?project_id=`, find the source in the project's config (read as
the caller, so a project they may not read is a 404), and act with the
source's own connection:

- `GET …/sharing` answers `source`, `share_mode`, `base` (the source's branch,
  else the repository default), `pull_requests` (whether a request can be
  opened through the connection by this caller) and, given `?head=` in
  `pull_request` mode, `open_pull_request` (`number`, `url`).
- `POST …/pull-requests` with `{ head, base?, title, body? }` opens a request
  from `head`, which the IDE has pushed, into `base`, or returns the one
  already open between them (`created: false`). It answers 400 with the reason
  when the source has no usable connection or its provider cannot open pull
  requests. Only the GitHub driver opens them today.

Notifications that must survive a failure go through
[`../notify`](../notify) instead of `POST /messages`.

## In the assembly

- Gear `studio-connector`, capabilities `[rest]`, deps `types_registry`,
  `account_management`, `credstore`; no database (the catalogue is tenant
  metadata, the tokens are in credstore).
- One plugin gear per provider (`<provider>-connector-plugin`, thirteen of them
  in `plugin.rs`), deps `types_registry`.
- Config sections `gears.studio-connector` and
  `gears.<provider>-connector-plugin` (`vendor`, `priority`).
- Registers the task type `connector.graph_sync` with
  [`../tasks`](../tasks) when built with the `graph` feature, and
  `connector.git_space_provision` always.

## Adding a provider

A driver module implementing `driver::ConnectorDriver` (only the capabilities
the provider has; the rest refuse by default), a plugin gear in its own child
module of `plugin.rs`, an instance id in `gts.rs`, and that id in
`KNOWN_DRIVERS` in `mod.rs`. Its base URL rule (`url_guard::HostRule`) is
`OneOf` its own hosts unless the provider can be self-hosted. The registry
driver's rule is `Registry`: any public host, and over plain `http://` only
the exact `host:port` a local stand lists in `STUDIO_PLAIN_HTTP_REGISTRIES`
(its anonymous registry beside a kind cluster,
[docs/glasshouse/run.md](../../../docs/glasshouse/run.md) "Local"); unset
everywhere else. The Gitea driver's (the Gitea kit's `driver.rs`) is `GitHost`: the same,
with the stand's Gitea listed in `STUDIO_PLAIN_HTTP_GIT_HOSTS`.
