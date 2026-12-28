# File transfers in and out of a Glasshouse session

How a file enters or leaves an IDE session, what Glasshouse records and
refuses, and what it cannot hold yet. Issue #1305 (workstream 12, stage A);
the network side is [session egress](session-egress.md), the IDE's own
switches are the [boundary policy](ide-boundary-policy.md), the audit is
[ADR-0092](../adr/0092-the-core-guarantees-the-audit-and-the-audit-kit-keeps-it.md).

## The guarantee

The Glasshouse edition's file (`studio-backend/editions/glasshouse.json`)
guarantees `transfers-reviewed`. Where it does:

- **Downloads** leave a session only through a request an organization's
  reviewer approves, served once by the backend, never by the session.
- **Uploads** through the IDE's upload are recorded in the audit before a
  byte reaches the session: who, which files, how many bytes, which project.
- **No archives**: a directory (which leaves only as an archive) and an
  archive by its name or its content (zip, tar, gzip, 7z, rar, a git bundle
  or pack, ...) are refused.
- **Repeats are reviewed again**: content the person already downloaded may
  be asked for again, but needs a new approval, and the reviewer sees how
  many times the person had it; a second request while one for the same
  content is pending is refused.
- **Limits**: the largest file, requests and bytes a person in 24 hours, how
  long an approval holds and how long requests are kept. The installation
  sets them; an organization may only tighten them.

Every request, refusal, decision, served download and upload is an event in
the organization's audit; deciding, serving and uploading are gated, so where
the audit cannot keep the event the action does not happen
(`503 AUDIT_UNAVAILABLE`).

## Where files cross, and what holds each

