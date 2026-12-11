# vendor-code-mfe

Organization › Vendor snapshots, the Vendor code kit's screen (`kits/vendor-code/kit.json`, Glasshouse edition).

- **The list**: `GET /cf/studio-vendor-code/v1/snapshots?tenant=<org>&offset=&limit=`, the snapshots this organization published, newest first, on mfe-shared's `ListGrid` (search, header sort, pages, the list's empty state): When, Source (repo@ref), Company / repository (linked into the company's Git), Commit (branch), By, Status (a failed row shows its error). A plain page is the server's page; a search or another order reads every snapshot and applies it in the browser (`src/model/list.ts`). Read again every 5 s while a snapshot is running.
- **The Publish picture** (#1135): Vendor's repository → Snapshot → Company's repository, each box filling in, tested (`POST /cf/studio-connector/v1/connections/{id}/test`) and turning green or red as it is chosen; Publish opens when both sides are green; then the same boxes follow the run (`src/model/flow.ts`). Stacked, arrows down, on a narrow screen.
- **Publish a snapshot**: the source is one of this organization's Git connections (GitHub, GitLab, Gitea) and a repository it reaches, at a ref (the repository's default branch unless changed); the target is an organization the caller sees (every organization for the platform administrator, else their memberships), one of its Git connections and the company's repository (`<owner>/<source name>`, the owner being the organization the connection's repositories live in, else `glasshouse`). `POST /cf/studio-vendor-code/v1/snapshots`, then `GET /cf/studio-tasks/v1/runs/{run_id}?tenant=<org>` until the run ends: the commit and a link to the company's repository, or why it failed.

```
npm run build && npm run preview   # port 3390
npm run test:unit
```
