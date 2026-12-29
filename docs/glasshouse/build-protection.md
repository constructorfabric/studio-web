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

The image check looks only for the vendor's code. When Studio queues a
protected build it asks the vendor-code kit
(`studio_kit_ports::session::VendorCodeImports`) for each of the build's
repositories: the revisions of the vendor's imports, and the vendor's
runtime paths. `prepare` fetches each revision and indexes the vendor's code
files there, leaving out those the runtime paths name. A project with no
vendor import has an empty index, and its images pass the source check (the
source-map checks still apply). If the kit cannot answer, the build does not
start (`BUILD_PROTECTION_UNAVAILABLE`). If `prepare` cannot fetch or read an
import, the build fails (`BUILD_IMAGE_UNCHECKED`).

The runtime paths are the vendor's files that ship as they are in a running
product, for example static assets under `public/*`. They are `*` globs on
repository paths, set by the vendor on the share
(`PUT /studio-vendor-code/v1/shares/{share_id}/runtime-paths`, MCP
`project_share_runtime_paths`). The change is gated in the audit as
`project_share.runtime_paths_set`. Only the vendor's side can set them, so
the company cannot widen the list.

The Job masks its own failures against every tracked code file of the
repositories it cloned.

## What happens

| Where | What | Kind |
|---|---|---|
| `GET /studio-environments/v1/builds/{build_id}/log` (and the `build_log` and `build_status` MCP tools, the portal's build page) | Every line that is a protected line is replaced with `[protected code withheld]`, one placeholder per run of lines. Known secret shapes are removed. In the Glasshouse edition, a run of 20 or more code-shaped lines (see [long code blocks](#long-code-blocks)) is replaced with `[long code block withheld]` whether or not the index knows its file. The CI steps (Gitea Actions logs) are masked too. When no checkout can be read, the whole log is withheld. Noted in the audit as `build_log.masked`, with how many lines, secrets and blocks, never what they said. | Masking is best-effort. Withholding the whole log is a hard rule. |
| `GET /studio-environments/v1/deployments/{deployment_id}/logs` (and the `deployment_logs` MCP tool) | A deployed release's container logs, masked as a build's log is: a running server can print its own sources too. Noted as `deployment_log.masked`. | Best-effort, as for a build's log. |
| A deploy's failure reason | The end of a crashing container's log it quotes is masked as a build's log is, by the deploy run, before the reason is recorded. Noted as `deployment.crash_log_masked`, with the counts only. | Best-effort, as for a build's log. |
| The `build` step's recorded failure | The step writes a fixed sentence as its termination message (`terminationMessagePolicy: File`). The build's record never quotes what BuildKit printed. | Hard |
| The `prepare` and `publish` steps' recorded failure | Masked in the Job against the cloned sources before it is written. | Best-effort |
| The built image | BuildKit pushes nothing. It exports each image as an OCI layout in the work folder (`type=oci,tar=false`). `publish` reads every layer of every image (gzip or plain tar). It refuses the build with `BUILD_IMAGE_CARRIES_SOURCE` when an image has any of these: a file byte for byte one of the vendor's indexed files (64 bytes or more); three or more of them at their repository paths (the vendor's tree copied); a source map (`*.js.map`, `*.css.map`, …) outside `node_modules`; a script or style sheet outside `node_modules` with an inline source map; where the project has a vendor's import, a repository folder (`.git`) outside `node_modules`, whose packed objects carry every file of the history compressed, where no byte comparison sees them. Only when every image passes does `publish` push them, from the checked layout, through the registry API with the build's push token. A refused image never reaches the registry. A layout or layer it cannot read refuses the build with `BUILD_IMAGE_UNCHECKED`. Noted as `build.protection_refused`. | Hard for exact copies, map files and inline maps in any layer. Best-effort for altered copies (the path rule). |
| Images a CI runner pushed (ADR-0097 D, rootless runners) | Refused with `BUILD_RUNNER_IMAGES_UNCHECKED`: Studio did not see them built and cannot check them. | Hard |
| A build for a Constructor Research environment | Refused with `BUILD_RESEARCH_IMAGES_UNCHECKED` before anything is sent (a plan, `dry_run`, names the refusal): Research builds the images and keeps them in its own registry, so Studio can neither check them nor keep them in the organization's registry. Noted as `build.protection_refused`. | Hard |
| The Dockerfile | Gets the build argument `GENERATE_SOURCEMAP=false`. Only a Dockerfile that declares it reads it. | Best-effort |
| A deploy | Refused with `DEPLOY_RUNTIME_UNPROTECTED` before anything is installed when the rendered chart starts Node's inspector (`--inspect…` in a command, arguments or `NODE_OPTIONS`), opens port 9229, sets `NODE_ENV=development` or `GENERATE_SOURCEMAP=true`, or turns on nginx's `autoindex`. Noted as `deployment.protection_refused`. | Hard for what the chart says. A server that does any of it of its own accord is not seen. |
| A build output (CI artifact, release file) | `/studio-artifact-ingest/v1/outputs/{output_id}/download` and `/content` answer 400 `DOWNLOAD_NEEDS_APPROVAL`, noted as `build_output_download.refused`, unless the caller has an approved, unserved transfer request for that file ([file transfers](file-transfers.md#a-build-output)); that approval is taken, so the file goes once. Listing outputs stays open. | Hard |

A refused image is never pushed. A build script that build protection does
not recognise fails the build instead of running unprotected.

## Long code blocks

The index knows only the files it read: not a file over 512 KiB, past the
first 8000, renamed, generated or fetched at build time. In the Glasshouse
edition a log is also masked by shape. A line is code-shaped when, with
BuildKit's prefix and a code frame's number taken off, it ends with one of
`; { } ( ) [ ] ,` or `=>`, or starts with a keyword most languages open a
statement with (`import`, `const`, `function`, `class`, `def`, `fn`, …), a
markup tag or a comment. A stack trace's frame (`at f (file.js:1:2)`) is not.
Blank lines and lines already withheld neither start nor break a run. A run
of 20 or more code-shaped lines is one `[long code block withheld]`. A
compiler's code frame or a test's short diff stays for the index to judge.

## Artifacts stay in the organization

Checked for this change:

- an own build's images go to the project's path on the environment's
  registry (`EnvironmentService::request_build_unaudited`: `place.prefix`, ADR-0062 §2),
  pushed from the checked OCI layout with a push token Studio mints for
  exactly those repositories. BuildKit exports no cache to a registry: the
  build cache is the project's claim in its own build namespace;
- a build output (CI artifact, release file) is downloaded only through the
  approval path above;
- a CI runner's images and a Research build's images, which Studio does not
  build, are refused under protection (the two rows above).

## Limits

- Masking recognises lines, not meaning. A line that was reformatted, cut
  differently or encoded (base64, a minified bundle) passes. A quote of one or
  two short lines may be too short to identify (12 characters at least).
- The image check looks at each layer's files. It does not look inside
  archives or compiled output. A bundle that includes the source (an
  unminified bundle, a `sourcesContent` copied into a script) passes unless it
  has an inline source map.
- `publish` trusts the layout BuildKit exported, and relies on BuildKit
  keeping a `RUN` step away from the Job's work folder.
- `prepare` fetches an import's revision by its commit id. A Git host that
  refuses to serve a commit by id fails the build.
- The Job-side checks run in the builder image. A builder image older than
  this change publishes without them, so roll the builder out before turning
  on `build-protection`.
- The long-code-block rule is by shape. A long list a tool prints in a
  code-like form (each line ending with `,` or `)`) is withheld with it;
  code reformatted onto fewer, longer lines, or under 20 lines, passes it.

## Decided (2026-12-29)

- Image check: the final image is exported as an OCI layout and every layer
  read before anything is pushed, rather than requiring a Dockerfile shape
  (multi-stage, no `COPY .` in the last stage). A Dockerfile can be written
  to pass a shape check and still copy the source; the layers cannot. A
  build stage is never exported, so it may hold the source.
- A `.git` folder in an image is refused only where the project has a
  vendor's import, as the vendor's files are: the company's own repository
  passes, as its code does.
- Long code blocks are withheld only in the Glasshouse edition; a project
  with a vendor's import in the Studio edition keeps index masking only.

## Decided (2026-12-25)

- The image check refuses only copies of the vendor's files. The vendor's
  runtime paths on the share let some of them ship. The company's own code
  passes.
- Under protection nothing is pushed before the check.
- Deploys are refused, not rewritten: no Helm post-renderer.
- Output downloads are approved per file, through the transfers' approval
  flow (#1305). `artifact_ingest/download_gate.rs` asks a `DownloadApproval`:
  the IDE kit's reviewed transfers, over the port
  `studio_kit_ports::transfers::TransferApprovals`; where no kit publishes it,
  every download is held.
