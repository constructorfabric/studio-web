# Only OpenCode inside Glasshouse; outside agents get answers, not vendor code

A product decision, agreed on 2026-12-23 by the Glasshouse product owner with
the two leads of the track it concerns. Recorded in
[ADR-0094 D11](../adr/0094-an-outside-client-drives-the-sessions-agent-through-studio.md#d11-amendment-2026-12-23-only-opencode-inside-glasshouse-no-vendor-code-to-outside-agents),
which amends D6 (the `answers` content level) and D9 (`ide_agent_ask`).
Tracking issue: #1314. Holds for the nearest phases; widening it is a new
decision, not a configuration change.

## The decision

1. **No vendor code or artifact leaves the Glasshouse boundary.** A local or
   outside agent (a person's own Claude Code, Codex, Cursor, any MCP or A2A
   client) is an orchestrator and planner. When it needs to know something
   about the vendor's project, it asks the Glasshouse agent, which answers in
   summaries and never cites the vendor's code: no "N lines" allowance, since a
   determined agent rebuilds a file over many shots. The company's own code,
   written on top of the vendor's, is available to the local agent.
2. **Only OpenCode runs inside Glasshouse.** No Codex, no Claude Code, no
   other lab's harness. Claude Code is closed; Codex is open source, but each
   extra agent needs its own guard, filter and review of every release.
   Commercial *models* stay allowed through Token Factory, and the vendor
   chooses which.
3. **`ide_agent_ask` goes through OpenCode under the boundary**, not Codex
   read-only. Until it does, it is refused in Glasshouse.

## What enforces it

| Where | What |
|---|---|
| `kits/ide/theia/Dockerfile`, stage `glasshouse` (the `rust` stage too) | Neither image has the Codex CLI, the Claude Code CLI, the Claude Agent SDK, the codex wrapper or the two assistant extensions (`anthropic.claude-code`, `openai.chatgpt`): only the default Studio target installs them. The vendored codex binary of `@openai/codex-sdk` is removed, and the build fails if any of them is there. |
| `kits/ide/theia/Dockerfile`, stage `build-glasshouse` | The Glasshouse IDE is built without Theia's Claude Code and Codex chat agents (`@theia/ai-claude-code`, `@theia/ai-codex`) and without `studio-agent-credentials` (`kits/ide/theia/agent-credentials`), the extension that rebinds them; the studio extension no longer depends on either agent, so nothing brings them back. The `glasshouse` stage removes `@openai/codex-sdk` and fails if the IDE's app still names either agent (#1321). |
| `kits/ide/theia/docker/entrypoint.sh` | Sets Codex up only where the binary exists. |
| `studio-backend/src/studio_session/service.rs` | Where the edition guarantees `opencode-only`, a session is told no model name only Codex or Claude Code reads (`STUDIO_CODEX_*`, `ANTHROPIC_MODEL` and the like); OpenCode's stay (#1321). |
| `kits/ide/theia/studio/src/node/orca-cli.ts` | The Agents panel offers only the agents the image names (`STUDIO_SESSION_AGENTS=opencode`), whatever else is on PATH (#1321). |
| `kits/vendor-code/backend/src/session_origin.rs` | A session opening a share's copy is told the commits of the vendor's snapshots in it (`STUDIO_VENDOR_REVISION`), from the kit's own record of what it copied, never from the repository, which a session can write (#1320). |
| `studio-backend/editions/glasshouse.json` | `guarantees` holds `opencode-only`. |
| `kits/ide/backend/src/rest.rs` | `POST /studio-theia/v1/agent-runs`, the route behind `ide_agent_ask`, runs the turn on OpenCode (`agent: opencode`, the default there) and read-only where the edition guarantees `opencode-only`; Codex, or a run that writes, answers 403 with reason `AGENT_NOT_ALLOWED_IN_GLASSHOUSE`. The audit notes the ask (`ide_agent.asked`, with the harness) and, once, how much the filter withheld from the answer (`ide_agent.answered`: counts only) (#1319). |
| `kits/ide/theia/studio/src/node/agent-runs.ts` | The session holds the same line where its image says `STUDIO_SESSION_AGENTS=opencode` or its launch locks the boundary on: a second door, for a session reached without the backend's check. A turn there goes to OpenCode and its answer through the answers filter; where OpenCode cannot run (no program, no relay, no workspace), the run is refused with the same code, never degraded (#1319). |
| `kits/ide/theia/studio/src/node/opencode-ask.ts` | One read-only turn of OpenCode for an outside client: `opencode run --format json` with the IDE chat's configuration (the relay as the only provider, the caller's token held by the relay for the turn, the boundary's policies and guard), no shell whatever the policy allows the chat, and edit, write and patch denied. Steps reach the client as tool names only (#1319). |
| `kits/ide/theia/studio/src/node/glasshouse-answers.ts` | The answers filter for outside clients: one line of vendor code is withheld, and so is every code block holding one and every inline quote of one; a sentence, heading or table row copied from one of the vendor's documents is withheld too; the company's code and documents added after the vendor's import pass. Every OpenCode answer to an outside client in Glasshouse goes through it (#1319). |

## What it does not settle

- **The network.** Limiting the agents does not keep the code in on its own: a
  session that reaches the internet can send code anywhere through a terminal,
  a package script or a build. The session must reach only Studio and
  Glasshouse, the company's Git and a package mirror (#1224, #1103, #1101).
- **The model provider.** A provider reads whatever an agent sends it,
  OpenCode's turns included. If Token Factory forwards a turn to a Claude or GPT
  model, the vendor's code in that turn reaches Anthropic or OpenAI. Which
  models a share may use is the vendor's choice: the share's model list
  (#1307).
- **Paraphrase.** The filter withholds the vendor's lines, not a retelling of
  them in other words. The guard tells the agent to answer in its own words and
  not quote; the audit covers the rest.

## Follow-ups

Done: `ide_agent_ask` runs through OpenCode, read-only, with the filtered
answer (#1319); the session is told the revisions of the
vendor's snapshots (`STUDIO_VENDOR_REVISION`, #1320), so the company's code
passes the filter; Theia's own Codex and Claude Code chat agents are left out
of the Glasshouse IDE build, and Orca's agent list is kept to OpenCode
(#1321).
