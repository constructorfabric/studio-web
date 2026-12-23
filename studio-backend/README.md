# Constructor Studio Backend

The Constructor Studio backend service, assembled from [CF/Gears](https://github.com/constructorfabric/gears-rust). First milestone: the users + multi-tenancy layer, demonstrated end-to-end on the **account-management** gear (capability review: `../../REVIEW-account-management-for-studio.md`).

**What it is.** A single HTTP API service — the CF/Gears analogue of an ASP.NET Core WebAPI host. It contains almost no code of its own (~150 lines): gears are linked in as library crates and discovered at link time (`src/registered_gears.rs`). The crate is a library (`src/lib.rs`: the gear modules and the command line), so a Gearbox product can link the Studio gears it names; the `studio-backend` binary is the assembly's (`assembly/`, the Cargo workspace's default member), a thin main over it that links the kits' crates (`kits/*/backend`). All functionality comes from the gears. The frontend consumes it via REST + OpenAPI (`/cf/docs`, ready for TS client codegen) and SSE for streaming.

## Studio as a Gearbox product

Studio is described the way any product built from gears is, so the portal and the engine read what it is made of from the code instead of guessing it.

- **`gear.gdl` beside every Studio gear** (`src/<module>/gear.gdl`, the connector drivers under `src/connectors/plugins/<provider>/`): what Gearbox needs that Rust does not already say — the name, a description, the category, the module file the `#[toolkit::gear]` is in (`cargo(..., attr = ...)`, since every Studio gear is a module of this one crate), what a plugin implements. The id, the capabilities and the dependencies are projected from the attribute.
- **`product.gdl` at the repository root**: Studio as a product — the gears this binary links, each from `studio-backend` (this crate) or `gears-rust`, plugins under their hosts. The engine writes it, not we: `studio-backend gears` prints what is linked, and `node scripts/product-gdl.mjs --gears <that> --gears-rust ../gears-rust [--image studio-backend]` hands the list to `gearbox/product/create` and `applyEdits`; which host a plugin goes under is the catalogue's answer. The script refuses an engine other than the one the images pin (`STUDIO_GEARBOX_REF`).
- **`cargo test`** fails when `product.gdl` names other gears than the binary links (`core_over_kits::product_gdl`, in the assembly). `gear-orchestrator` is linked and named by no product: it is the toolkit's runtime.

