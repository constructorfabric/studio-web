# The IDE boundary policy: decided by the server, applied by the IDE

What the Glasshouse boundary lets a session's agent and IDE do (#1146): the
commands the agent keeps, the paths it cannot change, the file kinds "text
files only" shows, the terminal, and whether a member may turn the boundary
off. The server decides it; the IDE applies what it receives and decides
nothing of its own.

## Two layers, the second only narrows

| Layer | Set by | Where |
|---|---|---|
| The ceiling | the installation, from its edition's values | Helm `backend.sessions.boundary` (`deploy/helm/editions/glasshouse.yaml` for Glasshouse), studio-session's `ide_boundary` |
| The narrowing | an organization's administrator (`access.manage`) | `PUT /studio-theia/v1/boundary-policy`, kept on the organization by the IDE kit |

The narrowing can:

- take shell commands away: an entry it lists stays only if one of the
  ceiling's globs covers it (`npm run *` covers `npm run test*`), so it can
  never add `go test*` where the ceiling has no such command;
- take file kinds away from "text files only";
- close the terminal; it cannot open one the ceiling closes;
- add protected paths;
- switch the boundary on and lock it; it cannot switch off or unlock what the
  ceiling switches on or locks;
- keep fewer of the agent's tools (`tools`) and of the environments deploys
  may go to (`deployTargets`), as it keeps fewer commands. Where the ceiling
  has no such list, the organization may set one of its own (#1303).

A product on another stack (Go, .NET, Python) gets its commands in the
installation's values, then each organization keeps what it wants of them.

`GET /studio-theia/v1/boundary-policy` answers the ceiling, the
organization's narrowing and the policy its sessions get. A change applies
to sessions started after it, and is gated in the organization's audit
(`ide_boundary.updated`).

## How the session gets it

studio-session joins the two layers at each launch
(`studio_kit_ports::ide_boundary::narrow`) and sets `STUDIO_IDE_BOUNDARY` on
the session: compact JSON, or `off` for no boundary. The variable comes from
the launcher, not from anything the session's user can change. The IDE reads
it (`kits/ide/theia/studio/src/common/glasshouse-boundary.ts`); under a policy
from the server, a session's own `STUDIO_GLASSHOUSE_BOUNDARY` no longer pins
anything, and a locked policy ignores the member's saved choice.

## Tools and deploy targets (#1303)

Two allow-lists, each absent when it limits nothing:

| Key | What | Enforced by |
|---|---|---|
| `tools` | The agent's tools it may call: OpenCode's own as `*` globs over the tool's name, and Studio's MCP tools as `mcp:` entries (below). | The Glasshouse guard (`kits/ide/theia/studio/opencode/glasshouse-guard`), in its `tool.execute.before` hook: a tool outside the list is refused with the rule `tool_not_allowed`, whatever OpenCode's configuration enables, subagents and Code Mode's nested calls included. Studio's MCP tools also by the IDE's relay and by studio-mcp. |
| `deployTargets` | The environments an organization's projects may be deployed to, `*` globs over the environment's name. | The delivery kit, on the server, at each deploy (`POST /studio-environments/v1/deployments`, a Research build that deploys itself, a built image's deploy): a deploy outside it answers 403 with reason `DEPLOY_TARGET_NOT_ALLOWED` and is noted as `deploy_target.refused`. |

OpenCode's tool names are those of the version the Glasshouse image pins
(`STUDIO_OPENCHAMBER_OPENCODE_VERSION`, 2.4.4: `read`, `glob`, `grep`,
`edit`, `write`, `patch`, `shell`, `todowrite`, `question`, `skill`,
`subagent`, `cd`, `webfetch`, `websearch`, and the rest of
`packages/core/src/tool/plugin` in that tag). Check them again when the pin
moves.

The Glasshouse edition's ceiling (`deploy/helm/editions/glasshouse.yaml`, and
the two Glasshouse compose files) gives `read`, `glob`, `grep`, `edit`,
`write`, `patch`, `shell` (still held to `shellAllow`), `todowrite` and
`mcp:@read`; no web fetch or search, no subagents or skills. It sets no
`deployTargets`: each organization sets its own.

The deploy check holds for whoever asks, a person in the portal as much as an
agent through MCP: the server cannot tell them apart, since the channel a
client names is a label, never proof (ADR-0094 D8). It reads the policy at the
time of the deploy (`studio_kit_ports::ide_boundary::deploy_targets`), so a
change applies to the next deploy, not only to sessions started after it.
Where the organization's narrowing cannot be read and a list is owed (the
ceiling has one, or the edition guarantees `ide-boundary`), only the
ceiling's list applies, and no deploy at all where the ceiling has none.

