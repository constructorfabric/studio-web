# Deploying studio-web to Kubernetes

The chart and environment values live in this repository so application and
deployment changes can be reviewed together. `.github/workflows/deploy.yml`
deploys backend and frontend services, while
`.github/workflows/deploy-infra.yml` deploys graph PostgreSQL and Keycloak.
Both are manually initiated and gated by GitHub Environments; no separate
infrastructure repository or Argo CD installation is used. The complete tag
and promotion contract is documented in [`PIPELINES.md`](PIPELINES.md).

## Images

Service images are published by the **Build Images** workflow on a `v*` tag:

- `ghcr.io/constructorfabric/studio-web/studio-backend:<tag>`
- `ghcr.io/constructorfabric/studio-web/studio-frontend:<tag>`

Infrastructure images are published only on an `infra-v*` tag:

- `ghcr.io/constructorfabric/studio-web/graph-postgres:<tag>`
- `ghcr.io/constructorfabric/studio-web/cf-studio-keycloak:<tag>`

Both run non-root (backend: `studio` system user; frontend:
nginx-unprivileged, uid 101, port 8080). Chart requires explicit immutable
tags — no `latest`.

## The gears-matcher service

The gears-matcher (ADR-0076, [`kits/gears-matcher/service/`](../kits/gears-matcher/service/README.md)) is a Python service the
backend calls inside the cluster. It is a Helm release of its own, `gears-matcher`, from
[`kits/gears-matcher/chart`](../kits/gears-matcher/chart/values.yaml), built, published and deployed by
`.github/workflows/gears-matcher.yml`, never by Studio Delivery:

```bash
gh workflow run gears-matcher.yml -R constructorfabric/studio-web --ref <branch> -f deploy=dev
gh workflow run gears-matcher.yml -R constructorfabric/studio-web --ref <branch> -f deploy=dev -f image_tag=sha-<40 hex>
```

The first builds the branch, publishes `gears-matcher:sha-<commit>` and deploys it; the second deploys an
image already published. The cluster pulls without credentials, so the `gears-matcher` package must be
public, as Studio's are (a package `GITHUB_TOKEN` creates starts private).

The LiteLLM gateway's address is not kept in the repository. The deploy takes it from the GitHub
Environment's `STUDIO_LITELLM_URL` (a secret of that name, else a variable; the https root, ending in
`/v1`) and sets it as `llm.litellmBaseUrl`, which reaches the service as `LITELLM_BASE_URL` and wins over
the Secret's `litellm_base_url`. Without it the deploy stops at its first step. A hand deploy adds
`--set-string llm.litellmBaseUrl=<the gateway>`.

The fork publishes to its own registry and deploys nothing:

```bash
gh workflow run gears-matcher.yml -R AndrejK666/studio-web --ref main
# then, by hand, with the fork's package and its pull Secret:
helm upgrade gears-matcher kits/gears-matcher/chart -n studio-dev -f kits/gears-matcher/chart/values-dev.yaml \
  --set image.repository=ghcr.io/andrejk666/studio-web/gears-matcher --set-string image.tag=sha-<40 hex> \
  --set 'imagePullSecrets[0].name=ghcr-pull' --set-string llm.litellmBaseUrl=<the gateway>
```

Made by hand once per environment, before the first deploy:

- **The database**, owned by the runtime role (the service creates its table at start):

  ```bash
  kubectl -n studio-dev exec studio-postgres-1 -c postgres --     psql -c 'CREATE DATABASE gears_matcher OWNER studio;'
  ```

  Its pool (3) is counted once in [the connection budget](k8s/cloudnative-pg/README.md).
- **The Secret `studio-gears-matcher`**, one key, `config.toml`, the service's keys:

  ```toml
  shared_secret = "..."          # the bearer token the backend sends to the service

  [llm]                          # the Constructor LLM connector; the key must cover every model the matcher uses
  access_key = "..."
  stand = "..."
  cmodel_id = "..."
  public_connector_id = "..."
  ```

  ```bash
  kubectl -n studio-dev create secret generic studio-gears-matcher --from-file=config.toml
  ```

  A changed Secret is read on the next start: restart the Pod, or bump `config.revision`.

