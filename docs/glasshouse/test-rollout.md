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

## 1. Gitea (independent of the upgrade; can go first)

```sh
bash scripts/glasshouse/test-gitea.sh up --dry-run   # manifests + server-side dry run
bash scripts/glasshouse/test-gitea.sh up             # apply, wait, admin, org `glasshouse`, Secret gitea-admin
bash scripts/glasshouse/test-gitea.sh status
```

- At `https://studio-test.cfabric.org/gitea/` (a path on TEST's host: no DNS
  needed). An nginx sidecar strips `/gitea` (Gitea cannot serve a sub-path
  itself; Traefik here has no Middleware). Until the Ingress exists, that path
  answers 200 with the portal's index.html, so the script checks Gitea's own
  `/api/healthz` body, not the status.
- Small: 110m / 272Mi asked, 1.2 CPU / 1088Mi at most, a 10Gi
  `cinder-postgres` claim (SQLite inside). Fits the LimitRange and the quota.
- The administrator `glasshouse-admin`, its password and Studio's token live
  only in the Secret `studio-test/gitea-admin` (`url, org, username, password,
  token`). Nothing is printed. `up --rotate-token` makes a new token.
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
helm --kube-context webstudio -n studio-test upgrade studio deploy/helm/studio-web \
  --reuse-values \
  -f deploy/helm/editions/glasshouse.yaml -f deploy/helm/editions/glasshouse-test.yaml \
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
2. **Installation Git** (Platform › Connections, root): `gitea`, base URL
   `https://studio-test.cfabric.org/gitea`, the token from `gitea-admin`
   (an operator copies it in the form; do not paste it into chat or files).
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

## 5. Rollback

```sh
helm --kube-context webstudio -n studio-test rollback studio <rev before step 2> --wait
bash scripts/glasshouse/test-gitea.sh down          # keeps Gitea's data and Secret
```

Edition back to `studio` turns the vendor-code kit off; its runs and the
Gitea repositories stay. Organization connections made in step 3 stay in the
database and answer `KIT_NOT_INSTALLED`/driver errors until removed.

## Admin request (cluster-admin only)

1. **Traefik must route Ingresses from Studio-made namespaces.** Today
   `--providers.kubernetesingress.namespaces=studio-dev,studio-test,studio-monitoring,studio-design`:
   add the demo's runtime namespace (e.g. `<slug>-demo`; Studio names it at
   the first deploy), or drop the list (every namespace). Without it the
   deploy succeeds and the app is unreachable.
2. **DNS for the app**: a Cloudflare-proxied record like `studio-test`'s for
   the app host (e.g. `frontx-showcase-test.cfabric.org` -> `188.42.240.112`),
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

[deploy-without-github]: ../../deploy/DEPLOY_STEPS.md