## Studio's MCP tools inside the boundary (#1303)

The agent may call the Studio MCP tools its policy's `tools` lists:

| Entry | Gives |
|---|---|
| `mcp:<glob>` | The tools whose name the glob matches (`mcp:spec_graph_*`). |
| `mcp:@read` | Every tool that only reads (its effect is `Read`, `readOnlyHint` in its annotations). |
| `mcp:@read:<glob>` | The tools that only read and whose name the glob matches. |

Under a ceiling of `mcp:@read`, an organization's `mcp:<glob>` keeps only the
read-only tools it matches (it is kept as `mcp:@read:<glob>`). No other entry
gives a Studio tool: `*` gives OpenCode's own tools only.

Where the policy lists any `mcp:` entry, the agent's configuration names
Studio's MCP server `studio` (its tools reach the agent as `studio_<tool>`),
reached through the IDE's relay at `/mcp`, which holds the person's bearer
for it. Three places hold the list:

- the guard refuses a `studio_<tool>` call that no `mcp:` entry gives by
  name; it sees names only, so for `mcp:@read` it leaves telling reads from
  writes to the other two;
- the relay lists only the allowed tools to the agent, answers a call of any
  other with `TOOL_NOT_ALLOWED` and reports it (`tool_not_allowed`), and
  forwards the rest with `X-Studio-Channel: agent` and `X-Studio-Workspace`;
- studio-mcp, for a call that says it comes from a session's agent, reads the
  workspace's organization's `tools` and refuses a tool outside them with
  `TOOL_NOT_ALLOWED`. Every such call is noted in the organization's audit:
  `mcp.session_agent_call`, or `mcp.session_agent_refused`.

What the server can tell: the agent has no Studio token of its own, so the
relay is its only way to studio-mcp, and the relay always says it is the
agent. A person calling studio-mcp with their own token and without those
headers is not limited there; the headers are a label, never proof. An outside
client's turn of the agent (`ide_agent_ask`) gets no MCP server at all.

## The session cannot loosen it (#1303)

The policy reaches the agent from outside what the session's user can change:

- `STUDIO_IDE_BOUNDARY` comes from the launcher. The guard reads it as well as
  its options, and its options never widen it: a command or a tool the launch
  does not list is dropped, a list the launch has cannot be dropped, and the
  launch's protected paths are always kept. A loosening found that way is
  ignored and reported as `policy_override`.
- OpenCode's configuration is written by the IDE backend
  (`OPENCODE_CONFIG_CONTENT`). `OPENCODE_DISABLE_PROJECT_CONFIG` and
  `OPENCODE_CONFIG_PROJECT_DISABLE` (which OpenCode 2 reads first) keep the
  workspace's `opencode.json` and `.opencode/` from being read, and
  `OPENCODE_CONFIG`, `OPENCODE_CONFIG_DIR`, `OPENCODE_PERMISSION` and
  `OPENCODE_TEST_HOME` are taken out of the agent's environment.
- OpenCode reads its global configuration from `$XDG_CONFIG_HOME/opencode`,
  and an earlier-loaded document's policies outrank a later one's, so the
  person's own `~/.config/opencode` could outrank the backend's. The OpenCode
  process gets its own `XDG_CONFIG_HOME` instead, never the IDE's plugin host:
  the Glasshouse image starts OpenCode through a root-owned wrapper
  (`/opt/glasshouse-opencode/opencode`, `kits/ide/theia/docker/glasshouse-opencode.sh`,
  named by `OPENCHAMBER_OPENCODE_PATH`) that points it at
  `/opt/glasshouse-opencode/config` (`STUDIO_OPENCODE_SEALED_CONFIG`), empty
  and not writable by the session's user, when the IDE backend asks for it
  (`STUDIO_OPENCODE_CONFIG_HOME`, set under the boundary). An outside
  client's turn sets it on its own process. Without the image's directory the
  backend prepares an empty one in its state directory, which the session's
  user can write.
