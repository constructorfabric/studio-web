# Build and runtime protection: the code does not leave through a build

Glasshouse workstream 13 (#1306). ADR-0097 keeps Studio's token out of CI and
deploys only verified digests. This covers the other way out: the build
itself. A step can print source files, an image can carry the source tree, and
a deployed web app can serve source maps.

Protection is on where the deployment's edition guarantees `build-protection`
(`studio-backend/editions/glasshouse.json`). A build's log is also masked in
any edition when the project's repository holds a vendor's code (the
vendor-code kit's import revisions). Elsewhere builds run as before.

## What is protected

A build's log is masked against the protected code, read from this server's
checkout of each of the project's sources:

- the vendor's files as they stood at each imported revision, when the
  checkout holds every one of them. A line the company wrote later stays
  readable. This is the answers filter's rule (ADR-0094 D11);
- otherwise every tracked code file at the commit the last sync read. This
  fails closed: the company's own lines are withheld with the vendor's.

Code files are those the answers filter counts (`.ts`, `.js`, `.rs`, `.py`,
`.css`, `.sql` and the rest). Documentation and data stay readable. A file
over 512 KiB, or past the first 8000 files, is not read.

In the build Job, which has no vendor revision, the protected code is every
tracked code file of the repositories the build cloned.

## What happens

| Where | What | Kind |
|---|---|---|
| `GET /studio-environments/v1/builds/{build_id}/log` (and the `build_log` MCP tool) | Every line that is a protected line is replaced with `[protected code withheld]`, one placeholder per run of lines. Known secret shapes are removed. The CI steps (Gitea Actions logs) are masked too. When no checkout can be read, the whole log is withheld. Noted in the audit as `build_log.masked`. | Masking is best-effort. Withholding the whole log is a hard rule. |
| The `build` step's recorded failure | The step writes a fixed sentence as its termination message (`terminationMessagePolicy: File`). The build's record never quotes what BuildKit printed. | Hard |
| The `prepare` and `publish` steps' recorded failure | Masked in the Job against the cloned sources before it is written. | Best-effort |
| The built image | BuildKit exports each image's final filesystem (`type=tar`) beside the push. `publish` reads it before it publishes the chart or the manifest, and refuses the build with `BUILD_IMAGE_CARRIES_SOURCE` when the image has: a file byte for byte one of the tracked code files (64 bytes or more), three or more tracked code files at their repository paths (the source tree copied), a source map (`*.js.map`, `*.css.map`, …) outside `node_modules`, or a script or style sheet outside `node_modules` with an inline source map. If the filesystem cannot be read, the build is refused with `BUILD_IMAGE_UNCHECKED`. Noted as `build.protection_refused`. | Hard for exact copies, map files and inline maps in the final filesystem. Best-effort for altered copies (the path rule). |
| Images a CI runner pushed (ADR-0097 D, rootless runners) | Refused with `BUILD_RUNNER_IMAGES_UNCHECKED`: Studio did not see them built and cannot check them. | Hard |
| The Dockerfile | Gets the build argument `GENERATE_SOURCEMAP=false`. Only a Dockerfile that declares it reads it. | Best-effort |
| A deploy | Refused with `DEPLOY_RUNTIME_UNPROTECTED` before anything is installed when the rendered chart starts Node's inspector (`--inspect…` in a command, arguments or `NODE_OPTIONS`), opens port 9229, sets `NODE_ENV=development` or `GENERATE_SOURCEMAP=true`, or turns on nginx's `autoindex`. Noted as `deployment.protection_refused`. | Hard for what the chart says. A server that does any of it of its own accord is not seen. |
| A build output (CI artifact, release file) | `/studio-artifact-ingest/v1/outputs/{output_id}/download` and `/content` answer 400 `DOWNLOAD_NEEDS_APPROVAL`, noted as `build_output_download.refused`. The approval path is #1305's. Until it exists, every output download is held. Listing outputs stays open. | Hard |

A refused image was already pushed under its `sha-` tag, to the
organization's own registry. The build publishes no chart and no manifest, so
Studio never deploys it.

## Limits

- Masking recognises lines, not meaning. A line that was reformatted, cut
  differently or encoded (base64, a minified bundle) passes. A quote of one or
  two short lines may be too short to identify (12 characters at least).
- The image check looks at the final filesystem. It does not look inside
  archives or compiled output. A bundle that includes the source (an
  unminified bundle, a `sourcesContent` copied into a script) passes unless it
  has an inline source map.
- `publish` trusts the filesystem BuildKit exported, and relies on BuildKit
  keeping a `RUN` step away from the Job's work folder.
- The Job-side checks run in the builder image. A builder image older than
  this change publishes without them, so roll the builder out before turning
  on `build-protection`.
- A runtime container's own log (`deployment_logs`) is not masked yet.

## For the owner to decide

- Whether a company's own code should pass the image check. Today every
  tracked code file counts. A Node app that runs its JavaScript uncompiled is
  refused, and so is a committed third-party file (`public/vendor/x.min.js`)
  that ships as is.
- Whether to delete a refused image from the registry, or keep it for the
  investigation.
- What replaces the download refusal once #1305's approvals exist: one
  approval per output, or per build.
- Whether to set runtime defaults (for example `NODE_ENV=production`) in
  every release, through a Helm post-renderer, instead of refusing a chart
  that says otherwise.