The Gear catalogue is cloned by an init container onto the release's claim and read once at start. On Dev
it is the corpus Studio shows (`backend.gearbox.corpusUrl` and `corpusRef` of the Studio release, a
shallow clone of the branch's tip; `kits/gears-matcher/chart/values-dev.yaml` names the same two, move them
together); on Test, which keeps no corpus, the commits the matcher pins. One replica: a run executes in
the Pod that accepted it, and the reply cache is on a ReadWriteOnce claim kept when the release goes.
`/readyz` says 503 until the run store and the reply cache can be used, so a wrong database or mount
fails the deploy, which rolls back. The per-run call bound (`limits.maxCalls`, 400) is the one cost limit
there is.

## Configuration model

One image, any environment:

- **Backend** starts with `--config config/k8s.yaml`, which resolves every
  environment-specific value from env vars; the chart wires those from
  pre-created Secrets (see `values-dmz.example.yaml` header for the exact
  Secret names/keys).
- **Frontend** serves a static bundle; per-environment values (OIDC issuer,
  client id, links) are injected at container start into `env.js`
  (`window.__STUDIO_ENV__`) — no rebuild per environment.

## Feature flags in cluster v1

- **The installation Git comes from a Secret** (`backend.installationGit`,
  Glasshouse, ADR-0087). With `enabled: true` and `existingSecret` naming a
  Secret in Studio's namespace, the backend reads its keys (`urlKey`,
  `tokenKey`, `usernameKey`, `passwordKey`, `adminTokenKey`, `orgKey`; each
  optional, a missing one left out) and at every start keeps one platform
  connection, "Installation Git", from `url` and `token`. Provisioning an
  organization's Git space needs Gitea's admin API: an `admin_token` with
  `write:admin` is used as it is; otherwise the site administrator's user name
  and password make Studio's own `studio-provisioner` token once (the password
  is never stored). A changed Secret is applied at the next start (a hash of
  its values is compared, never a value). Disabled, nothing is rendered. The
  glasshouse edition turns it on (`editions/glasshouse.yaml`), and "3. Deploy
  Infrastructure" makes its Gitea and the Secret `gitea-admin`
  ([docs/deploy/editions.md](../docs/deploy/editions.md)).

  ```yaml
  backend:
    installationGit:
      enabled: true
      existingSecret: gitea-admin   # keys: url, token, username, password, org
  ```

- **An installation names its own administrators** (`backend.platformAdmins`).
  A platform administrator is a membership of the platform root and nothing
  else (ADR-0018 §3): the token's tenant stopped granting it, so an
  installation that names nobody has no administrator at all, and the identity
  directory's routes answer `403 PLATFORM_ADMIN_REQUIRED` to everyone. The gear
  writes the membership from this list at every start, which is what makes it
  survive a database recreated from scratch.

  The value is Keycloak **subject ids**, comma-separated, and it is
  per-environment because a subject id is — the same person is a different
  subject on each Keycloak. Find one with

  ```bash
  curl -H "Authorization: Bearer $TOKEN"     "https://<host>/auth/admin/realms/studio/users?username=<name>&exact=true"
  ```

  Empty is a legitimate setting and the gear says so at boot rather than
  failing; it is only wrong if somebody expected to administer the place.
