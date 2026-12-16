# FrontX showcase: a vendor's web app built and deployed with Studio's default chart

[`cfabric/frontx-showcase`](https://github.com/cfabric/frontx-showcase) built
by Studio in the cluster (an own build, ADR-0054 §7, as [demo B](demo-b.md)
"Build in Kubernetes") and deployed **without a chart in the repository**:
nobody commits anything into the vendor's repository. The project's build
names no `chart`, so the build's prepare step writes Studio's default chart
and publishes it in its place.

Status (2026-12-02): code and unit tests only; not built or deployed on a
cluster yet.

## Studio's default chart

When `PUT /studio-environments/v1/project-build` (`kind: own`) names no
`chart`, the build runs exactly one image, and `prepare` writes a chart into
its work folder (beside the clone, never inside it):
`kits/delivery/backend/environments/default_chart.rs`. `publish` packages and
pushes it like a repository's chart (`oci://<registry>/charts/<image name>`,
version `0.1.0-sha.<commit>`), and the deploy, the chart's record and "Open
the product" are unchanged.

What it runs, for app `<app>` (the image's `app`):

| Object | What |
|---|---|
| Deployment | one replica; pod `runAsNonRoot`, `runAsUser`/`runAsGroup`/`fsGroup` = `web.run_as_user` when set, seccomp `RuntimeDefault`, no service-account token; container: no privilege escalation, all capabilities dropped, `readOnlyRootFilesystem` = `web.read_only_root_filesystem`, port `web.port`, readiness and liveness `GET web.health_path`, each of `web.writable_paths` an `emptyDir`, `web.env` and the project's configuration secrets (key by key from `<release>-config`) as environment variables |
| Service | port 80 → the container's port |
| Ingress | class `ingressClassName` (default `traefik`), host `host`, each of `paths` (default `/`) a Prefix; TLS is the host's (Traefik); annotation `studio.constructor.tech/url` = `studio.url`, else `https://<host><first path>`, which "Open the product" reads |

The build's `web` section (all optional; only without `chart`):

| Field | Default | |
|---|---|---|
| `port` | `8080` | |
| `health_path` | `/` | |
| `writable_paths` | none | absolute folders, at most 16 |
| `run_as_user` | the image's user | never `0` |
| `read_only_root_filesystem` | `false` | |
| `resources` | `cpu_request: 50m`, `memory_request: 64Mi`, `cpu_limit: 500m`, `memory_limit: 256Mi` | Kubernetes quantities |
| `env` | none | plain values; secrets are the project's configuration secrets |

It lands in the chart's `values.yaml` under `<app>` (`port`, `healthPath`,
`runAsUser`, `readOnlyRootFilesystem`, `writablePaths`, `resources`, `env`),
so a binding's values may still override any of it per environment. The
binding sets the address: `host` (required, the chart fails without it), and
optionally `paths`, `ingressClassName`, `studio.url`. The same contract as the
hand-written charts in `scripts/glasshouse/`.

## The project's build

```json
{
  "kind": "own",
  "images": [
    {
      "app": "showcase",
      "name": "showcase",
      "dockerfile": "Dockerfile",
      "context": ".",
      "build_args": {
        "SITE_ORIGIN": "https://showcase.<cluster domain>"
      }
    }
  ],
  "web": {
    "port": 8080,
    "health_path": "/",
    "run_as_user": 10001,
    "read_only_root_filesystem": true,
    "writable_paths": ["/data", "/config"],
    "resources": {
      "cpu_request": "50m",
      "memory_request": "64Mi",
      "cpu_limit": "500m",
      "memory_limit": "256Mi"
    }
  },
  "cache": { "size": "20Gi", "storage_class": "cinder-postgres" }
}
```

and the binding:

```json
{
  "items": [
    {
      "profile": "dev",
      "environment_id": "<environment id>",
      "values": { "host": "showcase.<cluster domain>" }
    }
  ]
}
```

What the repository's Dockerfile asks for, and where each is set:

| The image | Set by |
|---|---|
| build arg `SITE_ORIGIN`, required | `build_args`. **A plain value**: build args cannot read the binding's host, so write the same origin as `https://<host>` of the binding. It is baked into the image: a build serves one host, and another environment with another host needs its own build |
| Caddy on 8080 as uid 10001 | `web.port`, `web.run_as_user` |
| read-only root, writable `/data` and `/config` | `web.read_only_root_filesystem`, `web.writable_paths` (emptyDirs: nothing survives a restart, which a static site does not need) |
| `HEALTHCHECK` `GET /` | `web.health_path` (Kubernetes ignores the image's `HEALTHCHECK`; the probes replace it) |

The host must be routed to the cluster's Traefik (a record under the
cluster's wildcard). A path on the Studio host itself works too (`paths`:
`["/showcase"]`), but only if the site is built for that base path; the
showcase is built for the root of its origin.

```sh
API=https://<studio host>/cf
P=<project id>; AUTH="Authorization: Bearer $TOKEN"
curl -fsS -X PUT -H "$AUTH" -H 'content-type: application/json' \
  "$API/studio-environments/v1/project-build?project_id=$P" -d @project-build.json
curl -fsS -X PUT -H "$AUTH" -H 'content-type: application/json' \
  "$API/studio-environments/v1/bindings?project_id=$P" -d @bindings.json
```

Then build and deploy as demo B "Run it" (`POST /builds`, `POST
/deployments`), or `gear-demo-ship <environment id>` from a session.

## Build size on TEST

The Dockerfile runs `npm run setup && npm run build`. Per the showcase's
README, the build runs the MFE builds in parallel, half the cores up to 6,
each a full Vite run with a heap over 1 GB. The build container's size is the
installation's, not the project's: Helm `backend.builds.resources`
(`STUDIO_BUILD_{CPU,MEMORY}_{REQUEST,LIMIT}`), default 2 CPU / 4Gi asked and
6 CPU / 10Gi at most. TEST's LimitRange allows at most **4 CPU / 8Gi per
container**, so the default limits are refused there. On TEST set:

```yaml
backend:
  builds:
    resources:
      requests: { cpu: "2", memory: 6Gi }
      limits: { cpu: "4", memory: 8Gi }
```

Node counts the node's cores, not the container's limit, so on a large node
the build may still start 6 Vite runs inside 8Gi. If it is killed for memory,
the fix is a concurrency knob in the vendor's Dockerfile: it accepts no
`FRONTX_BUILD_CONCURRENCY` (or similar) build arg today. Ask the vendor for
one rather than committing a Dockerfile of our own into their repository;
once it exists, add it to `build_args` (e.g. `"FRONTX_BUILD_CONCURRENCY":
"2"`).
