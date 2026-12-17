# Deploying an edition: `studio` or `glasshouse`, on DEV or TEST

One chart, one set of backend and frontend images, two editions. The edition
is a runtime setting (`backend.kits.edition` → `STUDIO_EDITION`, which the
backend reads and the frontend gets through `env.js` at container start,
`studio-frontend/docker/10-runtime-env.sh`). The one image that differs is the
IDE session image: `cf-studio-theia` for `studio`, `cf-studio-theia-glasshouse`
(`theia/Dockerfile` target `glasshouse`: Node 24, the glasshouse scripts) for
`glasshouse`.

## The values

| Edition | Values files, in order |
|---|---|
| `studio` | `deploy/helm/values-<env>.example.yaml` (what it was before editions) |
| `glasshouse` | the above + [`editions/glasshouse.yaml`](../../deploy/helm/editions/glasshouse.yaml) + `editions/glasshouse-<env>.yaml` when it exists |

- `editions/glasshouse.yaml`: what every environment needs: the kits
  (`edition: glasshouse`, `enabled: all`), IDE sessions on, the glasshouse
  session image, the IDE only in Construct Browser.
- [`editions/glasshouse-test.yaml`](../../deploy/helm/editions/glasshouse-test.yaml):
  what only TEST needs: the image TEST pulls, pre-pull, egress on 443, session
  size within `studio-test`'s LimitRange, a 30Gi workspace, BuildKit size. It
  replaces `values-test-glasshouse.yaml` (same render, checked with `helm
  template`). DEV has no file of its own.

An edition may require kits (`studio-backend/editions/<edition>.json`,
`docs/design/studio-kits.md` §3.25): `glasshouse` requires `assistant`. A
backend whose `STUDIO_KITS_DISABLED` names a required kit, or whose
`STUDIO_KITS_ENABLED` list leaves one out, does not start and says which kit;
the deploy's rollout then fails instead of running the edition unprotected.

`bash deploy/helm/edition-values.sh <dev|test> <studio|glasshouse>` prints
the `-f` arguments; the workflow uses it, and so should a hand deploy.

## From GitHub Actions

Workflow **Studio Delivery**, *Run workflow*:

1. **Build** (once per commit, if the glasshouse image is needed):
   operation `Build and publish`, `source_ref` = the commit or branch,
   `session_images` = `studio,glasshouse`. Publishes the usual images plus
   `cf-studio-theia-glasshouse:sha-<commit>` (also under the old name
   `cf-studio-theia-rust`). The default `studio` skips that image: its Rust
   stage costs ~15 minutes cold, and only a glasshouse deploy needs it.
2. **Deploy**: operation `Deploy existing images`, deployment type
   `Services`, `environment` = `dev` | `test`, `edition` = `studio` |
   `glasshouse`, `source_ref`/`image_tag` as before.

`Build, publish and deploy` with edition `glasshouse` builds the glasshouse
image by itself.

What the deploy does on top of the earlier one:

- the job summary names the environment, the edition, the image prefix and
  the values files, then, **read from the rendered chart**,
  `STUDIO_EDITION`, `STUDIO_KITS_ENABLED`, `STUDIO_SESSION_ENABLED`,
  `STUDIO_SESSION_IMAGE`, `STUDIO_IDE_REQUIRES_CONSTRUCT` and every image;
- it fails before the upgrade when the rendered edition is not the one asked
  for, when the chart renders a DaemonSet, or when the session image (where
  sessions are on) is not in the registry; then `helm lint` and the
  server-side dry run, as before;
- after the rollout it checks the backend's `STUDIO_EDITION` and session image.

The session image's tag follows the deployed snapshot when the edition
changes (the running image is the other edition's); otherwise as before.

An **Infrastructure** deploy upgrades the same release, so it takes the
`edition` too and refuses one that is not the release's: without the overlay
it would turn a Glasshouse release back into `studio`. It keeps the running
session image.

## Registry and secrets

Nothing names a registry owner. The deploy jobs read:

| Name | Kind | Where | What |
|---|---|---|---|
| `STUDIO_IMAGE_PREFIX` | variable | repository or Environment `dev`/`test` | e.g. `ghcr.io/andrejk666/studio-web`. Set: every image repository in the release comes from it. Unset: this repository's ghcr path, and the values' repositories stay as they are. |
| `STUDIO_IMAGE_PULL_SECRET` | variable | same | a docker-registry Secret in the namespace (e.g. `ghcr-pull`); set as `imagePullSecrets[0]`, which session Pods use too |
| `STUDIO_REGISTRY_USER`, `STUDIO_REGISTRY_TOKEN` | variable, secret | same | sign-in for the manifest checks of a private package (`read:packages`); without them the job token is tried |
| `KUBE_CONFIG_B64`, `FILE_STORAGE_*` | secrets | Environment | as before |

The glasshouse session image is always pulled from the prefix: the workflow
publishes it nowhere else. The build jobs push to this repository's ghcr path
(`ghcr.io/<owner lowercased>/<repo>`).

## By hand

```sh
mapfile -t values < <(bash deploy/helm/edition-values.sh test glasshouse)
helm --kube-context webstudio -n studio-test upgrade studio deploy/helm/studio-web \
  "${values[@]}" \
  --set-string backend.image.tag=sha-<commit> \
  --set-string backend.fileStorage.image.tag=sha-<commit> \
  --set-string backend.sessions.image.tag=sha-<commit> \
  --set-string frontend.image.tag=sha-<commit> \
  --wait --timeout 15m
```

Without `--reuse-values` every value the values files do not hold has to be on
the command line (image repositories, pull secret, keycloak tag, builder
image); [glasshouse/test-rollout.md](../glasshouse/test-rollout.md) uses
`--reuse-values` for that reason.
