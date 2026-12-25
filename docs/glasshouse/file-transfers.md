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
- **No archives** and **no repeats**: a directory (which leaves only as an
  archive), an archive by its name or its content (zip, tar, gzip, 7z, rar,
  a git bundle or pack, ...) and content the person already has or already
  asked for are refused; each person has a daily count and volume.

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
   `TRANSFER_ARCHIVE_REFUSED`, `TRANSFER_TOO_LARGE` (over 20 MiB),
   `TRANSFER_LIMIT_REACHED` (20 requests or 50 MiB a person in 24 hours),
   `TRANSFER_REPEATED` (the same content, by its SHA-256, already served to
   or asked for by the person), `TRANSFER_FILE_NOT_FOUND`,
   `TRANSFER_REQUEST_DENIED`. Noted: `file_transfer.download_requested`, or
   `file_transfer.refused` with the code.
2. **Review.** A holder of `transfer.review` (seeded to the organization's
   administrators) sees the pending requests in the Inbox (the portal's
   `downloads-awaiting-review` source and the MCP `inbox` tool's `download`
   items), and approves or declines with a note (`POST
   .../downloads/{download_id}/decision`, MCP `ide_download_decide`). Nobody
   decides their own (`TRANSFER_SELF_REVIEW`); a decided request is
   `TRANSFER_NOT_PENDING`. Gated: `file_transfer.download_approved`,
   `file_transfer.download_declined`.
3. **Fetch once.** "Fetch Approved Downloads" in the IDE, or `GET
   .../downloads/{download_id}/content` by the person who asked, within a day
   of the approval. The backend reads the file again, serves it only if its
   hash is the one approved (`TRANSFER_CONTENT_CHANGED` otherwise), and marks
   it served before the first byte leaves: a second fetch is
   `TRANSFER_ALREADY_SERVED`, a late one `TRANSFER_EXPIRED`. Gated:
   `file_transfer.downloaded`.

The requests are kept on the organization (the metadata document
`cf.studio.theia.transfers.v1`, written only by the IDE kit's gear) for 30
days. The limits are constants of the kit for now.

## Audit actions

| Gear | Action | Gate |
|---|---|---|
| `studio-session` | `file_transfer.uploaded` | gated |
| `studio-session` | `file_transfer.refused` | noted |
| `studio-theia` | `file_transfer.download_requested` | noted |
| `studio-theia` | `file_transfer.download_approved`, `file_transfer.download_declined` | gated |
| `studio-theia` | `file_transfer.downloaded` | gated |
| `studio-theia` | `file_transfer.refused` | noted |

The audit kit's `repeated_downloads` rule matches `*.downloaded` and
`*.download_requested`; `file_transfer.refused` and `file_transfer.uploaded`
are for the alert rules to take up.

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
- **Approver's view.** A reviewer sees the path, size, hash and reason, not
  the content.
