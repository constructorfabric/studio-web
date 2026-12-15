# vendor-code-mfe

Organization › Vendor snapshots, the Vendor code kit's screen (`kits/vendor-code/kit.json`, Glasshouse edition), and Project › Shared with, a tab of every project of a vendor organization (ADR-0073 Amendment 4): two entries of one package (`./lifecycle`, `./sharedWithLifecycle`). The shell shows Shared with only where the organization in scope is a vendor (`presentation.vendorOnly`; a platform administrator marks it in Admin › Organizations), whatever the project's type.

- **The list**: `GET /cf/studio-vendor-code/v1/snapshots?tenant=<org>&offset=&limit=`, the snapshots this organization published, newest first, on mfe-shared's `ListGrid` (search, header sort, pages, the list's empty state): When, Source (repo@ref), Company / repository (linked into the company's Git), Commit (branch), By, Status (a failed row shows its error). A plain page is the server's page; a search or another order reads every snapshot and applies it in the browser (`src/model/list.ts`). Read again every 5 s while a snapshot is running.
- **The Publish picture** (#1135): Vendor's repository → Snapshot → Company's repository, each box filling in, tested (`POST /cf/studio-connector/v1/connections/{id}/test`) and turning green or red as it is chosen; Publish opens when both sides are green; then the same boxes follow the run (`src/model/flow.ts`). Stacked, arrows down, on a narrow screen.
- **Publish a snapshot**: the source is one of this organization's Git connections (GitHub, GitLab, Gitea) and a repository it reaches, at a ref (the repository's default branch unless changed); the target is an organization the caller sees (every organization for the platform administrator, else their memberships), one of its Git connections and the company's repository (`<owner>/<source name>`, the owner being the organization the connection's repositories live in, else `glasshouse`). `POST /cf/studio-vendor-code/v1/snapshots`, then `GET /cf/studio-tasks/v1/runs/{run_id}?tenant=<org>` until the run ends: the commit and a link to the company's repository, or why it failed.

## Project › Shared with (the vendor's side)

Any project of a vendor organization on its existing repositories (attached in Sources through the organization's Git connections) can be shared; the kit's "Existing product" type is the project for it (a plain create, its repositories connected first after). Its tab lists the companies the project's code is shared with and shares it with another. The gear refuses a snapshot from a project of an organization that is no vendor (403 `NOT_A_VENDOR`).

- **The list**: the organization's snapshots (`GET /cf/studio-vendor-code/v1/snapshots?tenant=<org>`, every page), kept to this product's: a snapshot whose run names the project (`project_id`), or, naming none, one taken from one of the project's repositories through the same connection (`src/model/sharedWith.ts`). One row per company repository: the company, its repository, the newest snapshot (repo@ref, status, when, the error of a failed one) and the commit the company has (the newest that succeeded).
- **Share with a company** / **Publish a snapshot** (per row): the same Publish picture, its source one of the project's repositories (`project.config` `sources`, read through account-management) at the repository's branch in Sources; a row's company comes filled in. The request is Vendor snapshots' with `project_id`, so the run records the project.

```
npm run build && npm run preview   # port 3390
npm run test:unit
```
