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
  ceiling switches on or locks.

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

## Fails closed

Where the edition's file guarantees `ide-boundary` (Glasshouse), a session
never goes without a policy. It gets the strictest one (on, locked, no
command, no visible file kind, no terminal, the ceiling's protected paths)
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
