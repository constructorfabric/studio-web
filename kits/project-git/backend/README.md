# studio-git

The Git remote a desktop session clones from and pushes to (ADR-0027): a Git
smart-HTTP proxy that takes the member's Studio token and attaches the
workspace's stored token upstream.

The design — why a desktop never holds a source host's token, how the protocol
routes authenticate themselves, what a push re-syncs, the REST surface — is
[`docs/design/studio-git.md`](../../../docs/design/studio-git.md). This README
is what you need to work in the directory.

## In the assembly

- Gear `studio-git` of the Project Git kit, capabilities `[rest]`, deps
  `account_management`, `credstore`, `authn_resolver`; all three clients are
  required at init.
- A crate of its own, `project-git-kit` (ADR-0079 §7, #1201), on
  `studio-kit-ports` and external crates only. What it reads of the core goes
  through the ports: a project's sources, connections and checkout
  (`git::ProjectRemotes`, filled by the core's studio-organizations), how a
  clone went (`clones::CloneOutcomes`), the re-sync's queue
  (`tasks::TaskQueue`), who looks again after a push (`git::PushListener`;
  the component registry listens) and the installation-wide request check
  (`gate::gate_api`).
- The re-sync is an `artifact.ingest` run of the kit's other gear,
  studio-artifact-ingest (`src/artifact_ingest/`, moved here from the core's
  crate, #1201): the same crate, so the run's payload is that gear's own
  type.
- The `repository` step of a project's creation (`src/creation_steps.rs`,
  registered for `studio-git` through the core's creation-step port,
  `creation::CreationStep`): a repository made through the organization's own
  connection, or an existing one attached, recorded as the project's source
  marked `gears_here`, through `repositories::Repositories`,
  `git::GitConnections` and `sources`. Moved here from the Product kit
  (2026-12-28) so every edition with Git, Glasshouse among them, creates a
  project with a new repository; the Product kit's `scaffold` takes the
  `MadeRepo` it hands on.
- No Cargo feature and no config section.

## Working here

- Every decision that needs no network — the upstream URL, the presented token,
  the upstream credential, the syncs a push asks for — is a plain function in
  `sources.rs` or `refresh.rs`, with its tests beside it.
