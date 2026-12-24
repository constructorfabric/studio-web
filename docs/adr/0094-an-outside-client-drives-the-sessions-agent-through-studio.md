---
type: adr
status: proposed
date: 2026-12-18
---

# ADR-0094: An outside client drives the session's coding agent through Studio: ADR-0082's agent runs, extended to OpenCode, conversations, a stream and approvals, Construct Browser's chat first

**ID**: `cpt-studio-adr-an-outside-client-drives-the-sessions-agent-through-studio`

Status: **proposed** · Date: 2026-12-18 · Amended 2026-12-23 ([D11](#d11-amendment-2026-12-23-only-opencode-inside-glasshouse-no-vendor-code-to-outside-agents): only OpenCode inside Glasshouse; outside agents get answers without vendor code) · Extends ADR-0082 (an agent outside Studio asks the IDE agent: its routes, rights, limits, audit and control methods are the base, and its rejection of a door of the session's own stands) · Builds on ADR-0030 (each person as themselves in a shared session), ADR-0039 (one way out to the model providers), ADR-0079 (kits reach the core through ports), ADR-0080 §4 (one control channel) and ADR-0092 (the audit) · Companion: the device-trust decision for Construct Browser (in progress) · Design: [`docs/design/session-agent-for-outside-clients.md`](../design/session-agent-for-outside-clients.md) · Accepted only once spikes S1 to S3 of the design pass

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Decision Drivers](#decision-drivers)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [D1. One door: Studio's agent API in the `ide` kit, over the control channel](#d1-one-door-studios-agent-api-in-the-ide-kit-over-the-control-channel)
  - [D2. Studio's own contract, in ACP's vocabulary](#d2-studios-own-contract-in-acps-vocabulary)
  - [D3. In the session: one agent per person, driven over ACP on stdio](#d3-in-the-session-one-agent-per-person-driven-over-acp-on-stdio)
  - [D4. Credentials: three hops, none reused](#d4-credentials-three-hops-none-reused)
  - [D5. Who may drive which agent](#d5-who-may-drive-which-agent)
  - [D6. The boundary: a narrow door and a content level](#d6-the-boundary-a-narrow-door-and-a-content-level)
  - [D7. Lifecycle, presence and limits](#d7-lifecycle-presence-and-limits)
  - [D8. Audit](#d8-audit)
  - [D9. MCP](#d9-mcp)
  - [D10. What Construct Browser changes](#d10-what-construct-browser-changes)
  - [D11. Amendment 2026-12-23: only OpenCode inside Glasshouse, no vendor code to outside agents](#d11-amendment-2026-12-23-only-opencode-inside-glasshouse-no-vendor-code-to-outside-agents)
  - [Consequences](#consequences)
  - [Confirmation](#confirmation)
- [Pros and Cons of the Options](#pros-and-cons-of-the-options)
- [More Information](#more-information)
  - [Waves](#waves)
  - [Open questions](#open-questions)
- [Traceability](#traceability)

<!-- /toc -->

## Context and Problem Statement

A Glasshouse session holds a vendor's code, and its coding agent — OpenCode 2
under OpenChamber, with the Glasshouse boundary, guard and model relay — is
the one adapted to that code. People reach it only in the IDE's browser
window. The chat they use everywhere else is Construct Browser's: the column
beside every page of the Electron browser whose Glasshouse page opens Studio.
That chat today talks to the person's own model or a local Claude Code, keeps
its conversations on the computer and feeds them to a profile; it has no
notion of a remote agent.

The owner wants Construct Browser's chat to drive the session's agent, the
code staying in the session; and, behind it, other clients and agents through
Studio's MCP.

Three things make it more than wiring:

- OpenCode's server is not a chat API. It is a whole-machine API — files, shell,
  terminals, configuration, credentials, plugins, pairing and tunnels, about
  200 operations in 2.4.4, most marked experimental — behind one Basic
  password, with no route-level control, and its routes are not tool calls the
  boundary's permissions or guard see (design §5.2).
- OpenCode's 2.x server API broke 1.x's, and nothing versions it. The image
  carries one of each (1.18.30 on `PATH`, 2.4.4 under OpenChamber).
- ADR-0082 already gives outside callers a door to the session's agent — REST
  in the `ide` kit, the control channel, rights, limits, audit, MCP — and
  rejected a port of the session's own. But it drives Codex, not OpenCode;
  answers by polling; has no approvals; and keeps runs in memory.

## Decision Drivers

- **One door into a session, Studio's.** No new port, ingress or passthrough;
  ADR-0082's rejection of a second door stands.
- **The code stays in the session.** What leaves is what the agent says, at a
  level the organization chooses; nothing reads files, runs commands or changes
  the agent's configuration from outside.
- **The agent outside is the agent inside**: the same boundary, guard, model
  relay and egress as the IDE's chat.
- **Each person as themselves** (ADR-0030): their token for the model, their own
  conversations, in a shared session too.
- **A contract Construct can keep**, through OpenCode's majors and other agents.
- **Everything through MCP**, and every attach, prompt and approval audited
  (ADR-0092).
- **Reuse what exists**: ADR-0082's routes and rights, the control channel, the
  relay, the presence record, the gateway's streams.

## Considered Options

1. **Extend ADR-0082**: Studio's own narrow agent API in the `ide` kit, the
   control channel to the session, a driver in the IDE's node. *(chosen)*
2. **Forward OpenCode's HTTP API through the session proxy**, at
   `/studio-session/v1/sessions/{id}/agent/…`, behind a route allowlist, the
   proxy adding OpenCode's password.
3. **ACP end to end**: Studio terminates ACP's draft remote transport
   (WebSocket at `/acp`) and Construct's chat speaks ACP.
4. **Publish OpenCode's port** on the session's Service or an ingress of its
   own, keyed by the gate token or OpenCode's password.
5. **OpenChamber's web UI** behind the IDE proxy instead of Construct's chat.
6. **A separate agent gateway service** in front of the sessions.

## Decision Outcome

Chosen option 1: it is the only one in which the door is as narrow as a chat,
owned by Studio, and already carries the rights, limits and audit outside
callers need. Option 2 is the one most worth recording, because it is what a
first draft reached for (see [Pros and Cons](#pros-and-cons-of-the-options)).

### D1. One door: Studio's agent API in the `ide` kit, over the control channel

- The routes are the `ide` kit's (gear `studio-theia`), beside ADR-0082's,
  authenticated, keyed by `project_id`, acting as the caller.
- The backend reaches the session over the control channel it already has
  (`/internal/ide/v2/*`, the session's control token). The live stream to the
  client is made by the backend from long polls of the session (each under
  20 s), so the gate, the session's Service, the IDE proxy, nginx and the
  session's NetworkPolicy do not change.
- The routes reach a session wherever ADR-0082's do, on either session
  driver.

### D2. Studio's own contract, in ACP's vocabulary

Routes (design §6.2): the caller's conversations; a conversation's messages;
`POST /studio-theia/v1/agent-runs` extended with `agent` and
`conversation_id`; ADR-0082's `GET` of a run; a conversation's events as
`text/event-stream` with `Last-Event-ID`; an approval's answer
(`allow_once`, `allow_always`, `reject_once`, `reject_always`, first answer
wins); a run's cancel. The events and the answers are named after ACP's
`session/update`, `session/request_permission` and stop reasons, so an agent
that speaks ACP maps onto them one to one and an ACP editor can be served by a
local adapter later. The control channel gains the capability
`agent_conversations` and the methods `agentConversations`, `agentMessages`,
`agentEvents`, `agentPermission`, `agentCancel`; `agentAsk` takes `agent` and
`conversationId`.

*Alternatives:* OpenCode's API on the wire (option 2), ACP on the wire
(option 3).

### D3. In the session: one agent per person, driven over ACP on stdio

- The IDE's node gains an agent host beside `agent-runs.ts`. Per person it
  starts one agent process on demand and speaks ACP to it over stdio, the
  protocol's official transport. For Glasshouse it is OpenCode 2's
  `opencode acp`, with the configuration the IDE's chat gets
  (`OpenCodeConnection.process`: relay provider, boundary policies and
  permissions, guard plugin, `OPENCODE_DISABLE_PROJECT_CONFIG`) and a data
  directory of the person's own.
- The host is that process's one ACP client; it declares no `fs` and no
  `terminal` capability, so the agent works with its own tools on the session's
  files; it fans updates out to the person's clients and keeps a bounded buffer
  per conversation for reconnects.
- Codex and Claude Code have ACP adapters; ADR-0082's Codex SDK path becomes
  one more driver behind the same methods, in Studio only. Inside Glasshouse
  the host drives OpenCode alone (D11): no other harness runs there.
- **Fallback**, if spike S3 finds `opencode acp` 2.4.4 cannot carry the
  Glasshouse configuration, or if the owner wants the IDE's chat and the remote
  chat live on one server: a per-person `opencode serve` on loopback with a
  password only the host knows, driven through `@opencode/client`, with
  OpenChamber pointed at it. The contract of D2 does not change either way.

### D4. Credentials: three hops, none reused

1. **Client → Studio**: the person's Studio token. Construct's main process
   gets it silently with Authorization Code, PKCE and `prompt=none` in the
   Glasshouse page's partition, where Keycloak's session already is, through a
   new public client `construct-browser` with a loopback redirect; the access
   token stays in main's memory, the refresh token in the system keychain; the
   window and the page never hand one over. Every call carries the device proof
   of the companion device-trust decision once it lands (a device key in
   Construct's main process, a short device-bound credential renewed against a
   server challenge, a DPoP-bound refresh token); until then the
   `Construct/<version>` check of today.

   **An outside agent over MCP or A2A** (Claude Code, Codex or Cursor on the
   person's computer) uses a short-lived token of its own: valid only for the
   agent routes and the MCP gateway, living about 15 minutes, revocable, with
   no long-lived refresh token on the computer. It is never the person's full
   Studio token. It carries no device proof: on a computer Studio does not
   control, nothing can prove which program holds a token, so a device check
   there would prove nothing. Studio checks the token and the person's rights
   (D5), and D6 caps what such a client receives.
2. **Studio → session**: the session's control token. Never the person's token
   as a door key.
3. **Session → model**: the caller's current token, passed by the backend on
   every control call and registered with the relay under the person's key, as
   ADR-0082 and the IDE's chat do. A turn whose person has had no client call
   for longer than the token lives fails its next model call and stops. A later
   wave exchanges it for a credential only `studio-llm-proxy` accepts.

   An outside agent's short-lived token (point 1) never reaches the relay:
   the model proxy does not accept it, and it stays valid only for the agent
   routes and the MCP gateway. For an outside agent's turn the backend
   exchanges it, on the server, for a model credential of the same person
   that only `studio-llm-proxy` accepts, as short-lived and revocable, and
   registers that with the relay. Until that exchange exists, a session
   takes no turn from an outside agent: it is refused, not run on another
   credential.

### D5. Who may drive which agent

In order: the project's live session the caller may have (`get`, `is_for`,
`may_reach`; 404 otherwise); only the caller's own agent and conversations,
also in a shared session; ADR-0082's privileges (`session.open`, plus
`document.edit` for an agent that may change files) and a new privilege,
`session.agent`, which every outside client needs, so an organization can open
the door to some members only (decided 2026-12-23);
accepted terms (ADR-0081 §3); the organization's policy; the device; the
limits of D7.

### D6. The boundary: a narrow door and a content level

- **By construction**, nothing reads a file, lists the tree, runs a command,
  opens a terminal or changes the agent's configuration, credentials, plugins or
  MCP servers from outside: there is no route for it, and the host calls none of
  OpenCode's server routes. No allowlist over OpenCode's API exists to fall
  behind its releases.
- **The agent is bound as in the IDE**: the same permissions, policies, guard,
  model filter and egress. An approval answers only what the agent's rules
  leave to `ask`.
- **What the agent says** leaves at the organization's **content level** per
  client class, applied in the host so withheld content never leaves the Pod:
  `full` (what the IDE's chat shows), `answers` (the agent's own words about
  the vendor's code, never the code: no citation and no verbatim of it at
  all, not a long quotation, not a few lines, not one, since a determined
  client rebuilds a file from many short quotes; every line of the vendor's
  code in the text, and every code block holding one, is withheld by the
  answers filter, `glasshouse-answers.ts`; the company's own code, written
  on top of the vendor's, is not withheld; tool calls as one line; approvals
  without diffs), `off`. The vendor's code is the workspace as of the
  vendor's import; until the session knows that revision every tracked code
  file counts as the vendor's, and the company's code is withheld with it
  (D11). The device check is Construct Browser's only: `full` for Construct
  on a trusted device, `off` for Construct while its device check fails.
  MCP, A2A and every other client are checked by their short-lived token
  (D4) and the person's rights, and receive `answers` at most. That ceiling
  is in the host's code: no edition value or organization policy raises it. The
  guard tells the agent in a remote conversation to answer in its own words
  and never quote the vendor's code: the filter is the backstop, not the
  instruction.
- **Policy** lives in the edition's values (`backend.sessions.agentClients`:
  `enabled`, `device` for Construct's class, a content level per client
  class up to the ceiling above), narrowed per organization; an organization
  may turn MCP and A2A off altogether.

### D7. Lifecycle, presence and limits

- The client launches a session with the portal's route when none runs; the
  agent routes never launch one.
- An agent process starts on a person's first call and stops after 15 minutes
  with no call and no running turn, and with the session; conversations stay
  on the workspace volume.
- An open event stream counts as presence for the reaper, through a core port
  that lends the kit `studio_session`'s presence record; a stream with no
  prompt, answer or reconnect for 30 minutes stops counting.
- A turn outlives its client and ends with a stop, its credential, 60 minutes,
  or the session.
- Limits: ADR-0082's per-person MCP rate; at most 4 running turns per session
  (ADR-0082 had 2) and 1 per conversation; at most 4 open streams per person.
  Nothing new is counted against ADR-0085's quotas: the session and the model
  tokens count as the same turn in the IDE does.

### D8. Audit

Through ADR-0092's handle, by the `ide` kit, with a new channel value `client`
and the client's name from `X-Studio-Client` in the detail; never a prompt, an
answer, a file or a diff:

- `ide_agent.asked`, noted (ADR-0082's), gains agent, conversation, client,
  device and content level;
- `ide_agent.watched`, **gated**: an event stream opens or messages are read,
  which starts moving what the agent sees to a device outside the session — the
  class ADR-0092 D5 gates; under Glasshouse's guarantee a stream whose event
  cannot be kept is refused;
- `ide_agent.permission_answered` and `ide_agent.cancelled`, noted;
- refusals as `request.refused`.

`X-Studio-Client` is what a client says about itself: a label in the audit,
never a reason to trust it.

The model calls stay gated `model.called` events, their content in the
transcript store (ADR-0092 D11).

### D9. MCP

The `ide` kit's tools: `ide_agent_conversations`; `ide_agent_ask` (extended
with `agent` and a conversation); `ide_agent_wait` (extended: events after a
cursor, pending approvals); `ide_agent_answer`; `ide_agent_stop`. Through the
same REST, as the caller, at the `answers` level, or lower if the organization
says so.

**A2A**, for agents that speak it, is an adapter onto the same REST: the same
token, checks, limits, audit and `answers` ceiling. It is not a second door.

**`ide_agent_ask` under the Glasshouse boundary (pilot).** Today the tool runs
Codex directly in the session (ADR-0082's path, `agent-runs.ts`), outside
OpenCode's Glasshouse boundary, guard, model filter and egress, and returns
its answer and steps unfiltered. In a session with the boundary the tool runs
only when both hold:

1. the turn runs through the OpenCode agent and the host of D3, under the
   Glasshouse boundary, guard and model filter. There is no Codex
   alternative in Glasshouse (D11): Codex does not run there at all, under
   the boundary or not. `read-only` does not qualify either: it limits writes
   to the workspace, not what reaches the model;
2. the answer leaves through the `answers` filter of D6: no vendor code at
   all, each step one line, no diffs and no command output. This filter
   protects what the client receives; it does not stand in for point 1.

Both hold since #1319: the turn runs on OpenCode, read-only, with the IDE
chat's configuration (relay, boundary policies, guard), and its answer leaves
through the `answers` filter. Where they cannot hold -- Codex asked for, a turn
that writes, a session where OpenCode cannot run -- the turn is refused, not
degraded, and the refusal
covers both doors: the `ide_agent_ask` tool and the agent-runs REST route it
calls (`/studio-theia/v1/agent-runs`), which a caller can reach directly. The
refusal carries the stable reason `AGENT_NOT_ALLOWED_IN_GLASSHOUSE`: the
backend refuses where the edition guarantees `opencode-only`, and the session
refuses where its image says `STUDIO_SESSION_AGENTS=opencode` or its launch
locks the boundary on. Studio without the boundary keeps ADR-0082's behaviour.

### D10. What Construct Browser changes

Not Studio's to make, listed so the two sides agree (design §8):

- a new conversation kind, "the Glasshouse session", whose turn is an external
  turn to the API of D2, chosen when the conversation starts and never mixed
  with the local model, Claude Code or the app's tools;
- nothing of it on the computer: not in the agent's files (or encrypted and
  deleted with the conversation), not on a paired phone, not in the profile,
  recall, search or feedback;
- the turn, the token and the device proof in Electron's main process
  (recommended: the background agent's socket is open to every program of the
  person, and the agent does not run on Windows), or, if Construct prefers,
  `chat-core`'s external turn with the token and proof lent per call;
- the silent sign-in of D4 with `construct-browser`, never a token taken out
  of the page;
- the calls with the bearer, the device proof, `Construct/<version>`,
  `X-Studio-Channel: client` and `X-Studio-Client`; the stream with
  `Last-Event-ID`;
- picking or launching the project's session; approvals with the four
  answers; Stop;
- the Glasshouse page's restrictions while such a conversation is on screen:
  hidden from captures where possible, no copy out, no print or save, links
  opened in the Glasshouse page.

### D11. Amendment 2026-12-23: only OpenCode inside Glasshouse, no vendor code to outside agents

Agreed on 2026-12-23 by the Glasshouse product owner with the two leads of
the track it concerns, and recorded here as the owner relayed it.

1. **No vendor code or artifact leaves the Glasshouse boundary.** An agent
   outside, a person's local agent or any MCP or A2A client, is an
   orchestrator and planner only. When it needs to know something about the
   vendor's project it asks the Glasshouse agent, which answers in summaries
   and never cites the vendor's code. There is no allowance of a few lines:
   a determined agent rebuilds the code over many shots. The company's own
   code, written on top of the vendor's, is available to the local agent.
   D6's `answers` level is amended to that.
2. **Only OpenCode runs inside Glasshouse** for the nearest phases. No Codex,
   no Claude Code, no other lab's harness: Claude Code is closed, and each
   extra agent, open source or not, needs its own guard, filter and review of
   every release. Commercial *models* stay allowed through Token Factory, and
   the vendor chooses which. The Glasshouse session image carries no Codex
   and no Claude Code (CLI, SDK or extension); the edition guarantees
   `opencode-only`.
3. **`ide_agent_ask` goes through OpenCode under the boundary**, not Codex
   read-only. Until the host of D3 runs it with the filtered answer, it and
   the agent-runs route are refused in Glasshouse (D9), not degraded.

Not settled by this amendment, and named so nobody reads it as more than it
is: restricting the agents does not by itself keep the code in, and a model
provider still reads what any agent sends it (see Consequences).

### Consequences

- Good: Construct's chat reaches the Glasshouse agent with nothing of
  OpenCode's server exposed, and Studio's rights, policy, device check and
  audit in front of every call.
- Good: one contract for every outside client and for MCP, independent of
  OpenCode's majors; other agents join through ACP adapters behind it.
- Good: no change to the gate, the Service, the IDE proxy, nginx or the
  NetworkPolicy; ADR-0082's PoC grows into the path instead of a second one.
- Bad: the remote chat's conversations live in the person's own agent process;
  with the ACP driver the IDE's OpenChamber sees them after a reload, not live
  (the fallback driver would, at the cost of OpenCode's API inside the Pod).
- Bad: an agent process per person costs memory in the session (spike S7).
- Bad: what the agent writes may still quote code at `full`; that level is
  for Construct on a trusted device only, and the audit makes it a decision of
  the organization, not a guarantee.
- Bad: at `answers`, what the agent says still leaves the perimeter: to the
  person's local agent and on to its model provider. No line of the vendor's
  code does (D11), but a description of it does, and so does code retold in
  other words, which no filter of exact lines catches. Glasshouse accepts this
  as a remaining risk, covered by the guard's instruction, the audit and the
  limits; an organization that does not accept it turns MCP and A2A off.
- Bad: until the session knows the revision of the vendor's import, the
  answers filter counts every tracked code file as the vendor's and withholds
  the company's own code too: safe, not yet what D11 allows.
- Bad: restricting the agents to OpenCode is not enough by itself. A session
  that can reach the internet can send the code anywhere through the
  terminal, a package script or a build. The session's network must reach
  only Studio and Glasshouse, the company's Git and a package mirror; that
  is tracked separately (#1224, #1103, #1101), and D11 does not stand in
  for it. For Pod sessions #1224 closes it: the edition guarantees
  `session-egress-closed`, and a launch without the chart's closed policy is
  refused ([session-egress](../glasshouse/session-egress.md)).
- Bad: the model provider still sees the code any agent sends it, OpenCode
  included. If Token Factory forwards a turn to a Claude or GPT model, the
  vendor's code in that turn reaches Anthropic or OpenAI. Which models a
  share may use is therefore the vendor's choice: the share's model list
  (#1307), not Studio's default.
- Bad: the stream is made from long polls of the session: one control call per
  20 s per open stream, and events arrive with the poll's latency (one round
  trip).
- Bad: until device trust lands, the device check is the spoofable User-Agent
  token of today; Glasshouse's policy should keep `full` behind it only for
  demonstrations.
- Bad: the turn's model credential is the person's full Studio token inside a
  shared session, as for ADR-0082 and the IDE's chat, until the exchange wave.
  An outside agent's turn waits for that exchange (D4 point 3): its token is
  never registered with the relay.

### Confirmation

- Unit tests: the host's drivers against a fake ACP agent (fan-out,
  first-answer-wins, buffer and reload, content levels, subject isolation);
  the kit's routes (each check of D5 in order, the 404s, the stream's
  `Last-Event-ID`, the gated `ide_agent.watched` refusing under the guarantee);
  the protocol contract tests on each side.
- On a cluster stand: a session with the Glasshouse boundary; a prompt through
  MCP read back at `answers` with a vendor span withheld; a turn from a
  Construct development build at `full`; an approval answered remotely; the
  session reaped only after the stream stopped counting.
- Refusals: an outside agent's token on any route but the agent routes and
  the MCP gateway; `full` to an MCP or A2A client whatever the policy;
  Codex, or a turn that writes, through `ide_agent_ask` and the agent-runs
  route in Glasshouse, with `AGENT_NOT_ALLOWED_IN_GLASSHOUSE`; a read-only
  OpenCode turn there passes, its answer filtered
  (`kits/ide/backend/src/rest.rs`, `kits/ide/theia/studio/src/node/agent-runs.ts`,
  `opencode-ask.ts` and their tests).
- The answers filter: one line of vendor code withheld, a code block holding
  one withheld whole, an inline quote withheld, a file rebuilt line by line
  gets nothing back, the company's code added after the import passes
  (`glasshouse-answers.test.ts`).
- The Glasshouse session image: its build fails if `codex`, `claude`, the
  Claude Agent SDK or either assistant extension is present
  (`kits/ide/theia/Dockerfile`, stage `glasshouse`).
- A check that the session still publishes one port, and that no route of
  OpenCode's server answers through Studio.

## Pros and Cons of the Options

**1. Extend ADR-0082 (chosen).** Good: one door with existing rights, limits
and audit; a contract as narrow as a chat; nothing of OpenCode's API forwarded.
Bad: Studio writes the contract, the host and the drivers; the stream is built
from long polls.

**2. Forward OpenCode's HTTP API through the session proxy, with an
allowlist.** Good: OpenCode's SDKs work as they are; multi-viewer streams for
free. Bad: a second door beside ADR-0082's, with its own rights, limits and
audit; an allowlist in front of ~200 experimental operations that change
several times a week, where one missed route (a file read, a shell, a
configuration change) is a hole the agent's permissions do not cover; the
password injected by the proxy is a whole-machine key; every ready-made client
it would serve needs the whole API and Basic credentials anyway, and 1.x
clients cannot talk to the 2.x server.

**3. ACP end to end.** Good: agent-neutral and standard. Bad: its remote
transport is a draft; one client per session, so a second viewer needs a
multiplexer; MCP and the gateway are request and answer, so the REST of D2
would be needed beside it. ACP is used inside the session (D3), where it is
official.

**4. Publish OpenCode's port.** Rejected by ADR-0082: a door past membership,
the gateway, the policy, the device check and the audit, whose key opens the
whole server.

**5. OpenChamber's web UI.** Bad: not Construct's chat; the whole OpenCode API
from a browser; copy, download and capture rules to rebuild around a UI we do
not own.

**6. A separate agent gateway.** Bad: one more component; the backend already
reaches every session. The `ide` kit's routes can move to a kit gear out of
process (ADR-0077) later without changing the contract.

## More Information

### Waves

1. Spikes S1 to S7 of the design (OpenChamber's password and external server;
   SSE through the gateway, nginx and Ingress; `opencode acp` 2.4.4 with the
   Glasshouse configuration and a per-person data directory; fan-out and
   reconnect; Construct's silent sign-in and DPoP on the deployed Keycloak; what
   `answers` withholds; memory).
2. The door, server-side: host, ACP driver for OpenCode, routes, stream,
   checks, audit, policy (Construct's class off), MCP tools at `answers`, the
   short-lived token for outside agents and `session.agent`; `ide_agent_ask`
   and the agent-runs REST route it calls refused under the boundary until
   the turn runs under the boundary and its model filter (D9).
3. Construct's chat at `full` behind the check of today.
4. Device trust on the agent routes for Construct Browser; Glasshouse's policy
   to `device: required` for Construct's class. MCP and A2A clients are not
   part of it (D4).
5. The model credential exchanged; outside agents' turns enabled on it (D4);
   presence and limits tuned.
6. Codex and Claude Code through ACP adapters, in Studio only (never inside
   Glasshouse, D11); a local ACP adapter for editors;
   the A2A adapter of D9.

### Open questions

1. Content level for Construct's chat in Glasshouse: `full` on a trusted device
   (proposed) or `answers` everywhere?
2. One live server for the IDE's chat and the remote chat (the fallback
   driver), or separate agent processes (the ACP driver, proposed)?
3. Strictly one's own conversations (proposed), or members of a shared session
   reading each other's?
4. Does a remote chat keep a session alive, and for how long idle (30 minutes
   proposed)?
5. Does a turn go on after its client leaves (proposed: yes, until its
   credential lapses or 60 minutes)?
6. ~~MCP in Glasshouse: on at `answers`, or off until device trust covers MCP
   clients?~~ Decided 2026-12-23: on, at `answers` at most, with a short-lived
   token and the person's rights; the device check is Construct Browser's
   only (D4, D6).
7. ~~The privilege `session.agent`: worth adding, or is `session.open`
   enough?~~ Decided 2026-12-23: added (D5).
8. Where Construct runs the turn: main process (proposed) or the background
   agent — Construct's owner decides.
9. ADR-0082's Codex path: one more driver behind the host (proposed), or
   retired once OpenCode serves outside callers? Decided for Glasshouse
   2026-12-23: not there at all (D11); open for Studio only.

## Traceability

- **PRD**: [PRD](../prd/constructor-studio.md)
- **DESIGN**: [the session's coding agent, driven from outside the IDE](../design/session-agent-for-outside-clients.md)

This decision directly addresses the following requirements or design elements:

* `cpt-studio-fr-theia-bridge`
* `cpt-studio-fr-ide-session`
* `cpt-studio-fr-ide-llm-proxy`
* `cpt-studio-design-session-agent-for-outside-clients`

Code this record reads, and the code the waves would change:

- The session image: `kits/ide/theia/Dockerfile`, `kits/ide/theia/browser-app/package.json`,
  `kits/ide/theia/docker/entrypoint.sh`.
- The IDE's node: `kits/ide/theia/studio/src/node/agent-runs.ts`,
  `kits/ide/theia/studio/src/node/open-code-relay.ts`,
  `kits/ide/theia/studio/src/node/studio-control-api.ts`,
  `kits/ide/theia/studio/src/common/glasshouse-boundary.ts`,
  `kits/ide/theia/studio/opencode/glasshouse-guard/index.js`.
- The protocol: `kits/ide/bridge/protocol.json`.
- The `ide` kit: `kits/ide/backend/src/rest.rs`, `mcp.rs`, `config.rs`,
  `kits/ide/kit.json`.
- The core: `studio-backend/src/studio_session/` (`service.rs`, `presence.rs`,
  `device.rs`, `proxy.rs`), `studio-backend/src/access_config.rs`,
  `studio-backend/crates/studio-kit-ports/src/audit.rs`.
- Policy and identity: `deploy/helm/editions/glasshouse.yaml`,
  `keycloak/realm-studio.json`.
- Related ADRs:
  - [ADR-0030](0030-a-shared-session-is-many-people-each-as-themselves.md)
  - [ADR-0039](0039-one-way-out-to-llm-providers.md)
  - [ADR-0077](0077-a-kit-gear-runs-beside-studio-and-joins-it-through-the-directory.md)
  - [ADR-0079](0079-core-knows-no-kit-kits-contribute-through-core-ports.md)
  - [ADR-0080](0080-the-ide-is-a-kit-behind-a-core-port-theia-or-vs-code.md)
  - [ADR-0081](0081-platform-roles-grants-to-an-organization-and-accepted-terms.md)
  - [ADR-0082](0082-an-agent-outside-studio-asks-the-ide-agent.md)
  - [ADR-0085](0085-an-organization-runs-within-limits-the-platform-sets.md)
  - [ADR-0092](0092-the-core-guarantees-the-audit-and-the-audit-kit-keeps-it.md)
