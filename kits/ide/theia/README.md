# Constructor Fabric Studio — Theia PoC

Single-user Studio proof of concept built on Eclipse Theia 1.75.0. It provides
a fixed Workspace, file editing, nested Git repository discovery, native source
control views, a Workspace graph, Analyze/Audit panels, and an optional
Markdown Save-to-Git pipeline.

## Prerequisites

- Node.js 22 (`.nvmrc` is included)
- npm 10 or newer
- Git 2.11 or newer
- Python 3 and a native build toolchain for `node-gyp`

Use the project-local Node version rather than replacing the system default:

```bash
nvm use
npm ci
```

## Local browser mode

The portal embeds `browser-app`. The same application can run locally against a
checkout with the Studio workbench, Explorer, and OpenChamber. Use Development
mode to browse source files and click **OpenChamber** in the **Tools** group to
open a chat beside the editor. The button also appears in **Doc editing** and
**Full functionality**.

For a local run with OpenChamber, install [OpenCode 2](https://opencode.ai/docs/)
and export `OPENCHAMBER_OPENCODE_PATH` with the absolute path to the executable.
After installing the Theia dependencies, build and run the browser app from
`kits/ide/theia/`.

```bash
mkdir -p .cf-studio/.core/schemas
cp docker/cfs-map.schema.json .cf-studio/.core/schemas/map.schema.json
npm --prefix drawio-editor run build
npm --prefix agent-credentials run build
GOMAXPROCS=2 npm run build:browser
STUDIO_GIT_MODE=disabled THEIA_WEBVIEW_EXTERNAL_ENDPOINT='{{hostname}}' \
  npm run start:browser -- --hostname=localhost --port=3003 "$(git rev-parse --show-toplevel)"
```

Open <http://localhost:3003>. OpenChamber starts its own loopback OpenCode server
when opened. Configure the model provider in OpenChamber or through OpenCode.
The session image includes OpenChamber 2.8.2 and supplies OpenCode 2.4.4 through
`OPENCHAMBER_OPENCODE_PATH`. The extension uses the session's plugin host and
webview configuration.

### Glasshouse workbench

In the embedded web IDE, use **Glasshouse: Open Workbench** from the Command
Palette. A launcher can select it at startup by appending
`studioLayout=glasshouse` to the IDE frame URL alongside its other parameters.
Glasshouse starts with OpenChamber in the main editor area. A single-folder
workspace opens with a new chat prompt. Open Explorer, Search, or Source Control
from the activity bar, use Quick Open for files, or return to **OpenChamber**
from the status bar. Switch to Development in Project settings to use a terminal.

Open the **Project settings** gear in the status bar to switch layouts or
toggle **File Explorer** and **Menu Bar**. Both are hidden by default. The
browser remembers these choices.

### Glasshouse boundary

The web IDE can keep a boundary around the workspace's code. Whether it has
one, and what it allows, is decided by the server and received by the session
at launch in `STUDIO_IDE_BOUNDARY` (#1146); the IDE only applies it.
studio-backend sets the variable on every launch from two layers:

- the installation's policy, the ceiling: `studio-session.config.ide_boundary`
  (Helm `backend.sessions.boundary`, compose `STUDIO_IDE_BOUNDARY` on the
  backend). The `studio` edition has none (`off`); the Glasshouse edition's
  values (`deploy/helm/editions/glasshouse.yaml`) carry its lists;
- the organization's narrowing, set by an administrator (`access.manage`)
  with `PUT /studio-theia/v1/boundary-policy`: it can take commands, file
  kinds and the terminal away, add protected paths, switch the boundary on and
  lock it, and never add what the installation does not give.
  `GET /studio-theia/v1/boundary-policy` shows the ceiling, the narrowing and
  what the organization's sessions get.

Where the edition guarantees `ide-boundary` (Glasshouse), a session whose
policy cannot be read (none configured, an unreadable one, a narrowing that
cannot be read) gets the strictest policy: on, locked, no command, no visible
file kind, no terminal.

| Policy key | Left out | Effect |
| --- | --- | --- |
| `enabled` | `true` | The boundary is on for a member who never chose. |
| `locked` | `false` | The member cannot turn it off. |
| `shellAllow` | none | Shell commands the agent may run, `*` globs over the whole command line. |
| `protectedPaths` | none | Workspace files the agent cannot change, `*` globs. |
| `textFiles` | none | Extensions "text files only" shows, such as `["txt", "md", "csv"]`. |
| `terminal` | `false` | The terminal stays available while the boundary is on. |
| `commandMode` | `restore` | What guards `protectedPaths` around an allowed command, which runs the project's own code: `restore` puts back what it changed, and where Landlock is usable runs the command with only the workspace and its temp folder writable; `lock` makes them read-only while it runs (Landlock, Linux 6.2+), which also stops the command adding or removing files in a folder that holds a protected one, where builds write; `off` does neither. Where the system has no Landlock, no agent command runs unless it is `off`. |
| `tools` | no limit | The agent's tools it may call: OpenCode's own as `*` globs over the name, Studio's MCP tools as `mcp:<glob>`, `mcp:@read` or `mcp:@read:<glob>`; the guard refuses any other (#1303, docs/glasshouse/ide-boundary-policy.md). |
| `deployTargets` | no limit | Environments deploys may go to, `*` globs over the name; the delivery kit enforces it, the IDE only carries it (#1303). |

A session launched without the variable, by a backend from before #1146, gets
the old built-in Glasshouse lists when the IDE is opened with
`studioLayout=glasshouse`, and no boundary otherwise. A value that is not a
JSON object gets the built-in lists too, so a typo never opens the boundary.

Where the installation has a boundary, a member changes it in Settings under
`glasshouse.boundary`, or by clicking **Boundary on** in the status bar.

| Setting | Default | Effect |
| --- | --- | --- |
| `glasshouse.boundary.enabled` | the policy's `enabled` | Text copied in the IDE pastes only inside the IDE, file downloads are off, the terminal is off unless the policy keeps it, and the OpenCode agent runs under the rules below. The IDE part applies at once; the agent's part applies after a reload. No effect when the policy is `locked`. |
| `glasshouse.boundary.modelFilter` | `log` | What the Studio model relay does with a request: `log` records which workspace files it carries, `replace` sends `[vendor code: file#lines]` and `[secret removed]` in their place, `off` does neither. Applies at once. |
| `glasshouse.boundary.textFilesOnly` | `false` | Shows and opens only the policy's `textFiles` (Glasshouse: `.txt`, `.md` and `.csv`). The agent still reads and edits the rest. |

The backend writes the agent's rules into `OPENCODE_CONFIG_CONTENT` and sets
`OPENCODE_DISABLE_PROJECT_CONFIG`, so a repository's own OpenCode files cannot
lift them. The rules are OpenCode permissions and policies plus the guard
plugin in `studio/opencode/glasshouse-guard`, which checks each tool call:

- The agent reads and edits files inside the workspace, except `.env` files,
  `.git`, the `scripts` section of `package.json` (all three always), and the
  policy's `protectedPaths` (Glasshouse: its own configuration, CI and build
  runner files).
- Its shell runs only the policy's `shellAllow` (Glasshouse: read-only Git
  commands, `cd`, and the scripts the project defines, such as
  `npm run <script>` and `npm test`). Chained, piped or redirected commands
  are refused.
  The list limits which commands start, not what they run: an allowed command
  runs the project's code, tests the agent wrote included (see
  `docs/glasshouse/ide-boundary-policy.md`, "What the allowed commands are,
  and are not").
- What an allowed command changes in `protectedPaths` is put back after it, or
  locked while it runs, as the policy's `commandMode` says.
- It has no web access, no MCP servers and no session sharing.

Only for a session launched without a policy (a backend from before #1146),
`STUDIO_GLASSHOUSE_BOUNDARY` set to `on` or `off` in the session environment
pins the boundary whatever the member chose. Under a policy from the server it
has no effect: nothing of the session's own environment decides the boundary. Boundary switches, model requests
and the guard's decisions are appended to `glasshouse-audit.jsonl` in
`THEIA_CONFIG_DIR`.

The boundary does not limit the network, and an allowed script runs the
project's own code. Containment of a hostile workspace needs network rules on
the session itself.

### Studio model connection

When Studio opens the IDE, OpenChamber offers the **Constructor Studio**
provider. OpenCode connects through a loopback relay that is scoped to the IDE
connection. The relay uses the current member token from the portal, including
silent renewals, to call the workspace's Studio LLM proxy. Studio resolves the
provider key from credstore or an AI connection the member can access.

The session uses its existing `STUDIO_LLM_AUTH` and `OPENAI_BASE_URL` to locate
the Studio proxy. Set `STUDIO_OPENCODE_PROVIDER` and `STUDIO_OPENCODE_MODEL` in
the IDE session environment or pass them as Docker build arguments to select
an alternate provider and model. The defaults are `openai` and `gpt-4.1-mini`.

An installation's own OpenAI-compatible gateway is configured on the backend
as data: `STUDIO_LLM_GATEWAYS` (Helm `backend.llmGateways`), each entry an
`id`, `baseUrl`, `model`, and optionally `displayName`, `keyEntry` and
`insecureTls` (see `kits/assistant/backend/README.md`). A member keeps
their key for it as a **private** Studio credstore entry named `<id>-key`
(unless `keyEntry` names another), or reaches one through an AI connection of
provider `<id>`. The member can create the profile entry through Studio's
`POST /cf/credstore/v1/secrets` with `reference`, `value`, and
`sharing: "private"`. A tenant-shared secret is not accepted as a profile key.

A session launched by a member with a key for a gateway gets
`STUDIO_OPENCODE_PROVIDER=<id>` and `STUDIO_OPENCODE_MODEL` from the backend
(the first configured gateway the member has a key for); a session's extra
environment cannot set `STUDIO_` names. `insecureTls` accepts an invalid
certificate only for model listing and chat completions at that exact
address; remove it when the gateway has a trusted certificate.

## Native AI providers

The browser and Electron applications include the native
`@theia/ai-codex` and `@theia/ai-claude-code` providers. For a local browser
run with both providers, start the IDE with an explicit workspace path.

```bash
./start-browser-ai.sh /absolute/path/to/workspace
```

Open <http://localhost:3003>. The launcher resolves the containing Git
repository and supplies defaults for the runtime and provider executables.

- `THEIA_CODEX_PATH` resolves to `codex` from `PATH` (normally
  `/opt/homebrew/bin/codex` on this machine).
- `THEIA_CLAUDE_CODE_PATH` resolves to the global Claude Agent SDK `sdk.mjs`.

Override either path by exporting its environment variable before running the
script. The providers require backend-only credentials; set
`OPENAI_API_KEY` and `ANTHROPIC_API_KEY` in the launch environment when using
API-key authentication. Do not store either key in Theia preferences,
workspace files, or source control.

Codex requests must contain text after the `@Codex` agent prefix. A request
containing only `@Codex` is rejected by the Codex CLI as an empty prompt.

The Codex and Claude Code path overrides are maintained as `patch-package`
patches for Theia `1.75.0`; `npm install` applies them automatically. Recheck
the patches whenever Theia is upgraded.

The Workspace must already exist. In `push` mode its repository and any nested
repositories used by Studio must have a current branch, an `origin` remote,
`user.name`, `user.email`, and working host-side Git credentials.

## Cloud or remote-browser mode

Theia uses a browser frontend and a Node.js backend. They communicate through
JSON-RPC over WebSockets and HTTP, so a reverse proxy must forward both normal
HTTP requests and WebSocket upgrades.

This PoC has no tenant authentication. Never expose its backend port directly
to an untrusted network. Bind Studio to loopback and place an authenticated
TLS-terminating reverse proxy in front of it:

```bash
STUDIO_ALLOWED_ORIGINS=https://studio.example.com \
STUDIO_GIT_MODE=push \
npm run start:browser -- \
  --hostname=127.0.0.1 \
  --port=3003 \
  /srv/studio/workspace
```

The proxy must:

- authenticate the single allowed user before forwarding requests;
- expose HTTPS and forward WebSocket upgrades;
- forward only to `127.0.0.1:3003`;
- set `Host` and forwarded-host headers consistently;
- apply request-size, timeout, and connection limits;
- prevent direct access to the backend port.

`STUDIO_ALLOWED_ORIGINS` is a comma-separated list of bare `http://` or
`https://` origins: the portals that may frame the IDE (the application page's
`frame-ancestors`) and talk to it through the portal bridge. Unset, only the
IDE's own origin may. Requests are a different matter (#489): a WebSocket
upgrade, and an HTTP request other than GET/HEAD/OPTIONS, is refused when its
`Origin` is not the IDE's own — Theia's `WsOriginValidator` compares it with
`Host`, or with `THEIA_HOSTS` when that is set. So the proxy must pass the
browser's `Host` through unchanged, and that comparison trusts `Host`: set
`THEIA_HOSTS` to the public host, or have the proxy refuse `Host` values it
does not serve. Otherwise a rebound hostname agrees with itself, and Theia
hands it a connection-token cookie on its first GET.
These settings do not implement user authentication. `STUDIO_SESSION_TOKEN` is
currently configuration-only and must not be treated as an authentication
mechanism.

## Runtime configuration

The launcher derives most values from the Workspace and its Git configuration.
They can be set explicitly when deploying:

| Variable | Meaning |
| --- | --- |
| `STUDIO_ACTOR_ID` | Audit identity for the single user |
| `STUDIO_WORKSPACE_ID` | Stable logical Workspace ID |
| `STUDIO_WORKSPACE_ROOT` | Absolute fixed Workspace root |
| `STUDIO_REPOSITORY_ROOT` | Absolute root repository path |
| `STUDIO_DATA_DIR` | Durable operation journal/cache directory |
| `STUDIO_ALLOWED_ORIGINS` | Optional comma-separated portal origins that may frame the IDE; unset = its own origin |
| `STUDIO_GIT_MODE` | `disabled`, `commit`, or `push` |
| `STUDIO_GIT_BRANCH` | Required branch for mutation modes |
| `STUDIO_GIT_REMOTE` | Remote name, normally `origin` |
| `STUDIO_GIT_FETCH_SOURCE_URL` | Repository-owned fetch URL |
| `STUDIO_GIT_PUSH_SOURCE_URL` | Repository-owned push URL |
| `STUDIO_GIT_FETCH_URL` | Resolved fetch URL used by the host |
| `STUDIO_GIT_PUSH_URL` | Resolved push URL used by the host |
| `STUDIO_GIT_AUTHOR_NAME` | Commit author name |
| `STUDIO_GIT_AUTHOR_EMAIL` | Commit author email |
| `THEIA_CODEX_PATH` | Absolute path to the Codex CLI executable |
| `THEIA_CLAUDE_CODE_PATH` | Absolute path to the Claude Agent SDK `sdk.mjs` |
| `OPENAI_API_KEY` | Codex API key, supplied only to the backend process |
| `ANTHROPIC_API_KEY` | Claude Code API key, supplied only to the backend process |

Do not put access tokens in browser-visible URLs or commit them to configuration
files. Git runs only in the backend and should use the host's SSH agent,
credential helper, or another deployment-managed credential mechanism.

## Workspace graph contract and runtime

The canonical graph is the JSON produced for the repository selected in Source
Control by `cfs map --format json --local-only`. The backend runs the command
with that repository as its working directory; it deliberately does not
materialize a federated all-workspace graph. Its
authoritative versioned contract is
`constructorfabric/studio/schemas/map.schema.json`. The Workspace-local
`.cf-studio/.core/schemas/map.schema.json` is a vendored runtime copy of that
upstream schema, not a second source of truth. The runtime copy is byte-matched,
and the adapter test suite checks its schema identity, version, and content
against the project-root authoritative copy so drift fails CI. Studio does not
maintain a second Markdown or source-code graph parser. The Theia
`WorkspaceGraphSnapshotV2` JSON-RPC type is a browser-facing view adapter over
that canonical payload. It preserves cfs nodes, edges, references, sources,
categories, available layout positions, bucket rectangles, category bands, and
dangling CPT uses while adding only the repository locations and freshness
metadata needed by Theia. Missing canonical positions remain absent so the
frontend can apply its own deterministic layout.

The backend resolves the map command in this order (`studio/src/node/cfs-command.ts`,
shared with the kit installer, which runs the first of them):

1. the exact executable set in `STUDIO_CFS_COMMAND`, when provided;
2. on a desktop, the Constructor Studio CLI extension (`studio-cli/`) in
   `STUDIO_CFS_RUNTIME`, once it has been fetched: its own Python, home and
   pinned engine;
3. `cfs` from the backend process `PATH`;
4. the Workspace-local `.cf-studio/.core/skills/studio/scripts/studio.py`
   through `python3`, or `python` then `py -3` on Windows, when present.

The `cfs` version and its skill engine are pinned in `kits/ide/theia/cfs.json`; the
session image installs exactly those, and so does the desktop's CLI extension.

Each candidate must support `map --help`; its `--version` output is recorded
with the cached snapshot. Studio launches the selected executable directly,
with a fixed argument vector and no shell, writes the temporary JSON beneath
`STUDIO_DATA_DIR`, applies a 300-second default timeout and bounded output, and
deletes the temporary output after the run. Deployments may set
`STUDIO_CFS_MAP_TIMEOUT_MS` to an integer from 1,000 through 1,800,000
milliseconds when a selected repository needs a different limit.

Command, timeout, malformed-output, incompatible-schema, and unowned-source
conditions are backend diagnostics. Raw command stderr is not sent to the
browser. A failed refresh remains visible as a failed/stale graph status; when
a last-known-good snapshot exists, Studio keeps that snapshot as a read-only
stale view instead of replacing it with partial or incompatible output.

## Git modes and Markdown Save flow

- `disabled`: editing works, but Studio performs no Git mutation.
- `commit`: an explicit Markdown Save creates a local per-file commit.
- `push`: an explicit Markdown Save runs `pull --rebase`, stages only the saved
  Markdown file, creates a generated commit, and pushes the configured branch.

The pipeline applies only when Theia detects the file language as Markdown.
Each operation is tied to one repository and one file. Other dirty or staged
paths block the operation instead of being included. A push failure remains
visible as `push-pending` and can be retried from Git Operations.

## Agents panel (Orca) — prototype

The project is already open in the IDE; this panel is where a person starts and
steers coding agents on it without leaving Theia. It talks to an
[Orca](https://github.com/stablyai/orca) runtime (MIT) — Orca owns the agent
runs and the isolated worktrees, Theia owns editing.

**Why through the CLI and not by importing Orca.** Orca is one Electron
project, not a set of packages: its `pnpm-workspace.yaml` declares
`packages: []`, and the engine ships as a single ~7 MB bundle bound to Electron
plus patched `node-pty`/`xterm`. There is nothing to `npm install`. What it does
expose is a client/server split: `orca serve` runs a headless runtime, every
command takes `--json` (and `--environment` to target a remote one), and
`orca agent-context --json` publishes the whole surface — 234 commands under
`schemaVersion: 1`. So Studio speaks to the runtime the same way Orca's own CLI
does, no vendored code, upgrades from upstream.

| piece | file |
| --- | --- |
| RPC contract | `studio/src/common/orca-protocol.ts` |
| CLI runner (binary resolution, envelope, timeouts) | `studio/src/node/orca-cli.ts` |
| service (payload mapping) | `studio/src/node/orca-service.ts` |
| panel | `studio/src/browser/orca-widget.tsx`, `orca-contribution.ts` |

The panel sits in the right area of the default layout, and toggles from
**View → Agents (Orca)** (command `studio.orca.toggle`). A session that
already has a saved layout picks it up after `View: Reset Workbench Layout`.
It does five things: shows whether a runtime is reachable; creates a task
(`worktree create --agent --prompt`), which gives the agent its own checkout so
the one you are editing is untouched; starts an agent in the selected worktree
(`terminal create`, then `terminal send` once `terminal wait --for tui-idle`
reports the TUI settled); steers a running one (send / wait / interrupt); and
lists what the agent changed in that checkout, each file opening in the editor
on a click.

That last one is read with git rather than through Orca — uncommitted changes
are a property of the checkout, and `GitExecutor` is what the rest of this
backend already uses for git. A worktree's own `status` says an agent
finished; it does not say what it touched, and the alternative was a terminal
and `git status` in a panel that exists so you do not need one.

Requirements: an `orca` binary and a reachable runtime. The binary is looked up
as `$ORCA_CLI`, then Orca's install locations and shell-command links for the
platform, then `orca`/`orca-ide` on PATH, and resolved to an absolute path
(the full order, and what the panel says in each failure state, is in
[docs/desktop-studio.md › Agent development](../../../docs/desktop-studio.md#agent-development-orca)).
A session container should set `ORCA_CLI` and run `orca serve --json
--project-root <workspace>` beside the IDE; on a member's machine the Orca app
is the runtime, and **Start Orca** opens it when it is closed. There, Studio
asks once before adding the open project's repositories to that Orca
(`studio.orca.addOpenedProjects`: always, not now, never) and removes only
what it added when the project closes
([Projects in the member's Orca](../../../docs/desktop-studio.md#projects-in-the-members-orca)).

**Open** on an agent shows its terminal as a terminal tab in the middle of the
workbench: all its output live, full-size, typing straight into it. The CLI
cannot do that — it has no attach, only `terminal read` and `terminal send` —
so the backend subscribes to the terminal on the runtime's WebSocket
(`terminal.subscribe`) with the client Orca ships next to its CLI
(`resources/app.asar.unpacked/out/shared`). That socket takes a paired device:
the entrypoint lifts the pairing offer `serve --json` prints into
`$STUDIO_ORCA_PAIRING_FILE`. Elsewhere, `STUDIO_ORCA_PAIRING_URL` takes an
`orca://pair?code=…` offer directly. With neither, off a session (a desktop
IDE beside the Orca app), the first **Open** asks for the link Orca
generates under *Settings → Pair another Orca client → This computer*, and
keeps it in `~/ConstructorStudio/orca-pairing`.

### Running the Orca runtime in a container (cluster notes)

The runtime is an Electron process, and that is the whole difficulty. Probed
against Orca 1.4.197's `orca-ide_1.4.197_amd64.deb` in a Debian container:

| container posture | result |
| --- | --- |
| default seccomp, Chromium sandbox on | **fails** — `Failed to move to new namespace … Operation not permitted`, as root *and* as uid 1000 |
| default seccomp, `ELECTRON_DISABLE_SANDBOX=1` | **works** — `runtime.state: ready` in ~2 s, no display |
| `--security-opt seccomp=unconfined`, sandbox on | works; `repo add` + `worktree list` verified end to end |
| `ELECTRON_DISABLE_SANDBOX=1` alone, repeated starts | **flaky** — some boots reach for X11 anyway and die: `Missing X server or $DISPLAY … The platform failed to initialize` → SIGSEGV |
| `ELECTRON_DISABLE_SANDBOX=1` + `xvfb-run` | **stable** — three cold starts, `state: ready` in 2 s each |

So the session image takes the first route and adds a virtual display: the
entrypoint exports `ELECTRON_DISABLE_SANDBOX=1` (unless
`STUDIO_ORCA_SANDBOX=1` says otherwise) and launches the runtime under
`xvfb-run` when the image has one. That combination needs no Pod privileges,
so it survives an admission policy that forbids `seccompProfile: Unconfined`.
Neither `ELECTRON_EXTRA_LAUNCH_ARGS` nor a `--no-sandbox` argument does
anything — the CLI rejects unknown flags.

The entrypoint also wipes `~/.config/orca` on every boot (opt out with
`STUDIO_ORCA_KEEP_STATE=1`). A second boot over a populated userData directory
was the reliable way to reproduce the X11 crash, and nothing of ours lives
there: the workspace is on the volume and the panel re-registers the repo.

Three more findings from the same probes, all baked into the Dockerfile:

* the Linux CLI is **`orca-ide`**, not `orca` (`/opt/Orca/resources/bin/orca-ide`,
  linked as `/usr/bin/orca-ide`);
* the package's `Depends` are incomplete — without the Electron runtime
  libraries the binary does not load at all (`libasound.so.2`);
* with those present, `orca-ide status --json` answers with **no display**.

Also expect two harmless log lines: no D-Bus, and "the OS keyring is
unavailable, so secrets are stored unencrypted" — Orca's own local state, in an
ephemeral container whose agent keys come from credstore per session.

Build and enable:

```bash
# an image without the runtime, for a deployment that would rather not pay for it
docker build --build-arg STUDIO_ORCA_VERSION= -t cf-studio-theia:no-orca .
```

Verified on an image carrying it: three `docker restart` cycles each reached
`state: ready` in 2 s, and the panel's own backend then registered the
workspace, created a process in the worktree, sent it a command and read the
answer back out of `terminal read`'s `result.terminal.tail`.

The runtime ships **by default** — pinned by version and per-architecture
digest in the Dockerfile, amd64 and arm64 both published upstream. It was
opt-in, and the result was a session whose Agents panel could only report the
runtime missing: neither the release workflow nor the deployment ever passed
the build arg, so no published image ever had it. `orca_enabled` follows, and
defaults to true in k8s.yaml (`${STUDIO_ORCA_ENABLED:-true}`) — with it false
the entrypoint never starts `orca serve`, and the panel reports an unreachable
runtime beside a binary that is right there.

### How this relates to Theia's own AI agents

They share credentials and nothing else, and that is worth stating because the
packages look interchangeable and are not.

Theia's providers run in-process: `@theia/ai-codex` imports `@openai/codex-sdk`
and `@theia/ai-claude-code` resolves `@anthropic-ai/claude-agent-sdk` — an
SDK, which `THEIA_CLAUDE_CODE_PATH` points at. Orca runs an agent's **CLI** as
a TUI inside a worktree, so it needs `claude`, `codex` and `opencode` as
programs on PATH. The image carries both kinds; the SDK has no CLI and the CLI
is not importable as an SDK, so neither can serve the other's purpose.

What is shared is the account: `agent_secrets` provisions `OPENAI_API_KEY` and
`ANTHROPIC_API_KEY` per user from credstore, both kinds read them from the
environment, and the entrypoint additionally writes codex's `auth.json`
because that CLI ignores the variable. So Theia's chat and an agent in an Orca
terminal act as the same person against the same provider.

The panel offers the agents this container actually has, not the three names in
`ORCA_AGENTS`: the runtime reports which of them resolve on PATH, and the
absent ones are named under the buttons. An image built without one of the
CLIs used to offer it anyway, and the agent answered `command not found`
inside its TUI two clicks later. On a desktop the IDE's `PATH` is not the one
Orca starts agents with, so there every agent stays on offer and a missing one
is only a hint.

What it costs, measured rather than estimated: **1.25 GB** of image (4.9 GB
against 3.7 GB) and an Electron process per session. `STUDIO_ORCA_VERSION=`
at build time, or `STUDIO_ORCA_ENABLED=false` at deploy time, opts out of
either half.

Tests: `cd studio && npx jest --config configs/jest.config.ts src/node/orca src/common/orca src/browser/orca`.
`orca-discovery.test.ts` covers finding the executable on each platform,
`orca-availability.test.ts` what the panel says in each state, and
`orca-worktree-groups.test.ts` the grouping by repository.
`orca-service.test.ts` is offline (fixtures are trimmed real payloads);
`orca-live.acceptance.test.ts` drives a real runtime when one is available and
stands down otherwise.

## Pushing from a session

A person in a session terminal — and an agent in one of Orca's worktrees —
can `git push`. That needed no new secret: the tokens were already in the
container. The studio-session gear resolves repository tokens from credstore
and passes them in `STUDIO_SOURCES`, the workspace root's in
`STUDIO_ROOT_TOKEN`, and a personal one in `STUDIO_GIT_PAT` — all plain Pod
environment variables, inherited by Theia, by every terminal it spawns and by
the Orca runtime. What was missing was git configuration that used them, so a
push failed with `could not read Username` (there is no prompt to fall back
on: `GIT_TERMINAL_PROMPT=0`).

`docker/git-credentials.mjs` is that configuration, installed by the image and
registered by the entrypoint as a global credential helper together with
`credential.useHttpPath` — without the latter git never sends the repository
path and a per-source token could not be confined to its own repository.

| request | answered with |
| --- | --- |
| a configured source, matched by host **and** path | that source's own token |
| any other path on a host this workspace uses | `STUDIO_GIT_PAT` |
| any other host, or a non-HTTP protocol | nothing — git fails, without a prompt |

`store` and `erase` do nothing, so nothing is persisted and every git
invocation re-reads the environment; a rotated token takes effect at once.

**The exposure this accepts.** A personal token answers for any repository on
a host the workspace uses, not only for the configured sources — an agent that
can run git can therefore push anywhere that token reaches. Narrowing it to
the configured sources would break the ordinary cases (a new remote, a
dependency, a fork), and it would not contain much: the token is in the
environment, so anything that can run git can also read it. The real controls
are the token's own scope and lifetime — a fine-grained token limited to the
repositories a session needs — and they live outside this container. What the
helper does contain is the blast radius across *hosts*: an unrelated host,
reached through a repository's config, a submodule or an agent, gets nothing.

Commit authorship comes from `STUDIO_GIT_AUTHOR_NAME` / `_EMAIL`, which the
gear now resolves from the caller's IdP record at launch, so a session's
commits name the person who opened it. When that lookup cannot answer — a
service account, an unreachable account-management, a user with no email
address — the entrypoint's `Constructor Studio <studio@constructor.tech>`
fallback stands and the person can set both in the session's own git config.

## Session startup

What a person waits through between opening a session and using the IDE, and
what each phase costs. The two phases that dominated were accidental rather
than chosen, and both are now addressed; the rest is recorded here so the next
person does not have to re-measure it.

| phase | cost | covered by |
| --- | --- | --- |
| image pull (cold node) | 3.7 GB, or 4.9 GB with the optional Orca runtime | partly — see below |
| workspace clones | the slowest source, once concurrent (was: the sum of all of them) | clone-phase splash |
| Theia backend boot | plugin deployment + backend bundle | gate's boot splash |
| frontend load | 5.4 MB minified bundle, transferred and parsed per cold session | gate's boot splash |

### The frontend is minified

`browser-app`'s `bundle` script builds with `theia build --mode production`.
In this app's esbuild configuration that flag is precisely `minify: true` and
no source maps (`browser-app/gen-esbuild.browser.mjs`, which `theia build`
generates: `minify = production`, `sourcemap = production ? false : 'linked'`) — there is no separate
optimizer to configure. It used to build `--mode development`, which arrived
with the initial import of the image rather than from a decision. Both modes
built from the same inputs:

| artifact | development | production |
| --- | --- | --- |
| `lib/frontend/bundle.js` | 10 487 027 B | 5 426 206 B (**-48%**) |
| the same, gzipped | 1 864 535 B | 1 431 277 B (**-23%**) |
| `lib/frontend` total | 53 MB | 15 MB |

Transfer falls by a quarter. The larger win is parse and compile time, which
tracks source bytes rather than compressed bytes, and it is paid on every cold
session. Development mode also wrote a 15 MB source map into the image.

For a debuggable image: `docker build --build-arg STUDIO_BUNDLE_MODE=development`,
or `npm run build:browser:dev` locally.

### Workspace clones run concurrently

Sources are independent directories, so the phase costs the slowest repository
instead of the sum. `STUDIO_CLONE_JOBS` caps the concurrency (default 4); the
constraint is network and volume throughput, not CPU. Measured with four
clones stubbed at two seconds each:

| `STUDIO_CLONE_JOBS` | wall time |
| --- | --- |
| 1 (the old behaviour) | 8 s |
| 2 | 5 s |
| 4 (default) | 2 s |

Two details that are easy to reintroduce. The per-source fields are separated
by US (`0x1f`), **not** a tab: a tab is IFS whitespace, so `read` collapses
runs of them, and a source carrying a token but no branch lost its empty
`branch` field and cloned as `--branch <token>` — which fails and prints the
token into the container log. And the token is passed in the git command's own
environment rather than exported into the shell, because concurrent clones
would otherwise overwrite each other's credentials. Both are locked by
`docker/clone-sources.test.mjs`, which extracts the real code out of
`entrypoint.sh` so it cannot drift from what ships.

### The workspace can outlive the session

`/workspace` is an ephemeral `emptyDir` by default, so a session starts from
nothing: sources are cloned, and when the Pod goes — a relaunch, or the reaper
at `max_session_secs` — agent worktrees, uncommitted edits and build caches go
with it. Set `gears.studio-session.config.k8s_workspace_persistent: true` and
the driver instead binds a per-workspace `ReadWriteOnce` claim named after the
session Pod, which is itself per-workspace.

Two consequences, one of them a startup win: the entrypoint already skips a
source that is materialized and only adopts a root that has no `origin`, so a
second launch clones nothing at all; and the four-hour reaper stops being
destructive, because what it stops can come back.

Three things to know before turning it on:

* **Nothing reclaims a claim.** It survives the session on purpose, and no
  code deletes it — deleting a workspace should, and does not yet. Storage
  grows with the number of workspaces ever launched.
* **A relaunch waits for the volume.** `ReadWriteOnce` means the replacement
  Pod cannot mount until the previous one is really gone, so `launch` waits
  for its deletion (bounded at 30 s) before creating the new Pod.
* **The Docker driver is unaffected** — it already mounts a host directory,
  and has always been persistent.
### Not done

* **Image size**, partly. On a cold node the pull, not the process, decides
  how long a session takes to appear, and the image measures 3.7 GB (4.9 GB
  with Orca). Its two heaviest layers are `COPY --from=build /app /app` at
  1.84 GB and the global agent CLIs at 608 MB.

  What is done: `@openai/codex` and `@openai/codex-sdk` each vendor six
  prebuilt binaries — musl, Windows and macOS, x86_64 and aarch64 — and an
  image runs one. `docker/trim-vendor-binaries.sh` keeps the one matching
  `TARGETARCH` and drops the rest in both stages: 206 MB under
  `/usr/local/lib/node_modules` and 179 MB under `/app/node_modules`, with
  `codex --version` still answering afterwards. The `@anthropic-ai` binary
  next to it is *not* touched: npm already resolved that one to a single
  platform, so there is nothing there to drop.

  Both numbers are bytes freed inside a container, and only one of them was
  ever bytes off the image. A layer records what its own command left behind,
  so a deletion in a later `RUN` adds a whiteout and the bytes still ship —
  measured with random, incompressible data (create 180 MB, delete 120 MB):
  217 037 180 B when the deletion is a separate `RUN`, 91 168 946 B when it
  shares one. The `/app` trim was always fine, because `COPY --from=build`
  takes the tree as it stands at the end; the global one was not, and now runs
  chained to the `npm install -g` that creates the tree.

  Do not trust this repository's image sizes to a machine, either: on the one
  where this was measured `docker images` and `docker image inspect` disagreed
  by a factor of four on the same tags, which is why the evidence above is a
  controlled before/after on unique data rather than a reading of the session
  image.

  What is left, and it is the larger half: `/app` still carries every
  workspace's devDependencies. `@nx` (26 MB) and `typescript` (23 MB) are
  build-time only, and `electron-app`'s dependencies are installed by the
  workspace-wide `npm ci` although a browser session never runs Electron. A
  plain `npm prune --omit=dev` is not the answer — the launcher resolves
  `@theia/cli/bin/theia.js` at runtime — so this needs a booted session to
  verify rather than a smaller number.
* **Shallower clones.** `--single-branch` and `--filter=blob:none` both cut
  transfer, and both charge for it: the first leaves one branch in the SCM
  views, the second makes history depend on the network for the life of the
  session.
* **The launch chain.** `bash -> npm -> node start-browser.js -> node
  theia.js` costs roughly a second in process startup.

## Validation

Run the gates separately:

```bash
npm test
npm run validate:browser-e2e
npm run validate:electron-build
```

The browser E2E creates a temporary repository and local bare remote. It does
not use external credentials or contact an external Git remote.

On a Windows checkout `npm test` leaves 14 suites failing, and that is the
platform rather than the checkout: the workspace mutation path fsyncs a
*directory* to make a rename durable, which Windows answers with `EPERM`
(`fs.open(dir).sync()` → `EPERM` there, fine on Linux), and a few temp-repo
teardowns hit `EBUSY`. Everything else runs — the suites that used to die on a
missing CFS-generated schema or on jsdom's absent `document.queryCommandSupported`
are handled in `configs/`.

A manual real-remote smoke test is optional and is not part of automation.
Before running it, explicitly provide:

- exact `STUDIO_WORKSPACE_ROOT`;
- exact `STUDIO_GIT_BRANCH`;
- credential mechanism;
- authenticated proxy URL.

## Security boundary and non-goals

This is a single-user PoC, not a multi-user or multi-tenant service. Anyone who
can reach the authenticated Studio session can read and edit the mounted
Workspace and cause configured Git operations. Workspace Trust and the fixed
Workspace UI reduce accidental actions; they are not authentication or tenant
isolation.

The PoC does not provide user provisioning, tenant isolation, per-user
authorization, secret storage, sandboxed builds, remote Workspace cloning,
high availability, or production credential management. Production deployment
requires those controls outside this application.

## Development

```bash
npm run watch:browser
```

Electron:

```bash
npm run build:electron
npm run start:electron
```

The Electron build is the desktop Studio (ADR-0027). How it signs in, which
Studios it offers and how to package an installer are in
[`docs/desktop-studio.md`](../../../docs/desktop-studio.md). It has what the browser
build has, plus Theia's Extensions view (`@theia/vsx-registry`) and
`studio-kits-view`, which only `electron-app` depends on (ADR-0032).

### The packages

| Package | What it is | Loaded by |
|---|---|---|
| `studio/` | the Studio extension: Studio views, the modes and ribbon, Orca, the desktop's backend and views | both |
| `product-ext/` | the product surface: the Markdown editor, rails, comments, tracked changes; hand-written JavaScript | both |
| `drawio-editor/` | the draw.io editor | both |
| `agent-credentials/` | `studio-agent-credentials`: Theia's Claude Code and Codex chat agents on each window's person (ADR-0030); the Glasshouse IDE is built without it and the two agents (ADR-0094 D11) | both (Studio images only) |
| `gearbox-studio/` | Building mode: the Gearbox port ([README](gearbox-studio/README.md)) | both |
| `studio-kits-view/` | Studio kits in the Extensions view | `electron-app` only |
| `studio-cli/` | the Constructor Studio CLI packed as a VSIX the desktop fetches; not an npm workspace | the desktop, at run time |
| `gearbox-engine/` | the `gearbox` executable packed as a VSIX the desktop fetches; not an npm workspace | the desktop, at run time |
| `gdl-language/` | the plain VS Code `.gdl` client; the image uses gearbox-studio's native GDL support instead | neither |

### The two extensions, and their opposite layouts

`studio/` and `drawio-editor/` are TypeScript: source in `src/`, `tsc` output in
`lib/`, which is generated and git-ignored. Its entry points are:

- frontend: `studio/lib/browser/studio-frontend-module`;
- backend: `studio/lib/node/studio-backend-module`.

`product-ext/` is the opposite: hand-written JavaScript with **no build step**,
so its `src/` is the code that runs and is edited directly. It has its own
`README.md`; read that before changing anything in it. It used to say the
package was vendored from `studio-desktop` and that an unported change here was
lost on the next sync — that is no longer true. The source lives here.

The frontend contains browser UI only. Filesystem, process, Git, and other
host integrations remain in the Node backend and are exposed through typed
JSON-RPC services declared in `studio/src/common`.
