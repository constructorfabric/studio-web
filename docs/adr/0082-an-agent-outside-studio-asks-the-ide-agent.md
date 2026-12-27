---
type: adr
status: proposed
date: 2026-12-03
---

# ADR-0082: An agent outside Studio asks the coding agent in a project's IDE session

**ID**: `cpt-studio-adr-an-agent-outside-studio-asks-the-ide-agent`

Status: **proposed** (proof of concept) · Date: 2026-12-03 · Builds on `cpt-studio-adr-theia-backend-bridge` (ADR-0022), `cpt-studio-adr-a-shared-session-is-many-people-each-as-themselves` (ADR-0030), `cpt-studio-adr-ide-runtime-port` (ADR-0080) · Extended by [ADR-0094](0094-an-outside-client-drives-the-sessions-agent-through-studio.md): the OpenCode agent, conversations, a stream and approvals, for Construct Browser's chat and MCP

## Context and Problem Statement

The coding agent in a project's IDE session is the one adapted to the project: it works on the session's
checkout, with the project's instructions, tools and model. A developer who works with an agent of their own
outside Studio -- Claude Code on a laptop -- cannot ask it anything. The agent's conversation lives in the IDE's
browser window; the backend relays only the agent's model calls (`studio-llm-proxy`), and neither the control
channel (ADR-0022, ADR-0080 §4) nor Studio's MCP server has a way to send the agent a message.

Glasshouse needs exactly this: a company's developer keeps the AI assistant they know, and the work happens in
Glasshouse, on code that never leaves it.

## Decision Drivers

- The answer must come from the same agent the IDE runs, not from the bare model: the model alone has no access
  to the project.
- The caller acts as themselves (ADR-0030): their own token is the turn's model credential, and they read back
  only their own runs.
- One way in for an outside agent: Studio's MCP server, where every tool goes through the REST API as its caller.
- Nothing new reaches the session that the IDE's own agents do not already get.

## Considered Options

1. **The control channel runs the IDE's agent headless; the backend exposes it; MCP tools wrap it.** (chosen)
2. **Drive the IDE's chat panel in a browser** (automation of the portal page). Rejected: it depends on the
   panel's markup, needs a browser per question, and has to present itself as Construct Browser to get past
   Glasshouse's IDE gate.
3. **Run a second agent in the backend.** Rejected: it would not be the session's agent -- no checkout, no
   project instructions, a different set of tools -- and it duplicates what the session already runs.
4. **Expose the session's agent directly (A2A or a port on the session).** Rejected for now: a second door into
   the session, outside the backend's membership check and the gateway.

## Decision Outcome

Chosen option 1.

1. **A capability and two control methods.** `kits/ide/bridge/protocol.json` gains the capability `agent` and the
   methods `agentAsk` and `agentRun`. Theia flags it; VS Code does not (its image has no agent CLI), and the
   backend answers a VS Code session with the "this IDE cannot …" sentence before any call.
2. **Theia runs the panel's own agent.** `kits/ide/theia/studio/src/node/agent-runs.ts` starts a turn of Codex through
   `@openai/codex-sdk`, the way the patched `@theia/ai-codex` does: the same binary (`THEIA_CODEX_PATH`), the
   same endpoint (`OPENAI_BASE_URL`, Studio's provider proxy), the caller's token as `apiKey`. A turn is
   `read-only` unless the caller asks for `workspace-write`. Runs are kept in memory (at most two running and
   fifty kept per session, a turn given up after fifteen minutes); the token is never logged or returned.
3. **Two routes.** `POST /studio-theia/v1/agent-runs?project_id=` answers 202 with the run;
   `GET /studio-theia/v1/agent-runs/{run_id}?project_id=` reads it. The backend passes the caller's bearer token
   and subject id; the session's membership check is the one every studio-theia route uses.
4. **Two MCP tools.** `ide_agent_ask` starts a turn and waits for it up to 25 seconds (under the gateway's 30);
   `ide_agent_wait` waits on one still running. The `ide` kit claims them. `ide_agent_ask` counts against a
   per-person limit, 30 an hour by default (`gears.studio-mcp.config.tool_calls_per_hour.ide_agent_ask`).
5. **Who may ask.** Asking needs the member privilege `session.open`, and `workspace-write` also needs
   `document.edit`, answered by studio-user's `OrgAuthority::may_use` for the caller's organization: on the roles
   model the privilege (a grant, or the owner), on the `tenant` model every active member, as every member opens
   the IDE today. An access config that cannot be read denies. Without studio-user nobody may ask.
6. **Audit.** Every question is recorded (`ide_agent.asked`): who, the project, the run, the sandbox and the
   question's length -- never the question, which may quote code.

### Consequences

- Good: an outside agent asks the project's agent with one tool call, as its person, through the one MCP server.
- Good: no new credential in the session; the token is the caller's, per turn, as for the IDE's own agents.
- Bad: the run is a private record in the session (rule D2 of `docs/api-conventions.md` wants work observed
  through `studio-tasks`); a restarted session forgets its runs. Acceptable for a proof of concept.
- Bad: the project needs a live session. The routes do not start one; an idle session is reaped after fifteen
  minutes even while a turn runs.
- Bad: the turn's environment holds the caller's token inside a session shared by its members, as the IDE's
  own agent turns already do (ADR-0030's open question). Before this leaves the proof of concept, the token is
  exchanged for a credential only `studio-llm-proxy` accepts, for the one run.
- Bad: the other studio-theia routes (the commit and push queue among them) still check membership only; this
  decision checks a role for its own two routes and leaves those as they are.

## Confirmation

- Unit tests: `agent-runs.test.ts` (token, ownership, sandbox, failures, the two-turn limit),
  `studio_theia::mcp` tests, and the protocol contract tests on each side.
- On a local stack: ask `ide_agent_ask` through `/cf/studio-mcp/v1/messages` with a member token while the
  project's session is up, and read the agent's answer.

## Traceability

- `cpt-studio-fr-theia-bridge`