- As a fallback, the agent's own configuration files the session holds (the
  workspace's, and the person's own where the image does not seal it) are
  written to the session's audit file and reported once to the organization's
  audit (`ide_agent.refused`, rule `policy_override`).
- In the Glasshouse image the guard the IDE loads is a root-owned, read-only
  copy (`/opt/glasshouse-guard`, `STUDIO_GLASSHOUSE_GUARD`), since `/app`
  belongs to the session's user.

Not covered: OpenCode also reads skills and agents from `~/.claude` and
`~/.agents`; they can describe an agent, never lift the guard's checks. The
OpenCode an Orca terminal runs (`opencode` on the PATH, version 1) is not
started by the IDE backend and gets none of this.

## What the allowed commands are, and are not

The guard keeps an allowed command from being turned into another one:

- the agent cannot change the `scripts` of any `package.json`, and a
  command's change to them is put back;
- the package managers' settings files (`.npmrc`, `.yarnrc*`,
  `.pnpmfile.*`) are protected paths: they can set the shell or the node
  options a script runs with, or a file to run, so the agent cannot write
  them and a command's change is put back or moved out;
- the same settings cannot be given on the command line instead
  (`--script-shell`, `--node-options`, `--userconfig`, pnpm's
  `--config.x`, a shortened form of one); words after `--` go to the
  script and are left alone;
- npm, pnpm and yarn may be pointed (`--prefix`, `--dir`, `--filter ./x`)
  only at folders of the workspace the guard checks: not `node_modules`,
  `target` or `.git`, which it leaves out, and not outside the workspace
  (`~` counts as the home folder, and a link counts as where it leads);
- the same goes for the folder a command runs in (the shell tool's
  `workdir`), which may not be a protected folder either; a command's paths
  are read from that folder;
- a file or folder a command names is protected through a link to it too.

That is a fence, not a wall. `npm test`, `npx jest` and `cargo test` run the
tests, and the configuration a test runner loads, that the agent writes
freely: an allowed command runs the agent's own code by design. So the list
of allowed commands is not the security boundary, and it does not limit
reading: a test can read any file the session can read, `.env` included, and
print it in its output, though the agent's own read of `.env` is refused.

The agent is told the same in the notice the guard adds to its instructions:
the list limits which commands start, not what they do, so it should not
write code that reads secret files or files outside the workspace, or prints
them. That asks the model; it enforces nothing. The notice claims the write
limit only where the lock is in force, and does not say commands cannot reach
outside the workspace: they can read there.

What holds whatever the command runs:

- the session reaches only the hosts its egress allows
  (`docs/glasshouse/session-egress.md`);
- a command writes only in the workspace and its temp folder, and protected
  paths are put back (or, under `lock`, cannot be written);
- what leaves for an agent outside the deployment passes the safe-answers
  check (`docs/mcp.md`).

## Fails closed

Where the edition's file guarantees `ide-boundary` (Glasshouse), a session
never goes without a policy. It gets the strictest one (on, locked, no
command, no visible file kind, no terminal, no tool, no deploy target, the
ceiling's protected paths)
when:

- no installation policy is configured;
- the configured one is not a JSON object;
- the organization's narrowing cannot be read.

Elsewhere an unreadable installation policy gives the strictest one too, and
an unreadable narrowing gives the strictest one wherever the installation has
a boundary.

## Not yet

- No screen: the narrowing is set through the API. The IDE kit has project
  screens only; an organization settings screen is a follow-up.
- No per-project-type layer: a project type narrowing an organization's
  policy is a follow-up of the same rule.
- The policy covers what the boundary covered before #1146. What an
  extension may do, and copy and paste, follow the boundary's switch and are
  not fields of their own.