- **The Gearbox engine is environment-controlled** (`backend.gearbox.enabled`,
  off by default). On, the backend keeps a checkout of each gear repository in
  an `emptyDir` (`sizeLimit: 2Gi`), or on a `ReadWriteOnce` claim kept across
  restarts with `backend.gearbox.persistence.enabled` (on in the dev example;
  one replica rolled out with `maxSurge: 0`), and serves the gear catalogue an IDE lists when
  its workspace has no gears, product previews, and the corpus clone relay
  (`/studio-product/v1/gearbox/*`, run by the `studio-product` gear; three
  deprecated aliases stay under `/studio-components-catalog/v1/gearbox/`);
  off, those routes answer 503
  (`STUDIO_GEARBOX_WORKDIR is not set`) and Building's catalogue is empty in such a workspace. `corpusUrl`, `corpusRef`
  and `refreshSecs` override the code's defaults. The dev example turns it on
  with `MikeFalcon77/gears-rust` at `feature/gearbox`, the branch that carries
  `gear.gdl` until constructorfabric/gears-rust#4793 merges. The published
  backend image carries the `gearbox` binary at the pin the session image
  uses; it does nothing until this is on.
- **The project checkouts live on the artifact-clones claim**
  (`backend.artifactClone`, a `ReadWriteOnce` claim of 20Gi by default,
  mounted at `STUDIO_ARTIFACT_WORKDIR`). Each project source has one clone on
  the server, `{root}/{project_id}/{dir}`, whole history, fetched only by the
  artifact sync and read by everything else at `refs/studio/synced`; the root
  is `STUDIO_WORKSPACES_ROOT` when `sessions.sharedWorkspaces` is on and this
  claim otherwise (every deployed environment). The claim is handed to uid
  1000 by `claim-owner` in the rollout that creates it
  (`backend.claimOwner`), and while it is mounted the chart refuses
  `backend.rollingUpdate.maxSurge` other than 0: a surged Pod on another node
  cannot attach it. `persistence.enabled: false` puts it back on an emptyDir
  that each restart empties.

  After the release that moved the checkouts here (Dev, Test, in order):

  1. Deploy. On Dev the existing 8Gi claim grows to 20Gi in place
     (`kubectl -n studio-dev get pvc studio-studio-web-artifact-clones`
     shows the new capacity once the resize finishes; `cinder-default`
     allows expansion). On Test the claim is new.
  2. Re-sync every project once (the project's Sources, Re-sync). Each sync
     clones `{project_id}/{dir}` with full history; until then readers fall
     back to the old shallow `{secret_ref}__{owner_repo}` clone where one
     exists, and say "not synced yet" where none does.
  3. Once every project has synced, delete the legacy clones by hand. The
     server never does: a legacy clone is keyed by connection and repository,
     so one project's sync cannot tell whether another still reads it.

     ```bash
     kubectl -n studio-dev exec deploy/studio-studio-web-backend -c backend -- \
       sh -c 'ls -d /var/lib/studio/artifact-clones/*__* && rm -rf /var/lib/studio/artifact-clones/*__*'
     ```
- **IDE sessions are environment-controlled** (`backend.sessions.enabled`).
  Dev enables the Kubernetes Pod driver and launches the immutable
  `cf-studio-theia` image matching the backend SHA. The backend needs a
  namespace-only Role for session Pods/Services. A cluster-admin chart install
  can create it with `backend.sessions.rbac.create=true`; restricted GitHub
  deployers must set that value to `false` and have an administrator bootstrap
  the Role and RoleBinding once (example below). Keep backend autoscaling
  disabled until the in-memory session registry is replaced by shared storage.
  Dev leaves session egress unrestricted so arbitrary Git sources can clone;
  controlled environments should enable the policy and list approved CIDRs.

  ```bash
  helm template studio deploy/helm/studio-web \
    --namespace studio-dev \
    --show-only templates/backend/sessions-rbac.yaml \
    --set backend.sessions.enabled=true \
    --set backend.sessions.rbac.create=true \
    --set backend.autoscaling.enabled=false \
  | kubectl --kubeconfig /path/to/admin.kubeconfig apply -f -
  ```

  Repeat with the target namespace for test/prod. Do not grant the application
  deployer general access to Roles or RoleBindings. Where the values keep
  `backend.sessions.rbac.create: true` under the restricted deployer (the
  Glasshouse edition on TEST), grant it the two session objects by name
  instead: `deploy/k8s/studio-deployer/sessions-rbac.template.yaml`, which
  explains why that needs no `escalate` or `bind`.
- **Namespace capacity is off until an administrator opens it**
  (`capacity.enabled`). The chart renders the namespace's `ResourceQuota` and
  `LimitRange` so the ceiling is reviewed like any other number, but the
  `studio-deployer` ServiceAccount the workflows run as cannot write either, and
  must not be able to grant itself the right. With it on, every deploy to that
  namespace stops at the server-side dry-run:

  ```text
  Error from server (Forbidden): resourcequotas "studio-dev" is forbidden:
  User "system:serviceaccount:studio-dev:studio-deployer" cannot patch
  resource "resourcequotas" in API group "" in the namespace "studio-dev"
  ```

  It stops safely — the dry-run precedes `helm upgrade`, so nothing is
  half-applied — but nothing deploys either. Same shape as the session Role
  above: an administrator grants it once, then the flag goes on.

  ```bash
  kubectl --kubeconfig /path/to/admin.kubeconfig apply -f - <<'YAML'
  apiVersion: rbac.authorization.k8s.io/v1
  kind: Role
  metadata:
    name: studio-deployer-capacity
    namespace: studio-dev
  rules:
    - apiGroups: [""]
      resources: ["resourcequotas", "limitranges"]
      # No `delete`: the chart only ever creates or updates these, and a
      # deployer that can delete a quota can lift its own ceiling.
      verbs: ["get", "list", "create", "patch", "update"]
  ---
  apiVersion: rbac.authorization.k8s.io/v1
  kind: RoleBinding
  metadata:
    name: studio-deployer-capacity
    namespace: studio-dev
  roleRef:
    apiGroup: rbac.authorization.k8s.io
    kind: Role
    name: studio-deployer-capacity
  subjects:
    - kind: ServiceAccount
      name: studio-deployer
      namespace: studio-dev
  YAML
  ```

  Then set `capacity.enabled: true` for that environment in the same change, so
  the flag and the permission it needs are reviewed together. Until then the
  hand-applied quota stays in force — the ceiling exists, git just does not
  describe it yet.
- **Kit gears beside Studio are off** (`backend.kitGears`, ADR-0077,
  studio-kits §3.23 step 2). On, the backend starts with `--overlay
  kit-gears` (`studio-backend/config/overlays/kit-gears.yaml`; the image is
  the same): its directory listens on `grpcPort` (50051) on the Pod and the
  backend Service, takes registrations only with a `kube` platform-plane
  token whose ServiceAccount is the gear's own name, from Studio's namespace
  or `namespace` (default `<release namespace>-kits`), and the gateway
  proxies the kit gears' routes. `audience` (default `<release
  namespace>-platform-plane`) is the audience of every platform-plane token:
  the chart projects one into the backend for its own calls, and a kit
  gear's chart projects one of the same audience. The directory lives in
  the backend's memory, so the chart refuses a second replica or an
  autoscaler while this is on. `GET /cf/studio-kits/v1/kit-gears` (MCP
  `kit_gears`, platform administrators) answers whether it is on and which
  kit gears are registered.

  The backend checks a peer's token with a TokenReview, which needs the
  ClusterRole `system:auth-delegator` bound to its ServiceAccount. The
  restricted deployer cannot bind a ClusterRole; an administrator applies
  the binding once per namespace:

  ```bash
  helm template studio deploy/helm/studio-web \
    --namespace <namespace> \
    --show-only templates/backend/kit-gears-rbac.yaml \
    --set backend.kitGears.enabled=true \
    --set backend.kitGears.tokenReview.createBinding=true \
    --set backend.autoscaling.enabled=false --set backend.replicas=1 \
  | kubectl --kubeconfig /path/to/admin.kubeconfig apply -f -
  ```

  No environment turns it on yet. Before one does (step 7), the backend
  image needs the platform's `k8s-auth` feature (without it the backend
  refuses to start with the overlay), the kits' namespace and a
  NetworkPolicy that lets it reach `grpcPort`, and the deployer's rights in
  that namespace.
- **User invites are optional**: set `backend.idpAdmin.baseUrl` +
  `idp_admin_secret` to enable the Keycloak Admin provisioning plugin;
  without them the plugin self-deprioritizes.

## Rollout, restart, and the outage window

**A backend deploy is an outage.** Every environment runs one backend replica
with `maxUnavailable: 1, maxSurge: 0`, so the old pod stops before the new one
starts and the API is unavailable for as long as a boot takes. This is written
down rather than fixed because both ways out are closed today:

- a second replica is refused by the chart while `backend.sessions.enabled` is
  true, and
- `studio-events` fans out in-process, so two replicas would each serve half
  the subscribers their own half of the events.

Where neither applies, the chart still allows **at most 2 backend
replicas**: one replica opens up to 68 PostgreSQL connections against
`max_connections: 160` ([the connection budget](k8s/cloudnative-pg/README.md)),
so a third does not fit. `backend.autoscaling.maxReplicas` is 2 by default,
and the chart refuses to render above 2, by autoscaler or by
`backend.replicas`.

Surge is not the missing piece either: `maxSurge: 1` needs a second backend's
worth of CPU and memory free on a stand that already runs at quota with IDE
sessions active, and it would still be refused by the replica guard.

What the chart does instead is make the window short and side-effect free:

| Setting | Default | What it prevents |
|---|---|---|
| `backend.startupBudgetSeconds` | 300 | A liveness probe killing the pod during boot. It migrates fourteen gear databases and may load an embedding model; the startup probe gives that its own budget, and liveness only begins after it passes. Before this, a slow boot looked like a crash loop. |
| `backend.preStopDrainSeconds` | 10 | 502s during the rollout. Endpoint removal and container shutdown are concurrent in Kubernetes, so without a pause the process starts stopping while kube-proxy still routes to it. |
| `backend.terminationGracePeriodSeconds` | 60 | In-flight requests being SIGKILLed. It deliberately does **not** cover the long-lived streams (SSE, the IDE WebSocket) — those run for minutes to an hour and waiting for them would mean never rolling. They are cut, and the portal reconnects with `?after_seq=`. |

The chart refuses to render if the drain does not fit inside the grace period,
and `studio-delivery.yml` asserts that refusal.

**The portal is not an outage.** `frontend.replicas: 2` in the environment
values, with the same `maxUnavailable: 1, maxSurge: 0`, rolls one pod at a time
with the other serving — zero downtime, no surge capacity, 50m/64Mi for the
second pod.

**PodDisruptionBudgets render only above one replica**, for backend, frontend
and Keycloak alike. At one replica the choice is between a budget
that permits the eviction, which protects nothing, and one that forbids it,
which blocks node drains and cluster upgrades on an operator. Neither is
availability, and an object in the cluster that looks like a guarantee while
being neither is worse than the gap being legible in `values.yaml`. So today
only the frontend budget exists in a deployed environment — which is also an
accurate statement of where redundancy exists.

## Which build a stand runs

Each part says which build it is, so a bug report — or a look at a stand —
answers "which build is this?" without access to the cluster:

- **The portal** serves `/version.json` (`commit`, `source_ref`, `built_at`),
  written into the frontend image from the build arguments
  `STUDIO_BUILD_COMMIT`, `STUDIO_BUILD_REF` and `STUDIO_BUILD_TIME`, and served
  with `Cache-Control: no-cache`.
- **The backend** answers `GET /cf/studio-assembly/v1/versions` to any
  signed-in person: its commit, ref, build time and version; the chart's name,
  version, appVersion and the release revision; the edition and the kits it
  runs with their `kit.json` versions; every image by repository and tag —
  backend, frontend, the IDE session image, Keycloak — never with its registry
  host; and the platform release's pins (gears-rust commit, toolkit and gearbox
  versions), compiled in from `platform-release.toml`. The MCP tool
  `studio_versions` returns the same.
- **The chart** writes what it deployed to the ConfigMap `<release>-deployed`,
  mounted into the backend at `/etc/studio/deployed` and named by
  `STUDIO_DEPLOYED_FILE`. It is a file and not environment variables so that a
  portal-only or Keycloak-only deploy does not change the backend's pod
  template — that would restart the backend, an outage (see
  [Rollout, restart, and the outage window](#rollout-restart-and-the-outage-window)). The
  backend reads the file on each request, so the answer follows a deploy
  within about a minute.
- **The images** carry the OCI label `org.opencontainers.image.revision`.

The portal's user menu opens **About this Studio**, which shows all of it, warns
when the portal and the backend were built from different commits (expected
after a delivery that rebuilt only one of them), and copies it as plain text.

An image built outside this repository's workflows says nothing unless its
build passes the same three values: `STUDIO_BUILD_COMMIT` (full SHA),
`STUDIO_BUILD_REF` (branch or tag) and `STUDIO_BUILD_TIME` (RFC 3339) as
build arguments of `studio-frontend/Dockerfile` and
`studio-backend/Dockerfile.src` (or as the environment of `cargo build` for a
prebuilt binary), and `--label org.opencontainers.image.revision=<commit>` for
the other images.

## Install

```bash
helm upgrade --install studio-web deploy/helm/studio-web \
  -n studio --create-namespace \
  -f values-dmz.yaml
```

Prerequisites: the Secrets from `values-dmz.example.yaml`, an OIDC realm
(issuer must serve real TLS), and a `studio-postgres-bootstrap` Secret. CNPG
uses that Secret for its `studio_bootstrap` managed role; the role has only
`LOGIN`, `CREATEDB`, and membership in `studio`, so it can create a missing
database owned by the application role without giving `CREATEDB` to the
runtime backend. The Secret must contain `host`, `port`, `username`,
`password`, and `dbname` (normally `postgres`). The Job runs before every
install and upgrade: it discovers PostgreSQL databases from the effective
`gears.*.database` config, creates only missing databases, then runs forward
migrations. It never drops or alters existing databases or data.

## Gateway API

On a cluster whose entry point is a Gateway rather than an ingress controller,
the chart renders Gateway API `HTTPRoute`s (`gateway.networking.k8s.io/v1`)
that route exactly what the Ingresses route. Both are off by default:

```yaml
httpRoute:
  enabled: true
  parentRefs:                      # required: the listener the routes attach to
    - name: example-gateway
      namespace: envoy-gateway-system
      sectionName: https
  annotations: {}
  timeouts: {}                     # e.g. { request: "0s" }, on every rule
keycloak:
  httpRoute:
    enabled: true                  # parentRefs empty: httpRoute.parentRefs
```

| Route | Hostnames | Rules, in order (all `PathPrefix`) |
|---|---|---|
| `<release>` | `global.hostname`, then each `global.customDomains` | `/api/file-storage-data` → backend `file-storage` (when `backend.fileStorage.enabled`); `researchEmulator.path` → research emulator (when `researchEmulator.enabled`); `/cf` → backend; `/` → frontend |
| `<release>-keycloak` | `keycloak.hostname` | `keycloak.relativePath` → Keycloak (when `keycloak.enabled` and a hostname) |

The Ingresses and the routes render from the same helpers
(`studio-web.portalRoutes`, `studio-web.keycloakRoutes` in `_helpers.tpl`), and
`scripts/check-chart-routes.sh` (CI, `test-deployment-config`) compares them
host by host and path by path, both ways of every optional path and every
environment's values. The chart refuses to render a route without
`parentRefs`, and the portal's without a hostname (it would take every host of
its listener).

**Moving a release.** The Ingress (`ingress.enabled`) and the route
(`httpRoute.enabled`) may be on together: each controller serves its own, and
DNS decides which gets the traffic. Afterwards turn off `ingress.enabled` and
`keycloak.ingress.enabled`; the first does not reach Keycloak's Ingress.

**What the gateway side owns.** TLS terminates at the listener named by
`sectionName`, so the routes have no `tls` and `ingress.tls`,
`keycloak.ingress.tls` and a `cert-manager.io/cluster-issuer` annotation have
no route counterpart: the certificate belongs to the Gateway's listener. The
listener's `allowedRoutes` must admit the release's namespace, and a namespace
that denies ingress by default must admit the gateway's proxy Pods. What an
Ingress sets by annotation and an `HTTPRoute` cannot express is gateway policy
(with Envoy Gateway: `ClientTrafficPolicy`, `BackendTrafficPolicy`,
`SecurityPolicy`); the chart renders none of these:

| On the Ingress | What Studio needs | On a Gateway |
|---|---|---|
| read and send timeouts (ingress-nginx `proxy-read-timeout`, `proxy-send-timeout`) | the events stream (`/cf/studio-events/v1/stream`, SSE) and the IDE's WebSocket stay open while a tab is; the frontend's own nginx allows them 3600 s idle | a bound on a request's total time is `httpRoute.timeouts.request` (`"0s"`: none); idle and stream-idle timeouts are policy, and must allow a quiet stream that long |
| buffering (`proxy-buffering: "off"`) | SSE frames go out as they are written | policy, only if the gateway buffers responses at all |
| body size (`proxy-body-size`) | `/cf` takes 64 MiB bodies (the frontend's own limit, spec analysis submits); `/api/file-storage-data` takes file uploads | policy, only if the gateway limits or buffers request bodies |
| WebSocket upgrade (ingress-nginx: no annotation needed) | the IDE behind `/` and `/cf` | the gateway must accept `Upgrade: websocket` |
| basic auth of a public exposure (an environment's own override) | as the environment wants it | policy |

## GitHub deployment

All routine dev and test deployments are performed only by the GitHub Actions
**Deploy Services** and **Deploy Infra** workflows. Direct local `helm` or
`kubectl` mutations are reserved for documented break-glass recovery; after
recovery, reconcile the same state through GitHub so the deployment history
remains authoritative.

Create GitHub Environments named `dev` and `test`. In each Environment add a
secret named `KUBE_CONFIG_B64` containing the base64-encoded kubeconfig for
that namespace's `studio-deployer` ServiceAccount. Never use the administrator
kubeconfig. Add required reviewers when repository access is hardened.

Run **Deploy Services** from `main` and select `backend`, `frontend`, or `all`.

**One frontend on both hosts (2026-11-27).** The chart has one frontend
Deployment, `<release>-frontend`, and the main ingress routes the environment's
host and every `global.customDomains` host (Dev and Test list their `-poc`
host there) to it. The prototype's Deployment, Service and ingress
(`<release>-frontend-prototype`) are gone from the chart, so the first upgrade
deletes them and updates `<release>-frontend` in place to the
`studio-frontend` image built from the renamed tree. That first deploy must
carry the frontend (`all` or `frontend`, a snapshot built after the rename):
keeping the running tag would leave the retired FrontX image on both hosts,
and the workflow refuses it, and any infrastructure deploy, while
`<release>-frontend-prototype` still exists. A `studio-frontend:sha-<commit>`
of an earlier commit is the FrontX portal, not this one.
A full `sha-<commit>` snapshot built from any internal branch may be deployed
only to `dev`. A versioned `v*` release tag pointing to a commit on `main` may
be deployed to `dev` or `test`. Run **Deploy Infra** only with a published
`infra-v*` release. Production will be added only after its namespace and
values exist. The workflows:

1. enforce the snapshot-to-dev and release-to-environment promotion policy and reject cluster-admin credentials;
2. verify the selected images and required namespace Secrets;
3. lint and server-side dry-run the rendered changes;
4. perform a Helm upgrade and wait for readiness; either rolls back
   automatically only when the last deployed revision runs the backend image
   being deployed (a new backend may have migrated the databases, and an older
   one does not start on them: roll forward, docs/glasshouse/test-rollout.md
   "Failed Services deploy");
5. verify deployed image tags, PostgreSQL health where applicable, HTTPS health
   and the environment OIDC issuer.
