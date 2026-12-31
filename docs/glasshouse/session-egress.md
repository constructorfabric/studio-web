# Closed session egress

What a Glasshouse IDE session can reach on the network, how the chart closes
the rest, and what a security test checks. Issue #1224; the network part of
[ADR-0094](../adr/0094-an-outside-client-drives-the-sessions-agent-through-studio.md)'s
consequences (restricting the agents is not enough: the session's network has
to be closed too).

## What a session reaches

In the Glasshouse edition (`deploy/helm/editions/glasshouse.yaml`,
`backend.sessions.networkPolicy.mode: closed`) a session Pod reaches:

| Destination | Why | How the policy names it |
|---|---|---|
| The cluster's DNS | name resolution | the DNS Pods (`closed.dns`: namespace and labels, `kube-system` / `k8s-app: kube-dns` by default), port 53 |
| The backend's session API port (`backend.sessions.apiPort`, 8091), not its API port | the session's `/studio-api` bridge, and the models: every agent reaches its model through studio-llm-proxy on the backend, never the provider directly. Only the allow-listed routes go on ([below](#what-a-session-reaches-of-studio)) | the backend Pods of this release |
| The installation Git (ADR-0087) | the company's Git space: clone, fetch, push | its Pods in this namespace (`closed.installationGit`), the proxy's port 8080 |
| Each entry of `closed.allow` | a package mirror, or another destination the installation decides on | its CIDRs or its Pods, with its ports |

Nothing else: not the internet, not the cluster's other Services, not another
session. Only the backend reaches a session (the policy's ingress), so the
sessions of two organizations in one namespace cannot reach each other.

The installation Git's public address (`https://<host>/gitea/`, for every host
the release serves) is handed to the session as its in-cluster Service
(`http://gitea.<namespace>.svc.cluster.local/gitea/`): the backend rewrites
the clone addresses it gives the session (`STUDIO_SESSION_GIT_URL_REWRITES`),
so the session needs no route out to clone its sources.

## What a session reaches of Studio

Issue #1330. The session's gate forwards `/studio-api/<gear path>` to Studio
with the person's bearer token, and the agent calls its model with the same
token, so the network alone would let a session call any route the person
may call: publishing a file through a connector to an outside repository
(`POST /studio-connector/v1/connections/{id}/files`) among them, which gets
around the closed network.

In mode `closed` the chart gives the backend a second port, the **session
API listener** (`backend.sessions.apiPort`, rendered as
`STUDIO_SESSION_API_BIND`), hands sessions that port as their gateway
(`STUDIO_SESSION_GATEWAY_URL`), and lets sessions reach that port only, not
the API port. Where the edition guarantees `session-egress-closed` the
listener (`studio-backend/src/studio_session/session_api.rs`) lets a request
on to the API only when its method and route are on the **allow-list**;
anything else is answered 403 with reason `SESSION_ROUTE_NOT_ALLOWED` and
noted in the organization's audit as `session_route.refused` (the person
the token proves, the session the gate names in `X-Studio-Session`, the
method and the path; never the body). Elsewhere the listener forwards
everything, and without the guarantee the chart does not start it. A launch
where the edition guarantees closed egress and no listener is configured is
refused like a runtime that does not confine the session.

The allow-list is declared where the routes are served
(`studio_kit_ports::session_api::SessionApiRoutes`): the core declares its
own routes, each kit the routes of its gears a session needs, in its own
crate. A kit's routes count only where the kit runs, and a kit runs only
where the edition lists it, so the edition is the ceiling. Today:

| Declared by | Routes | Why |
|---|---|---|
| core (`studio_session/session_api.rs`) | `GET /studio-user/v1/me`, `…/me/memberships`, `…/avatars/{subject}/{digest}`; `POST`/`DELETE /studio-presence/v1/me`; `GET /studio-organizations/v1/capabilities`, `…/logo`, `…/organization-requests`; `GET /account-management/v1/tenants/{id}` and `…/children`; `GET /studio-tasks/v1/runs/{run_id}`; `POST /studio-mcp/v1/messages`, `GET /studio-mcp/v1/oauth-protected-resource` | who the person is and their organizations, presence, the runs the IDE waits on, and Studio's MCP endpoint |
| `assistant` | `studio-llm` model calls on the workspace (`…/workspaces/{id}/providers/{provider}/{*rest}`, `…/chat/completions`), and the model list and client configuration (not `/keys`) | the agent's model calls (OpenCode's relay), the IDE's chat |
| `ide` | `POST /studio-theia/v1/events`, `POST /studio-theia/v1/agent-refusals` | the IDE's events and the OpenCode guard's refusals, for the audit |
| `project-specs` | a Studio document read, saved and validated; the document bindings; a quality analysis started; `GET` the specification model and the verdicts | documents edited in the IDE stay in Studio |
| `project-git` | `GET /studio-artifact-ingest/v1/nodes`, `…/edges`, `GET /studio-git/v1/sources` | the artifact graph and the sources the IDE shows |

