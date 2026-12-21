# Request to the cluster administrator: a Glasshouse installation on `webstudio`

**What:** a second Studio installation (edition `glasshouse`) in its own
namespace on the `webstudio` cluster, next to `studio-dev` and `studio-test`.
People sign in, open the IDE, change a gear of `constructorfabric/gears-rust`,
push a branch; Studio builds the gear in a build Job (prepare, rootless
BuildKit, publish) in the project's build namespace and deploys it
([demo-b.md](demo-b.md)).

**How we install:** `scripts/glasshouse/install.sh` (Helm,
`deploy/helm/values-glasshouse.example.yaml` + overrides). Without `--apply` it
only reads the cluster and prints which of the items below are still missing,
so you can run it to check your work:

```sh
bash scripts/glasshouse/install.sh --context webstudio \
  --image-prefix ghcr.io/andrejk666/studio-web --tag sha-<commit> \
  --keycloak-tag infra-v0.1.5 -f scripts/glasshouse/install-overrides.example.yaml \
  --build-namespace gears-rust-build
```

What we found on the cluster (read-only, 2026-12-01): 3 workers with 8 CPU /
~15.5Gi allocatable and ~89Gi ephemeral storage each; no Kyverno or Gatekeeper
(the only admission policies are the ValidatingAdmissionPolicies
`constructor-studio-environments` and the Gateway API one); Dev and Test pull
straight from `ghcr.io/andrejk666/*`; TLS for `*.cfabric.org` ends at
Cloudflare in front of the cluster's Traefik LoadBalancer; the
namespaces Studio makes (`studio-web-dev`, `studio-web-test`, `studioweb-dev`)
have no LimitRange, quota or pod-security label.

---

## 1. Namespace `studio-glasshouse`

```yaml
apiVersion: v1
kind: Namespace
metadata:
  name: studio-glasshouse
  labels:
    app.kubernetes.io/part-of: studio-web
    environment: glasshouse
    pod-security.kubernetes.io/enforce: baseline
    pod-security.kubernetes.io/audit: restricted
    pod-security.kubernetes.io/warn: restricted
```

Plus the five NetworkPolicies `studio-test` has, with the namespace changed:
`default-deny-ingress`, `allow-same-namespace`, `allow-from-traefik`
(namespace `traefik`, pods `app.kubernetes.io/name=traefik`),
`allow-metrics-scrape` (namespace `studio-monitoring`, port `metrics`),
`allow-cnpg-operator` (namespace `cnpg-system`, port 8000 to
`cnpg.io/cluster=studio-postgres`).

**Why:** the installation must not share a namespace with Test. Two Studio
backends in one namespace adopt each other's IDE session Pods (the session
driver lists every Pod labelled `cf.studio.session=1`), and the chart's
LimitRange and ResourceQuota are named after the namespace, so a second
release cannot own them. Same labels and policies as Test, so it behaves the
same way.

## 2. LimitRange and ResourceQuota

Let the chart own them (`capacity.enabled: true`), as in `studio-test`. Please
give the deployer the same Role as `studio-deployer-capacity` in `studio-test`
(create/get/patch/update `limitranges` and `resourcequotas` in
`studio-glasshouse`). Values the chart applies:

| Object | Value |
|---|---|
| LimitRange (Container) | default 1 CPU / 2Gi, defaultRequest 100m / 128Mi, **max 4 CPU / 8Gi** |
| ResourceQuota | limits 16 CPU / 24Gi, requests 6 CPU / 12Gi, storage 100Gi, pods 50, services 20, PVCs 10, no LoadBalancer/NodePort |

**Why:** the IDE session stays at its normal size (2 CPU / 2Gi): the gear is
compiled in the build Job (§7), not in the IDE. The numbers fit the platform
(backend 2 CPU / 4Gi, frontend, Keycloak, Postgres) plus four sessions.

*Only if we go back to compiling inside the IDE (image
`cf-studio-theia-rust`):* max 8 CPU / 16Gi, quota limits 24 CPU / 40Gi,
requests 10 CPU / 24Gi, storage 200Gi. A session then asks 4 CPU / 10Gi and
may use 8 CPU / 14Gi -- half a worker node reserved, all of it at peak.

## 3. DNS and TLS: `studio-glasshouse.cfabric.org`

