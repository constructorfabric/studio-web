# Glasshouse Learn demo: a partner changes Learn's frontend, Studio builds and shows it

> **2026-12-23:** only OpenCode runs inside Glasshouse, and outside agents get
> answers without the vendor's code ([opencode-only.md](opencode-only.md),
> ADR-0094 D11). Where this page has Claude Code or Codex in a session, read
> it as history: the Glasshouse image no longer carries them.

The Learn track of the [Glasshouse plan](../glasshouse-plan.md) ("The Learn
demo track"): a company customizes Constructor Learn's frontend (a partner
team's frontend repository on the company's Git host; pnpm 10 + Turbo, Vue
fragments) in a Studio IDE session, and Studio builds the change and shows it
running against the company's dev backend. Two ways to run it, the same
Dockerfile in both:

- **Cluster** (items 5–6 of the plan): the project's own build in Kubernetes
  pods (ADR-0054 §7, as [demo B](demo-b.md) "Build in Kubernetes"), deployed
  with the repository's chart onto the Studio host.
- **One host** (the docker-compose stand, as [demo A](demo-a.md)):
  `learn-demo-local` in the session builds the image with the host's Docker
  and runs it on a port.

Status (2026-12-29): the code is in, and the overlay's image has been built
against the frontend repository's main and run on one host (836058fe:
`/healthz`, the playground at `glasshouse` and at `main`, the fragment's
manifest and the sign-in page answer 200). The cluster build — the project's
own build in the build namespace, the deploy and the route on the Studio
host — has not run yet. The [checklist](#verification-checklist) says what
to run and what to look for.

## What a fragment needs to be seen

A Learn app is not a page. `learner-app` builds to federation entries that the
Constructor shell mounts from `/static/fragments/learner-app/<version>/`
(`manifest.<version>.json` and the chunks it names). Two ways to see one
outside the shell:

| Build | What it is | Can it be shown from our host? |
|---|---|---|
| `pnpm build` (fragment) | the entries, a manifest; no page | Only inside a shell that loads this version: the real shell on the company's dev backend would need to be pointed at our build (the partner team's mechanism), see [In the real shell](#in-the-real-shell) |
| `pnpm build:playground` (`FRONT_FRAGMENT_PLAYGROUND_BUILD=1`) | a standalone page (`@constructor/fragment-playground`): an entry list, the entry's components, a sign-in link; relative base, hash routing | Yes. It reads `<version>` from its own URL, `/fragments-playground/learner-app/<version>/`, and **loads the fragment at that version** from `/static/fragments/learner-app/<version>/`; other fragments at `main` |

So the playground alone shows whatever version the platform serves, not our
change. The image carries both builds, the fragment built as version
`glasshouse` (`FRONT_FRAGMENT_VERSION`), and nginx serves them where the
playground looks:

| Path | Served by |
|---|---|
| `/fragments-playground/learner-app/<any version>/` | the playground (one build serves every version) |
| `/static/fragments/learner-app/glasshouse/` | this build's fragment |
| `/static/…` (other fragments, other versions) | proxied to `UPSTREAM_ORIGIN` |
| `/api/…` | proxied to `UPSTREAM_ORIGIN`, with `Authorization: Bearer <ap_access_token cookie>`, no cookies forwarded either way |
| `/fragments-playground/_signin/`, `/oidc/login` | the sign-in page (below) |
| `/healthz` | 200 |

That gives a before/after for free: `/fragments-playground/learner-app/main/`
shows dev's current `learner-app`, `/fragments-playground/learner-app/glasshouse/`
ours, same page, same backend.

**Sign-in.** The playground's own sign-in (`/oidc/login`) is a feature of the
fragment's Vite dev server (`@constructor/devcert`'s `oidcPlugin`): a PKCE
flow with Keycloak client `web-ui` and `redirect_uri=https://<this host>/oidc/callback`.
A static build has no such server, and `web-ui` will not know our host as a
redirect URI. The image therefore does what the dev server does after
sign-in, with the token pasted by hand: `/fragments-playground/_signin/` takes
an access token of the dev backend (its `ap_access_token` cookie, from
DevTools after signing in there), keeps it as this host's HttpOnly cookie,
and nginx sends it on as Bearer to `/api` only; `/oidc/login` leads there.
Tokens are short-lived: paste again when the API answers 401. A real OIDC
flow needs a redirect URI on `web-ui` (or a client of ours) from the partner
team; that is item 0 of the plan.

## Vendor snapshot

