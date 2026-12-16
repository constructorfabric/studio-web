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
  (`composition::gate_api`).
- The re-sync is an `artifact.ingest` run of the kit's other gear,
  artifact-ingest, still a module of the core's crate: `ingest.rs` mirrors
  its payload, and the core's test holds the two to one JSON and one
  partition key.
- No Cargo feature and no config section.

## Working here

- Every decision that needs no network — the upstream URL, the presented token,
  the upstream credential, the syncs a push asks for — is a plain function in
  `sources.rs` or `refresh.rs`, with its tests beside it.