A record for `studio-glasshouse.cfabric.org` exactly like
`studio-test.cfabric.org`: Cloudflare-proxied, origin the cluster's Traefik
LoadBalancer, same SSL mode. Today the name does not resolve; there is no
`*.cfabric.org` wildcard.

**Why:** the chart serves the portal and Keycloak (`/auth`) on one host; the
OIDC issuer and redirect URIs are built from it. The Ingress has no `tls:`
block, like Test's: TLS is Cloudflare's. The demo gear is reached on the same
host (`/api/v1/<gear>`), so no second name is needed. If previews
([ADR-0055](../adr/0055-a-build-is-previewed-in-a-namespace-of-its-own-that-expires.md))
are wanted later: a wildcard `*.glasshouse.cfabric.org` the same way.

## 4. RBAC for IDE sessions

In `studio-glasshouse`, for the backend's ServiceAccount
`studio-studio-web` (or allow the chart to create it with
`backend.sessions.rbac.create: true`):

```yaml
apiVersion: rbac.authorization.k8s.io/v1
kind: Role
metadata: { name: studio-studio-web-sessions, namespace: studio-glasshouse }
rules:
  - apiGroups: [""]
    resources: ["pods", "services", "persistentvolumeclaims"]
    verbs: ["create", "get", "list", "watch", "delete"]
---
apiVersion: rbac.authorization.k8s.io/v1
kind: RoleBinding
metadata: { name: studio-studio-web-sessions, namespace: studio-glasshouse }
roleRef: { apiGroup: rbac.authorization.k8s.io, kind: Role, name: studio-studio-web-sessions }
subjects:
  - { kind: ServiceAccount, name: studio-studio-web, namespace: studio-glasshouse }
```

And for the deployer: the Role `studio-deployer` as in `studio-test`.

**Why:** the backend starts one Pod + Service per IDE session and, with a
persistent workspace, a claim per workspace (`cinder-postgres`, because only a
class with `fsType` lets `fsGroup` hand the claim to uid 1000). Without the
claims rule the first IDE launch fails.

## 5. PostgreSQL (CloudNativePG)

`deploy/k8s/cloudnative-pg/test-cluster.template.yaml` with
`namespace: studio-glasshouse` and `instances: 1` (a demo): Cluster
`studio-postgres` (PostgreSQL 19 graph image, `max_connections: 160`, 20Gi
`cinder-postgres`, 500m / 1Gi requests, 2 CPU / 4Gi limits), managed roles
`studio_bootstrap` (CREATEDB) and `keycloak`, Database `keycloak`. Before it,
the two password Secrets the roles name:

| Secret | Type / keys | Made by |
|---|---|---|
| `studio-postgres-app` | host, port, username, password, dbname | CNPG (initdb owner `studio`) |
| `studio-postgres-bootstrap` | host, port, username, password, dbname | you (`studio_bootstrap`) |
| `keycloak-postgres-app` | basic-auth + host, port, dbname | you (`keycloak`) |

**Why:** the installation's data stays its own; the bootstrap Job creates the
per-gear databases with `studio_bootstrap`, never with the runtime role.

## 6. Application and identity Secrets

