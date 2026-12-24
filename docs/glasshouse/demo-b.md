# Glasshouse demo B: a gear changed in the browser, built and deployed by Studio

How to run it, locally (compose stand + kind) or in the cluster, step by
step: [run.md](run.md). This page is the design and the cluster's details.

Demo B runs in our cluster (kube context `webstudio`). The flow:

1. Sign in to the Glasshouse portal (a Studio installation of edition
   `glasshouse`, see [the plan](../glasshouse-plan.md)).
2. Create a project from `constructorfabric/gears-rust` (a fork that carries
   its own Dockerfile and chart, see below).
3. Open the IDE session. An AI agent changes a gear on a branch;
   `make test GEAR=<gear>` in the session terminal.
4. In the terminal: `gear-demo-ship <environment-id>`. A notification asks
   the people at the IDE to allow it; one clicks **Allow**.
5. The script pushes the branch, Studio builds it in a Job in the cluster,
   deploys that build and the script prints the gear's address.
6. Call `https://<host>/api/v1/<gear>/...` from two browsers.

Nothing here was checked on the cluster yet. The delegation (broker, window,
helper) and `gear-demo-ship` are unit-tested against fakes; see "Tested".
Everything is opt-in: Dev and Test render exactly as before.

## What is built

| Piece | Where |
|---|---|
| Session size, workspace claim, extra env (Helm → env → `studio-session`) | `deploy/helm/studio-web/values.yaml` (`backend.sessions.resources`, `.workspace`, `.extraEnv`), `templates/backend/deployment.yaml`, `studio-backend/config/k8s.yaml` |
| Extra env reaches the session container, never a `STUDIO_*` name | `studio-backend/src/studio_session/k8s.rs` (`with_extra_env`), `config.rs` (`k8s_session_extra_env`) |
| The installation's values | `deploy/helm/values-glasshouse.example.yaml` |
| The ship command, run in the session | `scripts/glasshouse/gear-demo-ship` (+ `gear-demo-ship.test.mjs`) |
| A terminal acting as the person, without their token | `kits/ide/theia/studio/src/common/session-delegation-protocol.ts`, `node/session-delegation-broker.ts`, `node/session-delegation-contribution.ts`, `browser/session-delegation-window.ts`, `browser/session-delegation-contribution.ts`; the helper `scripts/glasshouse/studio-session-api` |
| A starting point for the repository's own chart (app `gear`) | `scripts/glasshouse/gear-demo-chart/` |

## Nothing is built in the session

The session builds and tests (`make test`), but what runs in the cluster is
built by Studio, from the pushed branch, the way every project build runs
([ADR-0048](../adr/0048-a-product-ships-as-images-and-a-chart-in-the-organizations-registry.md) §9,
[ADR-0054](../adr/0054-a-project-keeps-environments-of-its-own-on-places-the-organization-opens.md) §7,
`kits/delivery/backend/src/build.rs`). So the session needs no registry
credential, no image tooling and no Kubernetes access
(`automountServiceAccountToken: false` in `studio_session/k8s.rs`), and the
build and deploy are recorded in the project's Builds and Deploys like any
other. `gear-demo-ship`:

1. pushes the current branch to `origin` (the session's git credential
   helper) and waits until `git ls-remote` shows HEAD;
2. asks for a grant (below);
3. `POST /studio-environments/v1/builds?project_id=` with
   `{environment_id, ref: <branch>}` (and `profile`, `product_file` when
   set): a Job in the environment's cluster clones the branch, builds the
   images and publishes them and the chart under the environment's registry;
