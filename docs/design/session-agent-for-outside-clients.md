---
type: design
status: proposed
owner: studio-team
---

# Technical Design — the session's coding agent, driven from outside the IDE

- [ ] `p2` - **ID**: `cpt-studio-design-session-agent-for-outside-clients`

The question: can a client outside the IDE — first of all the chat of
Construct Browser, then OpenCode's own terminal and desktop clients, third-party
clients and agents over Studio's MCP — drive the coding agent of a Glasshouse
IDE session, while the code stays in the session? This document records how
the agent runs in a session today, what OpenCode's server and the Agent Client
Protocol offer, and specifies the door, the credentials, the boundary, the
lifecycle, the audit and the MCP tools. The decision is
[ADR-0094](../adr/0094-an-outside-client-drives-the-sessions-agent-through-studio.md).

Facts about OpenCode and ACP carry the version and the source they were read
from; facts about Studio carry the file. Nothing here was run on a stand,
except the locked shell of [§3.4](#34-the-boundary-around-the-agent), which
was tried on a local Compose stack running the glasshouse edition.

## Table of Contents

- [1. The short answer](#1-the-short-answer)
- [2. The scenarios](#2-the-scenarios)
- [3. How the agent runs in a session today](#3-how-the-agent-runs-in-a-session-today)
- [4. Construct Browser's chat today](#4-construct-browsers-chat-today)
- [5. What OpenCode and ACP offer](#5-what-opencode-and-acp-offer)
- [6. Design](#6-design)
- [7. Changes in Studio](#7-changes-in-studio)
- [8. Changes in Construct Browser](#8-changes-in-construct-browser)
- [9. Alternatives](#9-alternatives)
- [10. Waves and spikes](#10-waves-and-spikes)
- [11. Open questions for the owner](#11-open-questions-for-the-owner)
- [12. Traceability](#12-traceability)

## 1. The short answer

**Yes, through the door ADR-0082 already opened, made wide enough for a chat
and no wider.**

- Construct Browser's chat signs in with the sign-in its Glasshouse page
  already has, and calls Studio's own agent API in the `ide` kit: list the
  person's conversations, start a turn, follow it as a stream, answer the
  agent's questions, stop it. Studio checks the session, the person, the
  privileges, the organization's policy and the device, writes the audit, and
  reaches the session over the control channel it already has.
- In the session, the IDE's node runs the person's own agent — OpenCode 2, with
  the Glasshouse boundary, guard and model relay of the IDE's chat — and speaks
  the Agent Client Protocol to it over stdio. OpenCode's server API never leaves
  the Pod: no port, no passthrough, no allowlist to keep in step with OpenCode.
- What leaves is what the agent says, at a content level the organization
  sets: everything the IDE's chat shows, on a trusted device in Construct's
  restricted view; the agent's text with matched vendor code withheld, for
  everyone else.
- MCP gets the same through `ide_agent_*` tools. OpenCode's own clients
  (`opencode attach`, its apps, OpenChamber's remote mode) are not served: they
  need the whole server API.

## 2. The scenarios

**Primary: Construct Browser's chat drives the session's agent.** A company's
developer works in Construct Browser (github.com/constructorfabric/construct),
the Electron browser whose Glasshouse page opens Studio. The chat column beside
every page of Construct is where they talk to AI. With this design they pick
"the project's Glasshouse session" in that chat, and the conversation runs on
the coding agent inside the session: on the session's checkout, under the
session's boundary, on the model Studio's proxy reaches with their own key.
Construct holds no code, runs no tool and stores no turn of it; it shows what
the session's agent says, asks the person what the agent asks, and sends what
the person types.

**Secondary, each behind the organization's policy:**

1. An agent outside Studio (Claude Code on a laptop, any MCP client) through
   Studio's MCP server: list the person's conversations with the session's
   agent, send a prompt, read what happened, answer an approval, stop a turn.
   The same "everything through MCP" rule every Studio capability follows.
2. Other chat clients through the same Studio API: an editor that speaks the
   Agent Client Protocol (ACP) through a small local adapter, a command-line
   client, a phone.

**Not served: OpenCode's own clients against the session's OpenCode server**
(`opencode attach`, OpenCode's desktop and web apps, OpenChamber's remote
mode, community mobile apps). They need OpenCode's whole server API, which is
exactly what this design keeps inside the session
([§5.2](#52-the-server-api-and-what-it-can-do), [§9](#9-alternatives)).

Out of scope: a client that gets the code itself (a clone, a download, a file
read), and any door into the session that is not Studio's.

## 3. How the agent runs in a session today

Read on `main` at the time of writing.

### 3.1 Two OpenCodes in the image

`kits/ide/theia/Dockerfile` (the agent runtimes block):

- `opencode-ai@1.18.30`, installed with npm, is the `opencode` on `PATH`. Orca's
  Agents panel runs it as a terminal program in a worktree.
- OpenCode **2.4.4** (`STUDIO_OPENCHAMBER_OPENCODE_VERSION`), taken from the
  npm package `@opencode/cli-<platform>`, is installed as
  `/opt/openchamber/bin/opencode` and named by `OPENCHAMBER_OPENCODE_PATH`:
  "OpenChamber requires OpenCode 2". `OPENCODE_DISABLE_AUTOUPDATE=1` keeps its
  update button away.
- OpenChamber itself is its VS Code extension, 2.8.2
  (`kits/ide/theia/browser-app/package.json`), running in Theia's plugin host.

### 3.2 Who starts the server, and where it listens

OpenChamber starts its own loopback OpenCode server when it is opened
(`kits/ide/theia/README.md`, "Local browser mode"). Theia starts one plugin host per
frontend connection, so there is one OpenCode server per open IDE window, and
it lives as long as that window: no browser, no server. Nothing in this
repository sets an OpenCode password. OpenChamber's current code (2.10.2)
spawns `opencode serve` on a random port with a random password, and can
instead use a server it is given (`OPENCODE_HOST` or `OPENCODE_PORT` with
`OPENCODE_SKIP_START=true`, the password from `OPENCODE_PASSWORD`); that the
2.8.2 in the image does the same is [spike S1](#102-spikes). The server's port
is not published: the session's Service exposes only the gate's port
(`studio-backend/src/studio_session/k8s.rs`, the `ServicePort`).

### 3.3 The model credential

`kits/ide/theia/studio/src/node/open-code-relay.ts`: the IDE's backend runs a loopback
relay and gives each frontend connection a random 64-hex key. The plugin host
of that connection gets `STUDIO_OPENCODE_RELAY_KEY` and an
`OPENCODE_CONFIG_CONTENT` whose provider `studio` points at the relay. The
relay swaps the key for the member's current Studio token, which the portal
hands over and renews (`open-code-credentials.ts`, `setToken`), and calls
Studio's model proxy (`studio-llm-proxy`, ADR-0039) as that member. It answers
only `POST /chat/completions` and `GET /models`, and on the way applies the
boundary's model filter (`log`, `replace`, `off`) and writes
`glasshouse-audit.jsonl`.

### 3.4 The boundary around the agent

The installation's policy reaches the session as `STUDIO_IDE_BOUNDARY`
(`deploy/helm/editions/glasshouse.yaml`, `backend.sessions.boundary`: on and
locked, so a member cannot turn it off, no terminal, `shellAllow`, `protectedPaths` that include
`opencode.json`, `.opencode/*`, `.claude/*`, the IDE's workspace settings
(`.theia/*`, `.vscode/*`, `*.theia-workspace`, `*.code-workspace`) and the
agents' instruction files (`AGENTS.md`, `AGENTS.override.md`, `CLAUDE.md`,
`CLAUDE.local.md`, `.cf-studio/*`, `.prompts/*`)). When it is on, the relay adds
`boundaryOpenCodeConfig` (`kits/ide/theia/studio/src/common/glasshouse-boundary.ts`) to
the agent's configuration and sets `OPENCODE_DISABLE_PROJECT_CONFIG`:

- `share: disabled`, `update: disable`;
- OpenCode 2 `policies` and `permissions`: shell denied except `shellAllow`;
  `webfetch`, `websearch`, `browser`, `external_directory`, MCP and plugins
  denied; `.env` files unreadable; `protectedPaths` not editable;
- the guard plugin (`kits/ide/theia/studio/opencode/glasshouse-guard/index.js`), which
  re-checks every tool call in code, refuses chained shell commands and
  commands that name a protected path (read as bash reads the words, quotes
  taken off; a file pattern is matched against the protected entries), refuses
  every allowed command, read-only git included, that names a file closed to
  the agent's reads (a secret file, a git folder, a path outside the workspace;
  also git's `REV:path`, as in `git show HEAD:.env`, and an option's value),
  takes the sections of such files out of a git command's diff output (a
  committed `.env` in `git log -p`), keeps
  `package.json` scripts, strips secret-looking variables from the shell, and
  tells the model in the system context what is blocked;
- around each allowed command, which still runs the project's own scripts,
  the policy's `commandMode` decides what guards the protected paths:
  `restore` (the default, and Glasshouse's), `lock`, or `off`;
- `restore`: the guard copies the protected paths before a command and puts
  them back after it, with their permissions, keeping the changed version in
  the quarantine, and tells the agent. A new protected file or folder, even an
  empty one or one too large to copy, is moved to the quarantine. When a
  restore fails, the guard keeps its copy and refuses every tool call until a
  retry puts the files back. **Limit:** the guard cannot tell a command's
  change from the developer's own, so a protected file the developer saves or
  creates in the editor while a command runs is put back or moved out too.
  Their version is kept in the quarantine, but only the agent is told; the
  IDE notice for the developer is a follow-up. Where Landlock is usable, the
  command also runs in the launcher below with an outer lock only: the whole workspace is writable, so
  builds work, but outside it the command writes only in its scratch folder
  and `/dev`, and the launcher ends what it leaves running (a detached writer
  cannot change a protected file after the check; `/tmp`, where OpenCode and
  the IDE load code from, stays read-only). `.git` is writable to commands in
  this mode, so the guard also puts back each repository's `.git/config`,
  `.git/config.worktree`, `.git/commondir` (which sends git to another
  folder's config and hooks), each linked worktree's
  `.git/worktrees/<name>/config.worktree` and `commondir`, and `.git/hooks/`,
  which decide what git runs later, outside any lock, with the config and hooks
  of the folder an existing `commondir` names when that is in the workspace. A `.git` file (a linked worktree, a
  submodule) is put back too, with the config and hooks of the git folder it
  names when that is in the workspace. `.git` files and `commondir`s are put back first, then the
  paths are scanned again, so the files of a git folder they no longer name are never taken for new ones; a
  `commondir` the scan reaches only through a changed or new `.git` file is left where it is. A
  protected link's target file in the workspace is kept and put back too; a file put in place of a folder on the way
  to a protected file is kept in the quarantine and the folder made again. A folder's permissions are put back
  after the files in it, and a read-only protected folder is opened for the time a file is put back in it. A
  folder or a protected file the guard cannot read, a git folder or `.git` file it cannot read (or a `.git` that
  is not a regular file), and a protected link to a folder would leave something out of the copy, so the guard
  refuses commands until it can check it (under the lock, the launcher makes the folder a protected link points
  at read-only instead). Commands running at the same time under the lock share the earliest permissions of the
  protected files. Protected-path patterns match a line break in a folder's name too. What a kept
  config makes git load or run is kept too: the files its `include.path` and `includeIf` sections name (every
  condition taken as met, nested ones followed ten deep) and the folder `core.hooksPath` names, when they are in
  the workspace. Other config values that name a command or script (`core.fsmonitor`, `core.sshCommand`, a
  filter) are kept only as part of the config itself, not the script they point at. The agent cannot edit a
  protected file through a hard link a command made to it;
- where the kernel has no Landlock, the guard could find what a command
  leaves running only by a mark in its environment, which a process can
  clear, and so change a protected file after the check: there, unless
  `commandMode` is `off`, the guard runs no agent command at all (it says so
  to the agent, and its audit's `landlock` entry says `commands: refused`);
- `lock`: where the kernel has Landlock ABI 3 (Linux 6.2) and the image has
  Python 3 (the image build checks it), the guard sets OpenCode's `SHELL` to
  `glasshouse-guard/shell/bash`, which runs `landlock.py --shell`. The
  launcher starts bash and restricts it before it runs anything; the
  launcher itself stays outside the lock:
  - a command may write ordinary files in the workspace, a private scratch
    folder (`TMPDIR`, `XDG_CACHE_HOME` and npm's cache point there) and
    `/dev`; the protected paths, `.git`, the git folders a `.git` file, link
    or `commondir` names elsewhere in the workspace, the files their configs
    include and the folder `core.hooksPath` names, the workspace targets of
    protected links, `/app`, the home folder and `/tmp` are read-only for it
    and for everything it starts;
  - the launcher is a child subreaper, and ends every process the command
    started when it ends. When no other command of the agent runs, a command
    still running when its tool call ends (OpenCode moves it to the background
    at its timeout) is stopped through its launcher first, so what it detached
    is ended too, before the guard ends what is left and checks the files.
    While another command runs, the guard ends only orphaned processes, so a
    launcher that still has its parent is left running, as before;
  - in both modes the agent's commands run one at a time: a command sent while
    another runs waits until that one has ended and the guard has checked
    after it, so nothing of another command is running while the guard puts
    files back. A command that waits longer than `commandWait` (the guard's
    option, 60 seconds by default) is refused, and the agent is told to run it
    again later. Other tool calls do not wait. A command let through that
    has no process of its own after `commandStart` (3 seconds by default)
    never started (a waiting call the stop button cancelled still wakes, and
    no hook after it comes): the guard checks after it then, as after one
    that ended, even when no other command comes, so the developer's own
    edits after it are kept, and the next command runs;
  - if the lock cannot be applied, or a workspace folder cannot be read to
    plan it, the command does not run (exit 126);
  - Landlock grants rights per folder, so a new protected file in a folder
    that had none (`src/AGENTS.md`) can still be created. After each command
    the guard moves such entries to `glasshouse-quarantine/` beside the audit
    file and tells the agent; nothing is deleted;
  - for the same reason, another name (a hard link) for a protected file in a
    folder the lock grants would let a command change the file through it. A
    command cannot make one under the lock; while one made before is there,
    commands are refused and the agent is told to ask the developer to remove
    it (`restore` puts back a change made that way, as any other);
  - commands cannot create, remove or rename entries in a folder that holds
    a protected file: the top of a repository with `AGENTS.md`, a package
    with its own `jest.config.js`. Builds write there (`dist/`, `.next/`,
    `.tsbuildinfo`, `Cargo.lock`, `target/`), so `npm run build`, a clean
    rebuild and `cargo test` fail under the lock in the `/workspace/<name>`
    layout (checked 23 Dec 2026). The guard makes the usual output folders
    (`node_modules`, `dist`, `build`, `out`, `coverage`, `target`, and the
    workspace-top folders `CARGO_TARGET_DIR` and `CARGO_HOME` name) at the
    workspace's top before a command and removes those left empty; that does
    not help inside a repository. This is why `restore` is the default;
  - without Landlock ABI 3, no agent command runs (see above);
  - from Landlock ABI 6 (Linux 6.12) a locked command also cannot send
    signals to, or connect to the abstract Unix sockets of, processes outside
    its lock. The launcher is one of them, so a command cannot end it
    (`kill $PPID`) to keep a process it started running after the guard's
    check; below ABI 6 it can. Network access (ABI 4, by port only) and pathname Unix sockets
    (ABI 9) are not limited; the IDE's and the server's processes run as the
    same user in the same container;
- `off`: neither; the guard still refuses the agent's own edits.
- under `restore` and `lock`, the `scripts` of every `package.json` in the
  workspace (outside `node_modules`, `.git` and `target`) are compared before and after each
  command, since they decide what the allowed commands run: changed scripts
  are put back and the rest of the file is kept (an install's new
  dependencies stay), a new `package.json` loses the scripts it brought
  (one in a build's output folder, `dist/package.json`, keeps them when they
  are scripts a `package.json` of the workspace had before the command: a
  build's copy), a
  link put in place of one is replaced by the file, the scripts of a
  workspace file a link points at are checked there too (a target outside the
  workspace is not followed), the version the command left goes to the
  quarantine (with a developer's own edit made while the command ran, which
  the agent is told of too), and the agent is told. One the guard cannot read before or
  after a command, or that sits in a folder it cannot read, is reported as
  not checked, and its earlier scripts are held until it can be. Scripts the
  guard could not put back are tried again before the next command, and
  commands are refused until they are, since a command would run them; other
  tool calls go on. The agent's own edits to
  the scripts are refused in every mode. Other files outside `protectedPaths`
  a command changes stay as it left them.

The boundary governs what the **agent** may do. It does not govern what a
**client of the agent's server** may ask the server for: the server's own
routes (files, shell, configuration —
[§5.2](#52-the-server-api-and-what-it-can-do)) are not tool calls and pass no
permission or guard hook. Nothing outside the Pod reaches the server today;
what inside the Pod could is in [§6.5](#65-the-boundary), "The loopback
server".

### 3.5 The way into a session

- **The gate** (`kits/ide/theia/docker/entrypoint.sh`, `gate.js`) owns port 3003. The
  first navigation carries `?token=<STUDIO_SESSION_TOKEN>`, which it swaps for
  an HttpOnly cookie; every later request and every WebSocket upgrade needs
  the cookie. Control calls (`/internal/theia/v1/*`, `/internal/ide/v2/*`)
  skip the cookie and are checked by the IDE node with the session's control
  token (ADR-0022, ADR-0080 §4); the bypass covers plain HTTP only — the
  `upgrade` handler asks every WebSocket for the cookie.
- **The proxy** (`studio-backend/src/studio_session/proxy.rs`) forwards
  `/studio-session/v1/ide/{id}/…` to the session's Service, HTTP and
  WebSocket. The route is anonymous to the platform (`rest.rs`): the gate's
  token is the credential. With `require_construct_browser` every request
  must carry `Construct/<version>` in its User-Agent, a demo-grade check
  (`device.rs`). A spliced WebSocket is closed after
  `ide_proxy_ws_idle_secs` (120 s) without a byte.
- **Presence** (`presence.rs`): every request and open WebSocket through the
  proxy counts as a browser on the session; the reaper stops a session nobody
  had open for `idle_session_secs` (15 min), and any session after
  `max_session_secs` (12 h).
- **Who may have a session** (`service.rs`): `get` answers only when
  `Session::is_for` (the owner of a one-person session, anyone for a shared
  one) and `may_reach` (account-management says the caller reaches the
  workspace). Theia sessions are shared (`Capability::SharedSession`): several
  members, each as themselves (ADR-0030), in one container and one Unix user.
- **The gateway** answers a request within 30 s (`GATEWAY_REQUEST_TIMEOUT` in
  `kits/project-product/backend/src/product/rest.rs`); streams already pass it: the model
  proxy streams `text/event-stream` answers, and the portal's nginx serves
  `/cf/` with `proxy_buffering off` and a one-hour read timeout
  (`studio-frontend/nginx.conf.template`). That nginx does not forward a WebSocket
  upgrade under `/cf/` (no `Upgrade` header there; only `/studio/` has it).
- **Egress**: the session's NetworkPolicy opens DNS, the backend's port and the
  listed Git CIDRs (`sessions-netpol.yaml`); closing it to the company's Git
  space and the model proxy is planned work. Ingress is left to the cluster
  default.

### 3.6 What an outside caller can already do

ADR-0082 (proposed, a proof of concept) is the path this design extends:

- REST in the `ide` kit (gear `studio-theia`, `kits/ide/backend/src/rest.rs`):
  `POST /studio-theia/v1/agent-runs?project_id=` answers 202 with a run,
  `GET /studio-theia/v1/agent-runs/{run_id}?project_id=` reads it; both
  authenticated, as the caller.
- MCP: `ide_agent_ask` (waits up to 25 s, under the gateway's 30) and
  `ide_agent_wait` (`kits/ide/backend/src/mcp.rs`), claimed by the `ide` kit.
- The control channel: methods `agentAsk` and `agentRun` behind the
  capability `agent` (`kits/ide/bridge/protocol.json`); the backend passes the
  caller's token and subject id.
- Rights: `session.open` to ask, `document.edit` as well for
  `workspace-write`, through studio-user's `OrgAuthority::may_use`; 30 asks an
  hour per person (`gears.studio-mcp.config.tool_calls_per_hour.ide_agent_ask`).
- Audit: `ide_agent.asked`, noted, with the sandbox, the thread and the
  prompt's length, never the prompt (`rest.rs`).
- ADR-0082 rejected "a port on the session" as a second door past the
  membership check and the gateway.

Its gaps for this design: `kits/ide/theia/studio/src/node/agent-runs.ts` drives Codex
(`@openai/codex-sdk`), not the OpenCode agent the Glasshouse chat runs; the
result is read by polling, with no stream; there are no approvals (a turn is
`read-only` or `workspace-write` up front); runs live in the session's memory
only.

### 3.7 Audit

ADR-0092 (accepted): every gear writes through one handle; actions are
catalogued with `Gated` (written ahead, refused when the audit cannot keep
them) or `Noted`; "moves code or data across a boundary" is gated; model calls
are gated `model.called` at the model proxy, prompts and answers go only to
the restricted transcript store. The request layer sets channel, correlation,
client address and route.

## 4. Construct Browser's chat today

Read from `constructorfabric/construct` on `main` (README, `app/src`,
`agent/src`, `chat-core/src`).

- **Two harnesses** (`app/src/agent-settings.ts`, `Harness = 'model' |
  'claude-code'`): "My model" is the `chat-core` loop calling an
  OpenAI-compatible model the person configured, with the app's own tools
  (files of a workspace folder, bash, the Time tracker's dashboard, macOS
  accessibility); "Claude Code" runs `claude -p` with stream-json in and out
  (`agent/src/claude_chat.rs`), through `chat-core`'s `External` turn.
- **Where it runs:** in the Rust background agent (`construct-agent`), not in
  the window. The window (`ChatDock.tsx`) asks the Electron main process over
  IPC (`chat-protocol.ts`, `chat:send`, `chat:stop`, events `start`, `delta`,
  `tool`, `done`, `error`), and main asks the agent over its local socket
  (`agent-socket.ts`, one JSON line per message).
- **What it keeps:** conversations as plain files in the agent's data
  directory, unencrypted; a paired phone copies the chats; with collection on,
  prompts feed the person's profile in the Construct gear.
- **Windows:** the agent does not run there, so neither does the chat (the
  agent socket is not implemented on win32).
- **No remote agent and no agent protocol:** no notion of an "environment" or a
  remote agent, no ACP, no MCP client towards an agent; OpenCode appears only as
  an MCP client of the Browser page's debugging port (README).
- **The Glasshouse page** (`app/src/glasshouse.ts`, `glasshouse-view.ts`): a
  `WebContentsView` in the partition `persist:glasshouse`, apart from the
  app's own storage; the User-Agent gains `Construct/<version>`; copy out,
  downloads, printing, PDF and developer tools are blocked; on macOS the page
  is hidden from captures. The person signs in to Studio **in the page**: the
  portal runs Authorization Code with PKCE against Keycloak, keeps the access
  token in memory and the refresh token in the tab's `sessionStorage`
  (`studio-frontend/src-app/app/auth/keycloakOidcProvider.ts`). Construct's
  main process holds no Studio token; the IdP's session cookie lives in the
  partition.

## 5. What OpenCode and ACP offer

Read from the OpenCode repository (`github.com/anomalyco/opencode`, formerly
`sst/opencode`) at the tags `v1.18.30` and `v2.4.4`, from the npm registry,
from opencode.ai's documentation and its v1-to-v2 migration guide (both as of
2026-12-18, when 2.6.4 was the newest release), from the repository's security
advisories, and from OpenChamber's repository at 2.10.2. "1.x" is the npm
package `opencode-ai` (1.18.30, published 2026-09-09); "2.x" is a rewrite
published as `@opencode/cli` (2.0.0 on 2026-09-11, 2.4.4 on 2026-12-03).

### 5.1 The server

| | 1.18.30 | 2.4.4 |
|---|---|---|
| Command | `opencode serve`; `opencode web` is the same listener and opens a browser | `opencode serve [--hostname] [--port] [--cors …] [--service] [--stdio]`; no `web`, no `attach`, no mDNS (`packages/cli/src/commands/commands.ts`) |
| Address | `--hostname` 127.0.0.1; `--port` 0 tries 4096 then any free port; `--mdns` binds 0.0.0.0 | 127.0.0.1:4096, the next port while taken (`packages/server/src/process.ts`) |
| Password | `OPENCODE_SERVER_PASSWORD` (since 1.1.15); none set means no authentication ("server is unsecured") | always: `OPENCODE_PASSWORD`, else `OPENCODE_SERVER_PASSWORD`, else a random one it prints |
| Scheme | HTTP Basic, user `OPENCODE_SERVER_USERNAME` (default `opencode`); also `?auth_token=<base64(user:pass)>` | HTTP Basic with the user fixed to `opencode`; `?auth_token=`; a pairing cookie for same-origin browsers (`opencode pair`) |
| Bearer token | no (`server/auth.ts` matches `Basic` only) | no (`packages/server/src/middleware/authorization.ts`) |
| Covers | every route, the event streams included, except ticketed PTY WebSockets and a few static files | the same, plus ticketed PTY/MCP WebSockets, the pairing link, the machine link and the browser tunnel, each with its own ticket or handshake |
| CORS | no `Origin`, `localhost`, `127.0.0.1`, the desktop shells, any `https://*.opencode.ai`, plus `--cors` | the same list; since 2.2.6 cross-site requests to `/api/*` are refused |

### 5.2 The server API, and what it can do

- **1.18.30**: the OpenAPI document at `GET /doc` (and
  `packages/sdk/openapi.json`); route families for sessions
  (`/session…/message`, `/prompt_async`, `/abort`, `/permissions/{pid}`,
  `/shell`, `/command`, `/share`, `/diff`), `/permission` and `/question`
  replies, files (`/find`, `/find/file`, `/file/content`), `/config`,
  `/global/config`, `/auth/{provider}`, `/mcp`, `/pty`, `/tui/*`, `/event` and
  `/global/event` (SSE), `/experimental/*`.
- **2.4.4**: 201 operations, all under `/api/*` (the document at
  `GET /openapi.json`, and `packages/protocol/openapi.json`). The 1.x paths are
  not served.
- **No API versioning.** The migration guide calls the v2 server API an
  intentional break ("Integrations that call the V1 server API must
  migrate"). A 1.x `opencode attach` cannot talk to a 2.x server, and a 2.x
  CLI refuses a 1.x one (it asks `GET /api/info`). The image carries one of
  each ([§3.1](#31-two-opencodes-in-the-image)).
- **No route-level control.** Neither version has a read-only mode or a way to
  switch routes off: the password and the bind address are the whole access
  control. The agent's permissions and policies (what the Glasshouse
  boundary sets) govern the agent's tool calls, not the server's routes; in
  1.18.30 `/session/{id}/shell` runs a command with no permission check
  (`handlers/session.ts`).
- **A server's client can take the code out or lift the boundary**, in 2.4.4:

  | What | Routes |
  |---|---|
  | Run a command | `/api/shell`, `/api/session/{id}/shell`, `/api/pty`, persistent PTY, `/api/experimental/automation`, `/api/plugin/update`, adding an MCP server |
  | Read or write any file | `/api/fs/read/*`, `/api/fs/list`, `/api/fs/find`, `/api/experimental/fs/write`; the directory is the client's choice (`?location[directory]=` or `x-opencode-directory`) |
  | Change the configuration or credentials | `PATCH /api/experimental/config` (permissions, plugins, providers), `/api/credential`, `/api/integration/*`, `PUT /api/experimental/mcp/{server}` |
  | Send data off the machine | `/api/experimental/push`, `/api/pair` and `opencode pair --remote` (a public relay), `/api/experimental/browser/tunnel`, web search |

- **Advisories** that shaped the defaults: GHSA-vxw4-wv6m-9hhh (no
  authentication and CORS `*`: any local process or web page could run shell,
  PTY and file routes; fixed in 1.0.216), GHSA-c83v-7274-4vgp (web UI XSS to
  code execution; fixed in 1.1.10), GHSA-632h-h47v-g4x4 (a cross-site
  `POST /global/upgrade` installed a package; fixed in 1.18.22),
  GHSA-6rrh-crf8-pfvx (file reads served as HTML on the server's origin could
  call `/api/shell`; fixed in 2.2.6). The last two note that Basic credentials
  a browser has cached ride along on a cross-site request.

### 5.3 Clients, and how they reach a server

| Client | Speaks | Credential | Can send a Studio bearer? |
|---|---|---|---|
| `opencode attach <url>` (1.18.30) | 1.x HTTP + SSE | `--password`, `--username` (Basic) | no |
| `opencode --server <url>`, `run`, `mini` (2.4.4) | 2.x | the password from the environment, user `opencode`; warns on a version mismatch and goes on | no (`opencode api -H` alone takes headers) |
| OpenCode desktop and web app | 1.x keeps `{url, username, password}`; 2.x pairs by a link or QR code and keeps a cookie | Basic or cookie | no |
| `@opencode-ai/sdk` (1.x), `@opencode/client` (2.x) | HTTP + SSE | `headers` and a custom `fetch` | yes |
| OpenCode's VS Code extension (1.18.30) | `POST /tui/append-prompt` to a TUI it starts | none (breaks with a password) | no |
| `opencode acp` | ACP over stdio ([§5.4](#54-the-agent-client-protocol)); 1.18.30 also opens an HTTP listener | Basic from the environment | — |
| OpenChamber (2.10.2) | browser ↔ its own server: HTTP, SSE, WebSockets; its server ↔ OpenCode 2 (≥ 2.2.4) | overwrites `Authorization` with `Basic opencode:<password>`; its own UI password, device pairing, tunnels | no, towards OpenCode |
| Community mobile apps | the 1.x API | a URL and Basic credentials | not seen (unverified) |

Only the SDKs could carry a Studio token. Every ready-made client would need
OpenCode's whole API at a URL with OpenCode's password — the door this design
does not open.

### 5.4 The Agent Client Protocol

Read from agentclientprotocol.com and its repository (schema v1.39.0 and
v2.0.0-beta.8, both 2026-12-16), opencode.ai/docs/acp (2026-11-26) and the
adapters' npm releases.

- **Shape.** JSON-RPC 2.0 between a client (the editor or chat) and an agent.
  The agent serves `initialize`, `session/new`, `session/prompt` and
  optionally `session/load`, `session/list`, `session/resume`; it sends
  `session/update` (message chunks, tool calls and their updates, plans,
  diffs) and asks the client `session/request_permission` (allow once, allow
  always, reject). The client sends `session/cancel`. `protocolVersion` is an
  integer; capabilities not declared are unsupported.
- **The client's files and terminal are optional, and going.** `fs/*` and
  `terminal/*` exist so an agent can use the editor's state; an agent must not
  call them unless the client declares them, and ACP v2 removes them because
  agents sandbox themselves. A client that declares neither leaves the agent on
  its own tools and its own files — the session's.
- **Transport.** stdio is the only official one. A remote transport ("Streamable
  HTTP & WebSocket", a single `/acp` endpoint) is a draft RFD, active since
  2026-07-02; the TypeScript and Rust SDKs ship it, and Goose serves it.
  Authentication is left to the layer around it; ACP's own `authenticate` is
  the agent's model login, not a client's right to reach the agent.
- **One client per session.** A connection owns its sessions; a second viewer
  is an open RFD (`session/attach`) and needs a multiplexer today. ACP v1 does
  not replay what a client missed while disconnected; `session/load` replays
  the conversation.
- **OpenCode.** `opencode acp` since 0.15.10 (2025-10-20). In 1.x it starts an
  HTTP server in-process and is a client of it; in 2.x it serves ACP v1 on
  stdio, "starts a private OpenCode server for its own use", opens no port,
  and serves many ACP sessions per process: `session/load` with replay,
  `session/list`, resume, fork, model and mode options, permissions with a diff
  preview. One prompt per session at a time; a session is loaded from its own
  directory. How the 2.4.4 in the image behaves is [spike S3](#102-spikes).
- **Other agents.** Claude Code through `@agentclientprotocol/claude-agent-acp`
  (0.118.1), Codex through `@agentclientprotocol/codex-acp` (2.16.1), Gemini
  CLI natively (`gemini --acp`); all on stdio.

What follows for this design: ACP is the agent-neutral, narrow protocol, and it
is official where an agent is a child process — inside the session. Between a
client and Studio it would be a draft transport with one viewer per session.

## 6. Design

### 6.1 Topology: ADR-0082's path, extended

```text
Construct Browser                     Studio backend                          session Pod
┌─────────────────────────┐  HTTPS   ┌────────────────────────────────┐ HTTP ┌─────────────────────────────────────────┐
│ window: chat column     │  Bearer  │ api-gateway (authenticated)    │      │ gate :3003 (unchanged)                  │
│   ▲ IPC (no token)      │  + device│ ide kit, gear studio-theia     │      │  /internal/ide/v2/*: control token      │
│ main process            ├─────────►│  /studio-theia/v1/agent-…      ├─────►│ IDE node                                │
│  - Studio sign-in       │  REST +  │  rights, policy, device, audit │ ctrl │  agent host: one agent process per      │
│  - device proof         │  SSE     │  content level, presence       │ chan.│  person, spoken to over ACP on stdio    │
│  - the turn's client    │          │  SSE ◄── long-poll agentEvents │      │  (`opencode acp`, OpenCode 2.4.4)       │
└─────────────────────────┘          └────────────────────────────────┘      │  same config as the IDE's chat: relay   │
MCP client ──► studio-mcp ──► the same REST, as its person                    │  provider, boundary, guard              │
                                                                              │ relay ──► studio-llm-proxy (the person) │
                                                                              └─────────────────────────────────────────┘
```

- **The door is Studio's own API**, in the `ide` kit next to ADR-0082's agent
  runs: authenticated routes under `/studio-theia/v1/`, keyed by the project,
  as the caller. Nothing of OpenCode's server API is reachable from outside the
  Pod; the session publishes no new port, and the gate does not change.
- **The backend reaches the session over the control channel** it already
  has (`/internal/ide/v2/*`, the session's control token, ADR-0080 §4):
  request and answer, each well under 25 s. The live stream to the client is
  made by the backend from repeated long polls (`agentEvents`, below), so the
  gate needs no new WebSocket path and the internal hop is plain HTTP.
- **Inside the session the IDE node runs an agent host**, an extension of
  `agent-runs.ts`. Per person it starts one agent process on demand and speaks
  ACP to it over stdio — the protocol's official transport. For Glasshouse
  that process is OpenCode 2 (`/opt/openchamber/bin/opencode acp`), started
  with the configuration the IDE's chat gets today
  (`OpenCodeConnection.process`: the relay provider, the boundary's policies
  and permissions, the guard plugin, `OPENCODE_DISABLE_PROJECT_CONFIG`) and a
  data directory of the person's own. The host is the process's one ACP client
  and fans its updates out to every Studio client of that person; ACP's
  one-client rule ([§5.4](#54-the-agent-client-protocol)) holds inside.
- **Agent-neutral by the same means.** Codex and Claude Code have ACP adapters
  ([§5.4](#54-the-agent-client-protocol)); the host can run them the same way,
  and ADR-0082's Codex SDK path becomes one more driver behind the same
  methods. Which agents a session's IDE offers, it says in its capability.
  In Studio only: inside Glasshouse the host drives OpenCode alone, and the
  session image carries no other harness (ADR-0094 D11, 2026-12-23).
- **The fallback driver** is OpenCode's own server: a per-person
  `opencode serve` on loopback with a password the host makes, spoken to
  through `@opencode/client`, with OpenChamber pointed at it
  (`OPENCODE_HOST`, `OPENCODE_SKIP_START`) so the IDE's chat and the remote
  chat share one live server. Chosen instead if [spike S3](#102-spikes) finds
  that `opencode acp` cannot carry the Glasshouse configuration, or if the
  owner wants both chats live on one server ([§11](#11-open-questions-for-the-owner)).
- **Either session driver**: the routes reach a session wherever ADR-0082's
  do. Presence ([§6.6](#66-lifecycle-and-limits)) matters where the proxy's
  record decides the reaper, which is the Kubernetes driver.

### 6.2 The contract: Studio's agent API

ACP's vocabulary, Studio's transport. The routes extend ADR-0082's; every one
takes `?project_id=`, acts as the caller, and answers 404 when the project has
no live session the caller may have.

| Route | Does |
|---|---|
| `GET /studio-theia/v1/agent-conversations` | The caller's conversations with the session's agent: id, title, agent, updated, `idle` or `running`. Never another member's. |
| `GET /studio-theia/v1/agent-conversations/{conversation_id}/messages` | The conversation so far, at the caller's content level ([§6.5](#65-the-boundary)). |
| `POST /studio-theia/v1/agent-runs` | ADR-0082's route, extended: `agent` (`opencode`, `codex`; the session's default when left out), `conversation_id` to continue one (Codex's `thread_id` folds into it), the prompt. 202 with the run and its conversation. |
| `GET /studio-theia/v1/agent-runs/{run_id}` | As in ADR-0082: where a run stands, for a caller that polls. |
| `GET /studio-theia/v1/agent-conversations/{conversation_id}/events` | `text/event-stream`: what happens in the conversation, live. Each event has an `id`; a client that reconnects with `Last-Event-ID` gets what it missed while the host still has it, else a `reload` event and reads `messages`. A comment line every 15 s keeps proxies from closing it. |
| `POST /studio-theia/v1/agent-runs/{run_id}/permissions/{request_id}` | Answers the agent's question: `allow_once`, `allow_always`, `reject_once`, `reject_always` (ACP's option kinds). The first answer wins; the others get 409. |
| `POST /studio-theia/v1/agent-runs/{run_id}/cancel` | Stops the turn (ACP `session/cancel`). |

Events on the stream, after ACP's `session/update` and permission request:
`run_started`, `message_chunk` (the agent's text), `thought_chunk` (only at
content level `full`), `tool_call` and `tool_call_update` (kind, title,
status; inputs, outputs and diffs only at `full`), `plan`,
`permission_request` (the tool call it is about and the options),
`permission_resolved`, `run_finished` (the stop reason: `end_turn`,
`cancelled`, `refused`, `max_tokens`, or `failed` with why), `reload`.

Behind the routes, the control channel gains, under a new capability
`agent_conversations` (`kits/ide/bridge/protocol.json`):
`agentConversations`, `agentMessages`, `agentEvents` (events after a
sequence number, waiting up to 20 s for the first), `agentPermission`,
`agentCancel`; `agentAsk` takes `agent` and `conversationId`. The backend
passes the caller's subject, their current token
([§6.3](#63-credentials)) and the content level on each call; the host
answers only for that subject's agent.

Why Studio's own contract and not OpenCode's or ACP's on the wire: the client
is ours (Construct) and so is the server; a narrow API is the boundary itself
rather than a filter in front of a wide one; it fits REST, MCP and the gateway
as every other Studio capability does; and it keeps OpenCode's release cadence
and ACP's draft transport out of a contract Construct depends on. An ACP client
elsewhere (an editor) can be served later by a small local adapter that speaks
ACP on stdio and this API towards Studio ([§10](#10-waves-and-spikes)).

### 6.3 Credentials

Three hops, three credentials; none reused across hops.

1. **Client → Studio: the person's Studio token**, validated by the
   api-gateway as on any authenticated route.
   - **Construct Browser** reuses the sign-in the person already made in its
     Glasshouse page, without taking anything out of the page. Its main process
     runs Authorization Code with PKCE and `prompt=none` in the page's partition
     (`persist:glasshouse`), where Keycloak's session cookie already is, with a
     public client of its own, `construct-browser`, and a loopback redirect
     (RFC 8252, as `studio-desktop` and `studio-mcp` have). No second sign-in.
     The access token stays in main's memory and the refresh token in the
     system keychain (`safeStorage`); the window never gets either. When the
     page signs out, the silent renewal fails and the chat says so.
   - **Device proof** comes from the companion device-trust decision (in
     progress, not designed here): a non-exportable device key held by
     Construct's main process, a short-lived device-bound credential renewed
     against a server challenge every few minutes and checked on every request,
     and the refresh token bound to the key with DPoP (RFC 9449; Keycloak
     26.4+). The chat's calls are not a browser's, so they carry the same proof
     the page's requests do. Until it lands, the agent routes ask the check the
     IDE proxy asks today (`check_device`, the `Construct/<version>` token).
   - **MCP and A2A** (an outside agent on the person's computer): the
     short-lived token of ADR-0094 D4, valid only for the agent routes and the
     MCP gateway, about 15 minutes, revocable, with no refresh token on the
     computer. Never the person's full Studio token, and no device proof.
2. **Studio → session: the session's control token** (ADR-0022, ADR-0080 §4),
   which the backend already holds. Never the person's token as a door key.
3. **Session → model: the person's credential, per call.** As ADR-0082 and the
   IDE's chat do: the backend passes the caller's current token on every
   control call; the host registers it with `OpenCodeRelay` under the person's
   relay key and keeps only the newest. The agent's model calls go through the
   relay to `studio-llm-proxy` as that person (ADR-0030, ADR-0039), with the
   boundary's model filter on the way. A turn whose person has had no client
   call for longer than the token lives (one hour in the `studio` realm) fails
   its next model call and stops; it never runs on somebody else's key. A later
   wave exchanges the token for a short-lived credential only
   `studio-llm-proxy` accepts (ADR-0082's own follow-up).

### 6.4 Who may drive which agent

Checked by the backend on every call, in this order:

1. **The session.** The project's live session the caller may have
   (`SessionService::get`: `is_for` and `may_reach`); otherwise 404, saying
   nothing more.
2. **The person's own agent.** In a shared session (ADR-0030) each member has
   their own agent process, data directory and conversations; the host serves
   only the subject the backend names. This separates the routes, not the
   files: the session is one container and one Unix user, so code a member
   runs in it can read another member's data directory. A conversation in a
   shared session is therefore private from the door's other callers, not
   from the session's members (the workspace's trust boundary, as for its
   files); [§11](#11-open-questions-for-the-owner) question 3 decides whether
   that is enough.
3. **The privileges** of ADR-0082: `session.open` to read and prompt,
   `document.edit` as well for an agent that may change files. On the roles
   model an organization can narrow the door further with a new privilege,
   `session.agent` ("drive the session's agent from outside the IDE", added to
   ADR-0019's catalogue).
4. **Terms** accepted in the organization (ADR-0081 §3), as for a launch.
5. **The organization's policy** ([§6.5](#65-the-boundary)): the door on or
   off, whether a trusted device is needed, the content level.
6. **The device** ([§6.3](#63-credentials)).
7. **Limits**: ADR-0082's per-person rate for MCP asks
   (`tool_calls_per_hour.ide_agent_ask`), at most `agent_runs_per_session` running turns
   (4 by default; ADR-0082 had 2 for Codex), one running turn per conversation
   (OpenCode's own rule), at most `agent_streams_per_person` open event
   streams (4).

### 6.5 The boundary

**What cannot pass, by construction.** The door has the routes of
[§6.2](#62-the-contract-studios-agent-api) and no others. Reading a file,
listing or searching the tree, running a command, opening a terminal, changing
the agent's configuration, credentials, plugins or MCP servers, sharing,
pairing, tunnels — OpenCode's server routes of
[§5.2](#52-the-server-api-and-what-it-can-do) — have no Studio route, and the
host calls none of them: it speaks ACP to its child process, and the ACP
client it is declares no `fs` and no `terminal` capability. There is no
allowlist to keep in step with OpenCode's releases, because nothing of
OpenCode's API is forwarded.

**What the agent may do is unchanged.** The agent runs under the same
boundary as in the IDE ([§3.4](#34-the-boundary-around-the-agent)): the same
permissions, policies and guard, the same model relay and filter, the same
egress. A prompt from outside cannot widen it; an approval answers only what
the agent's own rules leave to `ask`.

**What the agent says still leaves.** A remote chat exists to show the
agent's answers, and they may quote code; tool calls carry file excerpts,
outputs and diffs. The organization's policy sets a **content level** per
client class:

| Level | The client gets |
|---|---|
| `full` | What the IDE's chat shows: text, reasoning, tool calls with inputs, outputs and diffs. |
| `answers` | The agent's own words about the vendor's code, never the code (ADR-0094 D6 and D11): no citation and no verbatim at all, not even one line, since many short quotes rebuild a file. Every vendor line in the text, every inline quote of one and every code block holding one is withheld by the answers filter (`kits/ide/theia/studio/src/node/glasshouse-answers.ts`); the company's own code, added after the vendor's import, passes. The vendor's documents (`.md`, `.mdx`, `.adoc`, `.rst`, `.txt`) are not quoted either: a sentence of the answer that shares two runs of eight words in a row with one of them is withheld, and so is a heading or table row the same as one of theirs; text found in three or more of the vendor's documents is its template and passes. A summary in the agent's own words passes, and so does the company's own document, except any vendor sentence in it. Documents count against the file limit (`STUDIO_ANSWERS_MAX_FILES`) and a byte limit of their own (`STUDIO_ANSWERS_MAX_DOC_BYTES`, 16 MiB); past either the session gives no answer. `safe-answers-vectors.json`, next to the filter, holds test cases every implementation of these rules runs. Tool calls as one line (kind, title, status); approvals with the path and no diff. |
| `off` | Nothing: the door is shut for that client class. |

Glasshouse's defaults: `full` for Construct Browser on a trusted device (its
chat is held to the Glasshouse page's restrictions, [§8](#8-changes-in-construct-browser));
`off` for Construct while its device check fails. The device check is
Construct's only: MCP, A2A and other clients are checked by their short-lived
token and the person's rights (ADR-0094 D4) and get `answers` at most, a
ceiling in the host's code that no policy raises. The level is applied in the host, next to the data, so what is
withheld never leaves the Pod. The guard adds one sentence to the system
context of a remote conversation: that it is shown outside the session, that
it answers in its own words, and that it never quotes the vendor's code. The
filter is the backstop: it finds the vendor's lines, not paraphrases, and the
audit ([§6.7](#67-audit)) is what makes the rest accountable. Which code is
the vendor's: the workspace as of the vendor's import, the revisions the
session is given (`STUDIO_VENDOR_REVISION`: the commits of the snapshots the
vendor-code kit copied into the repository, from its own record, #1320);
without them, or with one the clone does not hold, every tracked code file
counts as the vendor's and the company's code is withheld too, failing
closed.

**The loopback server.** The server OpenChamber starts for the IDE listens on
loopback, and so would the fallback driver's, in a Pod where an allowed script
runs the project's own code; the locked shell of
[§3.4](#34-the-boundary-around-the-agent) limits that code's writes, not its
connections. `opencode acp` opens no port of its own (OpenCode
2's documentation; checked in [spike S3](#102-spikes)). The fallback driver's
server always has a password only the host knows; [spike S1](#102-spikes)
confirms the IDE's server is started the same way.

### 6.6 Lifecycle and limits

- **No session yet:** the client launches one with the portal's
  `POST /studio-session/v1/sessions` (the same checks, ADR-0085's limit,
  terms) and waits for `running`. The agent routes never launch one.
- **The agent process** starts on a person's first call, and stops after
  `agent_idle_secs` (15 min) with no client call and no running turn, and with
  the session. Conversations are kept in the person's data directory on the
  workspace volume, so a relaunch finds them (`session/load`). The volume is
  the session's, so members of a shared session can read them from inside it
  ([§6.4](#64-who-may-drive-which-agent), point 2).
- **Presence:** an open event stream counts as a browser on the session for
  the reaper. `studio_session` lends the kit its `BrowserPresence` through a
  core port (ADR-0079: kits reach the core through ports), and the stream holds
  an attachment while it is open. A stream nobody has prompted, answered or
  re-opened for `agent_presence_secs` (30 min) stops counting, so a forgotten
  laptop does not keep a Pod for `max_session_secs`.
- **A turn outlives its client:** it runs in the session; a client that comes
  back reads it with `Last-Event-ID` or `messages`. It ends with the person's
  stop, with its credential ([§6.3](#63-credentials)), after
  `agent_turn_max_secs` (60 min; ADR-0082's Codex turns stay at 15), or with
  the session.
- **Session stop:** every open stream ends with a `run_finished` or a final
  `session_stopped` event, and the agent processes with the session.
- **Quotas (ADR-0085):** nothing new is counted. The session counts as today;
  the turn's model tokens count at the model proxy, as the same turn in the IDE
  does. The limits of [§6.4](#64-who-may-drive-which-agent) are the door's, not
  quotas.
- **Memory:** an agent process per person costs memory in a Pod limited to
  2 GiB by default; measured in [spike S7](#102-spikes), with a per-session cap
  of agent processes if needed.

### 6.7 Audit

Written by the `ide` kit through ADR-0092's handle, with the request's facts
(person, organization, correlation, client address, route). The channel is
what the client says, as ADR-0092 D3 has it; Construct says a new value,
`client`, and names itself in `X-Studio-Client` (`construct/<version>`),
which the detail keeps. No prompt, answer, file or diff is ever in an event;
the model calls' content goes to the transcript store of ADR-0092 D11.

| Action | Gate | When | Detail |
|---|---|---|---|
| `ide_agent.asked` | noted (as in ADR-0082) | a run starts | agent, conversation, prompt length, client, device, content level |
| `ide_agent.watched` | **gated** | an event stream opens, messages are read, or a polled run returns its answer or steps | conversation, content level, client, device |
| `ide_agent.permission_answered` | noted | an approval passes | run, request, the tool call's kind, the option |
| `ide_agent.cancelled` | noted | a stop passes | run |
| `request.refused` | noted | policy, device or limit refuses | the route, the reason |

`ide_agent.watched` is gated because it starts the movement of what the agent
sees to a device outside the session — the class ADR-0092 D5 gates. ADR-0082's
polling read (`GET /studio-theia/v1/agent-runs/{run_id}`) is in it too once the
run carries `answer` or `steps`; a poll that only says where the run stands is
not. Under Glasshouse's guarantee a stream, a read or a poll whose event cannot
be kept is refused (`AUDIT_UNAVAILABLE`). The agent's model calls are already gated
`model.called` events; the session and the conversation in them tie a remote
turn's calls to its run.

### 6.8 MCP

"Everything through MCP": an agent outside Studio does what Construct's chat
does, as its person, through the same REST. The `ide` kit claims the tools, as
it claims ADR-0082's.

| Tool | Does | Changes something |
|---|---|---|
| `ide_agent_conversations` | the caller's conversations in the project's session | no |
| `ide_agent_ask` (ADR-0082, extended) | a prompt, to a new or a given conversation, with `agent`; waits up to 25 s | yes |
| `ide_agent_wait` (ADR-0082, extended) | the run's events after a cursor (at the caller's content level), pending approvals, whether it still runs; waits up to 25 s | no |
| `ide_agent_answer` | answers a pending approval | yes |
| `ide_agent_stop` | stops a run | yes |

MCP clients get the `answers` level unless the organization says otherwise.

In Glasshouse, `ide_agent_ask` and the agent-runs REST route it calls run the
turn on OpenCode, read-only, under the boundary and its model filter, and the
answer leaves through the `answers` filter (ADR-0094 D9 and D11, #1319:
`kits/ide/theia/studio/src/node/opencode-ask.ts`). Codex, or a turn that
writes, is refused with `AGENT_NOT_ALLOWED_IN_GLASSHOUSE`, and so is a turn
where OpenCode cannot run in the session. There is no Codex alternative there:
Codex does not run in Glasshouse at all. Codex's `read-only` limits writes,
not what reaches the model, and the `answers` filter protects what the client
receives, not the model's input: neither qualifies on its own. An outside agent's turn also waits for the
model credential exchange (ADR-0094 D4): its short-lived token never reaches
the relay.
The tools keep their own shapes, so a change of driver or of OpenCode changes
the IDE node's code, not the tools.

## 7. Changes in Studio

| Where | Change |
|---|---|
| `kits/ide/theia/studio/src/node/agent-runs.ts` and a new agent host beside it | Drivers behind one interface: ACP over stdio (OpenCode 2 first), Codex's SDK as today; one agent process per person with its own data directory; fan-out of updates to clients, a bounded event buffer per conversation for `agentEvents`, first-answer-wins approvals; content levels with `VendorCodeIndex`; idle stop |
| `kits/ide/theia/studio/src/node/open-code-relay.ts` | A relay key per person for the host's agents (today: per frontend connection), fed the token the backend passes |
| `kits/ide/theia/studio/src/node/studio-control-api.ts`, `kits/ide/bridge/protocol.json` | The capability `agent_conversations` and its methods; `agentAsk` with `agent` and `conversationId` |
| `kits/ide/theia/studio/opencode/glasshouse-guard/index.js` | The remote-conversation sentence in the system context |
| `kits/ide/backend/src/rest.rs`, `mcp.rs`, `config.rs`, `kit.json` | The routes of §6.2, the SSE built from `agentEvents`, the checks of §6.4, the audit actions of §6.7, the tools of §6.8, the limits |
| `studio-backend/crates/studio-kit-ports` | A presence port the kit holds while a stream is open; the audit channel `client` |
| `studio-backend/src/studio_session/` | Lends `BrowserPresence` through that port; nothing else |
| `studio-backend/src/access_config.rs` | The privilege `session.agent` |
| Policy: Helm `backend.sessions.agentClients`, `deploy/helm/editions/glasshouse.yaml`; per organization within it | `enabled`, `device` (`required`, `checked`, `none`), content level per client class (`construct`, `mcp`, `other`) |
| `keycloak/realm-studio.json` | The public client `construct-browser` (PKCE, loopback redirect; DPoP when device trust lands) |
| Docs | `docs/mcp.md` (the tools), `kits/ide/theia/README.md` (the agent host), `docs/glasshouse/construct-browser.md` (the chat), ADR-0082's status line pointing here |

No change to the gate, the session's Service, the IDE proxy, nginx or the
session's NetworkPolicy.

## 8. Changes in Construct Browser

Listed apart, for Construct's own repository.

1. **A new conversation kind, "the Glasshouse session".** Beside `model` and
   `claude-code`, a harness whose turn is an external turn to Studio's agent
   API ([§6.2](#62-the-contract-studios-agent-api)). Chosen when the
   conversation starts and kept: a conversation never switches between the
   session's agent and a local one, so nothing the session's agent said
   reaches the person's own model, Claude Code or the app's tools.
2. **Nothing of it kept or copied on the computer.** The conversation lives in
   the session and is read from there. Not written to the agent's data
   directory (or, if a cache is needed, encrypted and deleted with the
   conversation), not copied to a paired phone, not fed to the profile, not in
   recall, search or feedback.
3. **Where it runs.** The Studio token and the device key live in the Electron
   main process; the recommendation is that the Glasshouse turn runs there too,
   with the window reached over IPC as `chat:send` and its events are today.
   Then the background agent, whose socket every program of the person can
   open, never holds the token or a turn, and the chat works on Windows, where
   the agent does not run yet. If Construct prefers `chat-core`'s `External`
   turn in the agent (as `claude-code` is), main lends it the token and the
   device proof per call and the rules of item 2 apply there.
4. **Sign-in reused.** Silent Authorization Code with PKCE (`prompt=none`) in
   `persist:glasshouse` with the client `construct-browser` and a loopback
   redirect; the access token in memory, the refresh token through
   `safeStorage`; renewal; sign-out follows the page's. Never a token taken out
   of the page.
5. **The device proof** of the companion device-trust decision on every call.
6. **The calls.** `fetch` from main with `Authorization: Bearer`, the device
   proof, `User-Agent` with `Construct/<version>`, `X-Studio-Channel: client`
   and `X-Studio-Client: construct/<version>`; the event stream read with
   `Last-Event-ID` on reconnect.
7. **Picking the session.** The person's projects and their sessions from
   Studio's REST API, a launch when none runs, the wait for `running`.
8. **Approvals and stop.** The agent's permission requests shown as questions
   with ACP's four answers; Stop calls `cancel`.
9. **Restricted like the Glasshouse page.** While a Glasshouse conversation is
   on screen, the window is hidden from captures where the system allows it,
   and copying out of it, printing and saving are refused
   (`glasshouse-view.ts` has the rules). A link in an answer opens in the
   Glasshouse page.

## 9. Alternatives

| Option | Why not |
|---|---|
| **Studio's session proxy forwards OpenCode's own HTTP API**, at `/studio-session/v1/sessions/{id}/agent/…`, behind a route allowlist, with the proxy adding OpenCode's password | A second door beside ADR-0082's, with its own rights, limits and audit to keep in step. The allowlist would stand in front of ~200 operations that OpenCode marks experimental and changes several times a week, where one missed route (a file read, a shell, a configuration change) is a hole the agent's permissions do not cover ([§5.2](#52-the-server-api-and-what-it-can-do)). Every ready-made client it would serve needs the whole API and Basic credentials anyway. |
| **ACP end to end**: Studio terminates the draft remote transport and Construct speaks ACP | A draft transport with one viewer per session; MCP and the gateway are request and answer, so Studio would still need the REST of §6.2 next to it. ACP is used where it is official, on stdio inside the session, and an ACP editor can reach Studio's API through a local adapter later. |
| **Publish OpenCode's port** on the session's Service or an ingress of its own, with the gate token or OpenCode's password as the key | ADR-0082 rejected it: a second door past membership, the gateway, the policy, the device check and the audit, and the key gives the whole server API. |
| **OpenChamber's web UI** (its web or PWA mode) behind the IDE proxy | Another web app, not Construct's chat; it uses the whole OpenCode API from the browser; copy, download and capture rules would have to be rebuilt around a UI we do not own. |
| **A separate agent gateway service** | One more component to run and secure; the backend already reaches every session's control channel. If load ever asks for it, the `ide` kit's routes can move to a kit gear out of process (ADR-0077) without changing the contract. |
| **OpenChamber's per-window server as the driver's target** | It exists only while an IDE window is open, and its password is OpenChamber's. |
| **Construct's own model, given the session's code** | The code leaves the session by design. |
| **Polling only** (ADR-0082 as it is) | A chat needs the agent's text as it comes and its questions at once; polling every second through the gateway costs more and still lags. |

## 10. Waves and spikes

### 10.1 Waves

1. **Spikes** (below), each answered in this document before the next wave
   starts, except S4, which needs wave 2's code: it runs at the end of wave 2
   and is answered before wave 3.
2. **The door, server-side.** The agent host with the ACP driver for OpenCode;
   the routes, the stream, the checks, the audit, the policy with Construct's
   class off; the MCP tools at `answers`; the short-lived token for outside
   agents (ADR-0094 D4: agent routes and the MCP gateway only, about 15
   minutes, revocable, no refresh token); `ide_agent_ask` and the agent-runs
   route refused under the boundary until the turn runs under it and its
   model filter. Proven with MCP and `curl`, no client change.
3. **Construct's chat.** The harness of [§8](#8-changes-in-construct-browser),
   the `construct-browser` client, content level `full` behind the check of
   today.
4. **Device trust.** The proof on the agent routes once the companion decision
   lands, for Construct Browser; Glasshouse's policy switches to
   `device: required` for Construct's class. MCP and A2A clients are not part
   of it (ADR-0094 D4).
5. **The model credential exchanged** for one only `studio-llm-proxy`
   accepts; presence and limits tuned from what waves 2 and 3 measured.
6. **More agents and clients.** Codex and Claude Code through their ACP
   adapters behind the same methods, in Studio only (never inside Glasshouse,
   ADR-0094 D11); a local ACP adapter
   (`studio agent acp <project>`) for editors; others on request.

### 10.2 Spikes

| | Question | How |
|---|---|---|
| S1 | Does OpenChamber 2.8.2 give the server it starts a password, and can it use a given server (`OPENCODE_HOST`, `OPENCODE_SKIP_START`, `OPENCODE_PASSWORD`)? | Run the image, read the extension's spawn, call the loopback server without credentials |
| S2 | Does an authenticated SSE route of a kit stream through the api-gateway past its 30 s (the deadline bounds the headers, as the model proxy's streams suggest), the portal's nginx (`/cf/`, `proxy_buffering off`) and the Ingress for an hour? | A test route that sends a comment every 15 s |
| S3 | Does `opencode acp` 2.4.4 load the Glasshouse configuration from `OPENCODE_CONFIG_CONTENT` (policies, permissions, the guard plugin, the relay provider) and honour `OPENCODE_DISABLE_PROJECT_CONFIG`; does it ask permissions over ACP; which data directory does it take and can a person have their own; does `session/load` replay from it? | The image, a stdio ACP client script, the guard's audit file |
| S4 | The fan-out: two clients of one person on one conversation; an approval answered by one; a reconnect with `Last-Event-ID` | Wave 2's code against S3's process |
| S5 | Construct's silent sign-in: `prompt=none` with a new public client in `persist:glasshouse`, loopback redirect, renewal; DPoP on the deployed Keycloak | A Construct development build against a test realm |
| S6 | `answers`: how much of a real conversation `VendorCodeIndex` catches, and what the one-line tool calls lose for the person | Replay recorded conversations through the filter |
| S7 | Memory and start time of an `opencode acp` per person in a 2 GiB session | Three people, one turn each |

## 11. Open questions for the owner

1. **Content level for Construct's chat in Glasshouse**: `full` on a trusted
   device (the default proposed here, equal to the IDE's chat in the same
   browser), or `answers` everywhere?
2. **One live server for both chats?** The ACP driver gives the remote chat
   its own agent process: the IDE's OpenChamber sees its conversations after a
   reload, not live. The fallback driver makes them one live server, at the
   cost of OpenCode's experimental API inside the Pod.
3. **Whose conversations:** strictly the person's own (proposed), or may a
   project's members read each other's in a shared session? The routes keep
   them apart either way; inside a shared session they are only as private as
   the workspace ([§6.4](#64-who-may-drive-which-agent), point 2). Private
   even from code a member runs needs them kept outside the session (the host
   writing them to the backend's store) or no shared sessions for the project.
4. **Presence:** may a remote chat keep a session alive, and for how long
   without activity (30 min proposed)?
5. **Does a turn go on after its client leaves** (proposed: yes, until its
   credential lapses or 60 min)?
6. ~~**MCP in Glasshouse:** on with `answers`, or off until device trust covers
   MCP clients too?~~ Decided 2026-12-23: on, `answers` at most, short-lived
   token and the person's rights; the device check is Construct's only.
7. ~~**The new privilege `session.agent`:** worth having, or is `session.open`
   enough?~~ Decided 2026-12-23: added.
8. **Where Construct runs the turn** (main process proposed, [§8](#8-changes-in-construct-browser)
   item 3): Construct's owner decides.
9. **ADR-0082's Codex path:** fold it into the host as one more driver (proposed),
   or retire it once OpenCode serves the outside callers? For Glasshouse
   decided 2026-12-23: not there (ADR-0094 D11); open for Studio.

## 12. Traceability

- **PRD**: [PRD](../prd/constructor-studio.md) — `cpt-studio-fr-theia-bridge`,
  `cpt-studio-fr-ide-session`, `cpt-studio-fr-ide-llm-proxy`.
- **Decision**: [ADR-0094](../adr/0094-an-outside-client-drives-the-sessions-agent-through-studio.md),
  extending [ADR-0082](../adr/0082-an-agent-outside-studio-asks-the-ide-agent.md).
- **Related**: [ADR-0030](../adr/0030-a-shared-session-is-many-people-each-as-themselves.md),
  [ADR-0039](../adr/0039-one-way-out-to-llm-providers.md),
  [ADR-0080](../adr/0080-the-ide-is-a-kit-behind-a-core-port-theia-or-vs-code.md),
  [ADR-0085](../adr/0085-an-organization-runs-within-limits-the-platform-sets.md),
  [ADR-0092](../adr/0092-the-core-guarantees-the-audit-and-the-audit-kit-keeps-it.md),
  [ADR-0093](../adr/0093-the-ide-is-a-micro-frontend-in-the-portals-document-not-a-frame.md);
  the device check today: [Construct Browser](../glasshouse/construct-browser.md);
  the plan: [Glasshouse plan](../glasshouse-plan.md).
- **Code read**: `kits/ide/theia/Dockerfile`, `kits/ide/theia/browser-app/package.json`,
  `kits/ide/theia/docker/entrypoint.sh`, `kits/ide/theia/studio/src/node/open-code-relay.ts`,
  `kits/ide/theia/studio/src/node/agent-runs.ts`,
  `kits/ide/theia/studio/src/common/glasshouse-boundary.ts`,
  `kits/ide/theia/studio/opencode/glasshouse-guard/index.js`,
  `kits/ide/theia/studio/opencode/glasshouse-guard/landlock.py`,
  `kits/ide/theia/studio/opencode/glasshouse-guard/shell/bash`,
  `deploy/helm/editions/glasshouse.yaml`,
  `deploy/helm/studio-web/templates/backend/sessions-netpol.yaml`,
  `studio-backend/src/studio_session/` (`proxy.rs`, `rest.rs`, `service.rs`,
  `access.rs`, `presence.rs`, `device.rs`, `config.rs`),
  `kits/ide/backend/src/` (`rest.rs`, `mcp.rs`),
  `studio-backend/crates/studio-kit-ports/src/audit.rs`,
  `keycloak/realm-studio.json`, `studio-frontend/nginx.conf.template`,
  `studio-frontend/src-app/app/auth/keycloakOidcProvider.ts`.