Left off on purpose: every connector route (file publishing, a share's pull
request to the source's provider), file storage, `studio-llm` keys,
mini-chat (it reaches a model outside the assistant's guard), the desktop's
routes (`/studio-session/v1/desktop-sessions`, `/studio-events/v1/stream`,
`/studio-theia/v1/desktop-sessions/…`), and the Desktop's Gearbox views
(delivery, product, reports, components, kits). A kit that needs another
route in a session adds it to its own declaration.

The agent may call Studio's MCP tools: the MCP endpoint is on the list, and
which tools a session's agent may call is decided at the tool, not by route.
A tool's own requests go from the MCP gear to the API inside the backend and
do not pass the listener.

### VM sessions reach the listener on a stable address

A session in a virtual machine (the `vm-sessions` kit) gets the same
environment, and the listener's address in it is the in-cluster Service name
(`http://<release>-backend:8091/cf`), which a VM on an OpenStack tenant
network can neither resolve nor reach. The operator:

1. exposes the session API port (8091) to the VM network on a stable
   address: the chart's `backend.sessionApi.vmService` (a LoadBalancer
   Service with the internal load balancer's annotations, off by default),
   or a NodePort behind a fixed address; only that port, never the API port;
2. leaves the kit's **`gateway_url`** unset to take that Service's address
   (`http://<load balancer address>:8091/cf`, or the chart's fixed
   `gatewayUrl`), or sets it (`http://192.0.2.10:8091/cf`) on the Virtual
   machines screen or through `ide_session_settings_set`. The
   driver moves every Studio URL of the session's environment onto it
   (`STUDIO_GATEWAY_URL`, the model proxy's `ANTHROPIC_BASE_URL` and
   `OPENAI_BASE_URL`, any other value under the gateway) before it reaches
   the guest;
3. lets the guest reach that address: it must be `backend_ip` or lie in a
   TCP entry of `egress_allow` with its port, and the session security group
   must allow the same;
4. gives the backend's traffic towards the VM network one fixed source
   address, `backend_ip`: the guest and the session group accept the session
   port from that address alone.

Where the settings name no security group (or Studio's own), Studio manages
the session group itself and keeps it to exactly these paths: ingress on
3003 from `backend_ip`, egress to the gateway and the allow-list, nothing
else. The readiness check (`vm_check`, on the Virtual machines screen as
Check) boots a probe VM that reports the backend's address as the VM sees
it (recorded as `backend_ip`) and whether the gateway (`gateway_path`) and
each entry (`egress_<n>`) are reachable, with a request text for the
infrastructure team
([vm-sessions §13.2](../design/vm-sessions.md#132-openstack)).

Where the edition guarantees `session-egress-closed`, a VM launch without
`gateway_url`, with a host name instead of an IPv4 address, or with an
address the egress does not reach is refused with the reason
([vm-sessions §13.6](../design/vm-sessions.md#136-how-a-vm-session-reaches-studio)).

## Pushes to the installation Git are audited

The organization's Git space has an organization webhook in Gitea
(`push` among its events), signed with the organization's hook secret, to
Studio's Git space event endpoint
(`studio-backend/src/connectors/git_space/rest/events.rs`). Each verified
push to a repository of the organization's space is noted in the
organization's audit as `repository.pushed`: the repository, the ref, the
commit range (`before`..`after`), the number of commits, whether it was
forced, Gitea's id of the account that pushed (`pusher_id`) and the Studio
person linked to that account (`person`, also the event's actor).
Server-side: a session cannot skip it, since the hook is Gitea's. It records
every push, from a session or not: the hook cannot tell where a push came
from.

### Each person pushes as themselves

Each Studio person who works in an organization's space gets their own Gitea
account (`studio-<subject id>`, restricted, made by the Gitea kit through
Gitea's admin API on first need), linked to them in the Git space ledger
(the person, the account and its Gitea id, and the spaces it is in). A
session of one person clones and pushes the project's sources in the space
with a token of that person's account instead of the space's service account
(`GitSpaceProvider::person_token`, asked by studio-session at launch after
it checked the person reaches the project; it reaches the container through
`STUDIO_SOURCES` and `git-credentials.mjs` as every source token does).
Gitea's tokens do not expire, so each new token deletes the person's session
tokens older than a day.

**Rights follow each project.** Before a token is made, the account is put
in the project's team in the space (`studio-p-<project id>`, made on first
need with no repository of its own to make and none but those it is given),
and the team is given the project's repositories in the space: those of the
project's sources that lend the space's connection
(`GitSpaceProvider::admit_to_project`, noted as
`git_project_access.granted` the first time). The ledger keeps which
projects' teams each account is in. When a person's access to a project is
taken away or narrowed (studio-organizations' access change, which ends or
cuts off their sessions there), their account leaves those projects' teams
(`GitSpaceProvider::leave_projects`, best-effort; the access change is what
the audit keeps) and the tokens shared sessions of those projects handed
them are deleted. The space-wide `studio-people` team of before (write on
every repository) takes nobody new; an account still in it is taken out the
next time a token is made for it. When a person leaves an organization (or
the organization is emptied), their account leaves that space's teams, and
once it is in no space its session tokens are deleted
(`GitSpaceProvider::forget_person`, from studio-user).

In a **shared session** (a Theia session on Kubernetes, which everyone who
opens the workspace works in), the container is launched with the space's
token, and the space's sources are marked `person` in `STUDIO_SOURCES`. Each
IDE window gets a private handle (`STUDIO_GIT_TOKEN_URL`,
`STUDIO_GIT_TOKEN_KEY`; `git-token-broker.ts`) in its plugin host's
environment, which the Git view and the agents run git from, and in the
environment of every terminal it opens (the window adds it to each terminal
it asks Theia's shared terminal server for, `git-token-terminal.ts`). The
credential helper trades it on loopback with the IDE backend, which calls
`POST /studio-session/v1/sessions/{id}/git-token` with that window's
person's bearer. Studio checks the person reaches the session and its
project, opens its sessions and is not cut off it, hands their own token
(reused for an hour) and notes `git_token.issued`. The route is on the
session API allow-list. A git run without a handle (a task Theia runs
outside a terminal), or without an answer, uses the token the session was
launched with.

When a session ends (stopped, reaped, or its project deleted), the tokens
made for it are deleted, best-effort (`GitSpaceProvider::end_session_tokens`).

Not yet:

- **A project's repositories are given, not taken.** A repository taken out
  of a project's sources stays in the project's team until somebody removes
  it in Gitea.
- **Access given back is applied lazily.** A person whose access to a
  project is given (back) gets the project's repositories with their next
  token, not at the grant.
- **Token lifetime** is kept by Studio (a day at most, a session's end, a
  person leaving or cut off), not by Gitea. Which tokens were handed out in a
  session is kept per process; after a backend restart, a session's tokens go
  at the day's end instead.

## The backend refuses a session it cannot confine

The edition's file (`studio-backend/editions/glasshouse.json`) guarantees
`session-egress-closed`. Where it does, the backend asks the session runtime
before every launch whether it confines the session's egress, and refuses the
launch if not (503, "IDE sessions are off"). The Kubernetes runtime answers by
reading the chart's policy (`STUDIO_SESSION_EGRESS_POLICY`): it must exist,
say `cf.studio/session-egress: closed`, select session Pods, limit their
egress and ingress, and let no rule go everywhere (no empty `to`, no
`0.0.0.0/0`). A read error counts as not closed. The VM runtimes (the
`vm-sessions` kit) answer from their own rules: on OpenStack the session
security group against the kit's `egress_allow` list, on KubeVirt the
namespace policy the kit's `provider.egress_policy` names
([vm-sessions §13.5](../design/vm-sessions.md#135-what-isolates-what)).
Without that setting a VM session is refused where the edition guarantees
closed egress. So is one without the kit's `gateway_url`
inside that egress (see above).

## Settings

```yaml
backend:
  sessions:
    networkPolicy:
      enabled: true
      mode: closed
      closed:
        allow:
          - name: npm mirror
            cidrs: ["192.0.2.10/32"]      # an address, never 0.0.0.0/0
            ports: [{ port: 443 }]
          - name: in-cluster mirror
            namespace: mirrors
            podLabels: { app: package-mirror }
            ports: [{ port: 4873 }]
```

The chart refuses `egressCidrs` in mode closed, an `allow` entry of
`0.0.0.0/0` or `::/0`, an entry without ports, and an unknown mode. A
NetworkPolicy names no host: a destination outside the cluster is an address
here, or a Cilium `toFQDNs` policy kept with the cluster's own policies (the
chart renders no CiliumNetworkPolicy: some Argo CD projects refuse the kind).

The Studio edition keeps mode `open` (DNS, the backend, and `egressCidrs` on
443 and 22).

### An npm mirror for the agent's installs

The edition lets the agent run `pnpm install --frozen-lockfile…` and
`pnpm install --offline…` (`shellAllow` in `editions/glasshouse.yaml`; never a
bare `pnpm install`, `pnpm add`, `dlx` or `exec`), and a workspace package's
tests with `pnpm --filter <package> test…` or `pnpm --filter <package> run
test…`. With egress closed, the
packages come only from a mirror the operator lists in `closed.allow`:

```yaml
backend:
  sessions:
    networkPolicy:
      mode: closed
      closed:
        allow:
          - name: npm mirror
            cidrs: ["192.0.2.20/32"]      # the mirror's address
            ports: [{ port: 443 }]
    extraEnv:
      GLASSHOUSE_NPM_REGISTRY: https://npm-mirror.example.com/repository/npm/
      # GLASSHOUSE_NPM_TOKEN: only if the mirror refuses anonymous reads
```

- **corepack.** A project's `packageManager` pin (another pnpm than the
  image's) is fetched by corepack, from `COREPACK_NPM_REGISTRY`, which
  `session-entrypoint` sets from `GLASSHOUSE_COREPACK_REGISTRY`, else
  `GLASSHOUSE_NPM_REGISTRY`. A mirror that proxies npmjs serves corepack too,
  so one `closed.allow` entry covers both; a mirror of private packages only
  needs `GLASSHOUSE_COREPACK_REGISTRY` pointing at one that does. corepack
  reads no `~/.npmrc` and the guard takes `*TOKEN*` variables out of the
  agent's commands, so the mirror must answer corepack anonymously. The
  agent's commands keep corepack's cache in their scratch folder, seeded from
  the image's (`/opt/corepack`, pnpm 10.34.10), so the image's version works
  with no network at all; nothing they fetch there runs outside the lock.
- **The token.** If set, `session-entrypoint` writes its value into
  `~/.npmrc` (mode 0600; the guard strips the variable from the agent's
  commands, so a `${GLASSHOUSE_NPM_TOKEN}` reference would expand empty).
  The agent's file tools and a reviewed download cannot name `~/.npmrc`
  (outside the workspace), but a test the agent writes can read it: the
  IDE's filters take the token's value out of what goes to the model and to
  an outside client. Use a short-lived, read-only token of the mirror.
- **The store.** pnpm's store and cache are on the workspace
  (`/workspace/.pnpm-store`, `/workspace/.pnpm-cache`), so `pnpm install
  --offline` works from what an earlier install, or the developer, fetched.

## Checklist for the security test

Closed by this change:

- [ ] A session cannot reach the internet: `curl https://example.com` and
      `git push` to an outside host fail from the IDE's terminal.
- [ ] A session cannot reach another session's Pod or Service.
- [ ] A session cannot reach the cluster's other Services (the database,
      Keycloak, the API server).
- [ ] A session clones from, fetches from and pushes to the installation Git.
- [ ] OpenCode reaches its model (through the backend).
- [ ] From the IDE's terminal, `curl` to the backend's API port fails, and a
      call through the session API port to a route off the allow-list (for
      example `POST /cf/studio-connector/v1/connections/<id>/files`) answers
      403 `SESSION_ROUTE_NOT_ALLOWED` and appears in the organization's audit
      as `session_route.refused`.
- [ ] A `git push` from a session appears in the organization's audit as
      `repository.pushed` with its ref and commit range.
- [ ] Deleting the policy, or changing its annotation, makes the next launch
      fail with "IDE sessions are off"; restoring it makes launches work.

To verify on the cluster, not given by the chart:

- [ ] No other policy selects session Pods and opens more: policies add up,
      so a namespace- or cluster-wide allow (for example a Cilium policy kept
      with the cluster's bundles) reopens what this one closes.
- [ ] DNS: the session can resolve names, so DNS tunnelling to an outside
      resolver depends on the cluster's DNS forwarding; a resolver that
      answers only the cluster's zones closes it.

Known open (tracked separately):

- **Package registries.** Without a mirror in `closed.allow`, `pnpm install`
  and `cargo fetch` from the public registries fail in a session. Builds use
  what the image and the workspace already hold (`CARGO_NET_OFFLINE`). For
  npm, see [An npm mirror for the agent's installs](#an-npm-mirror-for-the-agents-installs).
- **VM sessions** (`vm-sessions` kit): the OpenStack driver answers from the
  session security group, the KubeVirt driver from the namespace policy; the
  guest's nftables are a second layer only
  ([vm-sessions §13.4](../design/vm-sessions.md#134-inside-the-guest)). Nobody
  has run either against a live cloud or cluster yet. A Windows guest has no
  nftables layer.
- **Other channels** out of a session: IDE download and upload are held by
  the backend's IDE proxy and reviewed ([file transfers](file-transfers.md),
  #1305); the clipboard, the editor's own channel and the browser
  ([Construct Browser](construct-browser.md)) and terminal port forwarding are
  not network egress and stay with the browser track (#1315).
- **VM sessions and the session API port** (#1330): a VM session is handed
  the same gateway address, but whether its rules (the OpenStack security
  group, the KubeVirt policy) open only the session API port and not the
  backend's API port is the `vm-sessions` kit's configuration; nothing checks
  it at launch yet.
- **Gitea over plain HTTP in the cluster.** The session's Git traffic to the
  in-cluster Service is not TLS; it stays on the cluster network.