The company never forks Learn on the company's Git host and never reaches the
vendor's Git ([plan](../glasshouse-plan.md), "Decision: Studio does not host
Git"). The vendor publishes a snapshot of Learn into the installation's Git
(the operator's self-managed GitLab, or a GitHub organization) as the
company's repository, its "company main", and the company works there only.

Who does what:

| Who | Does |
|---|---|
| Operator | Runs the installation's Git (Gitea). **The installation Git is connected from the deployment's Secret**: the chart's `backend.installationGit` names it (`url`, `token`, and the site administrator's `username`/`password` or an `admin_token`), and Studio keeps the platform connection "Installation Git" from it at every start, never typed in ([ADR-0087](../adr/0087-an-organization-asks-for-a-git-space-and-studio-provisions-it.md)). Adds the **vendor's** connection at the platform's root (Platform › Connections: `gitlab`, base URL the company's Git host, e.g. `https://gitlab.example.com`, and a read-only token from the partner team on its frontend repository: `read_repository`). Makes nothing per company: **a company asks for a Git space** (Organization › Settings › Connections › Request a Git space), a platform administrator approves it in Admin › Organizations (or the platform approves automatically), and Studio makes the company's private Gitea organization, its service user and token, and the organization-level connection sessions and own builds clone through |
| Platform administrator | Marks the vendor's organization a vendor: Admin › Organizations, the organization's **Vendor** switch, or **Vendor** when creating it (`PUT /studio-organizations/v1/vendor?organization_id=<org>` with `{"vendor": true}`, or the `organization_vendor_set` MCP tool). Only a platform administrator may; a company is no vendor and has no Shared with tab |
| Vendor (the operator, signed in) | Creates an **Existing product** project (New project › Existing product: just a name, a goal and an owner), then, its first next step, connects Learn's repositories in Sources through the vendor organization's Git connections (Learn is several repositories). Shares it from the project's **Shared with** tab: Share with a company publishes a snapshot of one of the project's repositories into a company's repository, the run recording the project; each company's row shows its repository, the newest snapshot and the commit it has, and Publish a snapshot shares the next release. Organization › **Vendor snapshots** › Publish a snapshot (any repository of the organization's connections) and `scripts/glasshouse/publish-snapshot` still work |
| Company | Creates a "Work on vendor code" project on its repository: the source picked through its organization's connection, `vendor_repository` = the partner repository's path, `base_ref` = the snapshot's ref; works on branches; merges `vendor` into `main` on a later release |

What a snapshot is (`POST /studio-vendor-code/v1/snapshots`, the
`vendor_code.snapshot` run of the `studio-vendor-code` gear, kit
`vendor-code`):

- the tree of the vendor's repository at the ref (a branch, a tag or a full
  commit), fetched `--depth 1` through the vendor's connection, pushed as
  **one commit** with no vendor history: subject `Learn <ref> snapshot`,
  trailers `Vendor-Snapshot-Repository`, `Vendor-Snapshot-Ref`,
  `Vendor-Snapshot-Commit`;
- the company's repository is made when it is missing, empty and private
  (GitLab: in the group the path names, nested groups included), and the
  first snapshot is `main`'s first commit;
- a later snapshot goes on `vendor`, over the previous snapshot (never over
  the company's work), so merging `vendor` into `main` brings exactly what the
  vendor changed; a snapshot of a commit the branch already holds is not made
  again;
- the record is the run's result (`GET /studio-tasks/v1/runs/{id}`: source
  repository and commit, ref, target repository, branch, commit) and the
  commit's trailers. Tokens reach git through a one-shot credential helper,
  never a URL, argv or a log line;
- the run is filed under the source's tenant (the vendor's organization), and
  `GET /studio-vendor-code/v1/snapshots?tenant=<org>` lists that
  organization's snapshots, newest first, to whoever reaches it: what
  Organization › Vendor snapshots shows.

```sh
export STUDIO_API=https://studio.example.com/cf   # local stand: http://localhost:8090/cf
export STUDIO_TOKEN_FILE=~/.studio-token                     # the operator's access token
scripts/glasshouse/publish-snapshot \
  --source-connection <vendor connection id> --source <partner repository> --ref <tag or branch> \
  --target-connection <installation Git connection id> --target glasshouse/acme/learn \
  --label Learn --company acme
```

Locally (the docker-compose stand) the same script runs against
`http://localhost:8090/cf`; the backend container needs git (it has it) and a
route to both Gits. In the cluster the backend Pod needs egress to both.
Without access to the company's Git host yet, a GitHub repository as the
source works the same way through a `github` connection.

**The target locally is Gitea.** The installation's Git on the stand is the
Gitea `local-cluster.sh` runs ([run.md](run.md) "Gitea: the company's Git"):
`local-setup.sh` makes the organization's `gitea` connection
"glasshouse (local Gitea)" (`http://glasshouse-gitea:3000`, the token from
`~/.glasshouse-local/gitea.env`) and prints its id. A snapshot into it:

```sh
scripts/glasshouse/publish-snapshot   --source-connection <vendor connection id> --source <partner repository> --ref <tag or branch>   --target-connection "$GITEA_CONNECTION" --target glasshouse/learn   --label Learn --company acme
```