4. follows `GET /builds/{id}/log` (each step's tail, printed once) until
   `GET /builds/{id}` is `passed` (or stops at `failed` with its step and
   cause);
5. `POST /studio-environments/v1/deployments` with `{environment_id,
   profile, product, build}`: the backend reads the chart and images the
   build published (`service.rs`, `what_build_published`; `BUILD_NOT_PASSED`,
   `BUILD_PUBLISHED_NO_CHART`);
6. polls `GET /deployments/{id}/status` until `deployment.state` is
   `succeeded` and prints `https://<host>/` for each of its `hosts`. A
   protected environment answers `awaiting_approval`: the script stops there.

The project must build **its own** way (ADR-0054 §7, set in the portal's
project build settings, `/studio-environments/v1/project-build`): one image
with app `gear`, the repository's Dockerfile, and a chart folder. The chart
in `scripts/glasshouse/gear-demo-chart/` is that chart's starting point:
copy it into the gears-rust fork, set `gearName` and `host` in its
`values.yaml`. The Dockerfile must produce an image whose entrypoint runs
`cf-gears-example-server --config <config>` with the api-gateway on
`0.0.0.0:8087` and `prefix_path: /api`. **Neither is in gears-rust yet.**

## The person's token stays in their browser

A hosted session holds no person's token: several people share it
([ADR-0030](../adr/0030-a-shared-session-is-many-people-each-as-themselves.md)),
and a Glasshouse session keeps no secrets. The token is only in each
person's browser window (the portal bridge, `StudioApi.token`), refreshed
there. So a terminal command does not get a token; it borrows a window:

- The IDE backend starts a **delegation broker** on loopback and puts
  `STUDIO_SESSION_DELEGATE=http://127.0.0.1:<port>#<secret>` in its own
  environment before any window opens, so every terminal, task and agent
  inherits it (only in a hosted session: `STUDIO_SESSION_TOKEN` set, no
  `STUDIO_DESKTOP_URL`; the desktop has its own token broker).
- `studio-session-api grant <environment>` asks the broker for a grant. The
  broker asks every open window; each shows a notification ("a command in
  this session's terminal asks to build this project in environment … and
  deploy that build there, as <you>, for 30 min") with **Allow** / **Deny**.
  The first person to allow binds the grant to their window; the other
  windows' questions are withdrawn. Nobody answers in 2 minutes: refused.
- `studio-session-api call <grant> METHOD PATH [body]` relays one call. The
  broker checks it against the grant, then **the window makes it** with its
  own token through the same-origin `/studio-api` bridge, and only the
  answer comes back. The window checks it again against what it allowed:
  the IDE backend is reachable by anything in the container, the token is not.
- A grant covers exactly, for this session's project P (its workspace id,
  never the caller's choice) and one environment E:
  `POST /builds?project_id=P` naming E; `GET /builds/{id}` and
  `/builds/{id}/log`; `POST /deployments?project_id=P` naming E and a
  `build`, with no `chart`, `chart_ref`, `images`, `redeploy_of`, `preview`
  or non-install `action`; `GET /deployments/{id}/status`. The query is
  exactly `project_id=P`. Nothing else: no push tokens, no other project,
  environment or gear (`permits` in `session-delegation-protocol.ts`).
- It lasts 30 minutes, ends when its window closes, and `gear-demo-ship`
  revokes it on exit. What the terminal holds is a grant id, worthless for
  anything else.
- Studio records the build and the deployment as the person who allowed
  them.

Limits, stated: anyone in the container can ask (the broker's secret is in
every process's environment, as the session is shared by design); what
stops misuse is a person clicking Allow, and the grant's narrow list. The
window must stay open while the build runs (it makes the calls). In a
shared session the deploy is the approver's, not necessarily the typist's.

`STUDIO_TOKEN` is gone from the ship flow: the earlier draft fell back to
the agent's provider key (`ANTHROPIC_AUTH_TOKEN` under
`STUDIO_LLM_AUTH=bearer`), which is the person's full portal token in a
process environment. Not used any more.

## Tested

- `kits/ide/theia/studio`: `session-delegation-protocol.test.ts` (what a grant
  covers and refuses, paths that could mean something else past a proxy,
  expiry), `session-delegation-broker.test.ts` (first approver wins, others
  withdrawn, nothing relayed outside the grant, expiry/revoke/window close,
  hosted-session only; and `studio-session-api` against the real broker over
  HTTP, wrong secret refused), `session-delegation-window.test.ts` (no token
  → no lending, the window's own re-check, withdrawn questions, revoke,
  expiry). Run with jest in CI; locally they were run under Node 24's
  TypeScript support with a jest stand-in (no `node_modules` on the box).
- `node --test scripts/glasshouse/gear-demo-ship.test.mjs`: a local bare
  remote and a fake broker in front of a fake `studio-environments`: the
  branch reaches the remote, the build log is printed once per line, the
  exact call sequence (build, build status, deployment, deployment status,
  revoke), a failed build deploys nothing, outside a session it calls nothing.
- Not run: the IDE in a browser (the notification, the relay over the
  websocket), any real Studio build or deploy, the cluster.

## Helm values

`deploy/helm/values-glasshouse.example.yaml` is the whole installation, based
on Test. What matters for the demo:

| Value | Glasshouse | Why |
|---|---|---|
| `backend.kits.edition` | `glasshouse` | ADR-0079 §5 |
| `backend.sessions.image.repository` | `…/cf-studio-theia-rust` | the `glasshouse` stage of `kits/ide/theia/Dockerfile` (Rust, and Node 24 for [Learn](learn-demo.md#the-ide-session-for-learn)) |
| `backend.sessions.resources` | requests 4 CPU / 10Gi, limits 8 CPU / 14Gi | a worker node is 8 CPU / ~15.5Gi allocatable |
| `backend.sessions.workspace` | persistent, 50Gi, `cinder-postgres` | Cargo's registry and target dir survive a relaunch |
| `backend.sessions.extraEnv` | `CARGO_HOME=/workspace/.cargo`, `CARGO_TARGET_DIR=/workspace/.target`, `CARGO_BUILD_JOBS=6`, `CARGO_NET_OFFLINE=true` | warm, offline builds; 6 of 8 CPUs leaves the IDE responsive |
| `capacity` | limits 24 CPU / 40Gi, requests 10 CPU / 24Gi, `containerDefaults.max` 8 CPU / 16Gi | one session, one terminating, the platform |

The workspace class is `cinder-postgres`, not the default: the session runs
as uid 1000 and relies on `fsGroup`, which reaches a Cinder claim only when
its class sets `fsType` (#854). `cinder-default` sets none (checked with
`kubectl get sc`) and would mount `/workspace` root-owned and unwritable.
The backend's own claims use the `claimOwner` init container instead; a
session Pod has no such container.

A workspace claim is never deleted with its session (`destroy` keeps it, by
design). Each project that opens an IDE holds 50Gi until someone deletes
`cf-studio-session-<id>-workspace` by hand.

## What a cluster administrator does

The chart's deployer cannot do these (Argo CD project and RBAC limits).

1. **Namespace** `studio-glasshouse` for the installation, with the Postgres
   (CloudNativePG cluster and its `studio-postgres-app` /
   `studio-postgres-bootstrap` secrets), the IdP and app secrets as on Test,
   and DNS + TLS for `studio-glasshouse.cfabric.org` at Traefik.
2. **Session RBAC**: the namespaced Role/RoleBinding over pods, services
   **and persistentvolumeclaims** (create/get/list/watch/delete) for the
   backend's ServiceAccount (`rbac.create: false` as on Dev). With
   `rbac.create: true` the chart's `sessions-rbac.yaml` adds the claims rule
   itself when `workspace.persistent` is on; a Role bootstrapped by hand needs
   it added, or the first launch fails creating the workspace claim.
3. **Quota and LimitRange**: apply the chart's `capacity` block (or let the
   chart do it). The live LimitRange `max` is 4 CPU / 8Gi per container and
   refuses an 8 CPU / 14Gi session until raised.
4. **Kube API egress** for the backend (`kubeApiEgress` stays false; the
   CiliumNetworkPolicy goes into cluster-specific-bundles, as for Dev).
5. **Session egress**, only if the image is not prewarmed: a
   CiliumNetworkPolicy for `cf.studio.session: "1"` Pods with `toFQDNs`
   `crates.io`, `index.crates.io`, `static.crates.io`, `github.com`,
   `codeload.github.com`, plus the registry the demo pushes to and pulls its
   base from (`ghcr.io`, `pkg-containers.githubusercontent.com`,
   `registry-1.docker.io`, `auth.docker.io`, `production.cloudflare.docker.com`,
   or the company's registry). The chart's NetworkPolicy cannot name hosts.
   The session itself pushes only to the git host; the registry is the
   build Job's egress, which Studio's builds already need.
6. **The environment** in the portal (an administrator of the demo
   organization): Environments › add one of kind `kubernetes` on the
   `webstudio` cluster connection, namespace e.g. `studio-web-dev`, a registry
   connection whose registry has a token service (ghcr.io or Harbor), not
   protected, no `promote_from`. Bind it to the project; note its id for
   `gear-demo-ship <id>` (or `STUDIO_ENVIRONMENT_ID`).
7. **The project's build** (a project administrator): build its own way,
   one image (app `gear`, the fork's Dockerfile) and the fork's chart folder
   (`PUT /studio-environments/v1/project-build`, or the portal).

## What the session image needs (for the image owner)

`cf-studio-theia-rust` (the `glasshouse` stage of `kits/ide/theia/Dockerfile`, which is the Rust stage plus Node 24) must carry:

- `git` and `node` (already there);
- `scripts/glasshouse/gear-demo-ship` as `/usr/local/bin/gear-demo-ship` and
  `scripts/glasshouse/studio-session-api` as `/usr/local/bin/studio-session-api`
  (the Dockerfile copies both);
- an IDE built from this tree (the delegation broker and the window's half
  are in the `studio` extension);
- the prewarm: with `CARGO_NET_OFFLINE=true` the first build on an empty
  claim needs the registry in `/workspace/.cargo`. Either the image carries a
  `cargo fetch`ed `CARGO_HOME` that the entrypoint copies onto an empty claim,
  or the prewarm runs once with `CARGO_NET_OFFLINE=false` where egress is open.

`crane` and `helm` are still installed by that stage (the first draft
pushed and packaged from the session); demo B no longer needs them.

## Rehearsal

1. `helm template` with the Glasshouse values and read the session env:
   `STUDIO_SESSION_CPU_LIMIT=8`, `STUDIO_WORKSPACE_PERSISTENT=true`,
   `STUDIO_SESSION_EXTRA_ENV=CARGO_…`.
2. Install, sign in, create the project from gears-rust, open the IDE. Check
   the Pod: `kubectl -n studio-glasshouse get pod -l cf.studio.session=1 -o
   jsonpath='{.items[0].spec.containers[0].resources}'` and that
   `/workspace` is writable (`touch /workspace/x` in the terminal).
3. In the terminal: `cargo --version`, `ls $CARGO_HOME/registry`, then
   `make test GEAR=<gear>` (time it: the second run is the warm one).
4. On a branch with the change committed: `gear-demo-ship <environment-id>`
   (or ask the agent to run it), click **Allow** in the notification, keep
   the window open. It prints the build's log and then the gear's URL.
5. Open `https://studio-glasshouse.cfabric.org/api/v1/<gear>/…` in two
   browsers. The example config has `auth_disabled: true`: the API is open to
   whoever reaches the host. Keep the host private (the chart's ingress is,
   unless `ingress.annotations` make it public).

## Reset

- The release: the portal's deployments list › uninstall, or
  `POST /studio-environments/v1/deployments` with `action: uninstall` and
  `product: gear-demo-<gear>`.
- The images: delete the build's tags under the project's prefix in the registry.
- The session: stop it in the portal; delete its workspace claim
  (`kubectl -n studio-glasshouse delete pvc cf-studio-session-<id>-workspace`)
  for a cold start, keep it for a warm one.

## Build in Kubernetes

The other way to ship the changed gear: the developer pushes the branch from
the IDE, and Studio builds that commit in the cluster and deploys it. No
binary leaves the session, no registry token enters it, and no product
assembly (`gearbox generate`, `product.gdl`) is involved: the project builds
the repository's own Dockerfile and chart (an *own build*, ADR-0054 §7).

### What runs

`POST /studio-environments/v1/builds?project_id=` starts a Job in the
project's build namespace (`<slug>-build`, ADR-0062 §7):

1. `prepare` (the pinned `studio-builder`) clones the repository at the ref
   and names the image `gear-demo` and the chart `gear-demo`; Studio then
   mints a push token for exactly `<project path>/gear-demo` and
   `<project path>/charts/gear-demo`.
2. `cache-owner` (only with a cache) hands the cache claim's mount point to
   uid 1000.
3. `build` runs rootless BuildKit:
   `buildctl-daemonless.sh build --frontend dockerfile.v0 … --opt
   build-arg:GEAR=<gear>` on `deploy/glasshouse/Dockerfile`, pushing
   `<project path>/gear-demo:sha-<commit>`.
4. `publish` packages and pushes `deploy/glasshouse/chart`.

Then `POST /studio-environments/v1/deployments?project_id=` with
`{"environment_id": …, "build": "<build id>"}` installs the chart with the
built image (`gear.image.repository/tag`) and the binding's values
(`gearName`, `host`). The gear answers at `https://<host>/api/v1/<gear>/…`.

### What Studio gained for it (studio-web)

| Piece | Where |
|---|---|
| `build_args` per image, checked (`[A-Z0-9_]` names, one-line values), passed as `--opt build-arg:K=V` | `environments/model.rs` (`OwnImage`, `checked_build_args`), `build.rs` (`build_options_env`, `BUILD_SCRIPT`) |
| `cache` per own build: BuildKit's state on the claim `studio-buildkit-cache`, `cache-owner` init, GC at ¾ of the claim, one build at a time (`flock`) | `model.rs` (`BuildCache`), `build.rs` (`cache_claim_manifest`, `ensure_cache_claim`, `job_manifest`) |
| The `build` container's size from the installation | `build.rs` (`BuildResources`), env `STUDIO_BUILD_{CPU,MEMORY}_{REQUEST,LIMIT}`, Helm `backend.builds.resources` |
| An own build needs no saved product | `service.rs` (`OWN_BUILD_PRODUCT_FILE`) |
| `build_args` and `cache` over REST | `rest.rs` (`OwnImageDto.build_args`, `ProjectBuildDto.cache`) |

None of it is Rust's: build args are any Dockerfile's `ARG`s, and the cache
keeps whatever a Dockerfile mounts with `RUN --mount=type=cache` (a .NET
service's `--mount=type=cache,target=/root/.nuget/packages` before
`dotnet restore`, npm's, Maven's) and every layer, for every image of a
multi-service repository (each image is its own BuildKit run on the same
state, one after another).

Build args and the cache live in the Job the backend writes, not in
`prepare`, so they work with the builder image the installation already
pins; a new backend is enough.

Why a claim and not a registry cache (`--export-cache type=registry`): a
registry cache carries layers only, never the contents of
`RUN --mount=type=cache`, so Cargo would rebuild every crate whose layer
changed, which, with `COPY . .`, is all of them. With BuildKit's state on a
claim, Cargo's registry and `target/` survive between Jobs, and a change to
one gear recompiles that gear and the server. The price: one build per
project at a time (RWO claim, BuildKit's state lock; a second build waits),
and a 60Gi claim per project that nobody deletes but an administrator.

### Files for the project's repository (gears-rust)

`scripts/glasshouse/gears-rust-overlay/` holds what to commit into the
project's fork of `constructorfabric/gears-rust`, at the same paths:

- `deploy/glasshouse/Dockerfile`: `rust:1.98.1-bookworm` (as
  `rust-toolchain.toml` and `deploy/docker/oop-gear.Dockerfile`), `ARG GEAR`,
  builds `cf-gears-example-server` with the features `make run GEAR=$GEAR`
  uses (`--no-default-features --features
  $GEAR,static-tenants,static-authn,static-authz`, plus mini-chat's and
  construct's extras), release as `make build` (`BUILD_PROFILE=dev` builds
  faster; `RELEASE_CODEGEN_UNITS=16` too). `make build GEAR=$GEAR` alone
  builds only the gear's crates, not a server, so the Dockerfile follows
  `make run`. Cargo's registry and `target/` are cache mounts; since every
  build clones afresh, the RUN gives unchanged files an old mtime and changed
  ones (by content hash, kept in `target/`) the current one, so Cargo
  recompiles only what changed. Runtime: `debian:bookworm-slim`,
  `config/quickstart.yaml` with the gateway on `0.0.0.0:8087` under `/api`,
  user 65532, `… --config /app/config.yaml run`.
- `deploy/glasshouse/chart/`: `gear-demo-chart` with the gear and host read
  from the binding's values instead of being written in by a script.
- `deploy/glasshouse/studio/project-build.json`: the body of
  `PUT /studio-environments/v1/project-build?project_id=` (`kind: own`, one
  image `gear` → `gear-demo`, `build_args.GEAR`, the chart, `cache` 60Gi on
  `cinder-postgres`). Kept out of `.cf-studio/`, which belongs to the
  `cf-studio` tool.
- `deploy/glasshouse/studio/bindings.json`: the body of
  `PUT /studio-environments/v1/bindings?project_id=` (profile `dev`, the
  environment's id, values `gearName` and `host`). The PUT replaces all of
  the project's bindings; the profile is the one `POST /builds` uses (the
  bound one when the request names none).

To change the gear, change `GEAR` (project build) and `gearName` (binding)
together.

### What the demo organization configures

What would stop a build before it is queued (`readiness.rs`, README "Before
a build or a deploy is queued"), and what to set so it does not:

| Refusal | Configure |
|---|---|
| `BUILDER_NOT_PINNED` | the installation's `backend.builds.builderImage` = `…/studio-builder@sha256:…` (or the backend image CI baked one into); `STUDIO_BUILDER_ALLOW_TAG=1` only on a stand |
| `REPOSITORY_CONNECTION_PERSONAL` / `…_UNREADABLE` | the project's repository (the gears-rust fork) reached through an **organization** GitHub connection that can read it, not a member's personal one |
| `ENVIRONMENT_HAS_NO_REGISTRY`, `REGISTRY_CONNECTION_PERSONAL`, `REGISTRY_TOKEN_TOO_BROAD` | an organization `registry` connection on the environment, to a registry with a token service (ghcr.io, Harbor), whose token can push but not administer or delete (`write:packages`, not `repo`/`delete:*`), or `allow_broad_registry_token` on the environment |
| `CLUSTER_*`, `NAMESPACE_*` | the environment's `kubernetes` connection is the bootstrapped `studio-environments:deployer` (version 2): it creates `<slug>-build` and `<slug>-<env>` labelled as Studio's and is admin there (PVCs, Jobs, Secrets) |
| `PRODUCT_NOT_SAVED` | none any more for an own build |
| `RELEASE_NOT_PROMOTED`, `awaiting_approval` | an environment without `promote_from`, not protected |

The cluster, checked read-only on `webstudio` (2026-12-01): workers are
3 × 8 CPU / ~15.5Gi; Studio-made namespaces carry no PSA label, LimitRange or
quota, which the `build` container needs (BuildKit runs seccomp and AppArmor
`Unconfined`: the build namespace must stay PSA `privileged`); the only
admission policy, `constructor-studio-environments`, governs namespaces and
role bindings, not PVCs or Pods. `cinder-postgres` sets `fsType: ext4`, so
`fsGroup` reaches it; `cinder-default` does not, which `cache-owner` covers.
Build Pods need egress to crates.io, `static.crates.io`, `index.crates.io`,
github.com (PDFium for `file-parser`), Docker Hub (`rust`, `debian`,
`moby/buildkit`) and the registry: open on `webstudio` today.

The installation's Helm values:

```yaml
backend:
  builds:
    builderImage: "ghcr.io/…/studio-builder@sha256:…"
    resources:
      requests: { cpu: "6", memory: 12Gi }
      limits: { cpu: "8", memory: 14Gi }
```

8 CPU / 14Gi fits one worker only while the session does not hold it too
(the session asks 4 CPU / 10Gi): the build Pod then waits for a node. A
build Pod on the node with the cache claim attached elsewhere waits for the
detach (tens of seconds).

### Run it

```sh
API=https://studio-glasshouse.cfabric.org/cf
P=<project id>; E=<environment id>; AUTH="Authorization: Bearer $TOKEN"
curl -fsS -X PUT -H "$AUTH" -H 'content-type: application/json' \
  "$API/studio-environments/v1/project-build?project_id=$P" \
  -d @deploy/glasshouse/studio/project-build.json
curl -fsS -X PUT -H "$AUTH" -H 'content-type: application/json' \
  "$API/studio-environments/v1/bindings?project_id=$P" \
  -d @deploy/glasshouse/studio/bindings.json      # environment_id filled in
# after `git push origin demo/<gear>` in the IDE:
curl -fsS -X POST -H "$AUTH" -H 'content-type: application/json' \
  "$API/studio-environments/v1/builds?project_id=$P" \
  -d "{\"environment_id\":\"$E\",\"ref\":\"demo/<gear>\"}"   # -> build_id
curl -fsS -H "$AUTH" "$API/studio-environments/v1/builds/<build_id>/log?project_id=$P"
curl -fsS -X POST -H "$AUTH" -H 'content-type: application/json' \
  "$API/studio-environments/v1/deployments?project_id=$P" \
  -d "{\"environment_id\":\"$E\",\"build\":\"<build_id>\"}"
```

`POST /builds/plan` with the same body says what the build would do and the
refusal it would meet, without starting it: run it first.

Expect the first build cold (all of gears-rust's dependencies, release:
tens of minutes on 8 CPU; the Job's deadline is 60 minutes: use
`BUILD_PROFILE=dev` if it does not fit) and later ones to compile the
changed gear, the server and the link only. Run one warm-up build before
the demo.

### Not checked yet

Nothing of this section ran on a cluster: no build Job has run in a
`*-build` namespace on `webstudio`, and the Dockerfile was not built (no
image builds on the authoring host). Checked: the backend's unit tests
(manifest, build args, cache, sizes, validation), the `build` step's shell
script with a stub `buildctl` (each build arg one argument, nothing
expanded), the Dockerfile's mtime step on a scratch tree, the chart with
`helm lint`/`helm template`, and the Helm env with `helm template`. To see
on the first run: rootless BuildKit's snapshotter on an ext4 claim, `flock`
in the `moby/buildkit` rootless image (without it, two concurrent builds of
one project fail instead of waiting), and how long the cold and warm builds
take.

### Private feeds, stages and pod security

Added after the first pass, for any repository (Learn's .NET and Node
services as much as gears-rust):

- **Build secrets.** A Dockerfile that restores from a private feed reads
  the feed's credentials as a BuildKit secret, never an `ARG` (an `ARG`
  stays in the image's history):

  ```dockerfile
  RUN --mount=type=secret,id=npmrc,target=/root/.npmrc npm ci
  RUN --mount=type=secret,id=nuget.config,target=/src/nuget.config dotnet restore
  ```

  The image names each id and the configuration secret it is read from,
  `"build_secrets": {"npmrc": "NPMRC", "nuget.config": "NUGET_CONFIG"}` in
  `project-build.json`, and the environment sets the value once like any
  configuration secret (`PUT /studio-environments/v1/config-secrets/NPMRC
  ?project_id=&environment_id=`, `{"value": "<the whole .npmrc>"}`). A build
  in an environment that does not set it is refused before it is queued
  (`BUILD_SECRET_NOT_SET`). The value goes from credstore into a Secret of
  that build alone in the build namespace, mounted only into the `build`
  container and passed as `--secret id=npmrc,src=…`; it is removed when the
  build is recorded, and no spec, log, payload or API answer holds it.
- **Target.** `"target": "learn-api"` builds one stage of a multi-stage
  Dockerfile (`--opt target=learn-api`): one Dockerfile, an image per
  service, each image its own entry with its own `target`.
- **Pod security.** Studio now makes the build namespace
  `pod-security.kubernetes.io/enforce=privileged` (with
  `studio.constructor.tech/namespace-role=build`); the runtime namespace
  stays unlabelled. A build namespace made before is labelled at the next
  build, which takes `patch` on namespaces: bootstrap version 3. **The
  cluster administrator re-applies `deploy/k8s/studio-environments/bootstrap.yaml`**
  (its policy now also refuses changes to namespaces Studio did not make and
  `privileged` on any but a build namespace). At version 2 the build goes on
  and its progress says the namespace could not be labelled; `webstudio`'s
  default level lets it run either way.

| Piece | Where |
|---|---|
| `target`, `build_secrets` per image, checked (stage names; ids `[A-Za-z0-9._-]`, keys `[A-Z0-9_]`) | `model.rs` (`OwnImage`, `checked_build_secrets`, `is_stage_name`) |
| One `STUDIO_BUILD_OPTS` (`<app> arg|target|secret <value>`) read by `BUILD_SCRIPT` | `build.rs` (`build_options_env`, `BUILD_SCRIPT`) |
| The build-secrets Secret, its mount, its cleanup (also when the start fails) | `build.rs` (`build_secrets_name`, `build_secret_values`, `remove_build_secrets`) |
| `BUILD_SECRET_NOT_SET` before a build is queued | `service.rs` |
| Build namespace labels | `deploy.rs` (`namespace_labels`, `prepare_build_namespace`), `bootstrap.yaml` v3 |
| `target` and `build_secrets` over REST | `rest.rs` (`OwnImageDto`) |

Not run on a cluster either: a secret mount in rootless BuildKit, and the
version-3 policy's CEL on a live API server.
