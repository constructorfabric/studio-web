# Glasshouse demo on TEST: rollout

TEST (`webstudio`, namespace `studio-test`, Helm release `studio`) switches to
edition `glasshouse`, gets Gitea beside it, and builds and deploys
[cfabric/frontx-showcase](https://github.com/cfabric/frontx-showcase) with
Studio's own build. Runbook for the flow itself: [run.md](run.md); the vendor
snapshot: [learn-demo.md](learn-demo.md) "Vendor snapshot".

## What TEST runs now (read 2026-12-02)

- Release `studio` rev **46** (2026-12-01), chart `studio-web-0.1.0`; images
  `ghcr.io/andrejk666/studio-web/*` (backend/frontend
  `sha-cbf7f85f…-nonroot`), pull secret `ghcr-pull`. `spec-graph` (rev 3) and
  `gears-matcher` (rev 1) are separate releases in the same namespace.
- Edition: `STUDIO_EDITION=studio`, `STUDIO_KITS_ENABLED=none`. Sessions off.
- Builds: `STUDIO_BUILDER_IMAGE` = the **backend** image by digest
  (`studio-backend@sha256:9306a993…`; the server stage is a superset of the
  builder stage, so it works, but ADR-0062 wants `studio-builder`, which is
  not published under `ghcr.io/andrejk666` yet), BuildKit
  `moby/buildkit:v0.20.0-rootless`, no `STUDIO_BUILD_*`, so the defaults:
  2 CPU / 4Gi asked, 6 CPU / 10Gi at most.
- `studio-test`: LimitRange (Container) default 1 CPU / 2Gi, defaultRequest
  100m / 128Mi, max 4 CPU / 8Gi; ResourceQuota limits 16 CPU / 32Gi (used
  9.4 / 19Gi), requests 8 CPU / 16Gi (used 2.1 / 4.4Gi), storage 200Gi (used
  80Gi), PVCs 20 (used 5), no LoadBalancer/NodePort. PSA `baseline`.
  NetworkPolicies: default-deny ingress + same namespace + Traefik + metrics
  + CNPG.
- **Where builds and apps run:** not in `studio-test`. Studio's cluster
  connection is the deployer `studio-environments/deployer`
  (ClusterRole `constructor-studio-environments`, **bootstrap-version 2**;
  the repo's file is 3). It makes a build namespace `<slug>-build` (build
  Jobs: `prepare`, BuildKit, `publish`; emptyDirs 40Gi + 20Gi) and a runtime
  namespace per project and environment, labelled
  `app.kubernetes.io/managed-by=constructor-studio`. Such namespaces (today
  `studio-web-dev`, `studio-web-test`, `studioweb-dev`) have **no LimitRange,
  quota or PSA label**: a build is limited only by the worker (8 CPU /
  ~15.5Gi) and by `STUDIO_BUILD_*`. `studio-environments` holds only the
  deployer account.
- **Traefik serves Ingresses only from** `studio-dev, studio-test,
  studio-monitoring, studio-design` (`--providers.kubernetesingress.namespaces`)
  and runs no `kubernetescrd` provider. A deployed app's Ingress in a
  Studio-made namespace is therefore not routed: see the admin request.
- DNS: `studio-test.cfabric.org` via Cloudflare; no `*.cfabric.org` wildcard.

## 0. Before

- Images for the new backend/frontend built and pushed to
  `ghcr.io/andrejk666/studio-web` (tag `sha-<commit>-nonroot`, as TEST's are;
  [deploy-without-github] practice), including the gitea driver and the
  `vendor-code` kit. Optionally `studio-builder` (`docker build --target
  builder -f studio-backend/Dockerfile`), pushed and named by digest.
- Write down the current revision: `helm --kube-context webstudio -n studio-test history studio --max 1`.

## 1. Gitea: with "3. Deploy Infrastructure", once step 2 has run

Studio Delivery, `Deploy existing images`, deployment type
`Infrastructure`, environment `test`, edition `glasshouse`, `infra_tag` the
current `infra-v*`: after Keycloak it installs or upgrades Gitea and keeps
its Secret (docs/deploy/editions.md, "Gitea, with the infrastructure"). It
runs after step 2 (the infrastructure deploy refuses an edition the release
does not run), and again with every infrastructure deploy; each run adopts
the Gitea that is there and changes nothing that is already right.

By hand, with an administrator's context, the same script does the same:

```sh
bash scripts/glasshouse/test-gitea.sh up --dry-run   # manifests + server-side dry run
bash scripts/glasshouse/test-gitea.sh up             # apply, wait, admin, org `glasshouse`, Secret gitea-admin
bash scripts/glasshouse/test-gitea.sh status
```

(`GITEA_ENVIRONMENT=dev` for DEV's namespace and host.) After a hand `up`
that changed the Secret, restart the backend:
`kubectl --context webstudio -n studio-test rollout restart deploy/studio-studio-web-backend`.

- At `https://studio-test.cfabric.org/gitea/` (a path on TEST's host: no DNS
  needed). An nginx sidecar strips `/gitea` (Gitea cannot serve a sub-path
  itself; Traefik here has no Middleware). Until the Ingress exists, that path
  answers 200 with the portal's index.html, so the script checks Gitea's own
  `/api/healthz` body, not the status.
- Small: 110m / 272Mi asked, 1.2 CPU / 1088Mi at most (the init container
  asks no more than the Gitea container), a 10Gi `cinder-postgres` claim
  (SQLite inside). Fits the LimitRange and the quota.
- The administrator `glasshouse-admin`, its password and Studio's token live
  only in the Secret `studio-test/gitea-admin` (`url, org, username, password,
  token`). Nothing is printed. A Secret that is there is kept; the password is
  generated only when it has none, the token only when it has none or Gitea
  refuses it. `up --rotate-token` makes a new token.
- No `kubectl exec` (the deployer may not): Gitea's init container `admin`
  makes the administrator from the Secret, or sets its password to the
  Secret's, before Gitea starts; the token and the organization go through
  Gitea's API at its public address.
- Build Jobs and the backend reach Gitea over the public https address
  (Cloudflare -> Traefik), so no `STUDIO_PLAIN_HTTP_GIT_HOSTS` and no
  NetworkPolicy change: `studio-test` denies ingress from other namespaces.
- `down` keeps the data and the Secret; `down --purge` drops both.

## 2. Upgrade TEST to edition glasshouse

From GitHub Actions: Studio Delivery, `Deploy existing images`, environment
`test`, edition `glasshouse` (the session image first built with
`session_images: studio,glasshouse`); the variables it needs are in
[docs/deploy/editions.md](../deploy/editions.md). By hand:

```sh
# The Test Environment's addresses, exported first (docs/deploy/editions.md):
bash deploy/helm/deploy-time-values.sh test glasshouse > /tmp/deploy-time.yaml
helm --kube-context webstudio -n studio-test upgrade studio deploy/helm/studio-web \
  --reuse-values \
  -f deploy/helm/editions/glasshouse.yaml -f deploy/helm/editions/glasshouse-test.yaml \
  -f /tmp/deploy-time.yaml \
  --set backend.image.tag=sha-<commit>-nonroot \
  --set frontend.image.tag=sha-<commit>-nonroot \
  [--set backend.builds.builderImage=ghcr.io/andrejk666/studio-web/studio-builder@sha256:<digest>] \
  --wait --timeout 15m
```

The overlay changes only `STUDIO_EDITION=glasshouse`,
`STUDIO_KITS_ENABLED=all` and `STUDIO_BUILD_{CPU,MEMORY}_{REQUEST,LIMIT}` =
2 / 6Gi / 4 / 8Gi (checked: `helm template` with TEST's values, with and
without the overlay, differs in exactly those lines). The chart itself may
have moved since rev 46, so before running it compare
`helm get manifest studio` with `helm template studio deploy/helm/studio-web
-f <(helm get values studio -o yaml) -f deploy/helm/editions/glasshouse.yaml
-f deploy/helm/editions/glasshouse-test.yaml` plus the same `--set`s. (The
two files replace the former `values-test-glasshouse.yaml`; they render the
same.)

Check: the backend pod Ready; its env shows the edition; the portal shows
Glasshouse; `GET /cf/studio-vendor-code/...` answers instead of
`KIT_NOT_INSTALLED`.

## 3. Connections (as platform admin / organization admin)

`API=https://studio-test.cfabric.org/cf`.

1. **Vendor's Git** (Platform › Connections, root): `github`, a read-only
   token on `cfabric/frontx-showcase` (the repository is public; the token
   still identifies the reader).
2. **Installation Git**: nothing to type. `editions/glasshouse.yaml`
   enables `backend.installationGit` with the Secret `gitea-admin`, and the
   backend keeps the root connection "Installation Git" from it at every
   start (ADR-0087). Check: Admin › Git spaces no longer says "No installation
   Git is connected" (it does until step 1 has run).
3. **The company's organization** (the demo org): its own
   organization-level `gitea` connection, which own builds clone with:

   ```sh
   STUDIO_API=$API STUDIO_TOKEN_FILE=~/.studio-token ORG_ID=<org id> \
     bash scripts/glasshouse/test-gitea.sh connect     # -> GITEA_CONNECTION=<id>
   ```

4. **Cluster** (organization): `kubernetes`, the deployer's kubeconfig
   (`studio-environments/deployer-token`, from the cluster administrator, the
   cluster's public API address).
5. **Registry** (organization): `registry`, `https://ghcr.io`, a token that
   may push and pull `ghcr.io/<owner>/glasshouse/*` and nothing more.
6. **Environment** `demo`: kind `kubernetes`, connections 4 and 5, registry
   prefix `ghcr.io/<owner>/glasshouse`, strictness `dev`. `POST
   …/environments/<E>/test` lists the deployer's rights; readiness
   `bootstrapped`.

## 4. The demo: frontx-showcase

1. Vendor snapshot into Gitea (the operator, connections 1 and 2):

   ```sh
   STUDIO_API=$API STUDIO_TOKEN_FILE=~/.studio-token \
   scripts/glasshouse/publish-snapshot \
     --source-connection <github conn> --source cfabric/frontx-showcase --ref main \
     --target-connection <root gitea conn> --target glasshouse/frontx-showcase \
     --label "FrontX showcase" --company <org name>
   ```

   Gitea takes `owner/name` only: the target is `glasshouse/frontx-showcase`
   (private, made empty when missing; first snapshot is `main`).
2. In the demo organization: a project on `glasshouse/frontx-showcase`
   through its own Gitea connection (step 3.3), "Work on vendor code" with
   `vendor_repository=cfabric/frontx-showcase`, `base_ref=main`.
3. The project's own build (Releases › Build setup, or `PUT
   /studio-environments/v1/project-build?project_id=<P>`): the repository's
   `Dockerfile`, and the default chart (being added separately).
4. Plan, build, follow, deploy as in [run.md](run.md) "The demo", step 3,
   with `ref` `main`. The build runs in `<slug>-build`, the app in the
   project's runtime namespace.
5. Open the app: needs the admin request items 1 and 2 below.

## 5. Undo, and a failed Services deploy

**Roll forward. Never `helm rollback` across a backend migration.** Every
backend start, and the chart's pre-upgrade Job before it, migrates the gear
databases forward, and an older backend does not start on the newer schema:
it fails with `resource-group unreachable` and crash-loops. A rollback is
safe only to a revision whose backend image is the one running now (a
frontend-only or values-only change).

To leave the glasshouse edition, deploy edition `studio` with the **same or
a newer** backend image (Studio Delivery, `Deploy existing images`, edition
`studio`), and stop Gitea (an infrastructure deploy with edition `studio`
leaves it as it is):

```sh
bash scripts/glasshouse/test-gitea.sh down          # keeps Gitea's data and Secret
```

Edition back to `studio` turns the vendor-code kit off; its runs and the
Gitea repositories stay. Organization connections made in step 3 stay in the
database and answer `KIT_NOT_INSTALLED`/driver errors until removed.

### Failed Services deploy

"3. Deploy Services" rolls back automatically (`--rollback-on-failure`) only
when the revision Helm would return to, the last `deployed` one, runs the
backend image this deploy brings. That is not the same as "the backend keeps
its running image": after a failed backend upgrade the Deployment already
names the new image while the last good revision names the old one. When
Helm was asked to roll back, check `helm history`: a rollback that itself
failed leaves the newest revision `failed`. Otherwise a
failure leaves the release `failed` with whatever pods came up, and the job
summary ("Deploy failed in `studio-test`") lists `helm history`, the pods and
the recent events. Then:

1. Find the cause: `kubectl --context webstudio -n studio-test logs` of the
   failing backend pod or of the migration Job
   (`studio-studio-web-database-bootstrap`), and the events.
2. Fix it and roll forward: deploy a newer image with the fix (`Build,
   publish and deploy`), or the same tag again when the cause was outside the
   image (a Secret, the quota, a node). A `failed` revision does not block
   the next `helm upgrade`.
3. Do not `helm rollback` to the revision before. If one already ran and the
   old backend crash-loops on `resource-group unreachable`, deploy the newer
   backend image again: the databases are already at its schema.

**The manual path used today.** TEST was upgraded by hand (step 2's `helm
upgrade ... --wait`, no `--atomic`), with an administrator's kubeconfig. Keep
it that way: no `--atomic` and no `--rollback-on-failure` on a hand upgrade
that changes the backend image, and recover by upgrading again, as above.

Keycloak is upgraded by "3. Deploy Infrastructure" only. It upgrades the
same release `studio`, so a rollback there returns the backend too: it keeps
`--rollback-on-failure` only when the last deployed revision runs the backend
it keeps and the Keycloak it deploys (`scripts/helm-rollback-is-safe.sh`), as
Services does. After a failed backend upgrade that revision runs the older
backend, and after a new Keycloak image it runs the older Keycloak; both jobs
then leave a failure to be rolled forward. A Keycloak release that migrates
its own database is not downgradable either; read its release notes before a
Keycloak version bump, and see keycloak/README.md, "Upgrading Keycloak".

### Keycloak and the infra-v* image

Keycloak starts `--optimized`, so the build-time options the chart sets
(`KC_DB`, `KC_METRICS_ENABLED`, `KC_EVENT_METRICS_USER_ENABLED`,
`KC_HTTP_RELATIVE_PATH`, ...) must be the ones `keycloak/Dockerfile` built
the image with. A Services deploy keeps the running Keycloak image
(`cf-studio-keycloak:infra-v*`) and applies the new chart; when the chart
moved past the image, Keycloak crash-loops (exit 2, "build time options have
values that differ from what is persisted"). The deploy now checks this
before it changes anything (`scripts/check-keycloak-build-options.sh image`)
and names the infra tag needed: run "3. Deploy Infrastructure" with that tag
first, then the Services deploy. CI holds the chart to the Dockerfile
(`static`, test-deployment-config) and to the image it builds (test-infra).

### The deployer's RBAC

The Glasshouse edition runs IDE sessions with
`backend.sessions.rbac.create: true`, so the chart renders the Role and
RoleBinding `studio-studio-web-sessions`, and `studio-deployer` must be able
to read and update them. An administrator applies, once per namespace,
[deploy/k8s/studio-deployer/sessions-rbac.template.yaml](../../deploy/k8s/studio-deployer/sessions-rbac.template.yaml)
(applied to `studio-test` on 2026-12-16). It names those two objects only,
and grants `create`/`delete` on pods so the deployer holds every rule the
session Role grants: Kubernetes then lets it write that Role without
`escalate` or `bind`. The file says why that is the narrower choice. The
deployer's base Role is
[deployer.template.yaml](../../deploy/k8s/studio-deployer/deployer.template.yaml).
"3. Deploy Infrastructure" as `studio-deployer` also needs
[infra-cnpg.template.yaml](../../deploy/k8s/studio-deployer/infra-cnpg.template.yaml)
(CloudNativePG objects), which is not applied to `studio-test`: an
administrator runs that step there. Its Gitea step needs nothing more than
the base Role (no `pods/exec`); until the job runs on `studio-test`, the
hand `up` of step 1 stands in for it.

## Admin request (cluster-admin only)

1. **Traefik must route Ingresses from Studio-made namespaces.** Today
   `--providers.kubernetesingress.namespaces=studio-dev,studio-test,studio-monitoring,studio-design`:
   add the demo's runtime namespace (e.g. `<slug>-demo`; Studio names it at
   the first deploy), or drop the list (every namespace). Without it the
   deploy succeeds and the app is unreachable.
2. **DNS for the app**: a Cloudflare-proxied record like `studio-test`'s for
   the app host (e.g. `frontx-showcase-test.cfabric.org` -> the Traefik
   LoadBalancer's IP),
   or a wildcard `*.test.cfabric.org` for every preview. Gitea needs none
   (it is a path on `studio-test.cfabric.org`).
3. **Bootstrap v3**: `kubectl apply -f deploy/k8s/studio-environments/bootstrap.yaml`
   (the cluster has v2). v2 still builds; v3 also lets Studio label an
   existing build namespace `privileged` for rootless BuildKit.
4. **Pod Security default**: confirm the API server's default PSA level is
   `privileged` (Studio-made namespaces carry no label; v2 cannot add it to an
   existing one).
5. Optional, faster or bigger builds: TEST's own LimitRange is not what
   limits a build (builds run in `<slug>-build`). For a Rust gear raise
   `STUDIO_BUILD_*` to 6 / 12Gi requests, 8 / 14Gi limits (one build per
   worker). Raising `studio-test`'s max to 8 CPU / 16Gi is needed only if IDE
   sessions should compile (the Rust session image), which this demo does not.

[deploy-without-github]: ../deploy/editions.md#by-hand
