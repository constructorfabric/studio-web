# ide-transfers-mfe — the IDE kit's reviewed downloads

The IDE kit's second package (`kits/ide/mfe-transfers`, beside the editor's
frame package `kits/ide/mfe`), issue #1305. It imports only the shell SDK's
packages and builds and tests with the shell SDK's helpers.

It has no screen of its own. Its one entry is the "Downloads to review" block
in the Inbox, above its list (the shell's `organization.inbox.content` slot),
drawn only where the IDE kit is installed and only for a reviewer
(`transfer.review`) with something to decide:

- each pending request of somebody else's: the file's path, size, SHA-256,
  the person's reason, when it was asked for, and how many times the person
  already downloaded the same content;
- for a text file, its beginning (at most 256 KiB), read on demand: the read
  is in the organization's audit, and the backend serves it to the portal
  only, never to an MCP agent (`docs/glasshouse/file-transfers.md`);
- Approve, and Decline with a note.

- `src/api/TransfersApiService.ts` — `studio-theia`'s
  `GET /studio-theia/v1/transfers/downloads?review=true`,
  `POST …/downloads/{download_id}/preview-ticket`, then
  `GET …/downloads/{download_id}/preview?ticket=…` (one ticket per reading), and
  `POST …/downloads/{download_id}/decision`.
- `src/model/downloads.ts` — sizes, the request's lines and the decline's
  check, with no IO.
- `src/screens/downloads/Downloads.tsx` — the block.
