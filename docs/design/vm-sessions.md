---
type: design
status: proposed
owner: studio-team
---

# Technical Design — sessions in virtual machines on OpenStack

- [ ] `p2` - **ID**: `cpt-studio-design-vm-sessions`

**What this covers.** A Studio session can run in a virtual machine on
OpenStack, through a third session driver, `openstack`. This document gives:

- what the driver does for each call of `SessionDriver`;
- the launch, its stages and its failures;
- the workspace volume;
- the images, how they are built, published and pinned;
- sizes, allowances and metering;
- the warm pool;
- the network, the credentials and what a VM can read;
- the configuration;
- the MCP tools;
- the alternatives inside the cluster;
- the phases and the owner's open questions.

**Related documents.**

- The decision is [ADR-0096](../adr/0096-a-session-can-run-in-a-virtual-machine-on-openstack.md).
- The gear it extends is [studio-session](studio-session.md) (the drivers, the
  proxy, the readiness run, the reaper).
- The limits it uses are ADR-0085's; the costs it feeds are
  [studio-usage](studio-usage.md).

**Not decided here.** The Windows session's shape and licences, the GPU
flavors and who pays for them, and the backup policy are the owner's (§18).
Names of configuration keys and tools are proposals; the code may name them
otherwise, and this document follows it.

## Table of Contents

