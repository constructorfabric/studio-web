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

- `editions/glasshouse.yaml`: what every environment needs: the edition
  (`backend.kits.edition: glasshouse`, nothing else about kits), IDE sessions
  on, the glasshouse session image, the IDE only in Construct Browser.
- [`editions/glasshouse-test.yaml`](../../deploy/helm/editions/glasshouse-test.yaml):
  what only TEST needs: the image TEST pulls, pre-pull, egress on 443, session
  size within `studio-test`'s LimitRange, a 30Gi workspace, BuildKit size. It
  replaces `values-test-glasshouse.yaml` (same render, checked with `helm
  template`). DEV has no file of its own.

## The edition's kits

An edition's kit set is not in Helm. It is the edition's file in the backend
image, `studio-backend/editions/<edition>.json` (`docs/design/studio-kits.md`
§3.25), the single source of which built-in kits the edition has and on what
level:

| Level | What it means | What a deployment may do |
|---|---|---|
| `required` | always on; an organization cannot remove it (`KIT_REQUIRED_BY_EDITION`) | nothing: `STUDIO_KITS_DISABLED` naming it, or a `STUDIO_KITS_ENABLED` list leaving it out, stops the backend, which says which kit; the rollout then fails instead of running the edition unprotected |
| `default` | on, a base kit of every organization | switch it off with `backend.kits.disabled` (`STUDIO_KITS_DISABLED`) |
| `optional` | on, installed only where somebody asks for it | switch it off the same way |

A built-in kit the edition's file does not list is not part of the edition
and does not run; no value adds it (`STUDIO_KITS_ENABLED` naming one stops
the backend). `STUDIO_KITS_ENABLED` stays for `all` (the default) and for a
deployment that runs fewer kits than its edition: `none`, or a list of the
edition's kits. Changing an edition's kits is a Studio release, reviewed with
the edition's file. `glasshouse` requires `assistant`.

What the deployment runs, each kit with its level and whether it runs:
`GET /studio-kits/v1/edition` (MCP `kits_edition`), and the level badge on
the Kits screens.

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
| `STUDIO_SPEC_QUALITY_URL` | variable or secret | Environment `dev` and `test` | the spec-quality detector service's base URL, without `/v1` (`backend.specQuality.baseUrl`). Required in both. |
| `STUDIO_TOKEN_FACTORY_URL` | variable or secret | Environment `test` | the Token Factory gateway's OpenAI-compatible root, ending in `/v1` (`backend.llmGatewayBaseUrls.token-factory`). Required for the `glasshouse` edition on `test`. |
| `STUDIO_RESEARCH_ISSUER`, `STUDIO_RESEARCH_API_URL` | variables or secrets | Environment `dev` | Constructor Research's identity provider and platform-account API (`backend.research.issuer`, `.apiUrl`). Used whenever set; required once `dev`'s values turn the Research emulator off. |

`STUDIO_SPEC_QUALITY_URL`, `STUDIO_TOKEN_FACTORY_URL` and the two Research
addresses are addresses this public repository does not keep
([`deploy/helm/deploy-time-values.sh`](../../deploy/helm/deploy-time-values.sh)
says which environment and edition needs which). Each is read from the
Environment's secret of that name, else from its variable. Prefer the secret:
a variable's value is printed in the header of the step that reads it, in a
log anyone can read for a public repository, and is masked only after that.
The deploy checks them first, before the source, the images or the cluster,
and stops with the name of whatever is missing, is not an http(s) address or
names a reserved example host; it never deploys an empty or placeholder
address instead. They reach Helm as a
values file, never on a printed command line. gears-matcher's deploy reads
`STUDIO_LITELLM_URL` the same way ([deploy/README.md](../../deploy/README.md#the-gears-matcher-service)).

The glasshouse session image is always pulled from the prefix: the workflow
publishes it nowhere else. The build jobs push to this repository's ghcr path
(`ghcr.io/<owner lowercased>/<repo>`).

## By hand

```sh
mapfile -t values < <(bash deploy/helm/edition-values.sh test glasshouse)
# The Environment's addresses (above), exported first: STUDIO_SPEC_QUALITY_URL=...
bash deploy/helm/deploy-time-values.sh test glasshouse > /tmp/deploy-time.yaml
helm --kube-context webstudio -n studio-test upgrade studio deploy/helm/studio-web \
  "${values[@]}" -f /tmp/deploy-time.yaml \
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
