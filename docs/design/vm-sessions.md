---
type: design
status: accepted
owner: studio-team
---

# Technical Design — sessions in virtual machines, on OpenStack or through KubeVirt

- [ ] `p2` - **ID**: `cpt-studio-design-vm-sessions`

**What this covers.** A Studio session can run in a virtual machine through
one of two session drivers, built in parallel: `openstack` (a Nova server
beside the cluster) and `kubevirt` (a KubeVirt VM in the cluster). This
document gives:

- the pieces both drivers share, and the parts that differ;
- what each driver does for each call of `SessionDriver`;
- the launch, its stages and its failures;
- the workspace volume;
- the guest image, how it is built, published and pinned;
- sizes, allowances and metering;
- the warm pool;
- the network, the credentials and what a VM can read;
- the configuration;
- the MCP tools;
- which driver where, and the alternatives;
- the phases and the owner's open questions.

**Related documents.**

- The decision is [ADR-0096](../adr/0096-a-session-can-run-in-a-virtual-machine-on-openstack-or-in-the-cluster-through-kubevirt.md).
- The gear it extends is [studio-session](studio-session.md) (the drivers, the
  proxy, the readiness run, the reaper).
- The limits it uses are ADR-0085's; the costs it feeds are
  [studio-usage](studio-usage.md).

**Not decided here.** The Windows session's shape and licences, the GPUs and
who pays for them, the backup policy, and the infrastructure of Dev and Test
are the owner's (§19). Names of configuration keys and tools are proposals;
the code may name them otherwise, and this document follows it.

## Table of Contents