- [1. The short answer](#1-the-short-answer)
- [2. Terms](#2-terms)
- [3. What exists, and what the driver builds on](#3-what-exists-and-what-the-driver-builds-on)
- [4. Components](#4-components)
- [5. The driver, call by call](#5-the-driver-call-by-call)
- [6. Launch, stages and failures](#6-launch-stages-and-failures)
- [7. The workspace volume](#7-the-workspace-volume)
- [8. Images](#8-images)
- [9. Sizes and allowances](#9-sizes-and-allowances)
- [10. Metering](#10-metering)
- [11. The warm pool](#11-the-warm-pool)
- [12. Network and isolation](#12-network-and-isolation)
- [13. Credentials, and what a VM can read](#13-credentials-and-what-a-vm-can-read)
- [14. Configuration](#14-configuration)
- [15. MCP tools](#15-mcp-tools)
- [16. The alternatives inside the cluster](#16-the-alternatives-inside-the-cluster)
- [17. Phases](#17-phases)
- [18. Open questions for the owner](#18-open-questions-for-the-owner)
- [19. Traceability](#19-traceability)

## 1. The short answer

- **A session is a Nova server.** It boots from a pinned Glance image, at the
  flavor of its size, on a tenant network, with the workspace's Cinder volume
  at `/workspace`. Inside, the same session image a Pod runs starts as a
  container, beside a Docker daemon the person can use.
- **Nothing above the driver changes.** The backend reaches the VM at
  `SessionAddress::Service { host: <fixed IP>, port }`, through the same
  proxy, gate and presence as a Pod. The readiness run and the reaper work
  through the trait as they do today.
- **The VM is the boundary.** One port, admitted only from the backend; no
  floating IP; egress as Pods have it; no metadata service; no cloud
  credential inside.
- **A VM is slow to start** (30 to 90 s). The loader says how far it has come,
  and a warm pool per size, which costs money all day, makes it 10 to 25 s.
- **Sizes are flavors**, chosen by the person within the organization's
  allowances, with GPUs as an allowance of their own. Metering counts VM time
  at the flavor's size.

## 2. Terms

| Term | Meaning here |
|---|---|
| Session directory | `LaunchSpec::workspace_dir`: the workspace id for a shared session, the workspace and a suffix of the person's for a one-person one (ADR-0080 §7). One volume each. |
| Session network | The tenant network the session VMs sit on, routed to the cluster. |
| Session group | The one security group on a session VM's port. |
| Backend range | The source addresses the backend's traffic has when it reaches the session network. |
| Boot agent | The service in the VM image that mounts the volume, sets the firewall and starts the session container. |
| Size | An entry of the deployment's catalogue: an id, a label, vCPUs, memory, GPUs, a flavor. |
| Pooled server | A server of a size, booted with no volume and no session, waiting to be claimed (phase 4). |
| Enrolment | The one-time hand-over of a session's environment from the backend to a VM's boot agent (phase 4). |

## 3. What exists, and what the driver builds on

- **The trait** (`studio_session/driver.rs`) has eight calls:
  `image_present`, `refresh_image`, `launch`, `is_running`, `is_reachable`,
  `destroy`, `list_adoptable` and `launch_stage`. `SessionService` does the
  rest: access, sources, tokens, the admission port, the cache of the
  runtime's listing, readiness and reaping.
- **The Kubernetes driver** (`k8s.rs`) creates a bare Pod and a ClusterIP
  Service named `cf-studio-session-<session directory>`, labelled
  `cf.studio.session=1`, `cf.studio.workspace_id`, `cf.studio.tenant_id`,
  `cf.studio.port`, `cf.studio.launch_id`, `cf.studio.ide`, and when they
  apply `cf.studio.owner` and `cf.studio.limit_org`. It reads the gate and
  control tokens back from the Pod's environment on adoption. A namespace
  quota refusal is `NoCapacity`. Its stages are `scheduling`,
  `attaching_volume` and `starting_editor`.
- **The workspace** is an `emptyDir`, a per-workspace claim
  (`k8s_workspace_persistent`) or a claim the backend shares
  (`k8s_workspace_shared_claim`).
- **The size** is four numbers for the whole deployment (`k8s_session_*`),
  pinned by a test to the namespace quota's arithmetic in the chart.
- **Egress** for session Pods is the chart's
  `templates/backend/sessions-netpol.yaml`: DNS, the backend Pods on the API
  port, and `backend.sessions.networkPolicy.egressCidrs` on 443 and 22.
  Everything else is the cluster's default deny.
- **Metering** (`metering.rs`) records each running session's completed
  five-minute windows at the configured requests, with `provider` the driver.
- **The loader** (`studio-frontend/src-app/app/mfe/editorLaunchSteps.ts`)
  maps the readiness run's phase to a step: workspace, volume, clone, editor,
  opening. An unknown phase leaves the step where it was.
- **MCP** has no tool that opens or stops a session.

## 4. Components

```mermaid
flowchart LR
  subgraph Cluster
    B[studio-backend<br/>studio-session + openstack driver]
  end
  subgraph OpenStack project
    K[Keystone]
    N[Nova]
    C[Cinder]
    G[Glance]
    Q[Neutron]
    subgraph Session network
      V1[VM: boot agent<br/>Docker<br/>session container]
    end
    VOL[(workspace volume)]
  end
  Browser -->|"the proxy, /studio/{id}/"| B
  B -->|"application credential"| K
  B --> N & C & G & Q
  B -->|"the session port only"| V1
  V1 -->|"the gateway: studio-api, LLM, Git"| B
  VOL --- V1
```

### 4.1 The `openstack` driver

In the backend, `studio_session/openstack.rs`, selected by `driver:
openstack` in `gear.rs`. A thin client over Keystone, Nova, Cinder, Glance and
Neutron:

- authenticates with the application credential and reuses the token until
  shortly before it expires, or until a call answers 401;
- takes the endpoints from the token's catalogue, at the configured
  interface and region;
- pins a Nova microversion with tags on create (2.52 or later) and the
  embedded flavor (2.47 or later);
- at start, checks that the image, the network, the subnet and the session
  group exist and are as §12 says. If they are not, sessions are off with the
  reason, as with an unreachable cluster
  (`cpt-studio-constraint-session-boots-without-runtime`).

### 4.2 The boot agent

In the VM image. A systemd service ordered after cloud-init and before the
session starts. From the session's environment (§13) it:

1. writes Docker's daemon configuration (the bridge range, the mirror if
   any) and starts Docker;
2. finds the workspace volume by its serial (the volume id), formats it on
   first use, grows the filesystem if the volume grew, mounts it at
   `/workspace`, owned by uid 1000;
3. sets the firewall (§12.3);
4. starts the session image as a container: the runtime's container name, the
   session's environment, `/workspace`, the Docker socket with the socket's
   group added, and the runtime's port published on the VM's address;
5. watches the port, and restarts the container after a minute with nothing
   listening, as a Pod's liveness probe does.

The container restarts in place (`unless-stopped`), so the workspace and the
address survive an IDE crash, as with the Pod's `restartPolicy: Always`.

### 4.3 The VM image and its pipeline

Built by Packer in this repository's CI, published as an OCI artifact, and
uploaded into each installation's Glance by its deploy (§8).

### 4.4 The session network and group

The installation's, created by its operator from the deployment's values, and
checked by the driver (§12).

### 4.5 The pool keeper (phase 4)

A scheduled run, `session.pool`, beside `session.reap` (§11).

## 5. The driver, call by call

| Call | What it does in OpenStack |
|---|---|
| `image_present` | `GET` the configured Glance image: `active`, with the `cf_studio_artifact` property. Read once at start and cached |
| `refresh_image` | nothing |
| `launch` | refuse local binds; delete a leftover server of the same name and wait for the volume (§7); ensure the volume; create the port; create the server; answer the handle (the server id) and the port's address |
| `is_running` | `GET` the server: `BUILD` or `ACTIVE`, task state not `deleting`. `SHUTOFF`, `ERROR` and gone are not running |
| `is_reachable` | `GET /__studio_session_ready__` on the address answers 204, within a second |
| `destroy` | `DELETE` the server, then its port; a 404 on either is fine. The volume stays |
| `list_adoptable` | `GET /servers/detail?tags=cf-studio-session`, paged; each read back from its metadata and its address on the session network |
| `launch_stage` | §6.2 |
| `launch_fault` (new) | the server's `fault.message` when it is `ERROR`; "no valid host" is no capacity |

**The server.** Created with:

- `name` `cf-studio-session-<session directory>` and tag `cf-studio-session`;
- `metadata`: the keys a Pod's labels carry (§3), plus `cf.studio.size` from
  phase 2 and `cf.studio.claimed_at` for a claimed pooled server. No secret;
- `flavorRef` from the size;
- `block_device_mapping_v2`: the image as the local root disk (boot index 0,
  deleted with the server) and the workspace volume (not bootable,
  `delete_on_termination: false`);
- `networks: [{ port: <the port> }]`. Nova applies the port's security
  groups, so the session group is set on the port, not on the server;
- `user_data` (phase 1) and `config_drive: true`;
- no `key_name`, no floating IP, and the availability zone of the volume when
  the cloud forbids attaching across zones.

**The port.** Created first, on the session network's subnet, with the
session group only, named like the server and tagged. Its fixed IP is the
session's address from the start, so `launch` answers without waiting for the
boot. `destroy` deletes it, because Nova deletes only the ports it created
itself.

**Adoption.** A tagged server whose metadata lacks the workspace or tenant is
skipped, as an unlabelled Pod is. `created_at` is the server's `created` (or
`cf.studio.claimed_at`). The tokens come from credstore (§13.3). The source
summaries come from `cf.studio.sources`, names only, which the launch writes
because the environment cannot be read back.

**The listing cache.** The IDE proxy reads the session's address through the
service's listing, which `registry_ttl_secs` (3 s) keeps. Every proxied
request that misses it is a Nova list call. The driver therefore sets a floor
of 15 s on that cache for itself. A VM's address does not change while it
runs, so a longer cache costs only a later view of a deleted server.

## 6. Launch, stages and failures

### 6.1 A cold launch

**ID**: `cpt-studio-seq-vm-session-launch`

**Use cases**: `cpt-studio-usecase-open-ide-session`

```mermaid
sequenceDiagram
    participant P as Portal
    participant S as studio-session
    participant D as openstack driver
    participant C as Cinder
    participant Q as Neutron
    participant N as Nova
    participant V as VM (boot agent)
    P->>S: POST /sessions {workspace_id}
    S->>S: access, sources, tokens, admission (as today)
    S->>D: launch(spec)
    D->>C: find or create the workspace volume; wait available
    D->>Q: create the port (session group)
    D->>N: create the server (image, flavor, port, volume, metadata, user-data)
    D-->>S: handle, Service { fixed IP, port }
    S->>S: keep the tokens in credstore under the launch
    S-->>P: 201 starting, ready_run_id
    loop readiness run, every second
        S->>D: launch_stage / is_reachable
    end
    N->>V: boot; cloud-init reads the config drive
    V->>V: mount /workspace, firewall, docker run session image
    V-->>S: gate answers 204 on the readiness path
    S-->>P: run.succeeded; GET /sessions/{id} for the URL
```

`launch` must answer within the gateway's deadline (30 s). The volume's
creation takes seconds; the server's create call returns at once. The boot
is the readiness run's to wait for.

### 6.2 Stages

| What the driver sees | Stage | Loader step (`editor_launch_step_*`) |
|---|---|---|
| The server is `BUILD` with task state `scheduling` or `networking`, or has no status yet | `scheduling` | `workspace`: Starting the workspace |
| The server is `BUILD` with task state `block_device_mapping` | `attaching_volume` | `volume`: Attaching the workspace volume |
| The server is `BUILD` with task state `spawning`, or `ACTIVE` with the session port closed | `booting` (new) | `machine` (new): Starting the machine |
| The port accepts a connection, but the readiness path is not 204 | `starting_editor` | `editor`: Starting the editor |

- Nova's order is scheduling, networking, block device mapping, spawning, so
  the stages only move forward. The volume's creation happens inside the
  `launch` call, before there is a server to ask about.
- `LaunchStage::Booting` is the one new variant. Its wire string is
  `booting`, and the readiness run's test of the phases gains it.
- In the portal, `launchStageOf` maps `booting` to a new step `machine`,
  ordered after `volume` and before `clone`, with the key
  `editor_launch_step_machine`. The step list shows `machine` only once a
  `booting` phase has arrived, so a Pod session's loader is unchanged.

### 6.3 Failures

| What happens | What the driver does | What the person sees |
|---|---|---|
| Nova answers 403 "Quota exceeded", Neutron 409 over quota, or Cinder 413 | `NoCapacity` with the cloud's sentence | 503 naming the quota, as a full namespace |
| The server goes `ERROR` with "no valid host" (common for GPU flavors) | `launch_fault`: no capacity | the readiness run fails with "no room for a session of this size", not "stopped" |
| The server goes `ERROR` for another reason | `launch_fault`: the fault's message | the readiness run fails with it |
| The volume is still `detaching` from the previous server | waits up to a minute, then refuses | 503 "the workspace volume is still in use" |
| The user-data would exceed Nova's limit (64 KiB, encoded), with many sources | refuses (phase 1); enrolment removes the limit (phase 4) | 400 naming the limit |
| The VM boots but the gate never answers | nothing new: the readiness run retries, then fails; the reaper stops it at its maximum age | as today |
| Keystone or Nova cannot be reached | the call fails; at start, sessions are off with the reason | 503, as an unreachable cluster |
| The backend restarts during a launch | the server is listed on the next read, its tokens read from credstore | the session comes up; the portal's readiness run is re-queued as today |

## 7. The workspace volume

- **Name and keys.** `cf-studio-workspace-<session directory>`, with metadata
  `cf.studio.workspace_id`, `cf.studio.tenant_id`, `cf.studio.owner` (for a
  one-person session). Found by name and checked by its metadata, so a volume
  of the same name that is not Studio's is never attached.
- **Created on first launch** at `openstack_workspace_volume_size` (10 GiB by
  default, like the claim) and `openstack_workspace_volume_type`. An encrypted
  volume type is recommended where the cloud offers one.
- **Inside the VM.** The boot agent looks for the volume under
  `/dev/disk/by-id/` by its serial, which is the volume id (virtio-blk shows
  its first 20 characters). It never goes by device order. It formats a
  blank volume as ext4 with the label `cf-workspace`, runs `resize2fs` when
  the volume is larger than its filesystem, and mounts it at `/workspace`.
- **Single attach.** A volume is `in-use` by one server. The launch waits for
  `available` after deleting a leftover server, as the Kubernetes driver
  waits for a Pod with a `ReadWriteOnce` claim to be gone.
- **Stop.** Deleting the server powers the guest off without a shutdown.
  ext4's journal recovers at the next mount, and files saved are on the
  volume, as they are on a Pod's volume after its five-second grace. If a
  session's last writes go missing in practice, `destroy` can stop the server
  cleanly before it deletes it.
- **The mapping to today's modes** is ADR-0096 D2's table. The shared claim
  has no counterpart: artifact-ingest clones for itself.
- **Reclaim.** A workspace's deletion should delete its volumes, as it should
  delete its claims, and does neither today. Until it does, a platform
  administrator can list volumes by their metadata. Backups are open
  question 5.

## 8. Images

### 8.1 The Linux image

| Part | Detail |
|---|---|
| Base | a distribution's cloud image, LTS, pinned by checksum |
| Docker | Docker Engine, rootful; the bridge and the address pools in a range that overlaps no routed network (the installation may set its own through the session's environment); log rotation; the installation's mirror when it names one |
| Session image | the edition's, pulled by digest at build time, so the first start pulls nothing |
| Boot agent | §4.2, with its systemd units |
| cloud-init | only the `ConfigDrive` data source, so it never waits on the metadata service |
| Firewall | nftables, the rules of §12.3, loaded by the boot agent |
| Removed | the SSH server, every password, the package manager's network sources |

A person debugging a VM uses the IDE's terminal. An operator uses the
server's console log and, where the cloud gives one, its console.

### 8.2 The pipeline

1. **After the session image is built** in `studio-delivery.yml`, a job runs
   Packer's QEMU builder on a runner with hardware virtualisation (or,
   depending on open question 1, a builder inside the project).
2. Packer boots the base image, installs the parts above, pulls the session
   image by digest with a registry token passed as a build secret (never
   written to the disk), cleans cloud-init's state, and powers off.
3. The disk is converted to compressed qcow2 and pushed as an OCI artifact,
   `cf-studio-session-vm` (and `cf-studio-session-vm-<edition>` for another
   edition's session image), tagged like the session image, with annotations
   for the session image's digest, the source revision and the disk's
   SHA-512.
4. A scanner reads the image's root filesystem, with the session image's
   severity gate.
5. **Rebuilt** when the session image changes, and weekly for the operating
   system's updates. An image has no network to update from, so a security fix
   is a rebuild.

### 8.3 Publishing and pinning

1. The installation's deploy (the delivery workflow for an installation it
   deploys, or `scripts/openstack/publish-session-image.sh` by its operator)
   pulls the artifact **by digest** and checks it.
2. It uploads the disk into the installation's Glance as a private image
   (`disk_format qcow2`, `container_format bare`), with the properties
   `cf_studio_artifact` (repository and digest), `cf_studio_session_image`
   (repository and digest), `cf_studio_revision`, and the guest hints the
   cloud wants (`hw_qemu_guest_agent`, the disk and network bus).
3. Glance computes its own SHA-512 (`os_hash_value`); the step compares it
   with the annotation.
4. The new Glance id goes into the installation's values
   (`backend.sessions.openstack.image`). The id is the pin: Glance refuses to
   replace an active image's data.
5. Older images are kept while a running session may use them, and deleted
   by the same step after the next two releases.

The workflow reads the installation's credential from its own environment's
secrets. Nothing of the cloud is committed.

### 8.4 The GPU variant (phase 3)

The Linux image plus the GPU vendor's guest driver, matched to how the cloud
gives GPUs (a whole device, or a share of one, whose guest driver is usually
licensed), and the container toolkit. The boot agent then runs the session
container with the GPUs, so the IDE's terminal and the containers the person
starts see them. It is a separate artifact, because the driver is large and
its licence may forbid a public registry.

### 8.5 Windows (phase 5)

The shape is open question 2. Either way:

- the image is built from installation media or a licence-included base
  image in a private pipeline, with the virtio drivers and cloudbase-init (the
  Windows counterpart of cloud-init), and pinned by Glance id like the
  Linux one;
- the driver is the same, and a size's flavor must allow Windows;
- Docker inside is limited to Windows containers, or needs nested
  virtualisation for Linux ones, which the flavor may not allow.

| Shape | What runs | How it is reached | What changes |
|---|---|---|---|
| An IDE in the browser | a VS Code server built for Windows, behind the gate | the session port, the proxy, as today | a new IDE runtime (ADR-0080) or the VS Code one with a Windows image; its bridge as far as the server allows |
| A remote desktop | the Windows desktop and whatever is installed | a gateway such as Apache Guacamole beside the backend speaks RDP to the VM; the browser reaches the gateway through the proxy | the session group admits the gateway on RDP instead of the backend; a desktop runtime with no bridge capability; framed, never mounted (ADR-0093) |

## 9. Sizes and allowances

### 9.1 The catalogue

```yaml
backend:
  sessions:
    sizes:
      default: standard
      list:
        - id: standard
          label: Standard
          vcpus: 4
          memoryGiB: 8
          gpus: 0
          openstack: { flavor: "<a flavor of the installation>" }
        - id: large
          label: Large
          vcpus: 16
          memoryGiB: 64
          gpus: 0
          openstack: { flavor: "<a flavor>" }
        - id: gpu
          label: One GPU
          vcpus: 8
          memoryGiB: 64
          gpus: 1
          openstack: { flavor: "<a GPU flavor>", image: "<the GPU image's Glance id>" }
```

The driver checks each flavor at start: its vCPUs and memory must equal the
size's, so a size never says less than it costs. A size whose flavor is
missing is left out of the list, with a warning. Phase 1 has one size, made
from `openstack_flavor`.

### 9.2 Who chooses

- The person opening the session chooses among the sizes
  `GET /studio-session/v1/sizes?workspace_id=` marks allowed. With one size
  allowed, the portal asks nothing.
- The portal's Open button gets a menu of the allowed sizes, its default the
  catalogue's or the one the person used last in that project.
- A running session keeps its size. Opening it again at another size answers
  the running one with its size; the person stops it to change.
- The launch writes `cf.studio.size`; the session's answer carries `size`.

### 9.3 Allowances

| Resource | Kind | Amount per session | Default |
|---|---|---|---|
| `studio.sessions.running` | allocation (exists) | 1 | the organization's limit |
| `studio.sessions.running.<size>` | allocation | 1 | no policy: only the line above holds; 0: the size is not offered |
| `studio.sessions.gpus.running` | allocation | the size's GPUs | 0: no GPU size is offered until a platform administrator grants it |
| session hours, CPU-seconds | consumption (ADR-0085 §2) | per window | as ADR-0085 |
| GPU-hours | consumption | per window, × GPUs | none |

A launch reserves all of its allocations together, right before `launch`,
after the reuse check, and gives them back together. A reservation that fails
on any one of them releases the others.

## 10. Metering

| Field | A Pod session | A VM session |
|---|---|---|
| `provider` | `kubernetes` or `docker` | `openstack` |
| `item` | `ide-session` | `ide-session` |
| `runtime.cpu_millicores` | the configured request | the flavor's vCPUs × 1000 |
| `runtime.memory_mib` | the configured request | the flavor's memory |
| `runtime.gpus` (new) | 0 | the size's GPUs |
| metadata `size` (new) | none | the size's id |
| time from | the Pod's creation | the server's creation, or its claim |

- `usage_of_running` takes the size from each adopted session instead of
  the configuration, so `AdoptedSession` gains its runtime size. The
  Kubernetes driver fills it from its configuration, and nothing changes for
  it.
- The costs kit gains `cf.studio.session.gpu_seconds.v1`, a GPU-hour price,
  and an optional hourly price per size, which replaces the per-core and
  per-GiB prices for that size's records.
- A pooled server is listed by the driver under its own tag, not as a
  session, so it produces no record. The pool keeper's run reports its
  servers and their hours as its result, which is the platform's view of
  the pool's cost.

## 11. The warm pool

### 11.1 The keeper

- **Configured per size:** `ready` (how many servers to keep), and an
  optional schedule (a cron window in which `ready` holds; outside it, 0).
- **`session.pool`**, a scheduled run every minute, and a top-up right after
  each claim. For each size it lists the servers tagged `cf-studio-pool` with
  `cf.studio.pool_size=<size>`. It deletes those in `ERROR`, those older than
  a day (so a pool picks up a new image), and those beyond `ready`. It creates
  the missing ones, each with a port, no volume and an enrolment token in
  user-data.
- A pooled server is ready once its boot agent answers on the session port
  with 503 and its enrolment state.

### 11.2 A claim

```mermaid
sequenceDiagram
    participant S as studio-session
    participant D as openstack driver
    participant N as Nova
    participant V as pooled VM
    S->>D: launch(spec, size)
    D->>N: take a ready pooled server of the size (metadata compare-and-set)
    D->>N: attach the workspace volume
    D->>N: rewrite metadata and tags: session, claimed_at
    D->>V: enrol: the session's environment, over the session port
    V->>V: mount /workspace, docker run the session image
    D-->>S: handle, Service { fixed IP, port }
```

- **Taking a server** is made safe by writing a claim key into its metadata
  and reading it back. Two backends that race leave one key standing; the
  loser takes another server or launches cold.
- **With no ready server** of the size, the launch is cold (§6.1), and the
  keeper tops the pool up.
- **The volume** is attached to a running server (hot attach), which takes
  seconds. The stages are `attaching_volume`, then `starting_editor`; there
  is no `booting`.

### 11.3 Enrolment

- The pooled server's user-data carries only an enrolment token, 256 random
  bits, which the backend keeps in credstore under the server's id.
- The boot agent answers `PUT /__studio_session_enrol__` on the session port,
  once, to a request carrying that token. The body is the session's
  environment and the volume's id. Then it refuses every enrolment and
  forgets the token.
- Only the backend's range reaches the port (§12), and the enrolment token
  works once, so another VM cannot enrol it, and a replay does nothing.
- From phase 4, a cold launch enrols the same way: user-data carries only
  the token, and the 64 KiB limit and the config drive's copy of the
  environment are gone.

### 11.4 The cost

`ready` × the flavor's hourly price × the hours kept, plus the quota the
pool holds in the project. For example, a pool of 3 of a 4-vCPU flavor kept
around the clock is 3 × 24 × 7 = 504 server-hours a week, whether anybody
opens a session or not. A schedule for working hours (10 × 5) cuts it to 150.
A GPU size has no pool unless the owner asks for one.

## 12. Network and isolation

### 12.1 Topology

- The session network has one subnet and a router towards the network the
  cluster reaches. The cluster has a route to the subnet; the subnet has a
  route to the backend's gateway address.
- The backend's gateway address, as VMs reach it, is an internal address of
  the backend (an internal load balancer or ingress), not the in-cluster
  Service name, which a VM cannot resolve. A VM session's `gateway_url` is
  `openstack_gateway_url`.
- No floating IP, no public address. The browser goes through the proxy.

### 12.2 The session group

| Direction | Protocol and port | Peer | Matches in the NetworkPolicy |
|---|---|---|---|
| ingress | TCP, the IDE runtime's port | the backend range | (ingress is the namespace's default there; the Service is reached only by the proxy) |
| egress | UDP and TCP 53 | the subnet's DNS resolvers | DNS |
| egress | TCP, the gateway's port | the gateway address | the backend Pods on the API port |
| egress | TCP 443 and 22 | each of `egressCidrs` | the same list, the same ports |
| egress | TCP 443 | each of `registryCidrs` (empty by default) | none: Pods run no Docker |

- Nothing else: no SSH, no ICMP, no default egress rule, and no rule for the
  metadata service's link-local address.
- The project's `default` group is never on a session port. It admits every
  port in the same group, so sessions would reach each other.
- The driver checks the group at start: every ingress rule is the session
  port from the backend range, and every egress rule is in the table. Any
  other rule turns sessions off, with the rule named.
- Port security stays on (no allowed address pairs).

### 12.3 Inside the VM

The boot agent's nftables rules are a second wall:

- the session port is accepted only from the backend range;
- the metadata service's address is dropped for every process and every
  container, after cloud-init has read the config drive. A cloud whose
  metadata service is reachable whatever the group says is still closed
  this way; the Confirmation checks both;
- Docker's `DOCKER-USER` chain drops traffic from containers to the session
  network's other addresses.

### 12.4 What isolates what

| Between | In a Pod today | In a VM session |
|---|---|---|
| The person's code and the host | a shared kernel, an unprivileged container | a hypervisor |
| Two sessions | NetworkPolicy, the namespace | the session group (no peer rule), separate kernels |
| A session and the backend | NetworkPolicy: the API port | the group: the gateway port |
| A session and the internet | the default deny, plus Git hosts | the same list, in the group |
| A container the person runs and the same | not possible | the group applies at the VM's port, so a container gets no more than the IDE |
| The browser and the session | the proxy, the gate | the same |

The backend range is the cluster's egress range unless the cluster gives the
backend a fixed egress address (recommended). The gate's token is the
second lock, as it is for a Pod.

## 13. Credentials, and what a VM can read

### 13.1 The cloud's credential

- An application credential of the sessions project: role `member`,
  unrestricted `false`, and, where the cloud supports them, access rules
  limited to the calls in §5, §7 and §11 (servers, their volume
  attachments, metadata and tags; volumes; ports; reading images, networks,
  subnets and security groups). It cannot change the session group.
- Kept in the deployment's Secret (`backend.sessions.openstack.existingSecret`,
  keys `application-credential-id` and `application-credential-secret`), or in
  credstore. Read by the backend as environment
  (`STUDIO_OPENSTACK_CREDENTIAL_ID`, `STUDIO_OPENSTACK_CREDENTIAL_SECRET`,
  names set by `openstack_credential_id_env` and
  `openstack_credential_secret_env`), as the registry token is read today.
- Rotation: create a second credential, update the Secret, restart the
  backend, delete the first.
- Never in user-data, server metadata, an image or a log.

### 13.2 The session's tokens

- **Phase 1: user-data.** A `#cloud-config` document that writes the
  session's environment to a root-only file under `/run` and names the
  volume's id. It is read from the config drive. The environment is what a
  Pod's container gets: `STUDIO_SESSION_TOKEN`, the control token in the
  runtime's variable, `STUDIO_SOURCES` and `STUDIO_ROOT_TOKEN` with the
  sources' repository tokens, the gateway URLs, and nothing personal
  (ADR-0030 §1).
- **Phase 4: enrolment** (§11.3), for every launch.

### 13.3 Adoption

The backend writes the gate token and the control token to credstore at
launch, under a key of the launch, in the platform's tenant. Adoption reads
them back, `destroy` deletes them, and the reaper's pass deletes those whose
launch no server carries any more. A session whose tokens are missing is
adopted ungated, as an adopted session is today when its driver cannot read
them, and the reaper stops it at its maximum age.

Neither of the cloud's own stores is used. Nova keeps user-data, but only
the cloud's administrators may read it back. Server metadata is readable by
every member of the project and, through the config drive, by the VM.

### 13.4 What is readable from inside

| What | Where | Readable by |
|---|---|---|
| The session's environment (phase 1) | user-data on the config drive; the root-only file | root in the VM, which the person is through Docker; a container started with privileges or with the Docker socket |
| An enrolment token (phase 4) | user-data on the config drive | the same; already spent |
| Identifiers (workspace, tenant, launch, owner, organization, size) | the config drive's metadata | the same |
| The cloud's credential | nowhere | nobody |
| Another server's user-data or metadata | nowhere: the metadata service answers each server for itself, and is closed | nobody |

The person can read nothing they could not read in a Pod: the IDE process's
environment is readable there by the same user. An unprivileged container
the person runs sees none of it: it has no block device, no route to the
metadata service, and no access to the root-only file.

## 14. Configuration

The `studio-session` keys for the driver. Non-secret, from the chart's
values; the installation's values hold the real ones.

| Key | Meaning | Default |
|---|---|---|
| `driver` | `openstack` | `docker` |
| `openstack_auth_url` | Keystone's address | none: required |
| `openstack_region`, `openstack_interface` | which endpoints of the catalogue | the catalogue's only region; `internal` |
| `openstack_credential_id_env`, `openstack_credential_secret_env` | the environment variables holding the application credential | `STUDIO_OPENSTACK_CREDENTIAL_ID`, `STUDIO_OPENSTACK_CREDENTIAL_SECRET` |
| `openstack_image` | the Glance image id | none: required |
| `openstack_flavor` | the one size's flavor (phase 1) | none: required |
| `openstack_network`, `openstack_subnet` | the session network | none: required |
| `openstack_security_group` | the session group | none: required |
| `openstack_backend_cidrs` | the backend range, which the driver checks the group against | none: required |
| `openstack_gateway_url` | the backend as VMs reach it | none: required |
| `openstack_availability_zone` | where servers and volumes go | the cloud's default |
| `openstack_workspace_persistent` | a volume per session directory | `true` |
| `openstack_workspace_volume_size`, `openstack_workspace_volume_type` | the volume | `10` GiB; the cloud's default type |
| `openstack_docker_bridge` | Docker's address pool inside the VM | the image's |
| `openstack_registry_mirror` | the mirror Docker inside uses | none |

The chart gains a `backend.sessions.openstack` block with the same keys,
`existingSecret` for the credential, `registryCidrs` beside
`networkPolicy.egressCidrs`, `sizes` (phase 2) and `pool` (phase 4). With
`openstack` selected, the chart renders no session NetworkPolicy and no Role
over Pods, and the backend's own egress must reach Keystone and the cloud's
endpoints, which the cluster's egress policy has to allow.

## 15. MCP tools

| Tool | Who | What it answers or does | Phase |
|---|---|---|---|
| `ide_session_open` | a member who reaches the project | open or reuse the project's session, optional `size`; state, size, `ready_run_id`; never the URL | 1 |
| `ide_session` | the same | one session: state, size, driver, stage, started, last seen | 1 |
| `ide_session_stop` | the same | stop it; the volume stays | 1 |
| `ide_session_sizes` | the same | the sizes, whether the organization may use each, and why not | 2 |
| `ide_session_pools` | platform administrator | each size's pool: `ready`, schedule, servers by state, hours this week | 4 |
| `ide_session_pool_set` | platform administrator | set `ready` and the schedule of a size | 4 |
| `organization_limits`, `organization_limit_set` | platform administrator, account manager | ADR-0085's limits table, the session sizes and GPUs among them | 2, from the `quotas` kit |

The stage is also the readiness run's phase, which `task_run` reads. With
these, an agent opens a session, follows it to `running`, asks its agent
(`ide_agent_ask`) and stops it without a browser.

## 16. The alternatives inside the cluster

| | Docker inside | Own kernel | GPU | More than a node | Windows | What Studio changes | What the cluster needs |
|---|---|---|---|---|---|---|---|
| Pod, privileged daemon | yes | no; root on the node | node's | no | no | a flag | admits privileged Pods |
| Pod, rootless daemon or Sysbox | mostly | no | node's | no | no | the image | a runtime for Sysbox |
| Kata Containers | yes | yes | passthrough, few setups | no | no | `runtimeClassName` | hardware virtualisation on the nodes; the runtime installed |
| KubeVirt | yes | yes | passthrough to node and guest | no | yes, with hardware virtualisation | a driver of its own | an operator on every node; hardware virtualisation |
| **OpenStack VM** | **yes** | **yes** | **GPU flavors** | **yes** | **yes** | **a driver** | **nothing: a project beside it** |

Kata stays a later option for Linux-only isolation on a cluster that offers
it, as a `k8s_runtime_class` key of the Kubernetes driver.

## 17. Phases

| Phase | Delivers | Tests |
|---|---|---|
| 1 | The driver behind `driver: openstack`, on Dev; one size; the volume; the Linux image and its pipeline; user-data on a config drive; the network and group, checked at start; `booting` and `launch_fault`; `NoCapacity` from the quotas; credstore for adopted tokens; `ide_session_open`, `ide_session`, `ide_session_stop`; the loader's machine step | the driver's mapping from server states to stages and from errors to `NoCapacity`, against recorded API answers; the service's tests with a fake driver that boots slowly; ADR-0096's Confirmation on Dev |
| 2 | The size catalogue, `size` on the launch and the answer, `GET /sizes`, the portal's menu, the per-size allocations, the size on adopted sessions, prices per size; Test | allocations reserved and given back together; a size not offered answers 429 |
| 3 | GPU flavors, the GPU image, the GPU allowance, GPU-seconds | a GPU session sees its device in a container; no host free reads "no room" |
| 4 | The pool keeper, claims, enrolment for every launch, the pool tools | two backends racing for one pooled server; a replayed enrolment refused; a pooled server never metered before its claim |
| 5 | Windows, in the shape the owner picks | per the shape |

## 18. Open questions for the owner

1. **The OpenStack project for Dev and Test**: quota (instances, vCPUs, RAM,
   volumes, gigabytes, ports, with room for a pool); the session network and
   its routes both ways; the backend range as the VMs see it, or a fixed
   egress address for the backend; who creates the application credential
   and keeps the Secret; where Packer runs.
2. **Windows**: an IDE in the browser or a remote desktop (§8.5), and the
   licences of Windows, of remote access and of whatever IDE is installed.
3. **GPU**: which flavors, how many, whole devices or shares, and who pays.
4. **Per person or shared**: recommended per person (ADR-0096 D9).
5. **Snapshots and backups** of workspace volumes, and when an unused one is
   deleted.

Raised by this design: whether Docker inside a session may pull from a
mirror (recommended: none to start).

## 19. Traceability

- **ADR**: [ADR-0096](../adr/0096-a-session-can-run-in-a-virtual-machine-on-openstack.md) (`cpt-studio-adr-vm-sessions`)
- **PRD**: `cpt-studio-fr-ide-session`, `cpt-studio-nfr-credential-isolation`, `cpt-studio-nfr-session-bounds`
- **DESIGN**: `cpt-studio-design-session`, `cpt-studio-component-session-drivers`, `cpt-studio-component-session-ide-proxy`, `cpt-studio-component-session-ready-probe`, `cpt-studio-component-session-reaper`, `cpt-studio-design-usage`
- **ADRs it builds on**: [ADR-0003](../adr/0003-theia-sessions.md), [ADR-0027](../adr/0027-a-desktop-session-keeps-the-secrets-on-the-server.md), [ADR-0030](../adr/0030-a-shared-session-is-many-people-each-as-themselves.md), [ADR-0080](../adr/0080-the-ide-is-a-kit-behind-a-core-port-theia-or-vs-code.md), [ADR-0085](../adr/0085-an-organization-runs-within-limits-the-platform-sets.md), [ADR-0093](../adr/0093-the-ide-is-a-micro-frontend-in-the-portals-document-not-a-frame.md), [ADR-0094](../adr/0094-an-outside-client-drives-the-sessions-agent-through-studio.md)
- **Code**: [`studio-backend/src/studio_session/`](../../studio-backend/src/studio_session/)