| Secret | Keys |
|---|---|
| `studio-web-app` | `fs_signing_key`, `fs_finalize_secret`, `llm_api_key` (may be empty); optional: `credstore_key`, `s2s_client_secret`, `idp_admin_secret`, `github_token`, `gears_matcher_secret`, `spec_graph_secret` |
| `studio-web-idp` | `issuer_url` = `https://studio-glasshouse.cfabric.org/auth/realms/studio`, `client_id`, `client_secret` |
| `studio-web-keycloak-admin` | `username`, `password` |
| `studio-web-keycloak-realm` | `realm-studio.json`: Test's realm with redirect URIs and web origins `https://studio-glasshouse.cfabric.org/*` |
| `studio-web-keycloak-vault` | `studio_github-client-id`, `studio_github-client-secret` (a GitHub OAuth app whose callback is `https://studio-glasshouse.cfabric.org/auth/realms/studio/broker/github/endpoint`) |
| `ghcr-pull` | dockerconfigjson for `ghcr.io`, a read:packages token |
| `studio-spec-graph` | the spec-graph service in the release (`specGraph.enabled`): `NS_API_KEY` (`nsq_` + 40 random characters; the backend sends the same key), `NS_GRAPH_CLIENT_SECRET` (the secret of the realm's confidential client `spec-graph`, service account id `00000000-0000-4000-8000-000005ec9a4f` as in `keycloak/realm-studio.json`); optional `NS_OPENAI_KEY` (model runs) |

**Why:** each installation has its own realm, so subject ids, sessions and
social logins are not shared with Test. `ghcr-pull` because the Keycloak
image package is private (the backend, frontend and session images are public).

## 7. The build namespace (where the gear is compiled)

Studio makes it itself on the first build through its cluster connection
(`deploy/k8s/studio-environments/bootstrap.yaml`, already applied): name
`{project}-build`, e.g. `gears-rust-build`, labelled
`app.kubernetes.io/managed-by=constructor-studio`. What we ask:

1. **Pod security: privileged** (or no label and a privileged cluster
   default, as today). The BuildKit container runs rootless but with seccomp
   and AppArmor `Unconfined`, which `baseline` refuses. Please confirm the
   API server's default PSA level is `privileged`, or tell us to label the
   namespace.
2. **No LimitRange or quota below one build.** A build Pod: `prepare` 2 CPU /
   2Gi, `build` (BuildKit) **8 CPU / 14Gi limit, 4 CPU / 8Gi request** for a
   gears-rust release build (today hard-coded at 6 CPU / 10Gi in
   `environments/build.rs`; we raise it), `publish` 1 CPU / 512Mi. Ephemeral
   storage: 40Gi (BuildKit state) + 20Gi (work tree) as `emptyDir`.
   **Why:** a cold `cargo build --release` of a gear pulls ~90 crates; at 6
   CPU / 10Gi the link step risks the OOM killer. A worker is 8 CPU / ~15.5Gi,
   so one build occupies most of a node for its duration.
3. **Optional, faster builds:** may a build namespace hold one 50Gi
   `cinder-postgres` claim for BuildKit's cache (one build at a time, RWO)?
   Without it every build is cold (~15-25 min); with it, minutes. The
   alternative that needs nothing from you is a registry cache in the
   project's registry.
4. **Egress from build Pods** (today unrestricted: no egress policy on
   Studio-made namespaces, no Cilium cluster-wide policy). Please keep it so,
   or allow: `crates.io`, `index.crates.io`, `static.crates.io`, `github.com`,
   `codeload.github.com`, `objects.githubusercontent.com`, `ghcr.io`,
   `pkg-containers.githubusercontent.com`, `registry-1.docker.io`,
   `auth.docker.io`, `production.cloudflare.docker.com`. **Why:** the
   `prepare` step clones the branch, BuildKit fetches crates and the base
   image, `publish` pushes.
5. **Images admitted:** `moby/buildkit:v0.20.0-rootless` (Docker Hub) and
   `ghcr.io/<owner>/studio-web/studio-builder@sha256:…`. Nothing blocks them
   today. If a registry policy (Kyverno, Harbor-only) is ever added, we
   switch to `registry.example.com/proxy-docker.io/moby/buildkit` (the
   company registry's Docker Hub proxy) via
   `STUDIO_BUILDKIT_IMAGE` -- tell us before.
6. **A registry to push to:** a ghcr.io organization or a Harbor project for
   the demo, with a robot account that may push under `<project>/*` and a
   token service. Studio keeps the login server-side and gives each build a
   short-lived token for its own images only
   ([ADR-0048](../adr/0048-a-product-ships-as-images-and-a-chart-in-the-organizations-registry.md)).
   The deploy namespace then pulls with the same connection.
7. **Capacity:** with one build (8 CPU / 14Gi limit) and the platform
   running, one worker is fully used. If builds are frequent, a fourth worker
   (or a 16 CPU / 32Gi build node, tainted for `app.kubernetes.io/name=studio-build`)
   keeps builds off the nodes serving the portal.

## 8. Not needed on this cluster (for the record)

- **Kube API egress for the backend**: no egress policy exists, so nothing to
  add. On a cluster with default-deny egress: a CiliumNetworkPolicy to
  `kube-apiserver` for the backend Pods.
- **Session egress**: the chart's NetworkPolicy keeps IDE sessions to DNS and
  the backend; with the build in the build namespace the session needs no
  internet, only `github.com` for `git push` if we allow pushing from the
  terminal (`backend.sessions.networkPolicy.egressCidrs`, GitHub's
  `140.82.112.0/20`).