- [1. The short answer](#1-the-short-answer)
- [2. Terms](#2-terms)
- [3. What exists, and what the drivers build on](#3-what-exists-and-what-the-drivers-build-on)
- [4. Components](#4-components)
- [5. The `openstack` driver, call by call](#5-the-openstack-driver-call-by-call)
- [6. The `kubevirt` driver, call by call](#6-the-kubevirt-driver-call-by-call)
- [7. Launch, stages and failures](#7-launch-stages-and-failures)
- [8. The workspace volume](#8-the-workspace-volume)
- [9. The guest image](#9-the-guest-image)
- [10. Sizes and allowances](#10-sizes-and-allowances)
- [11. Metering](#11-metering)
- [12. The warm pool](#12-the-warm-pool)
- [13. Network and isolation](#13-network-and-isolation)
- [14. Credentials, and what a VM can read](#14-credentials-and-what-a-vm-can-read)
- [15. Configuration](#15-configuration)
- [16. MCP tools](#16-mcp-tools)
- [17. Which driver where, and the alternatives](#17-which-driver-where-and-the-alternatives)
- [18. Phases](#18-phases)
- [19. Open questions for the owner](#19-open-questions-for-the-owner)
- [20. Traceability](#20-traceability)

## 1. The short answer

- **A session is a virtual machine.** It boots a pinned guest image at its
  size, with the workspace's volume at `/workspace`. Inside, the same session
  image a Pod runs starts as a container, beside a Docker daemon the person
  can use.
- **Two drivers, one contract.** `openstack` runs a Nova server in a project
  beside the cluster; `kubevirt` runs a KubeVirt `VirtualMachine` in the
  cluster. A deployment chooses one. The image, the boot agent, the sizes,
  the quotas, metering, the warm pool, the MCP tools and who a session is for
  are the same for both.
- **Nothing above the driver changes.** The backend reaches the VM at
  `SessionAddress::Service`, through the same proxy, gate and presence as a
  Pod. The readiness run and the reaper work through the trait as they do
  today.
- **The VM is the boundary.** One port, admitted only from the backend; egress
  as Pods have it; no credential inside.
- **A VM is slow to start** (30 to 90 s). The loader says how far it has come,
  and a warm pool per size, which costs money all day, makes it 10 to 25 s.
- **Sizes are flavors or instancetypes**, chosen by the person within the
  organization's allowances, with GPUs as an allowance of their own.

## 2. Terms

| Term | Meaning here |
|---|---|
| Session directory | `LaunchSpec::workspace_dir`: the workspace id for a shared session, the workspace and a suffix of the person's for a one-person one (ADR-0080 §7). One volume each. |
| Guest image | The disk image a session VM boots: an operating system, Docker, the session image, the boot agent. |
| Boot agent | The service in the guest image that mounts the workspace, sets the firewall and starts the session container. |
| Launcher Pod | KubeVirt's `virt-launcher` Pod, which runs a VM's hypervisor process on its node. |
| Virtualisation pool | Cluster nodes with hardware virtualisation, where KubeVirt runs VMs. |
| Session network, session group | OpenStack only: the tenant network the session VMs sit on, and the one security group on their ports. |
| Backend range | The source addresses the backend's traffic has when it reaches a session VM. |
| Size | An entry of the deployment's catalogue: an id, a label, vCPUs, memory, GPUs, and a flavor or an instancetype. |
| Pooled VM | A VM of a size, booted with no workspace and no session, waiting to be claimed (phase 4). |
| Enrolment | The one-time hand-over of a session's environment from the backend to a VM's boot agent (phase 4). |

## 3. What exists, and what the drivers build on

- **The trait** (`studio_session/driver.rs`) has eight calls:
  `image_present`, `refresh_image`, `launch`, `is_running`, `is_reachable`,
  `destroy`, `list_adoptable` and `launch_stage`. `SessionService` does the
  rest: access, sources, tokens, the admission port, the cache of the
  runtime's listing, readiness and reaping.
- **The Kubernetes driver** (`k8s.rs`) creates a bare Pod and a ClusterIP
  Service named `cf-studio-session-<session directory>`, labelled
  `cf.studio.session=1`, `cf.studio.workspace_id`, `cf.studio.tenant_id`,
  `cf.studio.port`, `cf.studio.launch_id`, `cf.studio.pod`, `cf.studio.ide`,
  and when they apply `cf.studio.owner` and `cf.studio.limit_org`. It reads
  the gate and control tokens back from the Pod's environment on adoption. A
  refused create that names a quota is `NoCapacity`. Its stages are
  `scheduling`, `attaching_volume` and `starting_editor`.
- **The workspace** is an `emptyDir`, a per-workspace claim
  (`k8s_workspace_persistent`, created by `ensure_workspace_claim`) or a
  claim the backend shares (`k8s_workspace_shared_claim`).
- **The size** is four numbers for the whole deployment (`k8s_session_*`),
  pinned by a test to the namespace quota's arithmetic in the chart.
- **Egress** for session Pods is the chart's
  `templates/backend/sessions-netpol.yaml`: DNS, the backend Pods on the API
  port, and `backend.sessions.networkPolicy.egressCidrs` on 443 and 22.
  Ingress is left to the namespace's defaults.
- **Rights**: `templates/backend/sessions-rbac.yaml`, a namespaced Role over
  Pods, Services and claims, "never cluster-wide".
- **Metering** (`metering.rs`) records each running session's completed
  five-minute windows at the configured requests, with `provider` the driver.
- **The loader** (`studio-frontend/src-app/app/mfe/editorLaunchSteps.ts`)
  maps the readiness run's phase to a step: workspace, volume, clone, editor,
  opening. An unknown phase leaves the step where it was.
- **MCP** has no tool that opens or stops a session.

## 4. Components

```mermaid
flowchart LR
  Browser -->|"the proxy, /studio/{id}/"| B
  subgraph Cluster
    B[studio-backend<br/>studio-session]
    KV[kubevirt driver] --- B
    OS[openstack driver] --- B
    subgraph Virtualisation pool
      L[launcher Pod<br/>VM: boot agent, Docker,<br/>session container]
      PVC[(workspace claim)]
    end
  end
  subgraph OpenStack project
    API[Keystone, Nova, Cinder,<br/>Glance, Neutron]
    V[server: boot agent, Docker,<br/>session container]
    VOL[(workspace volume)]
  end
  KV -->|"Kubernetes API"| L
  B -->|"the session port only"| L
  OS -->|"application credential"| API
  B -->|"the session port only"| V
  L --- PVC
  V --- VOL
```

A deployment runs one of the two drivers; the picture shows both.

### 4.1 Shared

| Piece | Where | Used by |
|---|---|---|
| `LaunchStage::Booting`, `launch_fault`, the size on `LaunchSpec` and `AdoptedSession` | `driver.rs` | both |
| Readiness over HTTP (the gate's path wants 204) | a helper beside `driver.rs` | both |
| The adopted tokens in credstore under the launch | `service.rs` | both |
| The user-data document, then enrolment | a module both drivers call | both |
| The guest image and its pipeline (§9) | CI, `deploy/` | both |
| The boot agent (§4.2) | the guest image | both |
| The size catalogue, the allowances, metering's size (§10, §11) | `config.rs`, `service.rs`, `metering.rs` | both |
| The pool keeper and the claim logic (§12) | `pool_task.rs` | both, through a small trait for "attach a volume to a running VM" |
| The MCP tools (§16) | `studio-session` | both |

### 4.2 The boot agent

In the guest image. A systemd service ordered after cloud-init and before the
session starts. From the session's environment (§14) it:

1. writes Docker's daemon configuration (the bridge range, the mirror if
   any, on KubeVirt the data directory on the `emptyDisk`) and starts Docker;
2. finds the workspace disk by its serial, formats it on first use, grows the
   filesystem if the volume grew, mounts it at `/workspace`, owned by uid
   1000;
3. sets the firewall (§13.4);
4. starts the session image as a container: the runtime's container name, the
   session's environment, `/workspace`, the Docker socket with the socket's
   group added, and the runtime's port published on the guest's address;
5. watches the port, and restarts the container after a minute with nothing
   listening, as a Pod's liveness probe does.

The container restarts in place (`unless-stopped`), so the workspace and the
address survive an IDE crash, as with the Pod's `restartPolicy: Always`.

### 4.3 The `openstack` driver

In the backend, `studio_session/openstack.rs`. A thin client over Keystone,
Nova, Cinder, Glance and Neutron:

- authenticates with the application credential and reuses the token until
  shortly before it expires, or until a call answers 401;
- takes the endpoints from the token's catalogue, at the configured
  interface and region;
- pins a Nova microversion with tags on create (2.52 or later) and the
  embedded flavor (2.47 or later);
- at start, checks that the image, the network, the subnet and the session
  group exist and are as §13.2 says. If not, sessions are off with the reason
  (`cpt-studio-constraint-session-boots-without-runtime`).

### 4.4 The `kubevirt` driver

In the backend, `studio_session/kubevirt.rs`, beside `k8s.rs`, on the same
`kube` client. The KubeVirt objects are reached through `kube`'s dynamic API
or generated types; the code chooses. What both Kubernetes-side drivers share
moves into a module of its own: the namespace, the labels and their parsing,
the Service, the claim's creation, the classification of a refused create,
and `with_extra_env`. At start the driver checks that the `kubevirt.io` API
answers and that the configured instancetypes exist through the
`VirtualMachine`'s dry run. If not, sessions are off with the reason.

### 4.5 The pool keeper (phase 4)

A scheduled run, `session.pool`, beside `session.reap` (§12).

## 5. The `openstack` driver, call by call

| Call | What it does in OpenStack |
|---|---|
| `image_present` | `GET` the configured Glance image: `active`, with the `cf_studio_artifact` property. Read once at start and cached |
| `refresh_image` | nothing |
| `launch` | refuse local binds; delete a leftover server of the same name and wait for the volume (§8); ensure the volume; create the port; create the server; answer the handle (the server id) and the port's address |
| `is_running` | `GET` the server: `BUILD` or `ACTIVE`, task state not `deleting`. `SHUTOFF`, `ERROR` and gone are not running |
| `is_reachable` | `GET /__studio_session_ready__` on the address answers 204, within a second |
| `destroy` | `DELETE` the server, then its port; a 404 on either is fine. The volume stays |
| `list_adoptable` | `GET /servers/detail?tags=cf-studio-session`, paged; each read back from its metadata and its address on the session network |
| `launch_stage` | §7.2 |
| `launch_fault` | the server's `fault.message` when it is `ERROR`; "no valid host" is no capacity |

**The server.** Created with:

- `name` `cf-studio-session-<session directory>` and tag `cf-studio-session`;
- `metadata`: the keys a Pod's labels carry (§3), plus `cf.studio.size` from
  phase 2 and `cf.studio.claimed_at` for a claimed pooled server. No secret;
- `flavorRef` from the size;
- no `imageRef`: a flavor may have no local disk (the Glasshouse project's
  have none), so the server always boots from a volume.
  `block_device_mapping_v2` holds a root volume Nova makes from the verified
  image (`source_type: image`, `destination_type: volume`, boot index 0,
  `boot_gib` GiB, `delete_on_termination: true`) and, unless the server is
  pooled, the workspace volume (not bootable, `delete_on_termination: false`).
  Both take `volume_type` when the settings name one: a project may have no
  quota for the cloud's default type;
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
`cf.studio.claimed_at`). The tokens come from credstore (§14.3). The source
summaries come from `cf.studio.sources`, names only, which the launch writes
because the environment cannot be read back.

**The listing cache.** The IDE proxy reads the session's address through the
service's listing, which `registry_ttl_secs` (3 s) keeps. Every proxied
request that misses it is a Nova list call. The driver therefore sets a floor
of 15 s on that cache for itself. A VM's address does not change while it
runs, so a longer cache costs only a later view of a deleted server.

## 6. The `kubevirt` driver, call by call

| Call | What it does in the cluster |
|---|---|
| `image_present` | `true`: the node pulls the `containerDisk` |
| `refresh_image` | nothing |
| `launch` | refuse local binds; delete a leftover VM and Service of the same name and wait for the VMI to be gone (the claim is `ReadWriteOnce`); ensure the claim (§8); create the user-data Secret, the `VirtualMachine` and the Service; answer the handle (the VM's name) and the Service's address |
| `is_running` | the VM exists, has no deletion timestamp, and its VMI is `Pending`, `Scheduling`, `Scheduled` or `Running` |
| `is_reachable` | `GET /__studio_session_ready__` through the Service answers 204, within a second |
| `destroy` | delete the `VirtualMachine` and the Service; a 404 on either is fine. The VMI, the launcher Pod and the Secret go with the VM. The claim stays |
| `list_adoptable` | the `VirtualMachine`s labelled `cf.studio.session=1`, each read back from its labels |
| `launch_stage` | §7.2 |
| `launch_fault` | the VM's status: `ErrorUnschedulable`, or a failed create of the launcher Pod naming a quota, is no capacity; any other error status (`ErrImagePull`, `DataVolumeError`, a crash loop) is its message |

**The `VirtualMachine`.** A sketch, with the values the driver fills in:

```yaml
apiVersion: kubevirt.io/v1
kind: VirtualMachine
metadata:
  name: cf-studio-session-<session directory>
  labels: { cf.studio.session: "1", cf.studio.workspace_id: <id>, ... }
spec:
  runStrategy: Always
  instancetype: { kind: VirtualMachineClusterInstancetype, name: <size's> }
  preference: { kind: VirtualMachineClusterPreference, name: <size's> }
  template:
    metadata:
      labels: { cf.studio.session: "1", cf.studio.pod: <name>, ... }
    spec:
      evictionStrategy: None
      terminationGracePeriodSeconds: 10
      nodeSelector: <the virtualisation pool's label>
      tolerations: [<the pool's taint>]
      domain:
        devices:
          interfaces: [{ name: default, masquerade: {}, ports: [{ port: <runtime's> }] }]
          disks: [root, docker, workspace, cloudinit]
      networks: [{ name: default, pod: {} }]
      readinessProbe:
        httpGet: { path: /__studio_session_ready__, port: <runtime's> }
        periodSeconds: 1
        failureThreshold: 180
      volumes:
        - name: root
          containerDisk: { image: <guest image>@sha256:<digest>, imagePullSecret: <the session image's> }
        - name: docker
          emptyDisk: { capacity: <configured> }
        - name: workspace
          persistentVolumeClaim: { claimName: cf-studio-session-<dir>-workspace-disk }
        - name: cloudinit
          cloudInitNoCloud: { userDataSecretRef: { name: cf-studio-session-<dir>-<launch> } }
```

- **Why a `VirtualMachine` and not a bare VMI**: ADR-0096 D4. Instancetypes
  and preferences are referenced only by a `VirtualMachine`; a hot-plugged
  volume is kept in its spec; a drain restarts it elsewhere.
- **The Service** is the Kubernetes driver's own, named like the VM, with
  the selector `cf.studio.pod=<name>`, which the template's labels put on the
  launcher Pod. The readiness probe keeps the Service from routing to the
  splash, as the Pod's probe does.
- **The Secret** `cf-studio-session-<dir>-<launch>` holds the key `userdata`.
  It is created right after the `VirtualMachine`, with an owner reference to
  it, so it goes with it; the launcher Pod waits for it to exist. The driver
  needs `create` and nothing else on Secrets. A backend that stops between
  the two leaves a VM that never boots, which the next launch of the same
  directory deletes, and the reaper at its maximum age.
- **Adoption** parses the labels with the Kubernetes driver's code.
  `created_at` is the VM's creation, or `cf.studio.claimed_at` for a claimed
  pooled VM. The tokens come from credstore (§14.3).
- **The size read for metering** is the VMI's expanded spec: its guest CPU
  count and memory, and its GPUs. Studio never reads the cluster-wide
  instancetypes themselves.
- **No `serviceAccount` volume, no VNC or console rights**: nothing gives the
  guest a Kubernetes token, and nothing gives Studio a second door.
- **Quota.** A namespace `ResourceQuota` counts the launcher Pod, which
  requests the guest's memory plus KubeVirt's overhead (a few hundred MiB) and
  a CPU share set by KubeVirt's allocation ratio. The chart's quota
  arithmetic gets a line for it beside the Pod session's.

## 7. Launch, stages and failures

### 7.1 A cold launch

**ID**: `cpt-studio-seq-vm-session-launch`

**Use cases**: `cpt-studio-usecase-open-ide-session`

```mermaid
sequenceDiagram
    participant P as Portal
    participant S as studio-session
    participant D as VM driver
    participant R as OpenStack or the cluster
    participant V as VM (boot agent)
    P->>S: POST /sessions {workspace_id}
    S->>S: access, sources, tokens, admission (as today)
    S->>D: launch(spec)
    D->>R: ensure the workspace volume or claim
    D->>R: create the VM (and its port, or its Secret and Service)
    D-->>S: handle, Service { host, port }
    S->>S: keep the tokens in credstore under the launch
    S-->>P: 201 starting, ready_run_id
    loop readiness run, every second
        S->>D: launch_stage / is_reachable
    end
    R->>V: boot; cloud-init reads its disk
    V->>V: mount /workspace, firewall, docker run session image
    V-->>S: gate answers 204 on the readiness path
    S-->>P: run.succeeded; GET /sessions/{id} for the URL
```

`launch` must answer within the gateway's deadline (30 s). Creating a volume
or a claim takes seconds; creating the server or the `VirtualMachine` returns
at once. The boot is the readiness run's to wait for.

### 7.2 Stages

| Stage | `openstack` sees | `kubevirt` sees | Loader step (`editor_launch_step_*`) |
|---|---|---|---|
| `scheduling` | `BUILD`, task state `scheduling` or `networking`, or no status yet | the VMI is `Pending` or `Scheduling`, or does not exist yet | `workspace`: Starting the workspace |
| `attaching_volume` | — | the VMI is `Scheduled`: the node attaches the claim and pulls the `containerDisk` | `volume`: Attaching the workspace volume |
| `creating_disk` | `BUILD`, task state `block_device_mapping`: Cinder makes the boot volume from the guest image (a full copy without the image-volume cache: minutes for a large image) | — | `disk`: Creating the virtual machine's disk from the guest image |
| `booting` | `BUILD`, task state `spawning`, or `ACTIVE` with the port closed | the VMI is `Running` with the port closed | `booting`: Starting the virtual machine |
| `starting_editor` | `ACTIVE` and the session port accepts a TCP connection, the readiness path is not 204 | the same, through the launcher Pod's address (not detected yet: stays `booting`) | `editor`: Starting the editor |

- Both orders only move forward. A pooled VM's claim (§12) goes from
  `attaching_volume` to `starting_editor`, with no `booting`.
- `LaunchStage::Booting` is the one new variant. Its wire string is
  `booting`, and the readiness run's test of the phases gains it.
- In the portal, `launchStageOf` maps `booting` to a new step `machine`,
  ordered after `volume` and before `clone`, with the key
  `editor_launch_step_machine`. The step list shows `machine` only once a
  `booting` phase has arrived, so a Pod session's loader is unchanged.
- On KubeVirt, the first start on a node pulls the `containerDisk`, several
  gigabytes, inside `attaching_volume`. A DaemonSet on the virtualisation
  pool can pull it ahead of time; the warm pool also hides it.
- `creating_disk` (wire string `creating_disk`) is the portal's `disk` step,
  between `volume` and `booting`, shown only while it is under way, like
  `booting`.

#### How long a VM session may take to start

A slow boot is never a failed launch. The `session.await_ready` run watches
in attempts of three minutes; a container session keeps the queue's default
of five (about 15 minutes) and fails where it always did. A runtime that
needs longer says so through `SessionDriver::start_wait`: the OpenStack
driver answers five minutes plus a minute per 2 GiB of the pinned guest
image (the larger of its virtual and stored size; what Cinder copies onto
every boot volume), at most 30 minutes (`kits/vm-sessions/backend/src/boot.rs`,
the same formula as the readiness probe's). The run then has up to twelve
attempts, and fails only once the session is older than that wait, with
"did not start within <n> minutes (boot volume from a <size> GiB image)". A
16 GiB image gets 13 minutes. KubeVirt answers nothing and keeps the default.
Nova's own limit on waiting for a boot volume (`block_device_allocate_retries`
× `block_device_allocate_retries_interval`, 180 s by default) still applies:
where a cloud keeps the default and the copy takes longer, the server goes
to `ERROR` and the launch fails with that fault; the image-volume cache or a
larger Nova setting is the cloud's fix.

### 7.3 Failures

| What happens | `openstack` | `kubevirt` | What the person sees |
|---|---|---|---|
| A quota is full when the VM is created | Nova 403 "Quota exceeded", Neutron 409 over quota, Cinder 413: `NoCapacity` | a quota on `VirtualMachine`s or claims refuses the create: `NoCapacity` | 503 naming the quota |
| A quota or the nodes refuse after the create | `ERROR` with "no valid host": `launch_fault`, no capacity | the launcher Pod over the namespace quota, or unschedulable (`ErrorUnschedulable`): `launch_fault`, no capacity | the readiness run fails with "no room for a session of this size" |
| Another error after the create | `ERROR` with its fault | `ErrImagePull`, a crash loop, a volume error | the readiness run fails with that message |
| The workspace volume is still held by the previous VM | waits up to a minute for `available`, then refuses | waits up to a minute for the VMI to be gone, then refuses | 503 "the workspace volume is still in use" |
| The user-data would be too large, with many sources | Nova's 64 KiB (encoded) | a Secret's 1 MiB | 400 naming the limit (phase 1); enrolment removes it (phase 4) |
| The VM boots but the gate never answers | the readiness run retries, then fails and ends the launch: the server is deleted with its boot volume, the workspace volume stays | the same: the VM is deleted, the claim stays | as today; the next launch reattaches the workspace |
| The infrastructure cannot be reached | Keystone or Nova down: the call fails; at start, sessions are off | the API server or KubeVirt down: the same | 503, as an unreachable cluster |
| The backend restarts during a launch | the server is listed on the next read; its tokens come from credstore | the VM is listed the same way | the session comes up |
| A node or hypervisor goes away | the cloud's own live migration, where it has one; else the server is lost and relaunched | `runStrategy: Always` starts it on another node with its claim; the session reboots | the IDE reconnects, or the person opens it again |

When the readiness run gives up on a launch (out of time, out of attempts,
or a fault such as no capacity), it ends that launch as a Stop would
(`SessionService::abandon_launch`, from `ready_task.rs`): the runtime is
destroyed, the organization's allocations are released, and the workspace
volume is kept. The first real OpenStack launch showed why: the run failed
with "still starting after 3 minutes" and the server and its 40 GiB boot
volume stayed ACTIVE, because nothing but the next launch, the idle reaper
(which needs a browser to have left) or the 12-hour maximum age ended it. A
session that came up meanwhile, or a newer launch of the same session (a
different handle), is left alone.

## 8. The workspace volume

| | `openstack` | `kubevirt` |
|---|---|---|
| What | a Cinder volume | a `ReadWriteOnce` claim, the Kubernetes driver's code |
| Name | `cf-studio-workspace-<session directory>` | `cf-studio-session-<session directory>-workspace-disk` |
| Found by | name, checked by its metadata (workspace, tenant, owner) | name, checked by its labels |
| Created | on first launch, `workspace_volume_size` (10 GiB by default), `workspace_volume_type` | on first launch, `k8s_workspace_volume_size`, `k8s_workspace_storage_class` |
| In the guest | a virtio disk whose serial is the volume id (its first 20 characters) | a disk; on a Filesystem-mode claim KubeVirt keeps it as an image file in the claim |
| Mapped | at boot (`delete_on_termination: false`); hot-attached for a pooled server | at boot; hot-plugged (`addvolume`, persisted in the spec) for a pooled VM |
| Freed | `available` again after the server is deleted | free again after the VMI and its launcher Pod are gone |

- **Inside the guest** the boot agent looks under `/dev/disk/by-id/` for the
  disk by its serial, never by device order. It formats a blank disk as ext4
  with the label `cf-workspace`, runs `resize2fs` when the disk is larger
  than its filesystem, and mounts it at `/workspace`.
- **Blank, and told so.** The guest formats only a disk Studio calls new and
  that carries no filesystem signature, so a damaged filesystem is never
  formatted. On `openstack` a volume stays new until a session's guest has
  mounted it: when the session port answers (the guest opens it only after
  the mount), Studio sets `cf.studio.mounted: yes` in the volume's metadata.
  A volume made by a launch whose guest never mounted it (a boot that failed
  before the boot agent ran) is still blank, and the next launch formats it
  instead of failing on it forever. The server names its workspace volume in
  `cf.studio.workspace_volume`.
- **A failed start says where.** The boot agent writes
  `STUDIO-BOOT failed at line N: <command>` to the console, which the cloud
  API serves (`os-getConsoleOutput`); systemd starts it again after 10 s.
- **Why the claim has a name of its own on KubeVirt.** A Pod's claim
  (`…-workspace`) holds files; a VM's holds a disk. A workspace whose
  deployment moves from Pods to VMs starts with a fresh disk instead of
  mounting one as the other. Sharing a Filesystem claim into the guest over
  virtiofs would let one claim serve both, but it is behind a feature gate and
  is not used.
- **If a cluster's KubeVirt does not create the disk image** in an empty
  Filesystem-mode claim, a CDI DataVolume with a blank source makes the same
  claim with the image in it.
- **Stop.** Deleting the VM powers the guest off after its short grace.
  ext4's journal recovers at the next mount, and files saved are on the
  volume, as they are on a Pod's volume after its five-second grace.
- **The mapping to today's modes** is ADR-0096 D5's table. The shared claim
  has no counterpart: artifact-ingest clones for itself.
- **Reclaim.** A workspace's deletion should delete its volumes and claims,
  and does not today. Until it does, a platform administrator can list them by
  their metadata or labels. Backups are open question 5.
- An encrypted volume type or storage class is recommended where the
  infrastructure offers one.

## 9. The guest image

### 9.1 What is in it

| Part | Detail |
|---|---|
| Base | a distribution's cloud image, LTS, pinned by checksum |
| Docker | Docker Engine, rootful; the bridge and the address pools in a range that overlaps no routed network (the installation may set its own through the session's environment); log rotation; the installation's mirror when it names one |
| Session image | the edition's, pulled by digest at build time and **loaded into the guest's Docker storage** by the build (`bake.sh`), so the first start neither pulls nor loads anything |
| Boot agent | §4.2, with its systemd units |
| cloud-init | the `ConfigDrive` and `NoCloud` data sources only, so it never waits on a metadata service |
| Guest support | the virtio drivers, the QEMU guest agent |
| Firmware | boots under BIOS and UEFI; the kernel logs to the serial console (`console=ttyS0`) |
| Firewall | nftables, the rules of §13.4, loaded by the boot agent |
| Removed | the SSH server, every password, the package manager's network sources |

A person debugging a VM uses the IDE's terminal. An operator uses the
console log: the server's on OpenStack, the launcher Pod's serial log on
KubeVirt.

### 9.2 The pipeline, once for both

1. **After the session image is built** in `studio-delivery.yml`, the job
   `build-session-vm-images` runs `kits/vm-sessions/image/build.sh` on a
   runner with hardware virtualisation (KVM enabled by a udev rule), once
   per edition asked for. The **Glasshouse** guest image is built on every
   push to `main` and of a `v*` tag (after the Glasshouse session image the
   same run builds), so every commit an installation may run has
   `cf-studio-session-vm-glasshouse:sha-<commit>` on ghcr. There is no path
   filter: the guest carries the Glasshouse session image the run rebuilds,
   and no filter covers all its inputs and has an earlier guest image to
   copy. A newer push cancels an unfinished run, so a commit merged right
   after another can lack one; a `Build and publish` dispatch with
   `session_vm_images` naming the editions (default `none`) builds it for
   any commit, and is the only way to build the **studio** edition's: the
   dev and test stands run sessions as Pods.
2. The base disk is the Ubuntu LTS cloud image pinned by checksum in
   `kits/vm-sessions/image/base-image.env`. The build customises it offline
   with libguestfs (no SSH, no build account): it installs the parts above,
   copies in the session image pulled **by digest** from the run's own
   `sha-<commit>` tag (the registry login stays on the runner and never
   reaches the disk), cleans cloud-init's state. The cloud disk's root is
   grown first with `virt-resize`, which lays the partitions out anew: the
   boot code in the MBR then points at the sectors GRUB's BIOS core image
   had on the original disk, and a cloud starting the disk with its default
   BIOS firmware gets a server that goes ACTIVE with an empty serial console
   (found on an OpenStack cloud; UEFI booted the same disk through the ESP).
   So the build's last customisation (`bootloader.sh`) installs GRUB for
   BIOS again on the disk as it is and regenerates its configuration, which
   keeps `console=ttyS0` on the kernel command line. The second finding of
   that cloud: `cloud-init clean --machine-id` leaves `/etc/machine-id`
   absent (or `uninitialized`, by version), and systemd-networkd derives
   the DHCPv4 client's DUID and IAID from it; without the file DHCPv4 fails
   (`Failed to configure DHCPv4 client: No such file or directory`), the
   server has only an IPv6 link-local address and `wait-online` times out.
   So `machine-id.sh` leaves an **empty** `/etc/machine-id`, as a stock
   cloud disk ships (systemd writes the guest's own id at first boot, and
   D-Bus's id links to it), and the build asserts it is there and empty.
   The root is grown to 24 GiB (`DISK_SIZE`): the OS and the loaded
   Glasshouse session image (~8 GB of layers) with headroom. The image's
   `min_disk` follows from that virtual size, and the boot volume
   (`boot_gib`, 40 GiB by default) must not be smaller; cloud-init grows the
   root to the volume at first boot.
3. **The bake: the session image is loaded at build time.** The first disk
   carried the session image as an archive (`/opt/studio/session.tar`), and
   the boot agent ran `docker load` on every VM's first boot. On a real
   OpenStack cloud the guest booted fine (UEFI, DHCPv4, cloud-init done in
   69 s) and then sat on *Starting the virtual machine* for more than
   15 minutes: loading the ~8 GB archive over a network block volume on
   4 vCPUs took longer than the session start waits. So `build.sh` runs
   `bake.sh` on the customised disk: one boot under UEFI with KVM, written
   in place, with the archive attached as a read-only raw virtio disk
   (serial `studio-session-tar`, so the root never holds the archive beside
   the loaded layers) and a NoCloud seed whose user-data writes a script
   into `/run` and starts it as a transient unit after `cloud-final`. The
   script runs `docker load` from that device, checks `docker image
   inspect` of the local tag in `/opt/studio/image-ref` and that its layer
   digests equal `/opt/studio/image-layers`, removes any `session.tar`, stops
   Docker, runs `cloud-init clean --logs`, leaves an empty
   `/etc/machine-id` (as `machine-id.sh`), clears `/var/lib/cloud`, the
   DHCP leases, the journal (relinquished to `/run` first), the logs of
   that boot, the random seed and what cloud-init rendered for the seed
   (netplan, SSH host keys), runs `fstrim -av`, prints `STUDIO-BAKE-DONE`
   on the serial console and powers off. The guest names the image by a
   fixed local tag (`cf-studio/session:vm`, the tag the archive is saved
   with), never by its id: an image's id depends on the engine's image
   store (the config digest in the classic store, the manifest digest in
   the containerd one), so the build runner's id is not the guest's. On
   the first real cloud the guest's `docker image inspect` of the runner's
   id failed after a successful load, so `boot.sh` loaded the archive again
   on every restart of `studio.service` and the session never started.
   The layer digests are the same in either store, so they prove the
   loaded image is the one the build saved. `studio.service` is ordered
   after `cloud-config`, not `cloud-final`: Ubuntu orders `cloud-final`
   after `multi-user.target`, which wants `studio.service`, so the old
   ordering was a cycle, and systemd dropped `cloud-final` in one build
   (the bake, started from its `runcmd`, never ran). The bake fails on any
   `ordering cycle` in the boot's journal. The seed creates no user, keeps
   the hostname and writes no APT sources, and nothing of it stays on the
   disk: the data sources are still `ConfigDrive` and `NoCloud`, and the
   first boot on a cloud finds no instance and runs cloud-init as a new
   one. `bake.sh` fails on a `STUDIO-BAKE-FAILED` line, on QEMU exiting
   without the marker, or after 20 minutes; `build.sh` then asserts with
   libguestfs that Docker's image store is there, the archive and
   cloud-init's instance are not, `/etc/machine-id` is empty and the data
   sources are unchanged. The boot agent keeps the `docker load` fallback
   only for a disk that still has the archive; with neither, it fails the
   session with a message to the journal and the console. The job's
   summary reports the archive's size and the compressed disk's without
   and with the loaded image.
4. The disk is converted to compressed qcow2 and wrapped as a
   **`containerDisk`**: an OCI image with the disk under `/disk/`, owned by
   the hypervisor's user. It is pushed **by digest to the same registry as
   the session image**, as `cf-studio-session-vm` (and
   `cf-studio-session-vm-<edition>` for another edition's session image),
   tagged like the session image, with annotations (and labels) for the
   session image's digest, the source revision and the disk's SHA-512
   (`studio.session.image`, `org.opencontainers.image.revision`,
   `studio.disk.sha512`).
5. **The boot check.** After the build and the bake, `boot-check.sh` boots the disk in
   QEMU with KVM, once under **BIOS** (SeaBIOS on an i440fx machine, a
   cloud's default) and once under **UEFI** (OVMF on q35, what the Glance
   hints ask for), on a throwaway overlay, with a virtio NIC on QEMU's user
   network and a NoCloud seed as a cloud's config drive would carry it
   (network-config v2 with DHCPv4 on the virtio NIC; user-data whose
   `runcmd` prints `STUDIO-BOOTCHECK-IPV4 <address> image=<ok|missing>`
   to the serial console, `image=` telling whether Docker holds the session
   image). It waits up to five minutes for that line with an IPv4 and
   `image=ok`. A disk that does not boot, boots without an address, or
   without the session image, under either firmware fails the job before anything is pushed, with the console's
   tail (or the note that it stayed empty) in the log. Both findings above
   fail it.
6. Before the build, Trivy scans the session image the guest will carry, by
   its digest; before the push, it reads the guest's root filesystem, the
   session image's layers in Docker's storage (`/var/lib/docker/overlay2`)
   left out. Both are held to one gate: no fixable
   CRITICAL, and a finding fails the job before anything is pushed. The
   session image's own publishing step pushes it unscanned: this job is
   where it is gated, for the images a guest carries.
7. **Rebuilt** when the session image changes, and weekly for the operating
   system's updates. The guest has no network to update from, so a security
   fix is a rebuild. *Not yet automatic:* the delivery workflow has no
   schedule, so an installation that runs VM sessions dispatches the rebuild
   with each release and for a security fix.

### 9.3 Publishing and pinning, per driver

- **`kubevirt`:** nothing more. The configuration names the `containerDisk`
  by digest (`kubevirt_image`), and nodes pull it with the session image's
  pull secret. A new release is a new digest in the values.
- **`openstack`:** the backend itself publishes the guest image of **its own
  release** (`kits/vm-sessions/backend/src/image_sync.rs`, #1341 part C), so
  nobody runs a script or a workflow for it:
  1. it names the release's `containerDisk`, the first of:
     - the chart value `backend.vmSessions.guestImage`
       (`STUDIO_VM_GUEST_IMAGE`), the reference whole; pinned, it does not
       move with an upgrade;
     - **`backend.vmSessions.guestImageRepository`**
       (`STUDIO_VM_GUEST_REPOSITORY`), a repository `<registry>/<path>`: the
       backend adds `/cf-studio-session-vm[-<edition>]` and **its own release
       tag**, `sha-<commit>` of the commit it was built from (the
       `STUDIO_BUILD_COMMIT` CI compiles in, which `studio-assembly` reports),
       else the backend image's tag (`STUDIO_BACKEND_IMAGE_TAG`, the chart's
       `backend.image.tag`). Each promotion of the backend so moves the
       guest image with it. **The recommended setting**:
       `ghcr.io/constructorfabric/studio-web` (public, anonymous pulls), or
       a pull-through proxy of it on the installation's registry
       (`<registry>/<proxy-project>/constructorfabric/studio-web`). Where the
       session image comes from a mirror that holds no guest images (they
       need KVM to build, which a mirror's CI may not have), only this or
       `guestImage` finds them;
     - both empty: the session image's registry, path and tag with the
       edition's name, which the delivery workflow tags like the session
       image it carries; right only where that registry holds the guest
       images too. The chart leaves `guestImageRepository` empty by default
       so an installation keeps the reference it has (an air-gapped one may
       hold the guest images beside its session image).

     When the reference cannot be read, the readiness check `image` names
     it and suggests `guestImageRepository`;
  2. reads it over the registry's HTTP API, anonymously or with the pull
     credential (appSecrets key `vm_guest_registry_auth`,
     `<user>:<token>`), with no Docker daemon, checking the manifest's and
     config's digests; the config's labels give the disk's SHA-512, the
     session image and the revision;
  3. reuses an active private image of the same `cf_studio_artifact`
     (repository and digest) whose Glance SHA-512 checks out; otherwise it
     creates one (`disk_format qcow2`, `container_format bare`, the
     properties `cf_studio_artifact`, `cf_studio_session_image`,
     `cf_studio_revision` and the guest hints `hw_qemu_guest_agent`,
     `hw_disk_bus`, `hw_vif_model`, `os_type`, and the firmware hints
     `hw_firmware_type=uefi`, `hw_machine_type=q35`) and streams the disk out of
     the gzip'd layer into `PUT /v2/images/{id}/file`, chunked, never
     holding it in memory. A disk whose SHA-512 is not the build's aborts
     the upload before its last chunk; a new image that fails anywhere is
     deleted;
  4. compares Glance's own SHA-512 (`os_hash_value`) with the build's and
     pins the image for launches. The id is the pin: Glance refuses to
     replace an active image's data. The readiness check `image` records
     it in the settings (`provider.image`, `provider.sha512`). An image the
     settings name that is not a Studio guest image (no
     `cf_studio_artifact` of this repository) is the administrator's: it
     wins and is never synced over. A Studio guest image there, an earlier
     release's after an upgrade, is Studio's to replace: the backend looks
     it up when the driver is built, syncs this release's and launches move
     to it once it is pinned;
  5. prunes this repository's images of releases older than the previous
     two that no server boots from and no setting names. A release is one
     `cf_studio_artifact`; a failed Nova lookup stops pruning, and the
     publish stands.

  It runs as a background job, one at a time, with progress, three
  attempts (a hash mismatch is not retried) and cancellation, which
  deletes a half-uploaded image. It starts when the driver is configured
  with cloud settings that leave the image to Studio, when the readiness
  check `image` finds this release's image missing, and on demand: REST
  `GET|POST|DELETE /studio-kits/v1/session-image-sync` and the MCP tool
  `vm_image_sync` (`action`: `status`, `start`, `cancel`). The check `image`
  is ok when this release's image is active in Glance with the build's
  SHA-512; while it is syncing, missing from the registry or failed, the
  check is a warning when a last good image boots in its place, and a
  failure only when nothing can boot.

  **The last good image.** An installation that follows `main` is
  promoted every night, and each promotion names a new release's guest
  image: until it is synced (gigabytes) the backend has no image of its
  own release, and a commit whose guest image was never built never gets
  one. Launches therefore never wait on the sync. A finished sync records
  the image it pinned twice in the settings: `provider.image` and
  `provider.sha512` as before, and `last_good_image` (the Glance id, the
  SHA-512 Glance stores, the release's `cf_studio_artifact` and
  `cf_studio_revision`, and the cloud), which only the sync writes and an
  administrator's save keeps. Following the release, a launch boots, in
  this order: the administrator's own image the settings name; the image
  this backend synced; the Studio image the settings record (before the
  backend has looked it up after a restart); the last good image. The
  readiness check `image` then reads "syncing `<release>` …; launches use
  `<previous release>`'s image (`<id>`)", "`<release>`'s guest image is not
  published; launches use …" or "the last sync of `<release>` failed …;
  launches use …" as a warning, which blocks neither `both` nor `vms`, and
  fails only where none of those images is active in Glance with its
  SHA-512. Pruning keeps the last good image and a chosen one whatever
  their age, beside what launches boot and what servers boot from.

  **Choosing the image.** `image_mode` in the settings says how sessions
  pick: `follow_release` (the default, as above) or `pinned`, which always
  boots `pinned_image`, whatever the release. Both are set only through the
  choice, which checks the image first, so a settings save keeps them:
  - `GET /studio-kits/v1/session-images` (MCP `vm_images`) lists this
    repository's Studio guest images in the project's Glance (private,
    with a `cf_studio_artifact` of this repository) and the
    administrator's own image the settings name, newest first, each with
    its release (`sha-<12 hex>` of `cf_studio_revision`), `created_at`,
    size, `disk_format`, status and whether it carries the firmware hints,
    marked `this_release`, `chosen`, `last_good` and `booted` (what a
    launch boots now);
  - `PUT /studio-kits/v1/session-images/choice` (MCP `vm_image_choose`)
    takes `{mode: follow_release}` or `{mode: pinned, image_id}`. A pinned
    image must be active with a SHA-512 in Glance; a Studio guest image's
    SHA-512 must also be its build's, read from the registry by its
    `cf_studio_artifact` (the direct upload's, or a volume import's
    `cf_studio_disk_sha512`), where the registry still has the build
    (`verified_by: registry`; otherwise Glance's own hash stands,
    `verified_by: glance`). It saves over the settings it read, so a save
    in between is not overwritten.

  Platform administrators only, as the other VM settings routes. With
  `pinned` the release sync still runs in the background and records the
  last good image, without changing what launches boot; the check `image`
  passes while the chosen image is active with its SHA-512, says which it
  is and whether this release's image is in Glance to take, and fails
  (blocking) when the chosen image is gone, rather than booting another.
  Connecting another cloud resets the choice and the last good image. A
  server records the image it was created from (`cf.studio.image` in its
  metadata), and the start wait (§7.2) is the one for that image's size,
  so a session started before the choice moved waits for the image it
  actually boots.

  **Firmware hints.** Every image Studio publishes carries
  `hw_firmware_type=uefi` and `hw_machine_type=q35`, so Nova boots it with
  UEFI through the ESP, which does not depend on the BIOS boot path the
  build repairs (§9.2). A reused image without them, published by an older
  release, gets them by a JSON patch in place, never a new upload; so does
  the pinned image when the check `image` reads it. An administrator's own
  image is left as it is: the check passes with a warning (and the
  `openstack image set` command as its fix) when it lacks
  `hw_firmware_type`. A launch
  where the settings leave the image to Studio and neither a pinned nor a
  last good image is known is refused with "the guest image of this Studio
  release is not synced yet".

  **Where Glance refuses uploads.** Some clouds' Glance policy keeps
  `upload_image` from the project's roles: `PUT /v2/images/{id}/file`
  answers 403 (a client streaming gigabytes sees a connection reset
  mid-upload), and the interoperable import (`stage`, then `glance-direct`)
  may fail as well, while Cinder's upload of a volume to an image
  (`os-volume_upload_image`) works. Step 3 then goes through a volume
  (`kits/vm-sessions/backend/src/image_import_volume.rs`). The chart value
  `backend.vmSessions.guestImageImport` (`STUDIO_VM_GUEST_IMAGE_IMPORT`)
  chooses: `auto` (default) uploads one byte to a throwaway image before
  the disk, and a 403 picks the volume (remembered per cloud while the
  backend runs; a direct upload refused later switches too), `direct`
  only uploads, `volume` only takes the volume. The volume path:
  1. reads the qcow2 header off the first bytes of the layer for the
     disk's virtual size and creates a volume of it, rounded up to GiB, of
     the settings' volume type;
  2. boots a one-shot helper server: the smallest flavor with 1 GiB (as
     the network probe picks), from a volume of the newest public Debian or
     Ubuntu cloud image, its port in the session network under a temporary
     group `studio-vm-import-<installation>` (IPv4 egress anywhere,
     ingress on 3003 from `backend_ip`, or the private ranges before it is
     known), the target volume as its second disk, and a config drive whose
     cloud-init runs `image_import_volume.py`. The script pulls the layer
     by digest itself, anonymously (the registry's token flow) or, where
     the backend needs a credential, with the short-lived token the
     backend's own pull just minted; the long-lived credential never goes
     into user-data, and a registry that takes only Basic credentials
     cannot be used this way. It checks the layer's SHA-256 and the disk's
     SHA-512 against the build's, writes the disk onto the volume as raw
     (its own qcow2 reader, Python's standard library only, so no package
     mirror is needed; `qemu-img`, installed from the distribution's
     mirror, only for a feature the reader lacks: zstd compression,
     extended L2 entries, encryption), zeroes the rest of the volume, reads
     the whole volume back for its SHA-512, and answers the backend's poll
     on 3003 with its phase and progress, as the network probe does;
  3. deletes the helper (the volume detaches) and asks Cinder to upload
     the volume as a `qcow2`, `bare` image. Cinder converts it with
     `qemu-img`, which leaves the zeroed space out, so the image is about
     the size of the data instead of the volume's (a raw 16 GiB image is
     copied whole onto every boot volume, the probe's and each session's).
     Where the cloud refuses qcow2 (the action fails, or the image ends
     `killed`), the import deletes the failed image and retries once as
     `raw`, and its progress says so;
  4. sets the properties the direct sync sets at creation, plus
     `cf_studio_disk_sha512` (the build's qcow2 SHA-512),
     `cf_studio_raw_sha512` (the helper's SHA-512 of the volume it wrote),
     `cf_studio_import=volume`, `visibility=private` and `min_disk` (the
     image's virtual size in GiB, rounded up; the volume's where Glance
     gives none);
  5. pins Glance's `os_hash_value`. **The pin and `provider.sha512` hold
     the hash of what Glance stores**, because launches check Glance's hash
     against it. The integrity chain: the helper checks the build's
     SHA-512 before writing a byte (it stays on the image as
     `cf_studio_disk_sha512`) and reads the volume back. A raw image is
     byte for byte that volume, so Glance's hash must be the helper's and
     its size the volume's. Cinder's qcow2 output is not byte-predictable
     (the converter decides its layout), so no hash computed outside can
     be compared; Cinder made it from the verified volume within the same
     project, with no untrusted hop between, so Glance's hash of it is
     trusted as the pin, and its virtual size must be the volume's. A
     rerun reuses an active image whose `cf_studio_import` is `volume` and
     whose `cf_studio_disk_sha512` is the build's, qcow2 or the raw one an
     older release made. A cloud whose image store is Cinder itself
     records no hash, and the import refuses;
  6. always deletes the helper server, its port, the temporary group and
     the volume, on error and timeout too (90 minutes for the helper, 90
     for Cinder's upload); a cancelled sync deletes them from a spawned
     task and the half-made image, and each run first sweeps what an
     interrupted one left (servers tagged `cf-studio-vm-import`, volumes
     named `studio-vm-import-<installation>`).

  The `image` check and `vm_image_sync` show the way and the step
  (`through a volume: writing the disk onto the volume in the helper VM:
  40% …`); the sync's outcome says `import: direct|volume`. The volume path
  needs Cinder's upload-to-image, outbound access from the session network
  to the registry (the helper's group opens egress for it alone), a public
  Debian or Ubuntu cloud image, the session network known (Advanced, or
  discovery), and quota for one more small server, port and two volumes.

  Fallbacks, for a backend that cannot reach the registry or the cloud's
  image API: `scripts/openstack/publish-session-image.sh` (the reference
  behaviour, with `--prune [--apply]` and `--prune-only`) and the
  `vm-image-glance` workflow. Both print the id and the SHA-512 to set as
  the kit's `image` and `sha512`. Each authenticates only with an
  application credential and prints no secret; nothing of the cloud is
  committed.

  The workflow **VM image to Glance** (`.github/workflows/vm-image-glance.yml`,
  `workflow_dispatch`) runs the same script on a GitHub-hosted runner, so the
  multi-gigabyte upload does not depend on a workstation's network. It takes
  the containerDisk reference and the target installation, whose credential
  is held as repository secrets named after it (for Glasshouse
  `GLASSHOUSE_OS_AUTH_URL`, `GLASSHOUSE_OS_APPLICATION_CREDENTIAL_ID`,
  `GLASSHOUSE_OS_APPLICATION_CREDENTIAL_SECRET`); it runs only on `main`. The image id and SHA-512 are in the
  run's summary.

### 9.4 The GPU variant (phase 3)

The guest image plus the GPU vendor's guest driver, matched to how the GPU is
given (a whole device by passthrough, or a share of one, whose guest driver is
usually licensed), and the container toolkit. The boot agent runs the session
container with the GPUs, so the IDE's terminal and the containers the person
starts see them. It is a separate artifact, because the driver is large and
its licence may forbid a public registry.

- **`openstack`:** GPU flavors, which the cloud's operators define.
- **`kubevirt`:** a GPU node pool; the GPUs listed in the KubeVirt
  configuration's `permittedHostDevices` (PCI devices for passthrough,
  mediated devices for vGPU); the GPU vendor's operator in its mode for VM
  workloads, which binds the devices and runs the device plugins; an
  instancetype per GPU size that names the device.

### 9.5 Windows (phase 5)

The shape is open question 2. For both drivers:

- the image is built from installation media or a licence-included base image
  in a private pipeline, with the virtio drivers and cloudbase-init (the
  Windows counterpart of cloud-init);
- Docker inside is limited to Windows containers, or needs nested
  virtualisation for Linux ones, which the size may not allow.

Per driver:

- **`openstack`:** uploaded to Glance and pinned by id, like the Linux image;
  sizes whose flavors allow Windows.
- **`kubevirt`:** imported once by CDI into a claim in Studio's namespace,
  which each session clones as a DataVolume (so the driver gains `datavolumes`
  rights), or a `containerDisk` in a private registry. A Windows preference
  (its enlightenments and its EFI and TPM, whose state needs a storage class
  for it) is the size's.

| Shape | What runs | How it is reached | What changes |
|---|---|---|---|
| An IDE in the browser | a VS Code server built for Windows, behind the gate | the session port, the proxy, as today | a new IDE runtime (ADR-0080) or the VS Code one with a Windows image; its bridge as far as the server allows |
| A remote desktop | the Windows desktop and whatever is installed | a gateway such as Apache Guacamole beside the backend speaks RDP to the VM; the browser reaches the gateway through the proxy | the VM admits the gateway on RDP instead of the backend (the session group, or the ingress policy); a desktop runtime with no bridge capability; framed, never mounted (ADR-0093) |

## 10. Sizes and allowances

### 10.1 The catalogue, one for both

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
          kubevirt: { instancetype: "<a cluster instancetype>", preference: "<a cluster preference>" }
        - id: large
          label: Large
          vcpus: 16
          memoryGiB: 64
          gpus: 0
          openstack: { flavor: "<a flavor>" }
          kubevirt: { instancetype: "<an instancetype>", preference: "<a preference>" }
        - id: gpu
          label: One GPU
          vcpus: 8
          memoryGiB: 64
          gpus: 1
          openstack: { flavor: "<a GPU flavor>", image: "<the GPU image's Glance id>" }
          kubevirt: { instancetype: "<a GPU instancetype>", preference: "<a preference>", image: "<the GPU containerDisk by digest>" }
```

- A size carries a block per driver; the deployment's driver reads its own,
  and a size without one is not offered there.
- The driver checks each size at start: a flavor's vCPUs and memory must equal
  the size's (OpenStack); a dry-run `VirtualMachine` with the instancetype
  must expand to them (KubeVirt). A size never says less than it costs. A
  size that fails the check is left out of the list, with a warning.
- Phase 1 has one size per driver, made from `openstack_flavor` or
  `kubevirt_instancetype`.

### 10.2 Who chooses

- The person opening the session chooses among the sizes
  `GET /studio-session/v1/sizes?workspace_id=` marks allowed. With one size
  allowed, the portal asks nothing.
- The portal's Open button gets a menu of the allowed sizes, its default the
  catalogue's or the one the person used last in that project.
- A running session keeps its size. Opening it again at another size answers
  the running one with its size; the person stops it to change.
- The launch writes the size into the VM's metadata or labels
  (`cf.studio.size`); the session's answer carries `size`.

### 10.3 Allowances, the same for both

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

## 11. Metering

| Field | A Pod session | An `openstack` session | A `kubevirt` session |
|---|---|---|---|
| `provider` | `kubernetes` or `docker` | `openstack` | `kubevirt` |
| `item` | `ide-session` | `ide-session` | `ide-session` |
| `runtime.cpu_millicores` | the configured request | the flavor's vCPUs × 1000 | the VMI's guest CPUs × 1000 |
| `runtime.memory_mib` | the configured request | the flavor's memory | the VMI's guest memory |
| `runtime.gpus` (new) | 0 | the size's GPUs | the VMI's GPUs |
| metadata `size` (new) | none | the size's id | the size's id |
| time from | the Pod's creation | the server's creation, or its claim | the VM's creation, or its claim |

- A VM is recorded at the size the person got, not at what holds it: the
  launcher Pod's CPU request is a share KubeVirt derives from its allocation
  ratio, and its memory includes KubeVirt's overhead.
- `usage_of_running` takes the size from each adopted session instead of the
  configuration, so `AdoptedSession` gains its runtime size. The Kubernetes
  driver fills it from its configuration, and nothing changes for it.
- The costs kit gains `cf.studio.session.gpu_seconds.v1`, a GPU-hour price,
  and an optional hourly price per size, which replaces the per-core and
  per-GiB prices for that size's records.
- A pooled VM carries the pool's mark (§12), not a session's, so it produces
  no record. The pool keeper's run reports its VMs and their hours as its
  result, which is the platform's view of the pool's cost.

## 12. The warm pool

### 12.1 The keeper, shared

- **Configured per size:** `ready` (how many VMs to keep), and an optional
  schedule (a cron window in which `ready` holds; outside it, 0).
- **`session.pool`**, a scheduled run every minute, and a top-up right after
  each claim. For each size it lists the pooled VMs of that size. It deletes
  those in error, those older than a day (so a pool picks up a new image),
  and those beyond `ready`. It creates the missing ones, with no workspace and
  an enrolment token in user-data.
- **How a pooled VM is marked:**
  - `openstack`: the tag `cf-studio-pool` and the metadata
    `cf.studio.pool_size=<size>`, not `cf-studio-session`;
  - `kubevirt`: the labels `cf.studio.pool=<size>` and `cf.studio.session=1`
    (so the sessions' NetworkPolicy holds from its first boot), and no
    workspace label, so adoption skips it.
- A pooled VM is ready once its boot agent answers on the session port with
  503 and its enrolment state.

### 12.2 A claim

```mermaid
sequenceDiagram
    participant S as studio-session
    participant D as VM driver
    participant R as OpenStack or the cluster
    participant V as pooled VM
    S->>D: launch(spec, size)
    D->>R: take a ready pooled VM of the size (compare-and-set on its metadata or labels)
    D->>R: attach the workspace volume to the running VM
    D->>R: mark it a session: metadata or labels, claimed_at (kubevirt: and its Service)
    D->>V: enrol: the session's environment, over the session port
    V->>V: mount /workspace, docker run the session image
    D-->>S: handle, Service { host, port }
```

- **Taking a VM** is made safe by writing a claim key into its metadata (a
  read back on OpenStack) or by a patch conditioned on its
  `resourceVersion` (KubeVirt). Two backends that race leave one claim
  standing; the loser takes another VM or launches cold.
- **Attaching:**
  - `openstack`: Nova's volume attach to the running server, seconds. The
    volume and the server must be in the same availability zone where the
    cloud requires it;
  - `kubevirt`: `addvolume` on the `VirtualMachine`, persisted in its spec,
    with the `HotplugVolumes` feature gate on. The claim must be attachable
    on the VM's node; a zonal claim bound elsewhere falls back to a cold
    launch.
- **With no ready VM** of the size, the launch is cold (§7.1), and the keeper
  tops the pool up.
- KubeVirt has a `VirtualMachinePool` of its own. It is not used: it would
  replace a claimed VM as soon as the claim relabels it, and the keeper
  already decides the count.

### 12.3 Enrolment, shared

- The pooled VM's user-data carries only an enrolment token, 256 random bits,
  which the backend keeps in credstore under the VM's name or id.
- The boot agent answers `PUT /__studio_session_enrol__` on the session port,
  once, to a request carrying that token. The body is the session's
  environment and the volume's id. Then it refuses every enrolment and
  forgets the token.
- Only the backend reaches the port (§13), and the token works once, so
  nothing else can enrol it, and a replay does nothing.
- From phase 4, a cold launch enrols the same way: user-data carries only the
  token, and the size limit and the disk's copy of the environment are gone.

### 12.4 The cost

`ready` × the size's hourly cost × the hours kept, plus the quota the pool
holds in the project or the namespace. For example, a pool of 3 of a 4-vCPU
size kept around the clock is 3 × 24 × 7 = 504 VM-hours a week, whether
anybody opens a session or not. A schedule for working hours (10 × 5) cuts it
to 150. A GPU size has no pool unless the owner asks for one.

## 13. Network and isolation

### 13.1 Shared rules

- The VM publishes the gate's port and nothing else.
- The browser never reaches a VM: `/studio/{id}/` and the backend's proxy, as
  for a Pod.
- Egress is the sessions' policy today: DNS, the backend on its API port, the
  Git hosts of `egressCidrs` on 443 and 22. Docker inside a VM leaves through
  the VM's own interface, so a person's containers get the same policy and no
  more.
- One addition, empty by default: `registryCidrs`, the registries Docker
  inside a VM may pull from. Pods run no Docker, so it applies to VM sessions
  only.

### 13.2 `openstack`

- **Topology.** The session network has one subnet and a router towards the
  network the cluster reaches. The cluster has a route to the subnet; the
  subnet has a route to the backend's gateway address, an internal address of
  the backend (an internal load balancer or ingress), not the in-cluster
  Service name, which a VM cannot resolve. A VM session's Studio URLs are
  moved onto the kit's `gateway_url` setting (§13.6). No floating IP, no
  public address.
- **The session group:**

  | Direction | Protocol and port | Peer | Matches in the NetworkPolicy |
  |---|---|---|---|
  | ingress | TCP, the IDE runtime's port | the backend range | (ingress is the namespace's default there) |
  | egress | UDP and TCP 53 | the subnet's DNS resolvers | DNS |
  | egress | TCP, the gateway's port | the gateway address | the backend Pods on the API port |
  | egress | TCP 443 and 22 | each of `egressCidrs` | the same list, the same ports |
  | egress | TCP 443 | each of `registryCidrs` (empty by default) | the VM sessions' addition |

  Nothing else: no SSH, no ICMP, no default egress rule, and no rule for the
  metadata service's link-local address. The project's `default` group is
  never on a session port: it admits every port in the same group, so
  sessions would reach each other. Port security stays on.
- **The driver checks the group at start**: every ingress rule is the session
  port from the backend range, and every egress rule is in the table. Any
  other rule turns sessions off, with the rule named.
- **The backend range** is the cluster's egress range unless the cluster gives
  the backend a fixed egress address (recommended). The gate's token is the
  second lock.
- **Studio manages the group where the settings name none, or name Studio's
  own** (#1341; the readiness check records the group's id in
  `provider.security_group`). The driver ensures `studio-vm-sessions-<installation>` in the project, tagged
  `cf-studio-vm-sessions` and `cf-studio-installation-<installation>` (eight
  hex digits of SHA-256 over `STUDIO_INSTALLATION_ID`, which the chart sets
  to `<namespace>/<release>`, so installations sharing a project keep apart
  groups). It holds exactly: ingress TCP 3003 from `backend_ip/32` (none
  until the readiness check has detected the address), or from
  `backend_cidr` where the administrator sets that network (a private IPv4
  network, at most a /16: where the backend's source address moves, as on
  Kubernetes, whose nodes SNAT a Pod's traffic to their own address; the
  launch check and the closed-egress check then expect that network as the
  ingress, and the guest's firewall admits it, from the `backend-cidr` file
  of its launch data); where
  `egress_allow` is set, egress TCP to the gateway URL's address and port and
  each entry of the list, one rule per port (DNS only where the list names
  it); where it is unset (egress not closed), one IPv4 "any" egress rule.
  Neutron's IPv6 default egress is always removed, and the IPv4 one where
  egress is closed. The driver reconciles the group when it is rebuilt from
  changed settings and again before every launch, adding missing rules before
  removing extra ones, so a running session keeps its paths; a hand-made rule
  is reverted. It never touches a group without both tags, and two groups
  with both tags are an error, not a guess. Any other group the settings
  name (or one Studio cannot tell is its own) is only checked, never
  changed.

#### The network paths: part of the readiness check (#1341)

Whether VM sessions can work in this cloud is answered by the readiness check
(§15.2): after `cloud` (0), `volume_type` (50: the root and workspace
volumes' type has quota left for a root volume; unset, Studio picks one
with quota, the only one, else the cloud's default, else one named like
`standard`, else the first by name, and records it, so the probe and the
launches never take a cloud default the project has no quota for) and
`image` (100) come `security_group` (200, the
managed group above, created or reconciled and recorded) and the network
paths (500). The paths' check boots one short-lived probe server:

- the smallest enabled flavor with at least 1 GiB of memory (else 512 MiB),
  booted from a volume of the settings' volume type, deleted with the server;
- the smallest active image of a cloud-init distribution the project sees
  (Ubuntu, Debian, Fedora, CentOS, Rocky, AlmaLinux, openSUSE, RHEL; never
  Windows or CirrOS, nor Studio's own images): the script needs only
  cloud-init and Python 3 (cloud-init depends on it), and a small image
  boots in well under a minute. Only when the project has none does the
  probe boot from the guest image the settings pin (when Glance has it
  active); Cinder copies that image onto the boot volume;
- a wait that fits the image: five minutes plus a minute per 2 GiB of it
  (the larger of its virtual and stored size), at most 30
  (`boot::Timing`). While it waits, the readiness `GET` carries `phase`:
  the probe's boot volume being made from the image (Nova `BUILD`,
  `block_device_mapping`), the VM booting, the poll on 3003, the probe
  testing its outbound paths, the probe being deleted;
- the config drive only, no metadata service: a `#cloud-config` that writes
  the script and its config and starts it as a transient unit;
- its own group, `studio-vm-probe-<installation>` (tagged like the session
  group plus `cf-studio-vm-probe`): ingress TCP 3003 from the private ranges,
  since the backend's address after NAT is what the probe learns, with a
  random token on the poll; and the session group's egress, so the outbound
  tests take the paths a session gets.

The script listens on 3003 and records the source address of the backend's
poll, which is the `backend_ip` the session group must admit; it tries the
gateway URL (any HTTP answer counts) and each `/32` entry of the allow-list
on each port (TCP connect; UDP only for DNS on 53; a wider network is not
dialled). The backend polls until the script is done. The server, its port
and its group are always deleted, after the wait at most and on error too;
a check first deletes what an interrupted earlier one left.

**A slow boot is a warning, not a blocker.** When the wait runs out while
the probe is still building (Cinder still making the boot volume, or Nova
still in `BUILD`), the network was never tested, and nothing says it is
broken: `backend_path` is a warning (`warning: true`, not ok) reading "the
probe VM did not finish booting within <n> min (boot volume from a <size>
GiB image)", `gateway_path`, `egress_<n>` are "not tested" warnings, and the
report carries no request for the infrastructure team. Only a probe that is
`ACTIVE` and still does not answer on 3003 fails `backend_path` with the
route to ask for. A warning never refuses `both` or `vms`
(`readiness::usable`: a check ran and none is a blocking failure); the
blocking ones are the cloud's sign-in, a volume type, the image, the security
group, quota, a probe that cannot start, and the network paths when the
probe answers or fails to. The `settings` check still needs `backend_ip`
(or `backend_cidr`): a first check that only warns cannot detect it, so it
is set by hand or by a later check.

| Check | Passes when | The fix it offers |
|---|---|---|
| `security_group` | the managed group is created or reconciled (its id is recorded), or the named group admits the backend alone and closes egress where the list is set | the credential's Neutron rights, or the named group's rules |
| `backend_path` | (a warning, never blocking, when the probe is still building at the end of its wait) the credential signs in with compute, network, image and volume endpoints and a readable network; the probe server starts; the backend reaches it on 3003; it sees the backend connect from a private address. That detected address is recorded as `backend_ip` (authoritative for the managed group, which follows it at once). An address other than the recorded one is said, with a `backend_cidr` to set (the subnet Neutron shows it in, else its /23), never set by Studio; with `backend_cidr` set, the address must lie in it | quota, a flavor or an image for the probe; a route from the cluster to the subnet on TCP 3003; one fixed private source address (SNAT) for the backend |
| `gateway_path` | the VM got an HTTP answer from the gateway URL | `backend.sessionApi.vmService`, or a gateway the subnet reaches |
| `egress_<n>` | the VM reached entry n on its ports | a route to the entry |
| `closed_egress` (order 600, closed-egress editions only) | the session API listener is on, `egress_allow` is set, `gateway_url` lies inside it, and the session group (reconciled first where Studio manages it) closes egress by the driver's evaluation | the setting to set, an example `egress_allow`, the rule that lets out too much and whether a reconcile removes it (§15.2) |

With them comes the report's `request`, a plain-English request for the
infrastructure team: the project and network ids, the subnet, the backend's
address as seen, the gateway and each entry, an optional line asking for
Cinder's image-volume cache (`image_volume_cache_enabled`: every boot
volume after the first of one image is a fast clone, not a copy from
Glance), and what failed. It holds no secret; **Copy request** on the screen leads with it and adds the other
failing checks.

### 13.3 `kubevirt`

- **The pod network**, with the masquerade binding: the guest has a private
  address behind its launcher Pod, and the Pod's address is the session's.
  The interface's port list names only the session port, so nothing else is
  forwarded to the guest.
- **Egress, unchanged.** The launcher Pod carries `cf.studio.session=1`, so
  `sessions-netpol.yaml` selects it as it selects a session Pod. The guest
  gets the Pod's DNS, so `gateway_url` stays the backend Service's name.
  `registryCidrs`, when set, is a second policy selecting VM sessions only
  (`cf.studio.vm=1`).
- **Ingress, recommended for every session:** a policy admitting only the
  backend's Pods to the session port. Today's policy is egress-only, and the
  namespace's defaults let two sessions in it reach each other. For code we
  do not trust, that is not enough.
- **The virtualisation pool is tainted** for session VMs, and the VMs tolerate
  it, so a guest that escapes its hypervisor lands in a launcher Pod on a
  node with nothing else of the platform on it.

### 13.4 Inside the guest

The boot agent's nftables rules are a second wall:

- the session port is accepted only from the backend range (OpenStack) or
  from the launcher Pod's side of the masquerade (KubeVirt);
- on OpenStack, the metadata service's address is dropped for every process
  and every container after cloud-init has read the config drive. A cloud
  whose metadata service answers whatever the group says is still closed this
  way; ADR-0096's Confirmation checks both;
- Docker's `DOCKER-USER` chain drops traffic from containers to the session
  network's other addresses (OpenStack) or the pod network's (KubeVirt),
  except the gateway;
- with an `egress_allow` list in the settings (closed egress, #1224), the
  driver writes it to the config drive (`/run/studio/egress`, one entry a
  line: `tcp 192.0.2.0/24 443`) and the boot agent loads a postrouting chain
  with a drop policy: loopback, the Docker bridge, established flows, DHCP,
  the backend's address and the listed entries only, for the guest and every
  container. Each line is checked before a rule is written from it; a line
  that does not parse stops the boot. Without the list the guest's egress
  stays as the runtime's rules leave it.

### 13.5 What isolates what

Where the edition guarantees `session-egress-closed` (#1224), a launch is
refused unless the driver answers `egress_closed`. The Pod driver reads the
chart's closed policy. The VM drivers answer from the runtime's own rules, read
at most once a minute (a read that fails is "not closed" and is read again at
the next launch):

- **`openstack`**: only with an `egress_allow` list in the settings. The
  session group's ingress must be the backend range alone, and every egress
  rule must lie inside the list: an IPv4 network within the backend's address,
  or within an entry, with that entry's protocol and only its ports. Neutron's
  default "any" egress rules for IPv4 and IPv6 leave it open, so they are
  removed from the group; a group with no egress rule lets nothing out, which
  is closed. The same check runs again at each server's creation, so a group
  changed since the last answer stops the launch.
- **`kubevirt`**: only with `provider.egress_policy` naming a policy in the VMs'
  namespace. It must say `cf.studio/session-egress: closed`, select
  `cf.studio.session: "1"` (the chart's closed policy, when the VMs share its
  namespace: KubeVirt copies the VM template's labels to the launcher Pod) or
  `cf.studio.vm: "1"`, limit egress and ingress, and let no rule go
  everywhere. The policy the driver writes for each VM limits ingress alone and
  says nothing here.

The guest's nftables (§13.4) apply the same list as the second layer; the
driver never answers "closed" on their account, and a Windows guest has no such
layer yet.

Where the guarantee holds, a VM launch is also refused without a way to
Studio inside the egress: the kit's `gateway_url` must be set, name an IPv4
address, and that address and port must be the backend's address or lie in a
TCP entry of `egress_allow` (§13.6). The refusal says which.

| Between | In a Pod today | In an `openstack` VM | In a `kubevirt` VM |
|---|---|---|---|
| The person's code and the host | a shared kernel, an unprivileged container | a hypervisor | a hypervisor, inside a launcher Pod, on a tainted pool |
| Two sessions | the namespace's defaults (they can reach each other) | the session group (no peer rule) | the recommended ingress policy |
| A session and the backend | NetworkPolicy: the API port | the group: the gateway port | NetworkPolicy, unchanged |
| A session and the internet | the default deny, plus Git hosts; in mode `closed` (Glasshouse) only DNS, the backend, the installation Git and named mirrors ([session-egress](../glasshouse/session-egress.md)) | the same list, in the group | the same policy |
| A container the person runs | not possible | the group at the VM's port | the policy at the launcher Pod |
| The browser and the session | the proxy, the gate | the same | the same |

### 13.6 How a VM session reaches Studio

A session calls Studio itself: the IDE's `/studio-api/*` proxy, the agents'
model calls through the provider proxy, the relay's audit events. The
backend writes where Studio is into the session's environment as a container
in the cluster reaches it:

| Variable | Value as the backend writes it |
|---|---|
| `STUDIO_GATEWAY_URL` | the gateway base, `http://<release>-backend/cf`, or `http://<release>-backend:8091/cf` where the session API listener is on (closed egress, #1330) |
| `ANTHROPIC_BASE_URL`, `OPENAI_BASE_URL` | the model proxy's routes under that base (`…/studio-llm/v1/workspaces/<id>/providers/anthropic`, `…/openai`), from the kit that proxies model calls |
| `STUDIO_ROOT_URL`, `STUDIO_SOURCES` | the Git remotes, after `git_url_rewrites`: not under the gateway |

The in-cluster Service name is unknown to a VM on a cloud network, and on
KubeVirt the guest's firewall drops any address but the backend's and the
list. So the kit has one more setting, **`gateway_url`**: the base URL a VM
reaches Studio's session API on (`http://192.0.2.10:8091/cf`). The operator
exposes the backend's session API port (8091, `backend.sessions.apiPort`) to
the VM network on a stable address: an internal load balancer Service, or a
NodePort behind a fixed address. Only that port: the session API listener lets
a session's call on only on the routes the core and the running kits allow.

The driver moves the URLs in one place, where the environment becomes the
guest's (`guest_env`, used for the config drive, a standby's enrolment and a
Windows guest's config alike): every occurrence of the environment's
`STUDIO_GATEWAY_URL` base, in any value, becomes `gateway_url`. A variable a
kit adds under the gateway later moves with it; a longer path that only starts
alike (`…/cfx`) does not. Without `gateway_url` nothing moves, which is right
only where the guest resolves the cluster's names.

`gateway_url` is http or https with a host and no user, query or fragment.
Where the edition guarantees `session-egress-closed` it is required, and it
must name an IPv4 address (neither a security group nor the guest's firewall
matches a host name) that the guest's egress reaches on its port: the
backend's address (`backend_ip`), or a TCP entry of `egress_allow` with that
port. A launch without it is refused with the reason; saving one outside the
egress is refused on the Virtual machines screen and through
`ide_session_settings_set`.

**The default `gateway_url`** (#1341): the chart's
`backend.sessionApi.vmService` (off by default) adds a second Service of type
LoadBalancer with the session API port alone (8091), with the annotations of
the cloud's internal load balancer
(`service.beta.kubernetes.io/openstack-internal-load-balancer: "true"`), an
optional reserved `loadBalancerIP` and `loadBalancerSourceRanges`, and starts
the session API listener even where the session NetworkPolicy is open (Pod
sessions keep their gateway). The backend takes its address as `gateway_url`
when the settings leave it unset: `STUDIO_VM_GATEWAY_URL` where the operator
fixes it (`gatewayUrl`), else the Service's load balancer address, read from
its status (a Role lets the backend `get` that one Service),
`http://<address>:8091/cf`. Where egress is closed that address must still be
IPv4 and inside the egress (above). The backend reads it when it builds the driver (at
start and on each settings save) and for each readiness check, without
saving it: a load balancer address the cloud assigns later is taken at the
next save or restart.

The other direction needs a stable address too. The backend dials the VM's
session port, and the guest and the session group accept that port from
`backend_ip` alone, so the backend's traffic towards the VM network must leave
from one fixed source address (an egress gateway or a fixed SNAT for the
backend Pods). Where that address is also the load balancer's, a
`gateway_url` on `backend_ip` needs no `egress_allow` entry.

## 14. Credentials, and what a VM can read

### 14.1 The infrastructure's credential

- **`openstack`:** an application credential of the sessions project:
  - role `member`, unrestricted `false`, and, where the cloud supports them,
    access rules limited to the calls in §5, §8 and §12 (servers, their volume
    attachments, metadata and tags; volumes; ports; reading images, networks,
    subnets and security groups). It cannot change the session group;
  - kept in the deployment's Secret (`backend.sessions.openstack.existingSecret`,
    keys `application-credential-id` and `application-credential-secret`), or
    in credstore, read by the backend as environment
    (`STUDIO_OPENSTACK_CREDENTIAL_ID`, `STUDIO_OPENSTACK_CREDENTIAL_SECRET`),
    as the registry token is read today;
  - rotated by creating a second credential, updating the Secret, restarting
    the backend, and deleting the first.
- **`kubevirt`:** no cloud credential. The backend's ServiceAccount, with the
  namespaced rules ADR-0096 D4 lists, rendered by `sessions-rbac.yaml` when
  the driver is `kubevirt`. Studio names the cluster-wide instancetypes and
  preferences but never reads them, so the Role stays namespaced.
- Never in user-data, metadata, labels, an image or a log.

### 14.2 The session's tokens

- **Phase 1: user-data.** A `#cloud-config` document that writes the
  session's environment to a root-only file under `/run` and names the
  workspace disk's serial. The environment is what a Pod's container gets:
  `STUDIO_SESSION_TOKEN`, the control token in the runtime's variable,
  `STUDIO_SOURCES` and `STUDIO_ROOT_TOKEN` with the sources' repository
  tokens, the gateway URLs, and nothing personal (ADR-0030 §1).
  - `openstack`: Nova's `user_data`, read from the config drive;
  - `kubevirt`: the Secret behind `userDataSecretRef`, read from the
    cloud-init disk. Never inline in the spec, where every reader of
    `VirtualMachine`s would see it.
- **Phase 4: enrolment** (§12.3), for every launch on both.

### 14.3 Adoption

The backend writes the gate token and the control token to credstore at
launch, under a key of the launch, in the platform's tenant. Adoption reads
them back, `destroy` deletes them, and the reaper's pass deletes those whose
launch no VM carries any more. A session whose tokens are missing is adopted
ungated, as an adopted session is today when its driver cannot read them, and
the reaper stops it at its maximum age.

The infrastructure's own copies are not used. Nova keeps user-data, but only
the cloud's administrators may read it back. The KubeVirt Secret could be
read with `get` on Secrets, which Studio is not given.

### 14.4 What is readable from inside

| What | `openstack` | `kubevirt` | Readable by |
|---|---|---|---|
| The session's environment (phase 1) | user-data on the config drive; the root-only file | user-data on the cloud-init disk; the root-only file | root in the VM, which the person is through Docker; a container started with privileges or the Docker socket |
| An enrolment token (phase 4) | the config drive | the cloud-init disk | the same; already spent |
| Identifiers | the config drive's metadata (workspace, tenant, launch, owner, organization, size) | the cloud-init disk's meta-data (instance id, host name) | the same |
| The infrastructure's credential | nowhere | nowhere: no `serviceAccount` volume; the launcher Pod's environment and files are not the guest's | nobody |
| Another VM's data | nowhere: the metadata service answers each server for itself, and is closed | nowhere: each VM has its own disks | nobody |

The person can read nothing they could not read in a Pod: the IDE process's
environment is readable there by the same user. An unprivileged container
the person runs sees none of it: it has no block device, no route to a
metadata service, and no access to the root-only file.

Outside the VM, the same values are readable by the cloud's administrators
(Nova's user-data) or by whoever may read Secrets in the namespace (KubeVirt),
which is narrower than today's Pod environment, readable by every reader of
Pods.

## 15. Configuration

The `studio-session` keys. Non-secret, from the chart's values; the
installation's values hold the real ones.

**Both VM drivers:**

| Key | Meaning | Default |
|---|---|---|
| `driver` | `openstack` or `kubevirt` | `docker` |
| `vm_workspace_persistent` | a volume per session directory | `true` |
| `vm_docker_bridge` | Docker's address pool inside the guest | the image's |
| `vm_registry_mirror` | the mirror Docker inside uses | none |
| `vm_one_person` | every VM session is one person's (ADR-0096 D12) | `true` |

**`openstack`:**

| Key | Meaning | Default |
|---|---|---|
| `openstack_auth_url` | Keystone's address | none: required |
| `openstack_region`, `openstack_interface` | which endpoints of the catalogue | the catalogue's only region; `internal` |
| `openstack_credential_id_env`, `openstack_credential_secret_env` | the environment variables holding the application credential | `STUDIO_OPENSTACK_CREDENTIAL_ID`, `STUDIO_OPENSTACK_CREDENTIAL_SECRET` |
| `openstack_image` | the Glance image id | none: required |
| `openstack_flavor` | the one size's flavor (phase 1) | none: required |
| `openstack_network`, `openstack_subnet` | the session network | none: required |
| `openstack_security_group` | the session group | none: required |
| `openstack_backend_cidrs` | the backend range, which the driver checks the group against | none: required |
| `gateway_url` (in the kit's settings, both drivers) | the backend's session API as VMs reach it (§13.6) | none: required where session egress is closed |
| `openstack_availability_zone` | where servers and volumes go | the cloud's default |
| `openstack_workspace_volume_size`, `openstack_workspace_volume_type` | the volume | `10` GiB; the cloud's default type |
| `boot_gib`, `volume_type` (in the kit's settings) | the root volume's size; the type of the root and workspace volumes | `40` GiB; the cloud's default type |

**`kubevirt`:**

| Key | Meaning | Default |
|---|---|---|
| `kubevirt_image` | the `containerDisk`, by digest | none: required |
| `kubevirt_instancetype`, `kubevirt_preference` | the one size (phase 1) | none: required |
| `kubevirt_node_selector`, `kubevirt_toleration` | the virtualisation pool, and its taint | none: KubeVirt's own placement |
| `kubevirt_docker_disk` | the `emptyDisk` for Docker's data | `40Gi` |
| `kubevirt_grace_seconds` | the VM's termination grace | `10` |
| the claim's keys | `k8s_workspace_volume_size`, `k8s_workspace_storage_class`, `k8s_image_pull_secret`, `k8s_namespace`, read as the Kubernetes driver reads them | as today |

The chart gains a `backend.sessions.openstack` block with its keys and
`existingSecret`, a `backend.sessions.kubevirt` block with its keys,
`registryCidrs` beside `networkPolicy.egressCidrs`, the ingress policy,
`sizes` (phase 2) and `pool` (phase 4).

- With `openstack`, the chart renders no session NetworkPolicy and no Role
  over Pods, and the backend's own egress must reach the cloud's endpoints,
  which the cluster's egress policy has to allow.
- With `kubevirt`, the chart renders the sessions' NetworkPolicy as today,
  the Role with the KubeVirt rules, and a quota line for a VM's launcher Pod.

### 15.1 Where sessions run (ADR-0096 amendment 2026-12-28)

VMs are added beside Pods; they never replace them. The cluster driver is
always built, the kit's VM driver sits beside it, and
`studio_session/routing.rs` routes each launch.

| `runtime` (kit settings) | Sizes listed | A launch without a size | With a size |
|---|---|---|---|
| `pods` (default; also no settings, or settings saved before the field) | the cluster's (none on Kubernetes today) | Pod | Pod |
| `vms` | the kit's VM sizes | VM, the kit's default size | VM |
| `both` | `pod` (default, from the session CPU/memory requests) and each VM size, each with `runtime` | Pod | the size's runtime |

- Read before sizes are listed and before each launch: no restart. A changed
  document rebuilds the VM driver; the replaced one is kept to drain its pool.
- Missing or invalid VM settings refuse VM launches only (503 with the
  reason). The Pod runtime goes on.
- A VM session's handle is `vm:<handle>`; every later call on the session
  goes to the runtime it started on.
- Closed egress is asked of the routed runtime. Session API, IDE boundary,
  transfers and audit do not depend on the runtime.
- The portal shows the runtime beside each size when the catalogue carries
  it (`both`); `ide_session_sizes` returns it, `ide_session` returns the
  session's `driver`.
- Per-organization choice: not now; it would narrow the choice in
  `Routing::choice_for` from the organization the launch is counted against.

### 15.2 Setup from Studio (ADR-0096 amendment 2026-12-29)

The kit's settings ask the administrator only for the cloud: the identity URL
and an application credential (OpenStack), or the namespace, storage class
and containerDisk (KubeVirt). Every other identifier is optional, and unset
means Studio manages it:

| Value | Filled by |
|---|---|
| `provider.project` | the credential's token, at connect and at every check |
| `provider.network` | discovery, when the project has exactly one; otherwise picked by name under Advanced |
| `provider.volume_type` | discovery and readiness `volume_type`: of the types with quota left, the only one, else the cloud's default, else one named like `standard`, else the first by name |
| a size's `vcpus`, `memory_gib` | its flavor, read from discovery |
| `provider.security_group` | the Studio-managed group (readiness `security_group`, part B) |
| `backend_ip` | the address the probe VM sees the backend connect from (readiness `backend_path`, part B) |
| `gateway_url` | not stored: the chart's internal session API address, read at each driver build and check (part B) |
| `provider.image`, `provider.sha512` | the guest image of this release, synced into Glance (readiness `image`, part C); the background sync records them too when it ends, so a restart boots the image at once and its sync reuses it instead of uploading again |
| `last_good_image` | the background sync, when it ends: the image launches fall back to while a later release's is not there (§9.3) |
| `image_mode`, `pinned_image` | never derived: the administrator's choice through `PUT /studio-kits/v1/session-images/choice` (`vm_image_choose`), which checks the image; a save keeps them (§9.3) |
| `backend_cidr` | never: the administrator's own, which `backend_path` suggests when the detected address moves |

| Route (`/studio-kits/v1/session-settings…`) | MCP | What it does |
|---|---|---|
| `GET /discovery` | `vm_discover` | project, networks with subnets, flavors (`boot_from_volume` for zero-disk), volume types with quota left, quotas |
| `POST /connect` | `vm_connect` | sign in, discover, fill what has a single answer, propose sizes, save |
| `GET /readiness` | `vm_setup_status` (with the settings) | the last finished report, and whether a check is running |
| `POST /readiness` | `vm_check` | start every registered check (`readiness::Probe`, in `order`) in the background, or answer the running one; save what the passed checks derive and the report |
| `PUT` | `ide_session_settings_set`, `ide_session_runtime_set` | save; `vms`/`both` need a report without a blocking failure for these settings (`409` otherwise; a slow-boot warning does not block); `vms` also needs one under 30 minutes old and `confirm_vms_only: true` |

The checks, in order:

| Order | Check | Part | Records |
|---|---|---|---|
| 0 | `cloud`: the credential signs in to the project the settings name | A | `provider.project` |
| 50 | `volume_type`: the type has quota left for a root volume (*volume type X has no quota* otherwise); unset, one with quota is picked | A | `provider.volume_type` |
| 100 | `image`: this release's guest image active in Glance; a missing one starts the sync, and the check warns with its progress while a last good image boots in its place, fails when none can; with `image_mode: pinned`, the chosen image active with its SHA-512 (§9.3) | C | `provider.image`, `provider.sha512` |
| 200 | `security_group`: the managed group created or reconciled; a named one checked (§13.2) | B | `provider.security_group` |
| 500 | `backend_path`, then `gateway_path` and `egress_<n>`: the probe server (§13.2), with the report's `request` | B | `backend_ip` |
| 600 | `closed_egress`, only where the edition guarantees `session-egress-closed` (Glasshouse): what the session service asks before every VM launch (below) | — | |
| 1000 | `settings`: every value a launch needs is resolved (`launchable()`) | A | |

**`closed_egress`** (found on a real install: the screen read *Ready* and
the first VM session was refused with "this installation guarantees closed
session egress and the session runtime does not confine it"). Where the
edition guarantees closed session egress, the session service refuses a
launch unless the session API listener is on (`session_api_bind`) and the
driver answers `egress_closed` (§13.2). The check asks the same and blocks
`both` and `vms` on what fails, each with its fix under Details (the
listener beside the first of the others, which are taken in order):

- the session API listener is off: the kit reads `STUDIO_SESSION_API_BIND`,
  the variable the core's `session_api_bind` comes from (the chart sets it
  with `backend.sessionApi.vmService` or the closed session policy);
- `egress_allow` is not set: *this edition closes session egress: set
  egress_allow (DNS, the session API at gateway_url, the installation Git
  and mirrors) in Advanced*, with an example list built from what is known:
  the session subnet's `dns_nameservers` as UDP 53, `gateway_url`'s address
  and port as TCP, placeholders for the rest;
- `gateway_url` is unset, names a host name, or lies outside the egress
  (neither `backend_ip` nor a TCP entry of `egress_allow` with its port,
  §13.6): the fix names the TCP entry to add;
- the session group, after Studio has reconciled it where it manages it,
  does not close egress by the driver's own evaluation
  (`CloudApi::group_egress`, behind `egress_closed` too): the detail names
  each rule that lets out more than the list (Neutron's default open egress
  rule is the usual one), and the fix says whether a reconcile would help
  (Studio's group, reconciled just now: no; reconcile refused: once the
  credential may manage rules; a group the settings name: Studio never
  changes it).

Elsewhere the check is not shown. On KubeVirt the readiness run has no such
check yet; the driver's NetworkPolicy evaluation still guards each launch.

A check that fails leaves the settings as it found them, so a run that
stops partway saves only what the passed checks produced. The probe boots a
server, a few minutes, so the run is in the background: the POST starts it
(or answers the running one), the GET reads `running`, `started_at` and the
last finished report, `vm_check` waits up to 90 seconds and then answers
`running: true` (`result_only` follows it), and the screen polls. One run at
a time per backend replica (IDE sessions keep one). The report is saved
when the run ends; if an administrator saved other settings meanwhile, they
are kept and get only the report, which is then outdated for them.

A save keeps the stored readiness report and every derived value the request
leaves out. Settings stored before the amendment still load and launch. A
launch needs every value resolved (`Settings::launchable`); until then only
VM launches are refused, with the missing value named.

## 16. MCP tools

The same for every driver.

| Tool | Who | What it answers or does | Phase |
|---|---|---|---|
| `ide_session_open` | a member who reaches the project | open or reuse the project's session, optional `size`; state, size, `ready_run_id`; never the URL | 1 |
| `ide_session` | the same | one session: state, size, driver, stage, started, last seen | 1 |
| `ide_session_stop` | the same | stop it; the volume stays | 1 |
| `ide_session_sizes` | the same | the sizes, whether the organization may use each, and why not | 2 |
| `ide_session_pools` | platform administrator | each size's pool: `ready`, schedule, VMs by state, hours this week | 4 |
| `ide_session_pool_set` | platform administrator | set `ready` and the schedule of a size | 4 |
| `ide_session_runtime_set` | platform administrator | where sessions run: `pods`, `vms` or `both` (§15.1); `vms`/`both` only after a readiness check without a blocking failure (warnings pass), `vms` with `confirm_vms_only` (§15.2); applies at the next launch | amendment |
| `vm_setup_status` | platform administrator | whether the cloud is connected, its project, where sessions run, the last readiness report with each fix | amendment 2026-12-29 |
| `vm_discover` | platform administrator | what the connected project offers: networks, flavors, volume types, quotas | amendment 2026-12-29 |
| `vm_connect` | platform administrator | connect the cloud with the identity URL and an application credential; Studio picks single choices and proposes sizes | amendment 2026-12-29 |
| `vm_check` | platform administrator | run the readiness check (§15.2): image, security group, the network paths a probe VM tests, every value a launch needs; saves what passed checks derive; waits up to 90 s, then `running` (`result_only` follows it) | amendment 2026-12-29 |
| `vm_image_sync` | platform administrator | this release's guest image in Glance (§9.3): `status` (default), `start`, `cancel` | amendment 2026-12-29 |
| `vm_images` | platform administrator | the guest images sessions may boot, marked `this_release`, `chosen`, `last_good`, `booted` (§9.3) | |
| `vm_image_choose` | platform administrator | `mode`: `follow_release` (default) or `pinned` with `image_id`, checked first (§9.3) | |
| `organization_limits`, `organization_limit_set` | platform administrator, account manager | ADR-0085's limits table, the session sizes and GPUs among them | 2, from the `quotas` kit |

The stage is also the readiness run's phase, which `task_run` reads. With
these, an agent opens a session, follows it to `running`, asks its agent
(`ide_agent_ask`) and stops it without a browser.

## 17. Which driver where, and the alternatives

| | `openstack` | `kubevirt` |
|---|---|---|
| Choose it when | the deployment has an OpenStack project, and the cluster's nodes are VMs without nested virtualisation | the cluster has, or can get, a node pool with hardware virtualisation |
| Needs | a project with quota, a route to and from the cluster, a cloud credential, the Glance upload | the virtualisation pool, KubeVirt and CDI kept by a cluster administrator; a GPU pool for GPUs |
| Does not need | anything of the cluster's nodes | a cloud project, a route, a cloud credential |
| Windows | a Windows image, flavors that allow it | a Windows guest with the virtio drivers and a Windows preference |
| GPU | GPU flavors | `permittedHostDevices` and the vendor's operator: passthrough or vGPU |
| Largest size | the cloud's largest flavor | a node of the pool |
| Policy and quota | the session group, the project's quota | the cluster's NetworkPolicy, ResourceQuota and RBAC |
| First start on a host | Glance's image, cached by the hypervisor | the `containerDisk`, pulled once per node |
| Losing a host | the cloud's live migration where it has one | the VM restarts on another node with its claim |

The options that were not chosen (ADR-0096's Considered Options):

| | Docker inside | Own kernel | GPU | More than a node | Windows | What the cluster needs |
|---|---|---|---|---|---|---|
| Pod, privileged daemon | yes | no; root on the node | node's | no | no | admits privileged Pods |
| Pod, rootless daemon or Sysbox | mostly | no | node's | no | no | a runtime for Sysbox |
| Kata Containers | yes | yes | passthrough, few setups | no | no | hardware virtualisation on the nodes; the runtime installed |

Kata stays a later option for Linux-only isolation on a cluster that offers
it, as a `k8s_runtime_class` key of the Kubernetes driver.

## 18. Phases

Shared pieces are built once; the two tracks run in parallel, each on Dev as
soon as its infrastructure exists.

| Phase | Shared, once | `openstack` track | `kubevirt` track | Tests |
|---|---|---|---|---|
| 1 | The guest image and pipeline (`containerDisk` by digest); the boot agent; `Booting`, `launch_fault`, readiness over HTTP; credstore for adopted tokens; the user-data document; `ide_session_open`, `ide_session`, `ide_session_stop`; the loader's machine step | the driver on Dev with one flavor; the Glance upload step; the session network and group, checked at start; the Cinder volume | the driver on Dev with one instancetype; the shared Kubernetes module; the RBAC, the ingress policy and the quota line in the chart; the claim as a disk | each driver's mapping from states to stages and from errors to `NoCapacity`, against recorded API answers; the service's tests with a fake driver that boots slowly; ADR-0096's Confirmation on Dev, per driver |
| 2 | The size catalogue, `size` on the launch and the answer, `GET /sizes`, the portal's menu, the per-size allocations, the size on adopted sessions, prices per size; Test | flavors per size | instancetypes and preferences per size | allocations reserved and given back together; a size not offered answers 429 |
| 3 | The GPU image, the GPU allowance, GPU-seconds | GPU flavors | the GPU pool, `permittedHostDevices`, the vendor's operator | a GPU session sees its device in a container; no host or node free reads "no room" |
| 4 | The pool keeper, claims, enrolment for every launch, the pool tools | Nova volume attach | `addvolume` with `HotplugVolumes` | two backends racing for one pooled VM; a replayed enrolment refused; a pooled VM never metered before its claim |
| 5 | Windows, in the shape the owner picks | a Windows image in Glance | the image imported by CDI and cloned per session | per the shape |

### Landed

The following is the implementation record. It supersedes the deployment
examples and suggested phases above. No live infrastructure is required for
the repository tests.

| Phase | Implementation | Operator verification still needed |
|---|---|---|
| 1 | The session factory, per-person ownership, boot stage, HTTP probe, private adoption record, both provider clients and MCP open, inspect and stop. The image scripts are in [the kit](../../kits/vm-sessions/image/build.sh). | Build the guest, check both network boundaries and test stop, reopen and restart on Dev. |
| 2 | The size picker reads the workspace catalogue. The service reserves session, vCPU and memory quantities and meters the selected compute footprint. | Configure organization limits and verify the mapping of each Nova flavor. Per-size prices are outside this implementation. |
| 3 | GPU grants, quantity reservation, Nova flavor selection and KubeVirt device requests. | Supply device drivers, allowed devices and GPU-enabled images. Set a GPU-hour price in Costs. A GPU session with no GPU price remains unpriced. |
| 4 | The process-local keeper claims an idle guest once, attaches the disk and replenishes by size. Configuration changes drain idle guests. | Test hotplug and a backend restart. A process crash can leave unclaimed guests for the operator to remove. |
| 5 | A Windows size selects an operator image. Cloudbase-Init runs [the Windows bootstrap](../../kits/vm-sessions/image/windows.ps1) and starts the operator's browser IDE gate. | Verify licensing, the native launcher, disk drivers and browser access through the Studio proxy. |

**Configuration.** Use Admin → Virtual machines, or
`GET` and `PUT /studio-kits/v1/session-settings` as a platform administrator.
The corresponding tools are `ide_session_settings` and
`ide_session_settings_set`. The write body has a `settings` object. On
OpenStack, supply the application credential ID and secret as the separate
write-only fields `application_credential_id` and `application_credential_secret`.
Omitting both retains the existing credential for the same project and URL.
The read response contains `credential_set`. Restart the backend after saving.
The following example shows just the settings object.

```json
{
  "backend_ip": "10.0.0.8",
  "workspace_gib": 40,
  "default_size": "standard",
  "sizes": {
    "standard": { "vcpus": 4, "memory_gib": 8, "gpus": 0, "warm": 0 }
  },
  "gpu_organizations": [],
  "provider": {
    "driver": "kubevirt",
    "namespace": "sessions",
    "storage_class": "fast",
    "image": "registry.example.com/guest@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  }
}
```

For OpenStack set `driver` to `openstack`, `auth_url` to the Keystone URL
(for example `https://keystone.example.com/v3`), and supply `project`, `network`,
`security_group` and `image` UUIDs, `sha512` and a `flavor` ID per size.
Optionally set `boot_gib`, the root volume each server boots from (40 GiB by
default, 10 to 2048), and `volume_type`, the Cinder type of the root and
workspace volumes; name one where the project has no quota for the default
type.
Provide a routed private network and restrict ingress to the backend address.
Close metadata access, including from the default egress rules. For KubeVirt
install the operator on KVM nodes, enable hotplug for pools and bind the
[namespace role](../../kits/vm-sessions/session-role.yaml) to the backend
service account. Configure egress policy and a storage class supporting
ReadWriteOnce. A KubeVirt GPU size names `gpu_resource`. For Windows supply
`windows_image` per size and `windows_sha512` on OpenStack. The image must
install `C:\Program Files\Studio\session-gate.exe`, accepting `--workspace`
and `--port` and implementing the session gate and readiness contract.
Windows and Linux allocate separate workspace disks for NTFS and ext4.
Switching operating systems does not transfer unsynchronized files.

Run `packer init .` and `packer build .` under `kits/vm-sessions/image` on
a Linux builder with libguestfs, QEMU and Docker Buildx. Provide the local
Ubuntu cloud disk path in `BASE_DISK`, its verified `BASE_SHA256` and the
local digest-pinned `SESSION_IMAGE`. Inspect and scan the qcow2 and OCI
archive before distribution. The build publishes nothing.

## 19. Open questions for the owner

About OpenStack:

1. **The OpenStack project for Dev and Test**: quota (instances, vCPUs, RAM,
   volumes, gigabytes, ports, with room for a pool); the session network and
   its routes both ways; the backend range as the VMs see it, or a fixed
   egress address for the backend; who creates the application credential
   and keeps the Secret; whether CI has a runner with hardware virtualisation
   for Packer.

About both:

2. **Windows**: an IDE in the browser or a remote desktop (§9.5), and the
   licences of Windows, of remote access and of whatever IDE is installed.
3. **GPU**: which GPUs (flavors, or a node pool's devices), whole devices or
   shares, how many, and who pays.
4. **Per person or shared**: recommended per person (ADR-0096 D12).
5. **Snapshots and backups** of workspace volumes and claims, and when an
   unused one is deleted.

About KubeVirt:

6. **Can the Dev and Test clusters get a node pool with hardware
   virtualisation**, bare metal or nested?
7. **Who installs and upgrades KubeVirt and CDI**, and keeps the
   instancetypes and preferences the sizes name?
8. **Is there a GPU node pool**, and can its GPUs be given to VMs
   (passthrough or vGPU)?

Raised by this design: whether Docker inside a session may pull from a
mirror (recommended: none to start).

## 20. Traceability

- **ADR**: [ADR-0096](../adr/0096-a-session-can-run-in-a-virtual-machine-on-openstack-or-in-the-cluster-through-kubevirt.md) (`cpt-studio-adr-vm-sessions`)
- **PRD**: `cpt-studio-fr-ide-session`, `cpt-studio-nfr-credential-isolation`, `cpt-studio-nfr-session-bounds`
- **DESIGN**: `cpt-studio-design-session`, `cpt-studio-component-session-drivers`, `cpt-studio-component-session-ide-proxy`, `cpt-studio-component-session-ready-probe`, `cpt-studio-component-session-reaper`, `cpt-studio-design-usage`
- **ADRs it builds on**: [ADR-0003](../adr/0003-theia-sessions.md), [ADR-0027](../adr/0027-a-desktop-session-keeps-the-secrets-on-the-server.md), [ADR-0030](../adr/0030-a-shared-session-is-many-people-each-as-themselves.md), [ADR-0080](../adr/0080-the-ide-is-a-kit-behind-a-core-port-theia-or-vs-code.md), [ADR-0085](../adr/0085-an-organization-runs-within-limits-the-platform-sets.md), [ADR-0093](../adr/0093-the-ide-is-a-micro-frontend-in-the-portals-document-not-a-frame.md), [ADR-0094](../adr/0094-an-outside-client-drives-the-sessions-agent-through-studio.md)
- **Code**: [`studio-backend/src/studio_session/`](../../studio-backend/src/studio_session/)