Gitea has no nested groups: the target is `owner/name`, the owner the
organization `glasshouse` (or another the token may create repositories in).
The repository is made empty and private (`POST /api/v1/orgs/{org}/repos`),
the snapshot pushed over http with the token; the company's browser sees it
at `http://127.0.0.1:3300/glasshouse/learn` (sign in as `glasshouse-admin`,
password in `gitea.env`). The "Work on vendor code" project then picks
`glasshouse/learn` through the same connection; its sync reads the files from
the clone (issues and pull requests are not read from Gitea yet).

## GitLab (self-hosted)

What the operator configures for a self-managed GitLab (the vendor's or the
installation's Git):

- **The connection.** Provider `gitlab`, base URL the installation's root
  (`https://gitlab.example.org`, a path prefix kept; `/api/v4` may be typed
  or not), a personal, group or project access token (`glpat-…`). Studio
  sends it as `PRIVATE-TOKEN` to the API and as `oauth2:<token>` to git
  (sessions' credential helper, the Git proxy, own builds' clone). A
  connection is a token, not an OAuth app: `keycloak/GITLAB_SSO.md` is
  signing people in to Studio with GitLab, a separate thing.
- **The address check.** A public name such as `gitlab.example.com` passes as
  it is (HTTPS only). A host on a private network (`gitlab.corp.internal`,
  `10.20.0.5`) is refused unless the deployment allows it: chart value
  `backend.connections.privateHosts: [gitlab.corp.internal]` (env
  `STUDIO_CONNECTOR_PRIVATE_HOSTS`, a comma list, on the stand).
- **The network.** The backend Pod reaches the GitLab (the cluster's egress
  policy); session Pods do too when they clone directly
  (`backend.sessions.networkPolicy.egressCidrs`); build Pods clone it in the
  own build's `prepare` step. A certificate from a private CA is not
  supported yet: there is no extra-CA setting for the backend, sessions or
  build Pods.
- **Repositories.** A project's repository is its full path,
  `group/subgroup/name`; nothing assumes `owner/name`. Builds clone
  `<root>/<path>.git` with the token as `oauth2`'s password; a session's
  push goes through the same credential helper, matched on host and path.
- **Organization-level.** The company's connection must be its
  organization's: an own build refuses a personal one
  (`REPOSITORY_CONNECTION_PERSONAL`).

## The files

`scripts/glasshouse/learn-overlay/deploy/glasshouse/` is what a company
commits into its repository (the vendor snapshot) as `deploy/glasshouse/`:

| File | What |
|---|---|
| `Dockerfile` | `node:24.22.2-bookworm-slim` (`.nvmrc`; engines `>=24.22.2`, engine-strict) + corepack `pnpm@10.30.2`; `pnpm fetch` from the lockfile alone into a BuildKit cache mount (`id=learn-pnpm-store`), then `COPY . .` and `pnpm install --frozen-lockfile --offline`; `RUN_TESTS=1` runs the app's `test:unit`; `pnpm run build` (version `FRAGMENT_VERSION`) and `pnpm run build:playground`; runtime `nginxinc/nginx-unprivileged:1.29-alpine` on 8080, user 101. Args: `APP` (default `learner-app`), `FRAGMENT` (the vite `name` if not `APP`: `instructor-reports` is `learn-instructor-reports`), `FRAGMENT_VERSION` (default `glasshouse`), `RUN_TESTS`. `@constructor/*` from the company's npm mirror as the repo's `.npmrc` says; the optional BuildKit secret `npmrc` (`required=false`) is mounted as `/root/.npmrc` for `pnpm fetch` alone — the install after it is offline and never sees it, and no layer holds it. Studio's own build passes it from the project's configuration secret `NPMRC` (`build_secrets` in `studio/project-build.json`), by hand `--secret id=npmrc,src=…`. Before the runtime stage every `*.map` is deleted and every `sourceMappingURL` comment line stripped (the RUN fails if one is left): [build protection](build-protection.md) refuses an image with source maps |
| `Dockerfile.dockerignore` | `node_modules`, `dist`, `dist-playground`, `.turbo`, `.git` out of the context |
| `nginx/default.conf.template`, `nginx/learn-upstream.inc.template` | the paths above; `UPSTREAM_ORIGIN` (the binding's `upstreamOrigin`, the company's dev backend; the image's default is the placeholder `https://dev.example.com`) resolved at request time through the pod's resolver, so the preview starts even when the backend is unreachable; `autoindex off`, and any `*.map` path is denied (403), this build's and the upstream's |
| `nginx/18-learn-preview.envsh` | the entrypoint's step that reads the fragment and version the image was built as and derives `UPSTREAM_HOST` |
| `nginx/signin.html` | the token form |
| `chart/` | `learn-preview`: Deployment (uid 101, no privilege, `/healthz` probes), Service, and the route on the Studio host, no TLS secret: an Ingress (`ingress.enabled`, default on; `ingress.className` empty = the cluster's default class) and/or an HTTPRoute (`httpRoute.enabled`, `httpRoute.parentRefs`), see [Routing](#routing). The deploy sets `preview.image.repository/tag` (the image's `app` is `preview`, the `ValuesPaths` convention `<app>.image.*`); the binding sets `fragment`, `host`, `upstreamOrigin`. `paths` lists the prefixes routed to the preview on the host: `/fragments-playground`, `/static/fragments`, `/oidc/login` (Exact), and Learn's API prefixes the app uses (`/api/platform`, `/api/lms`, `/api/lms-km`, `/api/lms-storage`, `/api/announcement`, `/api/widgets`, `/api/fragment`), all longer than the portal's `/`, none of them Studio's |
| `studio/project-build.json` | `PUT /studio-environments/v1/project-build` body: `kind: own`, image `preview` → `learn-preview`, `build_args` `APP`, `FRAGMENT_VERSION`, `RUN_TESTS`, `build_secrets` `{"npmrc": "NPMRC"}`, the chart, a 20Gi cache on `cinder-postgres` |
| `studio/bindings.json` | `PUT /studio-environments/v1/bindings` body: profile `dev`, values `fragment`, `host`, `upstreamOrigin` |

In studio-web, for the one-host run:

- `scripts/glasshouse/learn-demo-local`: build and run (below), in the
  Glasshouse session image at `/usr/local/bin/learn-demo-local`
  (kits/ide/theia/Dockerfile, targets `rust` and `glasshouse`).
- `docker-compose.glasshouse.yml` passes `LEARN_DEMO_PUBLIC_HOST`
  (`GLASSHOUSE_PUBLIC_HOST`) and `LEARN_DEMO_PORT` (`GLASSHOUSE_LEARN_PORT`,
  default 8095) into sessions.

## Run it in the cluster

Prerequisites as [demo B](demo-b.md) "What the demo organization
configures": a pinned builder, an organization connection that reads the
company's repository (the [vendor snapshot](#vendor-snapshot) in the
installation's Git), an organization registry connection on the
environment, the bootstrapped deployer (`deploy/k8s/studio-environments/bootstrap.yaml`,
applied again if it was applied before the Gateway routes role, below).

- **Kubernetes 1.30 or newer** on the build cluster: the build Pod sets
  `appArmorProfile` (rootless BuildKit runs AppArmor `Unconfined`), a field
  1.30 added; the bootstrap's admission policy needs 1.30 as well.
- **Where it builds.** The project's `build_on` must be `{"kind":
  "environment"}` (the environment's cluster). When the organization's CI
  is Gitea Actions, a project's build starts from `build_on: ci`, which
  this overlay does not use: set it with `build_setup_configure`
  (`build_on: {kind: environment}`) before the first build.
- **The `NPMRC` secret.** `studio/project-build.json` names the build secret
  `npmrc` → the project's configuration secret `NPMRC`, so the environment
  built in must set it, or the build is refused before it is queued
  (`BUILD_SECRET_NOT_SET`). Its value is a whole npmrc: the mirror's
  `//<mirror host and path>/:_authToken=<token>` line. A mirror that needs
  no token still takes an `NPMRC`: a comment line (`# anonymous`) is
  enough, and the fetch reads anonymously. The value reaches BuildKit as a
  file and never the image, the Job's spec or the log.
- **Egress of the build namespace** (`<slug>-build`; operator checklist,
  the cluster's network policy or firewall):
  - [ ] Docker Hub: `node`, `nginxinc/nginx-unprivileged`, the
    `docker/dockerfile` frontend, `moby/buildkit` (unless the builder is
    mirrored)
  - [ ] `registry.npmjs.org`: corepack fetches pnpm there, and the public
    packages
  - [ ] the company's npm mirror (`@constructor/*`)
  - [ ] the registry the image is pushed to
  - [ ] the Studio host's Gitea (the build clones the repository there)
- **Egress of the runtime namespace:** the preview Pod to the company's dev
  backend (`upstreamOrigin`).

```sh
cp -r <studio-web>/scripts/glasshouse/learn-overlay/deploy <learn fork>/   # commit it on the fork
API=https://studio.example.com/cf
P=<project id>; E=<environment id>; AUTH="Authorization: Bearer $TOKEN"
curl -fsS -X PUT -H "$AUTH" -H 'content-type: application/json' \
  "$API/studio-environments/v1/project-build?project_id=$P" \
  -d @deploy/glasshouse/studio/project-build.json
curl -fsS -X PUT -H "$AUTH" -H 'content-type: application/json' \
  "$API/studio-environments/v1/bindings?project_id=$P" \
  -d @deploy/glasshouse/studio/bindings.json      # environment_id filled in
```

Then, from the IDE session's terminal in the Learn checkout, after the
change: `gear-demo-ship <environment-id>` (it is not gear-specific: push,
`POST /builds`, follow the log, `POST /deployments`, print the hosts), or the
same `curl` calls as demo B "Run it". The preview answers at
`https://<host>/fragments-playground/learner-app/glasshouse/`.

### Routing

The preview shares the Studio host: its `paths` are longer prefixes than
the portal's `/`, so they win, but only on the same entry the host already
goes through. Pick the chart's route by that entry, in the binding's
values:

| The Studio host's entry | Values | What renders |
|---|---|---|
| An ingress controller (an `Ingress` for the host) | `ingress.enabled: true` (default), `ingress.className: ""` (the cluster's default class, or the controller's) | an `Ingress`, `Prefix` paths (`/oidc/login` `Exact`) |
| A Gateway (Gateway API, e.g. Envoy Gateway; an `HTTPRoute` for the host) | `ingress.enabled: false`, `httpRoute.enabled: true`, `httpRoute.parentRefs: [{name: <gateway>, namespace: <its namespace>, sectionName: <listener>}]` | an `HTTPRoute`, `hostnames: [<host>]`, the same paths as `PathPrefix` matches (`/oidc/login` `Exact`) |

Both may be on while moving from one to the other. For the HTTPRoute:

- the deployer's `admin` in the project namespace includes `httproutes`
  only through the bootstrap's `constructor-studio-gateway-routes`
  ClusterRole (aggregated into `admin`): apply the current
  `bootstrap.yaml` on a cluster bootstrapped before it;
- **operator action:** the Gateway listener's `allowedRoutes.namespaces`
  must admit the project namespaces (`from: All`, or `from: Selector` on
  `app.kubernetes.io/managed-by=constructor-studio`); with the default
  `from: Same` the route is not accepted and the paths fall to the portal;
- "Open the product" reads the `studio.constructor.tech/url` annotation
  from the release's Ingresses only: with the HTTPRoute alone the release
  has no address on Releases (the route still serves); open
  `https://<host>/fragments-playground/learner-app/glasshouse/` directly.

## Run it on one host

In a session of the docker-compose stand started with
`docker-compose.glasshouse.yml` (the host's Docker socket in the session),
in the Learn checkout with `deploy/glasshouse/` present:

```sh
learn-demo-local                    # build learner-app, run it on :8095
learn-demo-local --build-only       # pre-warm: fills BuildKit's pnpm store and layers
learn-demo-local --rollback         # the previous container back
learn-demo-local --stop
LEARN_DEMO_RUN_TESTS=1 learn-demo-local   # unit tests inside the build
```

It tags `learn-preview-<app>:<commit>[-dirty]-<time>`, keeps the previous
container as `learn-preview-<app>-prev`, prunes older images, and prints the
URL, dev's version beside it, and the sign-in page. The session image ships
the static Docker CLI without buildx; then the script streams the checkout as
a tar into a `docker:29-cli` container whose buildx drives the same daemon
(`LEARN_DEMO_BUILDX_IMAGE`). Other settings in the script's header
(`LEARN_DEMO_UPSTREAM`, `LEARN_DEMO_VERSION`, `LEARN_DEMO_NPMRC`, …).

## Specs in Studio

Plan item 3. Learn's specifications are CyPilot artifacts, the same kit
Studio's own documents follow, so Studio reads them as written: nothing in
`documentation/architecture` is edited for the demo. Measured offline on a
copy of Learn's documents at the fork's head (2026-12-01; the classifier,
the reference index, requirements and the glossary finder, no model):

| What | What Studio does with Learn's documents |
|---|---|
| Types (Specs tab) | `.cypilot/config/artifacts.toml` is read on every sync: each `[[systems.artifacts]]` entry, the child systems' (`learner`, `instructor`) included, binds its file with the kind it names (`PRD`, `DESIGN`, `DECOMPOSITION`, `FEATURE` → the catalogue key of that name) and is confirmed by `convention`, reason "CyPilot registry (…): FEATURE "Terms CRUD"". All 21 registered documents present are confirmed with no review (the registry also names `features/training-mode-selection.md`, which the repository does not have). Without the registry the root PRD/DESIGN/DECOMPOSITION score high and the features 0.80, but `learner/DESIGN.md` and `instructor/DESIGN.md` only 0.57 (they have none of the root design's sections), so they waited in "Needs review" |
| OpenSpec (legacy) | `openspec/specs/<capability>/spec.md` are features, `changes/<id>/proposal.md`/`design.md` a PRD and a design, `tasks.md` not a spec, and `changes/archive/<id>/` read by the same layout as history: bound and shown, never counted as specs (layout rules). A change's delta specs (`changes/<id>/specs/…/spec.md`) and `explorations/`, `guidelines/cypilot-guide.md` stay "Needs review": nobody declared them, and a person picks or rejects them in one click |
| Requirements (domain model) | 288 labelled definitions (`**ID**: \`cpt-learn-…\``): 21 `fr`, 6 `nfr`, 5 `actor`, 17 `feature`, 56 `flow`, 36 `algo`, 71 `dod`, …, each with its priority, its checkbox (`[x]` done, `[ ]` open) and its basis |
| Flow steps | A numbered CDSL step's trailing ID (`5. [ ] - \`p1\` - … - \`inst-mpp-table-activity-sticky\``) is a defined identifier: a reference to it resolves, one to a step nobody wrote is `reference.dangling`. Steps are not requirements (646 identifiers indexed, 288 of them requirements) |
| Glossary | PRD §1.4 is found as the project's glossary (8 terms: Objective, Activity, Workflow, Term, Grading Scale, …); Glossary → "Move to docs/glossary.md" proposes the file in one pull request |
| Reference findings (no model) | 9 on Learn's text: 5 ADR IDs the DESIGN cites and no ADR defines (`cpt-learn-adr-mfe-architecture`, `-module-structure`, `-api-pattern`, `-ui-consistency`, `-styling`: Learn has no ADRs yet); `cpt-learn-feature-vrlab-user-panel-wrapper`, which the feature spec claims and DECOMPOSITION does not list; three DECOMPOSITION headings linking to feature folders that do not exist (`feature-course-discovery/`, `feature-assessment-management/`, `feature-instructor-config/`). The ID examples in `guidelines/cypilot-guide.md`'s naming table are not findings (a table row that writes the scheme out, `cpt-learn-fr-*`, gives examples) |
| Trace (requirement → code → test) | Learn's code names no `cpt-*` ID (its registry marks every artifact `traceability = "DOCS-ONLY"`), so the trace shows documents only. Say so in the demo rather than show an empty Code column; the agent's change can add the first `@cpt-…` marker |
| Facts, contradictions, open questions | Model-read per document revision on the caller's key: run "Build" on the Domain model tab before the demo (nondeterministic, plan item 3) |
| Spec graph | Set up with scope `--docs-root documentation/architecture --name learn .`: the setup proposes it from `.cypilot/config/artifacts.toml` (the deepest directory holding every registered document, the first system's slug), so the prefilled value is Learn's; `docs` only without a registry |

What to show, in order: the Specs tab (21 documents typed, the reason
naming the registry); a feature, `features/my-progress-page.md`, and its
open step `inst-mpp-table-activity-sticky` (the demo change below); the
Domain model's references: the missing ADRs and the unregistered VRLab
feature, two findings a reviewer believes at once; the glossary from PRD
§1.4; then the spec graph's contradictions if its run finished.

## The IDE session for Learn

The session image is `cf-studio-theia-glasshouse` (also tagged
`cf-studio-theia-rust`), built from the `glasshouse` target of `kits/ide/theia/Dockerfile` (compose: `docker-compose.glasshouse.yml`; CI:
`build-glasshouse-session-image`; cluster: `backend.sessions.image` in
`values-glasshouse.example.yaml`). What it gives a Learn checkout, read off
the repository:

| Learn needs | The session has |
|---|---|
| Node `>=24.22.2`, `engine-strict` (`.nvmrc`) | Node 24.22.2 in `/opt/node24` (nodejs.org tarball, sha256-pinned), first on `PATH` |
| `packageManager: pnpm@10.30.2` | corepack enabled in `/opt/node24/bin`, its cache (`COREPACK_HOME=/opt/corepack`) seeded with pnpm 10.34.10 and writable by the session user: Learn's 10.30.2 is downloaded there on the first `pnpm` in the checkout, without root. The agent's commands, which cannot write `/opt`, get a copy of that cache in their scratch folder (the guard's `COREPACK_HOME`) and fetch the pin there, from `COREPACK_NPM_REGISTRY` when the installation names a mirror. 10.30.2 is not seeded because it bundles tar 7.5.9 and cross-spawn 7.0.6, CRITICAL in the image scan |
| `@constructor/*` from the company's npm mirror (the repo's `.npmrc`) | nothing to do from the company network: the mirror answers anonymously. If it ever needs a token, set `GLASSHOUSE_NPM_TOKEN` and `GLASSHOUSE_NPM_REGISTRY` (the mirror's npm repository, as the `.npmrc` names it) in the session's environment (compose: on the host; Helm: `backend.sessions.extraEnv`); at start `session-entrypoint` writes `//<registry host and path>/:_authToken=<the token>` into `~/.npmrc` (mode 0600; the value, because the Glasshouse guard takes `*TOKEN*` variables out of the agent's commands; without `GLASSHOUSE_NPM_REGISTRY` it names the placeholder `npm-mirror.example.com`). A short-lived, read-only token: the agent's commands can read the file, and the IDE's filters keep its value from the model ([session egress](session-egress.md#an-npm-mirror-for-the-agents-installs)). Never in the image |
| `prepare`: `husky && constructor-cli postinstall`; husky's `pre-commit` / `prepare-commit-msg` call `pnpm` | git hooks run from the IDE's Source Control and from terminals with Node 24 on `PATH` |
| vitest (`test:unit`) | runs on Node 24; Playwright's Chromium (`test:storybook`) is not in the image |
| An agent in the checkout | OpenCode, the only agent in a Glasshouse session ([opencode-only.md](opencode-only.md)); `jq` installed. The repo's `.claude` settings and its `PostToolUse` hook are Claude Code's, which the image does not carry. The checkout is `/workspace/<source>` |
| pnpm store | `/workspace/.pnpm-store` (and metadata cache `/workspace/.pnpm-cache`), written at start into pnpm's global rc (`~/.config/pnpm/rc`) from `GLASSHOUSE_PNPM_STORE_DIR` / `GLASSHOUSE_PNPM_CACHE_DIR`: the same filesystem as the checkouts (pnpm hard-links), and it persists with the workspace |

**Two Nodes.** Theia itself stays on the image's Node 22.23.1: the
`glasshouse` target sets `STUDIO_THEIA_NODE=/usr/local/bin/node`, and
`kits/ide/theia/docker/entrypoint.sh` starts the IDE with that binary instead of
`npm run start` (which would take `node` from `PATH`); Theia's backend and
plugin host follow it (`process.execPath`). Everything the IDE spawns gets
the image's `PATH` unchanged, so terminals, git hooks and OpenCode see Node
24 first. In a terminal: `node -v` → `v24.22.2`,
`pnpm -v` → `10.34.10` outside a project and `10.30.2` in Learn's checkout; `ps -o args= -p $(pgrep -f 'theia.js start' | head -1)`
names `/usr/local/bin/node`.

The Rust toolchain stays in the same image (`glasshouse` is `FROM rust`): one
image serves both tracks, and Node adds tens of MB to a multi-GB image. The
`rust` target alone is still buildable, without Node 24.

Session network: `pnpm install` needs the company's npm mirror and
`registry.npmjs.org` (corepack's other pnpm versions, public packages); on the
cluster that is egress the sessions' network policy must allow. The deploy
does not depend on the session's Node: the build is in Docker. Memory and
time of `pnpm install` + `pnpm --filter @constructor/learner-app test:unit`
are still to be measured (checklist, item 6).

## The demo change

**`cpt-learn-feature-my-progress-page`, M5: the sticky Activity column**
(`documentation/architecture/features/my-progress-page.md`). The spec marks
it open: §1.1 says "the sticky Activity column (M5) is not yet built", §1.5
lists it as a gap, and flow `cpt-learn-flow-my-progress-page-table` step 5,
`inst-mpp-table-activity-sticky` (line 153), is unchecked: "The Activity
column stays visible while the rest scrolls horizontally on narrow
viewports".

- **Where:** `apps/learner-app/src/entries/loggedInEntry/modules/courseOverview/private/MyProgress/MyProgressTable.vue`,
  the `@container my-progress (width < 731px)` block (lines 197–226), which
  already makes the table scroll horizontally. Pin the header's
  `.my-progress-table__activity` and each row's Activity part (the first
  child of `.activity-tree-list-item-content`, styled through `:deep` as the
  block already does) with `position: sticky; inset-inline-start: 0`, an
  opaque `var(--acv-color-surface-primary)` background and a `z-index` above
  the trailing cells; the header's corner cell above both.
- **On screen:** an enrolled, started course → **My progress**; narrow the
  window until the table scrolls sideways (the content area under 731px, the
  side nav counts); scroll right. Before: activity names scroll away and the
  Status/Score/Due columns are nameless. After: the names stay at the left
  edge.
- **The spec follows the code:** tick `inst-mpp-table-activity-sticky`,
  drop the M5 bullet from §1.5 and the "not yet built" clause from §1.1, so
  the findings and the spec graph change with the commit.
- **Tests:** `MyProgressTable.test.ts` sits beside it; jsdom does not lay out
  CSS, so the visible check is the page, the unit run guards the template.

Fallback if no started course is at hand on dev: the not-started empty state
(`inst-mpp-empty-illustration`), visible on any enrolled course not yet
started: `courseOverview.myProgress.emptyState.title`/`.description` in
`apps/learner-app/src/translations/en.json` (lines 487–488) and the ghost in
`MyProgressEmptyState.vue`. Smaller, but a text-only change.

The change is not committed to Learn: the agent makes it in the session.

## In the real shell

The playground shows the fragment alone, with the playground's chrome and
`/api` calls through our proxy. To show it inside the Constructor shell on
the company's dev backend (the end of the SDLC, the week after the demo), one
of:

- **The shell loads our version.** The fragment build is already laid out as
  the platform serves it (`/static/fragments/learner-app/glasshouse/`). The
  shell would need to load `learner-app` at version `glasshouse` from our
  host: the partner team's override mechanism (a version override plus a
  static origin that is ours), and CORS on our side for the shell's origin.
  Their call.
- **`serve:cloud` in the session** (`FRONT_FRAGMENT_CLOUD_SERVE=1 vite`): the
  dev server proxies the real shell from `FRONT_API_ORIGIN` and serves the
  fragment locally, with its OIDC flow. Needs the session's port 8091 in a
  browser over HTTPS on a host `web-ui` accepts as a redirect URI.
- **The platform's own pipeline:** a branch of the Learn repository built by
  their CI (`build-deploy-fragment`) and deployed under a version, opened in
  the shell or its playground on dev. Leaves Studio's build out.

## Verification checklist

Items 1 and 3 ran on one host (836058fe); the rest, the cluster above
all, has not. In order, with what to look for:

1. **Image builds** (a Learn checkout with `deploy/glasshouse/` copied in;
   more than 6 GB free and no `cf-studio-gate-slot` container on this
   machine): `docker buildx build -f deploy/glasshouse/Dockerfile -t
   learn-preview .`. Look for: `pnpm fetch` reaching the npm mirror without a token
   (with one: `--secret id=npmrc,src=<npmrc>`);
   `pnpm install --offline` passing with scripts on (husky off by
   `HUSKY=0`; `constructor-cli postinstall` must not need git or a token,
   otherwise add `--ignore-scripts` and check the build still works);
   `dist/manifest.glasshouse.json` and `dist-playground/index.html` present
   (the RUN fails otherwise); no `*.map` and no `sourceMappingURL` line in
   the image (`docker run --rm learn-preview find /usr/share/nginx/html -name
   '*.map'` prints nothing); the image size.
2. **Times:** cold build (empty BuildKit cache), then touch one `.vue` and
   build again: only `COPY . .` and the build RUN rerun, the install offline.
   Note both, and the peak memory of the build (`docker stats` of the
   BuildKit container or the daemon), to size `backend.builds.resources`.
3. **Runs:** `docker run --rm -p 8095:8080 learn-preview`; `curl -si
   localhost:8095/healthz` → 200; `/` → 302 to the playground;
   `/fragments-playground/learner-app/glasshouse/` → the playground's HTML;
   `/static/fragments/learner-app/glasshouse/manifest.glasshouse.json` →
   JSON; `/static/fragments/learner-app/main/manifest.main.json` → dev's,
   through the proxy; `/api/platform/v1/users/me` → 401 without a token.
4. **Renders** (headless Chrome on the real DOM, as for the portal): the
   playground draws its entry list without console errors; the requests to
   `/api/*` and `/static/*` go to our host and come back 401/200, never a
   CORS error (they are same-origin); with a pasted token, `users/me`,
   tenant settings and permissions answer 200 and an entry (`loggedInEntry`
   → `learnerMain`) mounts. Screenshot. If the API refuses the proxied
   requests (an Origin or CSRF check), that is the first thing to settle
   with the partner team.
5. **Before/after:** `/fragments-playground/learner-app/main/` and
   `/…/glasshouse/` side by side with the demo change made.
6. **IDE loop** (a session of the `glasshouse` image, the Learn checkout
   open): `node -v` is 24.22.2 in a terminal while Theia runs on
   `/usr/local/bin/node` (22); `pnpm install` reaches the npm mirror without a token
   (`constructor-cli postinstall` and husky pass); `pnpm --filter
   @constructor/learner-app test:unit`; a commit from Source Control runs
   husky's hooks; OpenCode in the checkout makes the demo change and runs
   the unit tests. Time and peak
   memory of install and tests, to size the session (plan item 4). With
   `GLASSHOUSE_NPM_TOKEN` set, `~/.npmrc` has the reference line.
7. **One host:** `learn-demo-local` from a session of the glasshouse
   compose stand (the buildx fallback path), `--rollback`, `--stop`.
8. **Cluster:** `helm template deploy/glasshouse/chart --set host=h --set
   preview.image.repository=r` renders the Ingress, and with `--set
   ingress.enabled=false --set httpRoute.enabled=true --set
   'httpRoute.parentRefs[0].name=<gateway>'` the HTTPRoute; `build_on` is
   `environment`, `NPMRC` set, the egress above open; then `POST
   /builds/plan`, a warm-up build (publish passes build protection: no
   `BUILD_IMAGE_CARRIES_SOURCE`), a deploy, and the URL on the Studio host
   (the preview's paths win over the portal's `/`; with the HTTPRoute,
   `kubectl get httproute -n <ns>` shows it `Accepted` by the Gateway).