| Path | Way | Held by | Glasshouse |
|---|---|---|---|
| The IDE's download endpoint (Theia `/files`, one file, or a folder as a tar) | out | the core's IDE proxy, outside the session | **refused**, `403 TRANSFER_NEEDS_REVIEW`, noted `file_transfer.refused` |
| The product extension's preview (`/studio-preview/...`, any workspace file) | out | the IDE proxy | **refused** like a download |
| The IDE's upload endpoint (Theia `/file-upload`, "Upload Files...", a drop on the Explorer) | in | the IDE proxy | **recorded**, gated `file_transfer.uploaded`; refused in a shared session (`TRANSFER_UNATTRIBUTED`) |
| A reviewed download (`/studio-theia/v1/transfers/downloads`) | out | the IDE kit's gear | the only way out, below |
| The editor's own file reads and writes, over the IDE's WebSocket | in / out | the browser | **open**: the editor shows a file by reading it over this channel, so a browser can save what it shows. Construct Browser (#1315) |
| The clipboard | in / out | the browser | copy out is held by the boundary in the IDE page only; paste in is open. #1315 |
| `/studio-api` from the session (the session's page calls Studio as the person) | in / out | each route's own rules | as for the person anywhere in Studio; see "Not closed" |
| The installation Git (clone, fetch, push) | in / out | the session's network policy | the only network egress in closed mode ([session egress](session-egress.md)); pushes are not reviewed here |
| Package mirrors in `closed.allow` | in | the network policy | as the installation decides |
| The control channel (`readFile`, `installKit`, `openDocument`) | in / out | a token only the backend holds | `readFile` serves only the reviewed download |

The proxy is the only way a browser reaches a Kubernetes session, and it runs
in the backend, so the session's user cannot undo what it holds. It knows the
download and upload paths from the IDE's kit
(`studio_kit_ports::ide::IdeTransferPaths`): the core names no IDE. A Docker
session (development only) is opened directly and is not held.

## A reviewed download

1. **Ask.** "Ask to Download (Reviewed)" on a file in the IDE's Explorer, the
   MCP tool `ide_download_request`, or `POST
   /studio-theia/v1/transfers/downloads {project_id, path, reason?}`
   (`session.open`). The backend reads the file out of the person's live
   session over the control channel, hashes it and checks it. Refusals, with
   the code as the reason: `TRANSFER_DIRECTORY_REFUSED`,
   `TRANSFER_ARCHIVE_REFUSED`, `TRANSFER_TOO_LARGE` and
   `TRANSFER_LIMIT_REACHED` (the [limits](#limits)), `TRANSFER_REPEATED` (a
   request of the person's for the same content, by its SHA-256, is still
   pending), `TRANSFER_FILE_NOT_FOUND`, `TRANSFER_REQUEST_DENIED`. Noted:
   `file_transfer.download_requested` (with `already_downloaded`), or
   `file_transfer.refused` with the code. Content served before is asked
   for again like any other: a new request, a new approval.
2. **Review.** A holder of `transfer.review` (seeded to the organization's
   administrators) sees the pending requests in the Inbox (the portal's
   `downloads-awaiting-review` source and the MCP `inbox` tool's `download`
   items), and approves or declines with a note: in the portal's Inbox, in
   the IDE kit's "Downloads to review" block above the list, or `POST
   .../downloads/{download_id}/decision`, MCP `ide_download_decide`. Each
   request shows `already_downloaded`: how many times the person was served
   the same content. For a text file the reviewer can read its beginning
   first (see [the preview](#the-reviewers-preview)). Nobody decides their
   own (`TRANSFER_SELF_REVIEW`); a decided request is `TRANSFER_NOT_PENDING`.
   Gated: `file_transfer.download_approved`,
   `file_transfer.download_declined`.
3. **Fetch once.** "Fetch Approved Downloads" in the IDE, or `GET
   .../downloads/{download_id}/content` by the person who asked, while the
   approval holds. The backend reads the file again, serves it only if its
   hash is the one approved (`TRANSFER_CONTENT_CHANGED` otherwise), and marks
   it served before the first byte leaves: a second fetch is
   `TRANSFER_ALREADY_SERVED`, a late one `TRANSFER_EXPIRED`. Gated:
   `file_transfer.downloaded`.

The requests are kept on the organization (the metadata document
`cf.studio.theia.transfers.v1`, written only by the IDE kit's gear) for the
limits' retention.

## A build output

Where the edition also guarantees `build-protection` (#1306), a file of a
build's outputs (a CI artifact, or one file of a release) is held the same
way ([build protection](build-protection.md)):

1. **Ask.** In the portal, Project › Releases › "Files the builds made"
   (the delivery kit's Releases screen, drawn only where the edition
   guarantees `transfers-reviewed`) lists the project's CI artifacts and
   release files, each with Request download and an optional reason, and
   the person's newest request for it: waiting, approved (Download, once),
   declined with the reviewer's note, or downloaded. Underneath, and for an
   agent: `POST /studio-theia/v1/transfers/downloads {project_id,
   output_id, asset?, reason?}` or MCP `ide_download_request` with
   `output_id`; `GET /studio-theia/v1/transfers/downloads?mine=true` lists
   the caller's own requests, a reviewer's too. Studio does not read the file here: the request names the
   output and file, with no size, hash or preview. A pending request for the
   same file is `TRANSFER_REPEATED`; the daily count applies.
2. **Review.** In the same Inbox block and with the same tools as a session's
   file; it says "Build output" and how many times the person had it.
3. **Download once.** `GET /studio-artifact-ingest/v1/outputs/{output_id}/download`
   or `/content` (with the release's file) takes the person's approved,
   unserved request for that file through the port
   `studio_kit_ports::transfers::TransferApprovals`, marks it served
   (gated `file_transfer.downloaded`) and lets the download go; without one
   it stays `DOWNLOAD_NEEDS_APPROVAL`. The IDE's content route answers
   `TRANSFER_FROM_BUILD_OUTPUTS` for such a request.

## The reviewer's preview

When a person asks for a text file (UTF-8, no NUL byte in its first 8 KiB),
the backend keeps its first 256 KiB for the reviewer while the request is
pending, in a second metadata document of the organization's
(`cf.studio.theia.transfer_previews.v1`, written only by the IDE kit's gear),
and drops it once the request is decided. A reviewer cannot read the
person's session, so the beginning is taken when the request is made. The
organization's pending previews hold at most 4 MiB together; past that a
request is filed without one.

A request's `preview` says `kept`, `binary` or `not_kept`. With `kept`, a
reviewer (`transfer.review`, never of their own request) reads it,
read-only, **in the portal only**: the "Downloads to review" block in the
Inbox (the IDE kit's `ide-transfers-mfe`, in the shell's
`organization.inbox.content` slot). Each reading takes two calls: `POST
.../downloads/{download_id}/preview-ticket`, then `GET
.../downloads/{download_id}/preview?ticket=...`. Reading it is gated
(`file_transfer.previewed`, with how many bytes were shown): where the audit
cannot keep the event, nothing is shown. A binary file has no preview; its
reviewer sees its path, size, hash and reason.

No MCP tool reads a preview; requesting, listing and deciding over MCP carry
no content (`preview` says only whether one is kept). The route itself
refuses with `403 TRANSFER_PREVIEW_PORTAL_ONLY`:

- a token not issued to the portal's OAuth client: the IDE kit's gear reads
  the `azp` claim of the bearer token the gateway verified and serves only
  the clients in its `transfer_preview_clients` setting (default
  `studio-portal`). An MCP agent signs in as `studio-mcp`, the desktop app
  as `studio-desktop`, a service with its own client: all refused, whatever
  the request says about itself;
- a call the MCP server makes for a tool (it marks each one as MCP's), even
  with a portal token pasted into an agent;
- a token that names no sign-in session (no `sid`, no `session_state`): a
  service's;
- a call without the browser's fetch metadata: `Sec-Fetch-Site` must say
  `same-origin` or `same-site`. Every current browser sends it on the
  portal's calls; a script sends it only if it is written to. It turns away
  the plain script, nothing more.

The ticket makes each reading one the portal asked for a moment before. It
is random, kept only as its SHA-256 in the previews document, good for 60
seconds and for one reading, and bound to the reviewer, the request and the
sign-in session the token names. The reading spends it in the same versioned
write that finds it, so two readings cannot share one. A ticket read by
another person, for another request or with a token of another session is
refused with `403 TRANSFER_PREVIEW_TICKET` (as is no ticket, an unknown one,
a spent one or an expired one) and stays unused. A captured preview URL or a
captured ticket is therefore worth nothing once read, or after a minute, or
in another session.

## Limits

| Limit | Chart value (`backend.sessions.transfers`) | Default |
|---|---|---|
| The largest file | `maxFileBytes` | 20 MiB |
| Requests a person in 24 hours, declined ones included | `dailyCount` | 20 |
| Bytes a person in 24 hours, declined ones left out | `dailyBytes` | 50 MiB |
| How long an approval holds | `approvalHours` | 24 |
| How long requests are kept | `keepDays` | 30 |

The chart's values are the installation's ceiling; they reach the IDE kit's
gear as its `transfers` setting. An organization's administrator
(`access.manage`) may tighten any of them for the organization, never loosen
one: `PUT /studio-theia/v1/transfer-limits {organization_id?, narrowing}`
or MCP `ide_transfer_limits_set`; a value above the ceiling is refused
(`400 ABOVE_CEILING`), a null narrowing drops it. Gated:
`transfer_limits.updated`. `GET /studio-theia/v1/transfer-limits` (MCP
`ide_transfer_limits`, `session.open`) answers the ceiling, the narrowing and
what applies.

## Audit actions

| Gear | Action | Gate |
|---|---|---|
| `studio-session` | `file_transfer.uploaded` | gated |
| `studio-session` | `file_transfer.refused` | noted |
| `studio-theia` | `file_transfer.download_requested` | noted |
| `studio-theia` | `file_transfer.download_approved`, `file_transfer.download_declined` | gated |
| `studio-theia` | `file_transfer.previewed` | gated |
| `studio-theia` | `file_transfer.downloaded` | gated |
| `studio-theia` | `transfer_limits.updated` | gated |
| `studio-theia` | `file_transfer.refused` | noted |

The audit kit's `repeated_downloads` rule matches `*.downloaded` and
`*.download_requested`, so a person asking for the same content again keeps
counting there; `file_transfer.refused` and `file_transfer.uploaded` are for
the alert rules to take up.

## Not closed

- **The editor's channel and the clipboard.** What the IDE shows, the browser
  has. Only a browser that holds the page (Construct Browser, #1315) closes
  it; the boundary's in-page blocks are a courtesy, not a control.
- **`/studio-api` from the session.** A session's page calls Studio as the
  person, so whatever Studio lets the person move (file storage, publishing a
  file to a connection's repository, documents) it can move from inside the
  session too. Each of those routes is governed by its own rules, not by this
  guarantee.
- **The installation Git.** A push leaves the session for the company's Git
  space, and anyone with access there can fetch it. Reviewing pushes is not
  part of this change.
- **VS Code sessions.** openvscode-server serves workspace files to the
  browser through paths its page needs for everything else, so its runtime
  registers no transfer paths. Use Theia where transfers are reviewed.
- **Binary files under review.** A reviewer reads the beginning of a text
  file, but of a binary file only its path, size, hash and reason.
- **A portal token outside the portal.** The preview's checks know the
  client a token was issued to and its sign-in session, not the program
  holding it. A token Keycloak mints for `studio-portal` with a password
  (the realm allows the password grant for that client) carries the same
  claims as the browser's: `azp`, a `sid` of its own session, `auth_time`,
  `acr`. Nothing in it tells the two apart, and the fetch-metadata headers
  are the caller's to send. So a reviewer who copies their portal token out
  of the browser, or mints one with their password, and whose script sends
  `Sec-Fetch-Site: same-origin`, can ask for a ticket and read, one ticket
  per reading; each reading is still in the audit under their name, and only
  their own reviews are open to them. Turning off direct access grants on
  `studio-portal` in a Glasshouse realm narrows this to a token copied from
  the browser; only a browser that holds the page (#1315) closes it.