Checked with the pinned engine: `gearbox validate --root ../gears-rust --root studio-backend --product product.gdl` reports no error. `gearbox resolve` stops at one gap outside this repository: account-management fills tenant-resolver's point itself (`tr_plugin.enabled: true` in our profiles), which gears-rust's description of it does not say (GBX0511, constructorfabric/gears-rust#5374). studio-connector takes its drivers by `vendor` like any toolkit host (`ConnectorGearConfig`, each driver publishing what it registered under beside it), so its point resolves.

## Assembly (fixed at link time; optional parts are Cargo features `llm`, `graph`, `theia-bridge`, `theia-event-broker`)

| Layer | Gears |
|---|---|
| Entry | api-gateway (port 8090, prefix `/cf`, per-request auth, OpenAPI UI at `/cf/docs`) |
| Auth (dev stubs) | authn-resolver + **static-authn** (bearer tokens + mini-chat S2S), authz-resolver + **static-authz** (permissive PDP) |
| Platform | grpc-hub, gear-orchestrator, nodes-registry, types-registry (GTS), tenant-resolver |
| Domain | **account-management** (tenants, users, conversions, metadata) + its co-located TR plugin + IdP plugins (**keycloak-idp** for real Keycloak provisioning in docker/oidc/k8s; **static-idp** echo for the Keycloak-less dev/postgres profiles), resource-group (group hierarchies, memberships) |
| Features | **mini-chat** (workspace AI chat, SSE) + static model-policy plugin, **oagw** (LLM egress) + **credstore** + static secrets plugin, **simple-user-settings** (per-user theme/language), **file-storage** |

Plus Studio's own gears in `src/` (26 by default, 27 with `theia-bridge`) and the 11 connector plugin gears in `src/connectors/plugin.rs`. The live list is `GET /cf/studio-assembly/v1/manifest`.

Ask AI needs a real provider key: put your OpenAI API key into
`static-credstore-plugin.config.secrets[key=studio-assistant-llm-key]` (both profiles ship
`sk-REPLACE_ME`). Without it, chats are created but streamed replies fail at the
provider with 401.

Production swaps are config + imports: static-authn → OIDC plugin, static-authz → a Studio PDP plugin (workspace-level roles), SQLite → Postgres. The IdP swap is already done — the official `cf-gears-keycloak-idp-plugin` is the active IdP in the docker/oidc/k8s profiles (static-idp echo remains only for the Keycloak-less dev/postgres profiles).

## API surface (47 operations; live contract at `/cf/docs`)

- `/cf/account-management/v1/*` — tenant CRUD + suspend/unsuspend + children; tenant-scoped users (provision/list/delete via the pluggable IdP contract); dual-consent mode conversions (`/conversions`, `/child-conversions`); extensible tenant metadata; `/me` identity reflection.
- `/cf/resource-group/v1/*` — groups (CRUD, descendants/ancestors), memberships (`group × resource_type × resource_id`), RG types.
- `/cf/types-registry/v1/*` — GTS entity registration and lookup.
- Auth: `Authorization: Bearer studio-admin-token` (dev static token; see `config/dev.yaml`).

## Data

PostgreSQL: one server, one database per gear (`studio_account_management`, `studio_resource_group`, `studio_types_registry`, …) in the `postgres`, `docker`, `oidc` and `k8s` profiles. Only `dev.yaml` still keeps most gears on SQLite, one file per gear under `~/.cf-studio-backend/<gear>/`; Studio's own tests run on Postgres only. Migrations run automatically at startup. Logs: `~/.cf-studio-backend/logs/`.

## Running (Windows + WSL2, no repo copies)

Files live only in `C:\Repos\CFS` (git/IDE on Windows); WSL builds straight from `/mnt/c` with heavy I/O redirected to ext4. Once, in `~/.bashrc`:

```bash
export CARGO_TARGET_DIR=$HOME/.cargo-target   # build artifacts on ext4, not NTFS
export PROTOC=/usr/bin/protoc                 # don't pick up a Windows protoc from PATH
```

System packages: `sudo apt install -y build-essential pkg-config cmake protobuf-compiler curl jq`.

```bash
cd /mnt/c/Repos/CFS/studio-web/studio-backend
cargo run -- --config config/dev.yaml --list-gears   # verify the assembly
cargo run -- --config config/dev.yaml run            # migrations apply on start
./demo/demo.sh                                       # in a second terminal
./demo/demo-groups.sh <user-id>                      # user-groups scenario
```

### The API contract

Every REST operation this assembly registers follows
[`docs/api-conventions.md`](../docs/api-conventions.md), and the rules are a
test rather than a review note:

```bash
cargo test api_contract                                          # the rules, the snapshot, compatibility
cargo run --quiet -- api-contract --accept                       # regenerate the surface and the accepted contract
cargo run --quiet -- api-contract > docs/api-contract.json       # regenerate the surface only
cargo run --quiet -- api-contract --violations                   # what is still broken, with baseline lines
node ../scripts/check-api-usage.mjs                              # do both portals call paths that exist?
```

`api-contract` reads the source — no config, database or listener, same as
`gts-types` — and emits the surface the code declares: method, path,
`operation_id`, tag, summary, request and response DTOs, declared errors. It is
**not** the OpenAPI document (that one is built at boot and served at
`/cf/docs`); it is the half that can be proven offline, and its diff is what a
frontend reviewer reads.

Existing breaks are listed in [`docs/api-contract-baseline.txt`](docs/api-contract-baseline.txt)
and the test asserts the live set equals that file exactly, so the file can only
shrink. Adding a line to it is a deliberate, reviewable act.

Compatibility ratchets the other way (rule G4). `docs/api-contract-accepted.txt`
lists every promise already published — operations, request and response
fields, event kinds and payload fields from `docs/events-catalog.md` — and
`cargo test api_contract` fails when a change takes one away, unless the line is
recorded with a reason in [`docs/api-contract-breaks.txt`](docs/api-contract-breaks.txt).
`--accept` rewrites the accepted file after a compatible change, and refuses
while an unrecorded break is open.

### GTS types

Every GTS document the assembly registers — both registries — is emitted offline and
committed as a snapshot, so a schema change is a reviewable diff instead of a
`post-init failed` on a pod:

```bash
cargo run --quiet -- gts-types > docs/gts-types.json   # regenerate after a type change
cargo test gts_inventory                               # the drift + validity gates
```

A running deployment is audited against that same inventory — the check CI
cannot do, since a pod may run an older image or a profile may have lost an
entry:

```bash
cargo run --quiet -- gts-audit   --base-url http://127.0.0.1:8090/cf --token studio-admin-token
```

It reads `GET /types-registry/v1/entities` and `GET /graph-storage/v1/types`,
compares both to what this binary would register, and exits non-zero on any
disagreement — so it can gate a deploy. A gear that stands down in a profile
takes its types with it (the dev profile gives `studio-documents` no
database, so its nine `doc.*` types are absent there), and the audit
names them rather than leaving you to notice an empty screen.

`gts-types` needs no config, database or registry. The nine tests in
`src/gts_inventory.rs` assert offline what the registries would otherwise only
discover at boot: the snapshot is current, every deployment profile declares the
types the code reads (and the same set as its siblings), graph-storage documents
derive from a family while types-registry documents stay free-form, every
`cf.studio.*` segment has its five grammar tokens, and no two documents claim one
id. Two of them pin that **the registries do not disagree**: every type in
graph-storage is also in the platform catalog, and the reverse exceptions are an
explicit list (`gts.cf.studio.doc.*` — documents live in the gear's own tables,
not in the graph). A schema that changes under an unchanged type id is a graph-storage migration,
not an edit — the gear treats a registered type's schema as immutable.

Config profiles: `dev.yaml` (SQLite, zero deps), `postgres.yaml` (host run against the
compose Postgres), `docker.yaml` (in-container: DB host `postgres`, binds 0.0.0.0).
Docker orchestration lives at the repo root — see `../docker-compose.yml`
(`docker compose up --build -d` for the full stack, `up -d postgres` for DB only).

Measured: full build from /mnt/c ~1m20s (deps cached), incremental — seconds. Requires Rust ≥ 1.96 (edition 2024) and a `gears-rust` checkout as a sibling of `studio-web` (path dependencies `../../gears-rust`).

## Verified end-to-end (2026-07-28, WSL2 Ubuntu, Rust 1.97.1)

Everything below was exercised over HTTP against the live server — the same way the frontend will:

1. **Identity**: `/me` through the full gateway → authn → AM chain (subject id, type, home tenant from the validated token).
2. **Bootstrap**: root tenant auto-created on first start (`classification="fresh"`); restart is a no-op (`"skipped"`) — idempotency contract holds.
3. **Data-driven tenant topology**: Studio tenant types `organization` and `workspace` (with `allowed_parent_types` constraints) seeded declaratively via `types-registry.config.entities` — no domain code written.
4. **Hierarchy + type barrier**: root → organization → workspace created; creating a workspace directly under root is rejected with a structured violation (`TYPE_NOT_ALLOWED`, machine-readable context).
5. **Users via the IdP contract**: provision into a workspace (echo IdP plugin), tenant-scoped listing with keyset pagination, deterministic user UUID.
6. **User groups via Resource Group**: container group + nested group (self-parent rule AM registers at init), membership using the member-handle type, `descendants` traversal (tenant_id from SecurityContext, depth), cycle attempt rejected (`Failed Precondition`).
7. **Dual-consent mode conversion**: child requests self-managed (`pending`, 72h window) → parent approves via `child-conversions` → tenant becomes `self_managed: true`, with per-side audit (`requested_by`/`approved_by`, per-transition comments).

## Debugging findings (already reflected in config/scripts)

- The build needs `protobuf-compiler`; set `PROTOC=/usr/bin/protoc` so a Windows protoc on the WSL PATH isn't picked up.
- A GTS id segment is strictly 5 parts `vendor.package.namespace.type.version` (`cf.studio.tenant.workspace.v1`, not `cf.studio.workspace.v1`).
- Gear routes have no `/api` prefix: `/cf/account-management/v1/...`. The OpenAPI artifact in the gear's docs says `/api/...` — the code is right, the artifact isn't.
- types-registry logs a failed static-entity registration as a generic `Request validation failed`, hiding the actual cause in field violations → issue candidate for gears-rust.
- RG membership takes the member-handle type `gts.cf.core.rg.type.v1~cf.core.am.user.v1~`; AM PRD §5.6 mentions bare `gts.cf.core.am.user.v1~` — another docs/code divergence (code wins).

## Next steps

1. ~~ADR: identity mapping~~ — done: `docs/adr/0001-identity-mapping.md` (decision: dedicated `studio-identity` gear).
2. Studio PDP plugin (member/reviewer/owner workspace roles) replacing static-authz.
3. ~~Postgres config profile + docker-compose~~ — done: `config/postgres.yaml` + `docker-compose.yml` (untested against a live Postgres yet).
4. ~~gears-rust issue drafts~~ — done: `docs/upstream/gears-rust-issues.md` (3 issues, ready to file).
5. `studio-identity` gear: PRD/DESIGN via the gears SDLC kit, then implementation.
