# Glasshouse demo, option A: one host, docker compose

Runbook for the 2026-12-05 demo. A developer opens a project cloned from
`constructorfabric/gears-rust` in the Studio IDE, an AI agent (Claude Code)
changes a gear, the developer builds, tests and deploys it, and the gear's
REST API is called from two browsers. Everything runs on one machine.

Not checked end to end yet: the pieces below were written and linted, but the
`rust` image has not been built and no gear has been deployed with them.
The first rehearsal is that check.

> **2026-12-23:** only OpenCode runs inside Glasshouse, and outside agents get
> answers without the vendor's code ([opencode-only.md](opencode-only.md),
> ADR-0094 D11). Where this page has Claude Code or Codex in a session, read
> it as history: the Glasshouse image no longer carries them.

| Piece | Where |
| --- | --- |
| IDE image with Rust (and Node 24 for Learn) | `kits/ide/theia/Dockerfile`, target `glasshouse` (= `rust` + Node 24) → `cf-studio-theia-rust:local` |
| Compose override | `docker-compose.glasshouse.yml` |
| Pre-warm | `scripts/glasshouse/prewarm.sh` |
| Deploy command (in the IDE) | `gear-demo-deploy` (`scripts/glasshouse/gear-demo-deploy`); `gear-demo-ship` beside it for option B |
| Session mounts | `studio-session` `docker_extra_*` (`studio-backend/config/docker.yaml`) |

> **The override gives every IDE session the host's Docker socket: root on the
> host, for the person and for every agent in the session.** Use it only on a
> throwaway demo machine. Never on the shared stand, Dev or Test.

## Prepare (the day before)

Host: Linux (or Docker Desktop), 8+ cores, 32 GB RAM, 150 GB free disk. Port
80 free: deployed gears are published there.

1. In `.env` next to `docker-compose.yml`:

   ```sh
   GLASSHOUSE_PUBLIC_HOST=<the name or IP the two browsers use>
   GLASSHOUSE_DOCKER_GID=$(stat -c %g /var/run/docker.sock)   # Linux; Docker Desktop: 0
   # GLASSHOUSE_CARGO_BUILD_JOBS=6   # cap if a build runs out of memory
   # GLASSHOUSE_GEAR_PORT=80
   ```

2. Build and start (the IDE image is ~25 min plus ~10 min for the Rust layer
   and cargo-gears; do it when nobody else builds on the box):

   ```sh
   C="-f docker-compose.yml -f docker-compose.glasshouse.yml"
   docker compose $C build session-image
   docker compose $C up -d --build
   ```

3. Cold pre-warm, with the gear the demo will change (fills the cargo registry
   and every third-party crate; ~20–40 min):

   ```sh
   scripts/glasshouse/prewarm.sh <gear>
   ```

4. Sign in to the portal, create the demo project from the gears-rust
   repository and open it in the IDE once, so the workspace is cloned. Find
   the workspace directory on the host
   (`/srv/cf-studio-workspaces/<workspace id>`; `docker inspect` of the
   session container shows it) and the checkout's name in it (usually
   `gears-rust`), then pre-warm in that very checkout — same paths, same
   files, so the demo's first build only relinks:

   ```sh
   scripts/glasshouse/prewarm.sh <gear> --workspace /srv/cf-studio-workspaces/<id> --dir gears-rust
   ```

5. Push the fallback branch (below) and pre-warm it the same way
   (`git checkout` it in the workspace, run step 4, check out `main` again).

## What the session has

- `cargo`, `make`, `cargo nextest`, `cargo gears`, `protoc`, `mold`, `docker`,
  `crane`, `helm`.
- `CARGO_HOME=/workspace/.cargo` and `CARGO_TARGET_DIR=/workspace/.target`,
  on the volumes `studio-glasshouse-cargo` and `studio-glasshouse-target`
  (shared by every session on the host — one demo workspace at a time).
- An offline seed: gears-rust's dependencies at the commit
  `GLASSHOUSE_SEED_REF` (kits/ide/theia/Dockerfile) in `/opt/cargo-seed`, copied into
  `CARGO_HOME` at session start when it has no registry yet, so
  `CARGO_NET_OFFLINE=true` builds work on a fresh workspace. Set the ARG to the
  commit the demo starts from before building the image.
- `STUDIO_EDITION=glasshouse` (backend and session).
- `gear-demo-deploy <gear>`: builds what `make run GEAR=<gear>` builds (debug),
  runs it as the container `gear-demo-<gear>` on host port 80 with the
  gateway on `0.0.0.0:8087` and prefix `/api`, waits for `/api/healthz` and
  prints `http://<host>/api/...`. The previous deploy is kept stopped as
  `gear-demo-<gear>-prev`. Data (SQLite) survives redeploys in the volume
  `gear-demo-<gear>-data`. Authentication is off (`auth_disabled` in
  gears-rust's `config/quickstart.yaml`), CORS on.

## The demo, step by step (rehearse it twice)

1. Portal → project → **Open in IDE**. Terminal: `cd /workspace/gears-rust`.
2. Ask Claude Code for the change in `gears/<gear>/…`.
3. `make build GEAR=<gear>` — compiles the gear's crates (release; optional,
   the deploy below builds what it needs).
4. `make test GEAR=<gear>` — nextest over the gear and its reverse deps.
5. `gear-demo-deploy <gear>` — prints the URL.
6. Two browsers on `http://<GLASSHOUSE_PUBLIC_HOST>/api/docs`, then the
   gear's endpoint; show the same data from both.

Time each step at the rehearsal. With a warm target, an incremental change in
one gear should be a minute or two for the deploy; if it is ten, the
workspace was not pre-warmed in place (step 4 of Prepare).

## Fallback

- **The agent stalls or writes something that does not compile:** keep a branch
  with the change already made, e.g. `glasshouse/demo-<gear>` in the demo's
  gears-rust fork, pre-warmed (Prepare, step 5). In the IDE:
  `git stash -u && git checkout glasshouse/demo-<gear>`, then deploy.
- **The new deploy does not start:** `gear-demo-deploy --rollback <gear>` puts
  the previous container back.
- **The build is too slow live:** deploy the fallback branch before the demo,
  and show the agent's change and the tests only.
- **Docker in the session says it cannot reach the daemon:** the session was
  started before the override was up, or `GLASSHOUSE_DOCKER_GID` is wrong.
  Fix `.env`, `docker compose $C up -d backend`, stop and reopen the session.

## Reset (between rehearsals and after the demo)

```sh
docker rm -f $(docker ps -aq --filter label=cf.glasshouse.gear-demo)
docker volume rm $(docker volume ls -q --filter name=gear-demo-)   # gear data
```

In the IDE terminal: `git checkout main && git reset --hard origin/main &&
git clean -fd` (or delete the workspace in the portal and open it again — then
re-run Prepare step 4). Keep `studio-glasshouse-cargo` and
`studio-glasshouse-target`: they are the warm cache. Removing them costs a full
pre-warm.

Tear the whole thing down: `docker compose $C down`, then remove the
`studio-glasshouse-*` volumes.
