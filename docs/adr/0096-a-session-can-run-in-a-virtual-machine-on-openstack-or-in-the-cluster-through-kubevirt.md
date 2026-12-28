---
type: adr
status: accepted
date: 2026-12-21
---

# ADR-0096: A Studio session can run in a virtual machine, on OpenStack or in the cluster through KubeVirt

**ID**: `cpt-studio-adr-vm-sessions`

Status: **accepted** · Date: 2026-12-21 · Amended: 2026-12-22, 2026-12-28 · Builds on `cpt-studio-adr-theia-sessions` (ADR-0003: the driver behind one contract), `cpt-studio-adr-a-desktop-session-keeps-the-secrets-on-the-server` (ADR-0027), `cpt-studio-adr-a-shared-session-is-many-people-each-as-themselves` (ADR-0030), `cpt-studio-adr-ide-runtime-port` (ADR-0080: the IDE is a kit behind a core port), `cpt-studio-adr-organization-limits` (ADR-0085), `cpt-studio-adr-the-ide-is-a-micro-frontend-of-the-portal` (ADR-0093) and `cpt-studio-adr-an-outside-client-drives-the-sessions-agent-through-studio` (ADR-0094: one door into a session) · Amends ADR-0003 (two more drivers) · Design: [`docs/design/vm-sessions.md`](../design/vm-sessions.md)

The implementation amendment below takes precedence over earlier recommendations and open questions. Acceptance records the design choice. Deployment confirmation remains an operator exercise.

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Decision Drivers](#decision-drivers)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [D1. Two VM drivers behind the same contract](#d1-two-vm-drivers-behind-the-same-contract)
  - [D2. Which driver where](#d2-which-driver-where)
  - [D3. The `openstack` driver](#d3-the-openstack-driver)
  - [D4. The `kubevirt` driver](#d4-the-kubevirt-driver)
  - [D5. The workspace is a volume of its own, kept across sessions](#d5-the-workspace-is-a-volume-of-its-own-kept-across-sessions)
  - [D6. One image pipeline for both](#d6-one-image-pipeline-for-both)
  - [D7. One size catalogue, and an organization's allowances](#d7-one-size-catalogue-and-an-organizations-allowances)
  - [D8. Metering counts VM time at the size](#d8-metering-counts-vm-time-at-the-size)
  - [D9. Start time: the stages in the loader, and a warm pool per size](#d9-start-time-the-stages-in-the-loader-and-a-warm-pool-per-size)
  - [D10. Network: one port, only from the backend](#d10-network-one-port-only-from-the-backend)
  - [D11. Credentials, and what a VM can read](#d11-credentials-and-what-a-vm-can-read)
  - [D12. A VM session is one person's](#d12-a-vm-session-is-one-persons)
  - [D13. Everything through MCP](#d13-everything-through-mcp)
  - [What this changes in earlier records](#what-this-changes-in-earlier-records)
  - [Consequences](#consequences)
  - [Confirmation](#confirmation)
- [Implementation amendment](#implementation-amendment)
- [Amendment 2026-12-28: VMs are added beside Pods, chosen by the platform](#amendment-2026-12-28-vms-are-added-beside-pods-chosen-by-the-platform)
- [Amendment 2026-12-29: Setup from Studio](#amendment-2026-12-29-setup-from-studio)
- [More Information](#more-information)
  - [Phases](#phases)
  - [Open questions](#open-questions)
- [Traceability](#traceability)

<!-- /toc -->

## Context and Problem Statement

A session runs today in one of two runtimes, behind `SessionDriver`
(`studio-backend/src/studio_session/driver.rs`, ADR-0003):

- **Docker** (`docker.rs`), the MVP: a container on the backend host's
  daemon, on a loopback port.
- **Kubernetes** (`k8s.rs`): a bare Pod and a ClusterIP Service per session,
  reached only through the backend's IDE proxy (`proxy.rs`). The Pod is
  unprivileged: non-root, every capability dropped, `RuntimeDefault` seccomp,
  no ServiceAccount token. Its size is four numbers for the whole deployment
  (`k8s_session_*`: 250m/2 CPU, 512Mi/2Gi by default).

The owner wants sessions that run in a virtual machine, for five reasons:

1. **Docker inside the session.** A person runs containers in their
   workspace. An unprivileged Pod cannot run a Docker daemon, and a privileged
   one is root on its node.
2. **Isolation of code we do not trust.** A VM is the boundary, not a kernel
   shared with every other Pod on the node.
3. **GPU.**
4. **More resources** than a Pod gets.
5. **Windows** sessions.

Two ways give a full virtual machine, and both cover all five reasons, each
under its own conditions:

- **OpenStack**, beside the cluster: a Nova server per session in a project
  the deployment names. It needs that project, a network route between it and
  the cluster, and a cloud credential.
- **KubeVirt**, in the cluster: full KVM guests as cluster objects, Windows
  included (with the virtio drivers), and GPUs through the KubeVirt
  configuration's `permittedHostDevices` and the GPU vendor's operator, by
  passthrough or by a share of a device (vGPU). It needs:
  - nodes with hardware virtualisation: a bare-metal node pool, or one whose
    hypervisor allows nested virtualisation;
  - the KubeVirt operator, and CDI for disk imports, installed and upgraded
    by a cluster administrator;
  - a GPU node pool for GPU sessions;
  - and a size is bounded by its node.

Kata Containers (a `runtimeClassName` on the session Pod) covers reasons 1 and
2 cheaply, but not Windows, and GPU only in a narrow set of setups.

The question: **how does a session run in a VM, on OpenStack or through
KubeVirt, without changing what the portal, the REST surface, the proxy and
the reaper already do, and what does the VM get, keep and expose?**

## Decision Drivers

- **One contract.** ADR-0003 put the runtime behind a driver so that "the
  gear's REST surface and the portal flow do not change". Each VM driver is
  another runtime, not a second session system.
- **What the two VM drivers share is written once**: the guest image, the
  boot agent, the sizes, the quotas, metering, the warm pool, the MCP tools,
  who a session is for. Only what talks to OpenStack or to KubeVirt differs.
- **One door into a session** (ADR-0094). The VM publishes one port, the
  gate's, and only the backend reaches it. The browser never reaches a VM.
- **Secrets stay on the server** (ADR-0027), and **nothing personal goes into
  the session** (ADR-0030 §1). A VM holds no cloud or cluster credential and
  no person's token.
- **What runs is pinned**, by an id or a digest whose bytes cannot change.
- **An organization is held to limits the platform sets** (ADR-0085), and a
  GPU is a separate allowance.
- **Everything through MCP.** An agent can open a session at a size, see how
  far its VM has come and stop it.
- **The repository is public.** Nothing of an installation's cloud or cluster
  (endpoints, projects, networks, node pools, credentials) is in it.

## Considered Options

1. **Pods as today, with a privileged Docker daemon beside the IDE.** It
   gives reason 1 at the price of reason 2: a privileged container is root
   on its node, over every other tenant's Pod. **Rejected.**
2. **Docker inside an unprivileged Pod** (a rootless daemon, or a runtime
   such as Sysbox). It gives reason 1 within limits. The kernel is still
   shared (reason 2), and reasons 3 to 5 are untouched. Not a substitute; it
   may stay a cheap option for the Kubernetes driver.
3. **Kata Containers** (`runtimeClassName: kata` on the session Pod). Each Pod
   runs in a light VM with its own kernel, so a Docker daemon runs inside and
   untrusted code meets a hypervisor (reasons 1 and 2). The driver change is
   one key. But it runs Linux guests only (no Windows), GPU passthrough into
   it works in few setups, it needs hardware virtualisation on the nodes as
   KubeVirt does, and the size is still the node's. **Not chosen** (owner,
   2026-12-21). It stays a later option for Linux-only isolation on a cluster
   that offers it, through the Kubernetes driver.
4. **KubeVirt** *(chosen, in parallel with 5)*. Full KVM guests in the
   cluster: Windows with the virtio drivers, GPUs by passthrough or vGPU
   through `permittedHostDevices` and the vendor's operator. The session
   stays inside the cluster's NetworkPolicy, quota and RBAC, and needs no
   cloud project, route or credential. Its conditions are the Context's:
   virtualisation nodes, the operator and CDI kept by a cluster
   administrator, a GPU node pool for GPUs, and a size bounded by the node.
5. **OpenStack** *(chosen, in parallel with 4)*. A Nova server per session, a
   Cinder volume per workspace, a Glance image per release, in a project the
   deployment names. It needs nothing of the cluster's nodes, and a size is
   bounded only by the cloud's flavors. Its conditions are a project with
   quota, a route to and from the cluster, and a cloud credential.

**Chosen: 4 and 5, in parallel** (owner, 2026-12-21). They meet the same
five reasons in different places, so a deployment picks the one its
infrastructure has (D2). Everything above the driver is the same for both.

## Decision Outcome

### D1. Two VM drivers behind the same contract

- **Decided** (owner, 2026-12-21): two more implementations of
  `SessionDriver`, `openstack` (`studio_session/openstack.rs`) and `kubevirt`
  (`studio_session/kubevirt.rs`), built in parallel. `driver:` in the
  `studio-session` configuration chooses one; a deployment runs one driver,
  as today.
- **Unchanged:**
  - `studio-session`'s REST surface, the portal's flow, the IDE proxy, the
    `session.await_ready` run and the `session.reap` run;
  - the session's contract with its image (`STUDIO_*`, the gate and its
    token, `/__studio_session_ready__`) and ADR-0080's IDE runtime port;
  - the `ide_agent_*` tools (ADR-0082, ADR-0094), which reach a VM session
    as they reach a Pod.
- **The same inside both VMs.** The guest runs the same session image a Pod
  runs, as a container, started by a boot agent with `/workspace` and the
  Docker socket (D6). ADR-0080's runtimes, the entrypoint, the gate and the
  bridge do not fork.
- **The address** is `SessionAddress::Service { host, port }` for both,
  which the proxy already dials: the VM's fixed IP on OpenStack, the session's
  Service on KubeVirt.
- **What the trait gains**, additive, with Docker and Kubernetes keeping
  their defaults:
  - `LaunchStage::Booting` (`booting`): the guest is starting, and the
    session port is not open yet (D9);
  - `launch_fault(handle)`, defaulting to none: why a VM that was accepted
    then failed. A VM is refused for room after `launch` has returned (no
    host free, a quota on the launcher Pod), so the readiness run reports
    "no room for a session of this size" instead of "stopped before it became
    ready";
  - the size, on `LaunchSpec` and on `AdoptedSession` (phase 2, D7, D8).
- **Shared by both drivers:**
  - **Readiness over HTTP.** `is_reachable` asks the gate's readiness path
    and wants 204. A Pod's Service routes only after the Pod's readiness
    probe passes, so a TCP connect is enough there. In a VM the splash holds
    the port before the gate does, so a TCP connect would say "running" too
    early.
  - **The tokens the backend needs back on adoption** (the gate token and the
    control token) are kept in credstore under the launch (D11). Neither
    runtime gives them back to Studio as a Pod's environment does.
  - **No local binds.** Both refuse local folder sources, as the Kubernetes
    driver does.

### D2. Which driver where

- **`openstack`** where the deployment has, or can get, an OpenStack project
  with a route to and from its cluster, and the cluster's nodes are virtual
  machines without nested virtualisation, so KubeVirt cannot run there at
  speed. A size can be as large as the cloud's largest flavor.
- **`kubevirt`** where the cluster has, or can get, a node pool with hardware
  virtualisation (bare metal, or nested virtualisation the hypervisor
  allows). It needs no cloud project, no network route and no cloud
  credential, and the session stays under the cluster's NetworkPolicy, quota
  and RBAC. A size can be as large as a node of that pool.
- **Windows and GPU work on both**, each under its own conditions:

  | | `openstack` | `kubevirt` |
  |---|---|---|
  | Windows | a Windows image in Glance and flavors that allow it | a Windows guest with the virtio drivers and a Windows preference |
  | GPU | GPU flavors | a GPU node pool, `permittedHostDevices`, the vendor's operator; passthrough or vGPU |
  | Size | up to the cloud's flavors | up to a node of the virtualisation pool |
  | What the cluster needs | egress to the cloud's API and a route to the session network | the virtualisation pool, KubeVirt and CDI |
  | What the deployment needs besides | a project, its quota, a cloud credential | nothing |

- Software emulation (KubeVirt without hardware virtualisation) exists and is
  too slow for an IDE. It is not a third way.

### D3. The `openstack` driver

- **A session is:**
  - **a Nova server**, booted from the pinned Glance image (D6) at the size's
    flavor (D7), on the session network (D10), with the workspace's Cinder
    volume mapped at boot (D5), named like the Pod,
    `cf-studio-session-<session directory>`;
  - **a Neutron port** the driver creates first, with the session group, so
    the address (its fixed IP) is known before the server boots.
- **Its record is the server.** The tag `cf-studio-session` marks it, and its
  metadata carries the keys a Pod's labels carry (`cf.studio.workspace_id`,
  `cf.studio.tenant_id`, `cf.studio.launch_id`, `cf.studio.ide`,
  `cf.studio.owner`, `cf.studio.limit_org`, and from phase 2
  `cf.studio.size`). Adoption lists the tagged servers and reads them back,
  so the runtime stays the registry.
- **Each call of the trait:**

  | Call | OpenStack |
  |---|---|
  | `image_present` | the pinned Glance image is `active` |
  | `refresh_image` | nothing: an image is published, not pulled (D6) |
  | `launch` | ensure the volume (D5), create the port, create the server; answer the port's address |
  | `is_running` | the server is `BUILD` or `ACTIVE` and not being deleted |
  | `is_reachable` | the gate's readiness path answers 204 (D1) |
  | `destroy` | delete the server and its port; the volume stays |
  | `list_adoptable` | the servers tagged `cf-studio-session` |
  | `launch_stage` | from the server's state and the port (D9) |

- **No capacity.** Nova's, Cinder's and Neutron's quota refusals are
  `NoCapacity`, answered 503 with the quota named. A server that found no
  host ("no valid host", common for GPU flavors) is no capacity through
  `launch_fault`.
- **Its credential** is an OpenStack application credential (D11).

### D4. The `kubevirt` driver

- **A session is a `VirtualMachine`, not a bare `VirtualMachineInstance`.**
  The Kubernetes driver chose a bare Pod because a session is one lifetime,
  and a VMI would be the same choice. The `VirtualMachine` is chosen anyway,
  for three reasons:
  - a size names an instancetype and a preference (D7), and only a
    `VirtualMachine` can reference them;
  - a volume hot-plugged into a pooled VM (D9) is kept in the
    `VirtualMachine`'s spec;
  - a node drain or a crash of the guest restarts it on another node, with
    its Service and claim, instead of ending the session.

  `runStrategy: Always`, so the session ends only when the driver or the
  reaper deletes the object. `evictionStrategy: None`, because a VM on a
  `ReadWriteOnce` claim cannot live-migrate, and a drain would otherwise
  block. `terminationGracePeriodSeconds` is short, as for the Pod (5 to 10 s
  against KubeVirt's 180 by default), so a relaunch does not wait minutes for
  the claim.
- **Beside it, the Service the Kubernetes driver already makes**, named like
  the VM, selecting the VM's launcher Pod by the label the VM's template sets
  (`cf.studio.pod`, as for a Pod). The address is
  `SessionAddress::Service { <service>.<namespace>.svc, <the runtime's port> }`,
  reached only through the backend's proxy.
- **The guest's disks:**
  - the root disk is a `containerDisk`: the guest image as an OCI image,
    pinned by digest, pulled by the node like any image with the session
    image's pull secret, and ephemeral (D6);
  - an `emptyDisk` for Docker's images and layers, sized by the deployment,
    ephemeral;
  - the workspace claim (D5);
  - the cloud-init disk (`cloudInitNoCloud`) with `userDataSecretRef` to a
    Secret the driver creates per launch, never inline user-data (D11).
- **Labels, as the Kubernetes driver writes them**, on the `VirtualMachine`
  and its template, so the launcher Pod carries them too:
  `cf.studio.session=1` and the rest. Adoption lists the labelled
  `VirtualMachine`s, as the Kubernetes driver lists Pods.
- **The network:** the pod network with the masquerade binding, the
  interface's port list naming only the session port. The launcher Pod is an
  ordinary Pod on the pod network, so the sessions' NetworkPolicy applies to
  it, and its egress is a Pod session's with nothing extra (D10). The guest
  gets the Pod's DNS, so `gateway_url` stays the backend Service's name.
- **Readiness:** the VM declares a readiness probe on the gate's path, so the
  Service publishes the session only once the gate answers. `is_reachable`
  asks the same path (D1). No liveness probe on the VM: a liveness failure
  would reboot the guest, and the boot agent already restarts the IDE's
  container in place.
- **Each call of the trait:**

  | Call | KubeVirt |
  |---|---|
  | `image_present` | `true`: the node pulls the `containerDisk` |
  | `refresh_image` | nothing |
  | `launch` | ensure the claim (D5), create the user-data Secret, the `VirtualMachine` and the Service |
  | `is_running` | the VM exists, is not being deleted, and its VMI is `Pending`, `Scheduling`, `Scheduled` or `Running` |
  | `is_reachable` | the gate's readiness path answers 204 (D1) |
  | `destroy` | delete the `VirtualMachine` and the Service; the VMI, the launcher Pod and the Secret go with the VM; the claim stays |
  | `list_adoptable` | the `VirtualMachine`s labelled `cf.studio.session=1` |
  | `launch_stage` | from the VMI's phase and the port (D9) |

- **Code reuse.** The driver lives beside `k8s.rs` and reuses what is the
  same: the client and namespace, the labels and their parsing for adoption,
  the Service, the claim's creation and naming (D5), the classification of a
  refused create (`exceeded quota` is `NoCapacity`), and `with_extra_env`.
  Those move to a module both drivers import; the Pod and the VM specs stay
  each driver's own.
- **No capacity:**
  - a create refused by a quota on `VirtualMachine`s is `NoCapacity` at once,
    as for a Pod;
  - the launcher Pod refused by the namespace's quota, or unschedulable (no
    virtualisation node, or no GPU node, with room), is `NoCapacity` through
    `launch_fault`, read from the VM's status (`ErrorUnschedulable`, or a
    failed create naming the quota).
- **Its rights.** Studio's ServiceAccount gets, in its own namespace only
  (the chart's `sessions-rbac.yaml` says "never cluster-wide"):
  - `kubevirt.io` `virtualmachines` (create, get, list, watch, delete, patch)
    and `virtualmachineinstances` (get, list, watch);
  - `subresources.kubevirt.io` `virtualmachines/addvolume`, for the pool
    (phase 4);
  - `cdi.kubevirt.io` `datavolumes` (create, get, list, delete), only once a
    session's disk is cloned by CDI (the Windows image, D6);
  - the core resources it has today (Pods to read the launcher's state,
    Services, claims), and **Secrets with `create` only**: no `get` or
    `list`, and garbage collection deletes each with its `VirtualMachine`;
  - nothing on `virtualmachineinstances/vnc`, `console`, `portforward` or
    `ssh`: no second door, for Studio or through it.

  The cluster-wide instancetypes and preferences are only named in a
  `VirtualMachine`; KubeVirt resolves them, and Studio does not read them.
  There is no cloud credential.
- **The virtualisation pool is tainted for session VMs**, and the VMs
  tolerate the taint, so a guest that escapes its hypervisor lands in a
  launcher Pod on a node that runs nothing else of the platform.

### D5. The workspace is a volume of its own, kept across sessions

- **One volume per session directory** (`LaunchSpec::workspace_dir`: the
  workspace for a shared session, the workspace and a suffix of the
  person's for a one-person one, ADR-0080 §7), created on the first launch,
  kept when the session stops, mapped into the next one.
  - **`openstack`:** a Cinder volume, `cf-studio-workspace-<session
    directory>`, at the configured size and volume type, carrying the
    workspace, tenant and owner in its metadata. It is mapped at boot with
    `delete_on_termination: false`.
  - **`kubevirt`:** the per-workspace claim the Kubernetes driver already
    creates (`ensure_workspace_claim`, `ReadWriteOnce`, the configured size
    and storage class), named `cf-studio-session-<session
    directory>-workspace-disk`. The guest sees it as a disk; on a
    Filesystem-mode claim KubeVirt keeps that disk as an image file inside
    it. The name differs from a Pod's claim (`…-workspace`) on purpose: a
    Pod's claim holds files, a VM's a disk, and a workspace that moves from
    Pods to VMs must never have one taken for the other.
- **Inside the guest**, the boot agent finds the disk by its serial, formats
  it on first use, grows the filesystem when the volume grew, and mounts it at
  `/workspace`.
- **One session at a time.** Both volumes attach to one VM, as a
  `ReadWriteOnce` claim to one node; the service already admits one live
  session per session directory. A relaunch waits for the volume to be free.
- **How it maps to today's choice:**

  | Kubernetes today | `openstack` | `kubevirt` |
  |---|---|---|
  | `emptyDir` (the default) | `vm_workspace_persistent: false`: on the root disk, gone with the server | `vm_workspace_persistent: false`: an `emptyDisk`, gone with the VM |
  | a per-workspace claim (`k8s_workspace_persistent`) | **the default**: a Cinder volume per session directory | **the default**: the same claim code, as a disk |
  | a claim the backend shares (`k8s_workspace_shared_claim`) | none | none |

  Neither VM can share a claim with the backend, so artifact-ingest keeps
  its own clone, as it does with the other two modes. On KubeVirt, sharing a
  Filesystem claim into the guest over virtiofs would let one claim serve a
  Pod or a VM, but it is behind a feature gate and is not used.
- **Persistent is the default for VMs**, unlike Pods: a VM already takes a
  minute to start, and a fresh clone on top of every start is the larger
  part of the wait.
- **Reclaim.** Nothing deletes a workspace's volume or claim yet. Deleting a
  workspace should. Snapshots and backups are open question 5.

### D6. One image pipeline for both

- **The guest image** (Linux, phase 1):
  - a distribution's cloud image, pinned by checksum;
  - Docker Engine, **rootful inside the VM**. That is acceptable because the
    VM is the boundary (reason 2): what a person does as root in their VM
    reaches only that VM;
  - the edition's session image (Theia or VS Code, ADR-0080), **pre-pulled by
    digest**;
  - the boot agent: it mounts the workspace, sets the firewall, and starts the
    session image as a container with `/workspace` and the Docker socket, so
    the IDE's terminal has `docker`;
  - cloud-init, no SSH server, no password, no credential.
- **Built once.** Packer, in this repository's CI, on a runner with hardware
  virtualisation, in the job after the session image. It is rebuilt when the
  session image changes, and on a schedule for the operating system's
  updates, and scanned with the session image's severity gate.
- **Published once, as a `containerDisk`:** an OCI image with the disk under
  `/disk/`, pushed **by digest to the same registry as the session image**,
  annotated with the session image's digest and the source revision.
  - **`kubevirt`** boots it as it is, pinned by digest in the configuration.
  - **`openstack`** takes the disk out of the same image: a deploy step pulls
    it by digest, uploads the disk into the installation's Glance as a private
    image with properties naming the artifact, the session image and the
    revision, and the configuration pins the **Glance image id**. Glance does
    not let an image's data change once uploaded, so the id names fixed
    bytes. The driver refuses an image without those properties.
- **Who publishes.** Building is the Studio team's, as for the session image.
  Uploading into a cloud is the installation's deploy, with its own
  credential. Nothing of the installation is in the repository.
- **GPU (phase 3).** A variant with the GPU guest driver and the container
  toolkit, so `docker run --gpus` works. It is a separate image, because the
  driver is large and its licence may restrict where it is published.
- **Windows (phase 5).** Open question 2. Its licence keeps it out of a public
  CI and a public registry. It comes from a private pipeline: into Glance for
  `openstack`; for `kubevirt`, imported once by CDI into a claim that each
  session clones (a DataVolume), or as a `containerDisk` in a private
  registry.

### D7. One size catalogue, and an organization's allowances

- **A size** is an entry in a catalogue the deployment configures (the
  chart's `backend.sessions.sizes`): an id, a label, vCPUs, memory, GPUs, and
  what it means to each driver:
  - `openstack`: a Nova flavor, GPU flavors included;
  - `kubevirt`: a `VirtualMachineClusterInstancetype` and a
    `VirtualMachineClusterPreference` (a Windows preference for a Windows
    size), which the cluster's administrators keep;
  - Kubernetes may later read the four `k8s_session_*` numbers from it.

  One size is the default. Phase 1 has one size per driver.
- **Set by the platform**, because a flavor or an instancetype is a fact of
  the infrastructure, and maintained by the platform's operator.
- **Chosen by the person who opens the session**, among the sizes the
  organization may use. A running session keeps its size. Changing it is a
  stop and a new start, and the volume keeps the files.
- **Allowances are ADR-0085 quantities**, the same for both drivers, set by a
  platform administrator or an account manager as quota-enforcement
  policies:
  - `studio.sessions.running` (exists): sessions at once;
  - `studio.sessions.running.<size>`: sessions of that size at once. A size
    with no policy of its own is held only by the line above; a policy of 0
    means the size is not offered to that organization;
  - `studio.sessions.gpus.running`: GPUs held at once, **the separate GPU
    allowance**, 0 until a platform administrator grants it, so a GPU size is
    offered to nobody by default;
  - beside ADR-0085 §2's session hours and CPU-seconds, GPU-hours.

  Over a limit, the launch answers ADR-0085's 429
  `ORGANIZATION_LIMIT_EXHAUSTED` naming the resource. Infrastructure with no
  room is a 503 (D3, D4).
- **REST, from phase 2, additive only:** an optional `size` on
  `POST /studio-session/v1/sessions`, the size on the session's answer, and
  `GET /studio-session/v1/sizes?workspace_id=` with each size, whether the
  caller's organization may use it, and why not. The portal offers a choice
  only when more than one size is allowed.

### D8. Metering counts VM time at the size

- **The sweep is unchanged** (`metering.rs`): every reaper pass records the
  five-minute windows each running session has completed.
- **A VM session's record** carries:
  - `provider`: the driver, `openstack` or `kubevirt`;
  - the size's vCPUs (as millicores) and memory, read from the VM: a
    flavor's, or the instancetype's guest CPUs and memory. This is the size
    the person got, not what the launcher Pod requests, which KubeVirt sizes
    by its CPU allocation ratio;
  - its GPUs, a new field of the metering port's `Runtime` (a minor version
    of `studio-kit-ports`), counted by a new GPU-seconds counter in the costs
    kit;
  - its size's id, so the price list can price a size by the hour. A size's
    hourly price replaces the per-core and per-GiB prices for its records.
- **Time runs from the VM's creation**, or from its claim for a pooled one, to
  the last completed window. As today, the window a session ends in is lost.
- **A pooled VM (D9) is metered to nobody until it is claimed.** The pool's
  idle time is the platform's cost, shown by the pool keeper's run.

### D9. Start time: the stages in the loader, and a warm pool per size

- **A VM is slow to start**: 30 to 90 s against a few seconds for a Pod. On
  KubeVirt, the first start on a node also pulls the `containerDisk`, which
  is several gigabytes; the node keeps it for the next start. The readiness
  run's three-minute attempt covers a start; a longer one is a retry, as
  today.
- **The stages** the readiness run reports, for the portal's loader:

  | Stage | `openstack` | `kubevirt` | Loader step |
  |---|---|---|---|
  | `scheduling` | Nova places the server | the VMI is `Pending` or `Scheduling` | Starting the workspace |
  | `attaching_volume` | Nova maps the volume (the launch created it, on first use) | the VMI is `Scheduled`: the node attaches the claim and pulls the disk | Attaching the workspace volume |
  | `booting` **(new)** | the guest boots, the port is closed | the VMI is `Running`, the port is closed | Starting the machine **(new)** |
  | `starting_editor` | the port answers, the gate not yet | the same | Starting the editor |

  A pooled VM is already booted, so its claim goes from `attaching_volume`
  (the hot-plug) to `starting_editor`. The loader puts the new step after
  the volume's and shows it only once a `booting` stage arrives, so a Pod
  session never shows it. A portal that does not know the stage keeps its
  previous step (`launchStageOf` answers `null`), so deploying the backend
  first breaks nothing.
- **A warm pool, as an option per size, the same for both** (phase 4,
  recommended where start time matters):
  - A pool keeper keeps `ready` VMs of a size booted, with no workspace and no
    session. It runs as a scheduled run beside the reaper, and tops up right
    after each claim. A schedule may keep the pool only in working hours.
  - A launch of that size claims a pooled VM. It attaches the workspace
    volume to the running VM (Nova's volume attach; KubeVirt's `addvolume`,
    with the `HotplugVolumes` feature gate), writes the session's metadata or
    labels, and hands the session its environment (D11). The expected start
    is 10 to 25 s, mostly the attach and the IDE's own start.
  - **A pooled VM serves one session and is deleted with it.** It never goes
    back to the pool, so nothing crosses from one session or person to the
    next.
  - **Its cost** is `ready` × the size's hourly cost for every hour the pool
    is kept, 24 × 7 unless a schedule cuts it, and the quota it holds in the
    project or the namespace. A GPU size has no pool unless the owner asks
    for one.

### D10. Network: one port, only from the backend

- **For both:** the VM publishes the gate's port and nothing else. **The
  browser never reaches a VM**: it goes through `/studio/{id}/` and the
  backend's proxy, as for a Pod, so the gate, the device check and presence
  work unchanged. Egress is the policy Pods get today
  (`templates/backend/sessions-netpol.yaml` in the chart): DNS, the backend on
  its API port, and the deployment's Git hosts on 443 and 22
  (`backend.sessions.networkPolicy.egressCidrs`). Docker inside a VM leaves
  through the VM's own interface, so every container a person runs gets the
  same policy and no more. One addition, empty by default: the registries
  Docker inside a VM may pull from (a mirror the installation names).
- **`kubevirt`:** the launcher Pod carries `cf.studio.session=1`, so the
  NetworkPolicy applies to it **unchanged**, and egress matches today's
  sessions with nothing extra. The masquerade binding forwards only the
  session port to the guest. **Recommended for both Pods and VMs:** an
  ingress policy admitting only the backend's Pods to the session port.
  Today's policy is egress-only and leaves ingress to the namespace's
  defaults, under which two sessions in the namespace can reach each other.
- **`openstack`:**
  - **the session network** is a tenant network in the installation's project,
    routed to the cluster both ways: the backend dials the VM's fixed IP, and
    the VM reaches the backend's gateway address (an address on that route, not
    the in-cluster Service name);
  - **no floating IP**, no public address;
  - **one security group**, the session group, on the port. Ingress is the
    session port from the backend's source range only. Egress is the
    NetworkPolicy's rules, built from **the same list**, so the two match by
    construction. The project's `default` group is never attached, because it
    admits every member of the group;
  - **the metadata service is closed**: no rule admits its link-local
    address, and cloud-init reads a config drive;
  - **"only the backend" is the backend's source range**: usually the
    cluster's egress range, with the gate's token as the second lock, or a
    fixed egress address for the backend where the cluster's network plugin
    offers one (recommended);
  - the network and the group are the installation operator's, created with
    the operator's rights. The driver checks them at start and refuses a
    group that admits more than the session port from the backend's range.
- **Inside both guests**, the boot agent's firewall is a second wall: the
  session port only from the backend's range, and on OpenStack the metadata
  address dropped after cloud-init has read its disk.

### D11. Credentials, and what a VM can read

- **The infrastructure's credential stays on the server:**
  - **`openstack`:** an application credential of the sessions project, role
    `member`, unable to create other credentials, narrowed by access rules
    where the cloud supports them. It is kept in the deployment's Secret (or
    credstore) and read by the backend as environment, as
    `STUDIO_REGISTRY_TOKEN` is. It is rotated by creating a new one, updating
    the Secret and deleting the old one;
  - **`kubevirt`:** no cloud credential. Studio's ServiceAccount, with the
    namespaced rights of D4;
  - in both, **never in a VM**, never in the repository.
- **The session's own tokens** (the gate token, the control token, the
  repository tokens of the workspace's sources: the same environment a
  session Pod gets today, with nothing personal in it, ADR-0030 §1) reach the
  VM through cloud-init user-data in phase 1:
  - **`openstack`:** user-data, read from a config drive;
  - **`kubevirt`:** a Secret per launch, referenced by
    `cloudInitNoCloud.userDataSecretRef`, never inline in the VM's spec,
    where everybody who can read `VirtualMachine`s would see it. The Secret
    is readable only by those who may read Secrets in the namespace, which is
    narrower than a Pod's environment today.
- **On adoption**, the backend takes the gate and control tokens from
  credstore (D1). It writes them at launch, and deletes them on destroy and,
  for launches no VM carries any more, in the reaper's pass. It never reads
  Nova's user-data, which only the cloud's administrators may read, or the
  KubeVirt Secret, on which Studio has `create` only.
- **What root inside the VM can read, and why that is acceptable:**

  | What | `openstack` | `kubevirt` | Read by |
  |---|---|---|---|
  | The session's environment (the tokens above) | user-data on the config drive | user-data on the cloud-init disk | root in the VM, which the person is through Docker; a container they start with privileges or the Docker socket. Not an unprivileged container: it has no block device, and on OpenStack no route to the metadata service |
  | Identifiers: workspace, tenant, launch, owner, organization, size | server metadata on the config drive | the cloud-init disk's meta-data (instance id, host name) | the same |
  | A cloud or cluster credential | nowhere | nowhere: no `serviceAccount` volume, and the launcher Pod's environment is not the guest's | nobody |
  | Another VM's data | nowhere: the metadata service answers each server for itself, and is closed | nowhere: each VM has its own disk | nobody |

  It is acceptable because these are the values the IDE process already holds
  in its environment, which the person's terminal can read today in a Pod
  (the same user). Nothing reaches the person that they did not have. What is
  new is that the disk keeps them for the VM's life, which is the session's
  life, and that the cloud's administrators, or the Secret's readers, can read
  them, as a cluster's administrators read a Pod's environment.
- **How it is avoided where it matters.** A pooled VM (D9) boots before its
  session exists, so user-data cannot carry the session's environment.
  Phase 4 therefore moves it to a **one-time enrolment**, for both drivers:
  - user-data carries only a single-use enrolment token;
  - the backend hands the session's environment to the boot agent over the
    session port, once;
  - the environment lives in the VM's memory, and the disk holds a spent
    token.

  From phase 4, cold launches enrol the same way. The phase 1 code keeps the
  hand-over in one place, so that the switch stays local.

### D12. A VM session is one person's

- **Recommended, for both drivers:** a VM session is a one-person session,
  whatever its IDE, with the person in `cf.studio.owner` as ADR-0080 §7
  already does for VS Code. The service sets the owner when the driver asks
  for one-person sessions, as it does when the IDE runtime lacks
  `shared_session`.
- **Why.** ADR-0030 §4 accepts that one person in a shared container can read
  another's processes. With rootful Docker, a person in a VM is root over the
  IDE the others type in, and can change it, not only read it. A size and a
  GPU are also a person's allowance more naturally than a workspace's.
- **The cost** is a VM per person per workspace. Open question 4 asks the
  owner.

### D13. Everything through MCP

- **Today studio-mcp cannot open a session.** `ide_agent_ask` tells the agent
  to "open its IDE once if Studio says there is none". That is a gap whatever
  the driver, and a VM's minute-long start makes it worse. This record adds
  `studio-session` tools, the same for every driver:
  - `ide_session_open`: open or reuse the project's session, with an
    optional `size`. It answers the session's state, size and `ready_run_id`,
    never its URL, which carries the gate token;
  - `ide_session`: one session's state, size, driver, stage, and its start
    and last-seen times;
  - `ide_session_stop`;
  - `ide_session_sizes`: the sizes the caller's organization may use in a
    project, and why not the others.
- **The stage** is also the readiness run's phase, which `task_run` reads
  with the `ready_run_id`.
- **The warm pool** (phase 4), for platform administrators:
  `ide_session_pools`, `ide_session_pool_set` (`ready` and the schedule per
  size).
- **The allowances** (D7) are ADR-0085's limits. Its screen and
  quota-enforcement's REST set them, but no tool does. This record needs
  `organization_limits` and `organization_limit_set` from the `quotas` kit.

### What this changes in earlier records

Flagged as `docs/agents/domain.md` asks. Each is amended when its phase lands.

- **ADR-0003** names Docker and a Kubernetes successor. Two VM drivers join
  them, and its decision 2's "one container per (tenant, workspace)" reads
  "one runtime: a container, a Pod or a VM".
- **ADR-0030 §4** (the trust boundary is the workspace, one OS user): it does
  not hold inside a VM with rootful Docker, which is why D12 recommends
  one-person VM sessions.
- **ADR-0080 §1** lists the drivers the core keeps as "Docker, Kubernetes";
  `openstack` and `kubevirt` join them in the core, and the IDE kits do not
  change. A Windows session (phase 5) is either a new IDE runtime or a
  desktop runtime that flags no bridge capability.
- **ADR-0085 §2 and §11:** the per-size and GPU resources, and GPU-hours.
- **ADR-0093:** a VM session is reached on the portal's origin through the
  proxy, so it can be mounted like a Pod's. A Windows desktop can only be
  framed.
- **ADR-0094** ("one door into a session") holds: a VM publishes one port,
  and Studio is granted no console, VNC or port-forward into a KubeVirt VM.
- **The metering port** (`studio-kit-ports`, `metering::Runtime`) gains
  `gpus`, and the costs kit a GPU-seconds counter and its price
  ([studio-usage](../design/studio-usage.md)).
- **The studio-session design**: the drivers component, the deployment
  topology, and "A host without a runtime still boots", which then also
  covers an unreachable Keystone or a cluster without KubeVirt. The
  glossary's "Session" row then reads "a container, Pod or virtual machine".
- **The chart:** `sessions-rbac.yaml` gains the KubeVirt rules of D4 when
  `kubevirt` is chosen, and the namespace quota's arithmetic a line for a VM's
  launcher Pod (the guest's memory plus KubeVirt's overhead).

### Consequences

- **Good:**
  - A person gets Docker, a kernel of their own, a GPU, more resources and,
    later, Windows, from the same Open button.
  - Nothing above the driver forks, and the two VM drivers share everything
    but the calls to their infrastructure.
  - A deployment uses what its infrastructure has: a cloud project beside the
    cluster, or virtualisation nodes in it.
  - Untrusted code meets a hypervisor, not a shared kernel.
  - The workspace survives every stop, by default.
- **Bad:**
  - A cold start is 30 to 90 s, and only a pool that costs money all day
    makes it short.
  - Two drivers to build, test and keep, against two kinds of infrastructure
    that the team does not run itself.
  - A second image pipeline: a disk image per release, built on a runner
    with hardware virtualisation, several gigabytes per edition.
  - `openstack` needs a cloud project, a route to and from the cluster, and
    an operator to keep them. `kubevirt` needs a virtualisation node pool,
    and KubeVirt and CDI kept current by a cluster administrator.
  - A VM per person costs more than a shared Pod, even idle (the reaper's
    idle stop matters more).
  - The trait grows: a stage, `launch_fault`, and a size on the spec and the
    adopted session.
  - Volumes and claims accumulate until workspace deletion reclaims them.

### Confirmation

- A Docker or Kubernetes deployment behaves as before, and the
  `k8s_session_*` footprint test still passes.
- On Dev, with each VM driver in turn:
  - a project's IDE opens from the portal; the loader shows the volume, the
    machine and the editor; the IDE answers through `/studio/{id}/`;
  - `docker run` of an image the VM has works in the IDE's terminal;
  - from inside the VM, nothing but the backend, DNS and the listed hosts is
    reachable, another session's VM answers on no port, and no credential is
    found on any disk; on OpenStack, the metadata service does not answer;
  - from the cluster, only the session port answers, and only from the
    backend;
  - Stop deletes the VM and leaves the volume free; the next open of the same
    workspace finds its files;
  - a backend restart adopts the session, and the open IDE keeps working;
  - full quota refuses with 503 naming it; a size no host or node can take
    fails the readiness run with "no room";
  - the usage records carry the driver and the size.
- On KubeVirt: a node drain moves the session to another node with its files.
- Through MCP alone, an agent opens a session, follows its stage, asks its
  agent and stops it.

## Implementation amendment

The virtualization kit owns provider selection, infrastructure clients, settings,
tools and the administration screen. The core discovers a driver factory through
the session port. An unconfigured deployment keeps its existing driver.
A configuration change takes effect on backend restart (superseded by the
2026-12-28 amendment below: it applies at the next launch). Drain live sessions
before changing the provider, network, namespace or project. Never share a
deployment's project or namespace with another Studio deployment.

1. The unit of isolation is a person in a workspace. The persistent disk follows
   that identity, with separate NTFS and ext4 disks. One active guest may use a disk. Backups, retention and
   eventual deletion are operator responsibilities.
2. An administrator sets the provider in Studio. Store settings and the
   application credential in a private service record in credstore. Return
   only the presence of the credential. Require replacement on a change of
   Keystone endpoint or project. In-cluster calls use the mounted service account.
3. The provider selector takes either a Glance UUID and SHA-512 or a containerDisk
   reference pinned by SHA-256. Offline Packer customization produces one qcow2
   for both outputs. Publishing and distribution are separate operator actions.
4. The browser uses Studio's authenticated proxy. Select a private backend IPv4
   source and a single gate port. Require an HTTP 204 on the readiness path
   from the backend. KubeVirt publishes the private endpoint during boot
   so the probe needs no ingress exception for cluster nodes.
   The guest receives launch data on a config drive or through a Secret
   reference. Adoption needs the private launch record. No credential is
   recovered from the cloud's user data.
5. The size catalogue uses vCPUs, GiB and device counts. Nova uses the mapped
   flavor. KubeVirt uses direct guest quantities and named GPU devices.
   Reserve quantities through organization admission. A GPU also needs a
   platform grant and a counted GPU lease. Platform operators choose the
   flavor's extra specs, device resources and licensing terms.
6. A Linux standby guest holds no workspace. Claim once, attach the person's
   volume, then send an authenticated encrypted assignment on the session port.
   A failed claim discards the guest. Pools are local to the backend process.
   Use one pool keeper per deployment. Cold starts use boot-time configuration.
7. Windows uses a browser IDE behind the same gate. The operator supplies the
   Windows image with Cloudbase-Init, virtio drivers and a compatible native
   launcher. The guest disables RDP. No desktop gateway or direct client
   connection is required. Windows sessions start cold. The operator must
   license Windows, the IDE and any installed software for this use.
8. Session tools use the same authorization as REST and return only session
   progress and identifiers. Size and pool configuration are available through
   the settings tools. Never give an agent the browser capability URL.

## Amendment 2026-12-28: VMs are added beside Pods, chosen by the platform

The owner's requirement: the vm-sessions kit **adds** virtual machines as a
place to run IDE sessions and never takes running sessions as Pods away.
Where sessions run is a platform-level choice of a platform administrator.

Before this amendment a kit driver with valid settings replaced the cluster
driver for every session of the installation after a restart, and invalid
settings turned sessions off altogether. Now:

1. **The cluster driver is always built** (Kubernetes, or Docker on a compose
   stand). The kit's VM driver sits beside it, and a routing layer in the core
   (`studio-backend/src/studio_session/routing.rs`) chooses per launch.
2. **The platform's choice** is `runtime` in the kit's settings, on the
   Virtual machines screen and through `ide_session_runtime_set` /
   `ide_session_settings_set`: `pods` (the default, and what an installed but
   unconfigured kit or a settings document saved before this amendment means),
   `vms`, or `both`. With `both`, the size catalogue lists the Pod runtime as
   one entry (`pod`, sized from the ADR-0085 session quantities) and each VM
   size, each with its `runtime`; the person opening a session picks one in
   the portal or in `ide_session_open`'s `size`. Without a pick the Pod entry
   is the default: Pods stay the platform's default, VMs are added. The choice
   is platform-wide; a per-organization narrowing would be read where the
   routing resolves the choice for the organization a launch is counted
   against, as `gpu_organizations` narrows VM sizes today.
3. **No restart.** The core re-reads the kit's stored settings before sizes
   are listed and before each launch. A changed document rebuilds the VM
   driver; the replaced one is kept so its standby pool drains itself. With
   `pods` chosen the VM driver is still built, with no standby machines, so
   running VM sessions keep a driver.
4. **Invalid or missing VM settings refuse only VM launches**, with the reason
   (`503`, "virtual machine sessions are unavailable: …"); Pod launches go on.
   With `vms` chosen and the settings broken, VM launches are refused, never
   turned into Pods.
5. **A running session stays on the runtime it started on.** A VM session's
   handle is recorded as `vm:<provider handle>`; stop, inspect, reconnect,
   the readiness probe, the launch stage, adoption after a restart and
   metering reach the driver that launched it, whatever the choice is now. A
   session's `driver` (REST and `ide_session`) names its own runtime.
6. **Guarantees on both runtimes.** Closed session egress is asked of the
   runtime the launch is routed to (`egress_closed_for`), so a Pod launch
   needs the cluster's policy and a VM launch the provider's rules. The
   session API allow-list, the IDE boundary policy, the transfers review and
   the OpenCode-only agent are runtime-agnostic: they live in the session's
   environment, the backend's session API listener and the IDE proxy, which
   every session passes through. The launch's runtime is logged and appears
   as the session's `driver` and the metering record's provider.

Not covered: changing the provider (OpenStack to KubeVirt) while VM sessions
run; stop them first, since the new driver does not know the old provider's
machines. Two kits offering a session driver: the first is used.

## Amendment 2026-12-29: Setup from Studio

Issue #1341. The owner's requirement: a platform administrator sets up VM
sessions entirely from Studio, in the UI and through MCP, without CLI or CI
steps and without typing identifiers. The Virtual machines screen had about
twenty fields (UUIDs, JSON sizes, backend address, gateway URL, image id and
SHA-512, security group). Now it has four steps: connect, check, choose sizes,
choose where sessions run. The work is split into three parts that share one
contract. A is the settings model, discovery, the screen and the guard. B is
the Studio-managed security group and the readiness probe. C is the guest
image in Glance.

1. **The administrator gives only the cloud.** For OpenStack that is the
   identity URL and an application credential; for KubeVirt it is the
   namespace, the storage class and the pinned containerDisk. Every other
   identifier is optional in the stored settings, and **unset means Studio
   manages it**:

   | Value | Who fills it |
   |-------|--------------|
   | `provider.project` | the credential's token, at connect and at every check (A) |
   | `provider.network`, `provider.volume_type` | discovery, when the project has exactly one (A); otherwise the administrator picks one by name under Advanced |
   | sizes' `vcpus`, `memory_gib` | the flavor picked for the row (A) |
   | `provider.security_group` | Studio's own group, created and kept by the readiness check (B) |
   | `backend_ip` | detected by the readiness probe (B) |
   | `gateway_url` | the chart value that exposes the session API on an internal load balancer, read at each driver build and check and not stored, so a moved address follows; checked by the probe (B) |
   | `provider.image`, `provider.sha512` | the guest image of this Studio release, synced into Glance and pinned (C) |

   Settings stored before this amendment, with every field set, still load
   and launch unchanged. `validate()` checks the shape of what is set, so
   saving works before everything is derived. `launchable()` checks that
   every value a launch needs is resolved. The VM driver is built only after
   that check passes, so until then only VM launches are refused, with the
   missing value named (as in amendment 2026-12-28, item 4). When an
   administrator saves and leaves a derived value out, the stored one is
   kept. The readiness check is what replaces it.

2. **Discovery.** `GET /studio-kits/v1/session-settings/discovery`
   (`vm_discover`) signs in with the stored credential and lists the
   project, the networks (external ones excluded) with their subnets and
   CIDRs, the flavors (vCPU, memory, disk; a zero-disk flavor is marked
   `boot_from_volume`, which is fine because Studio always boots from a root
   volume), the volume types with the quota left, and what is left of the
   compute and volume quotas. Networks and flavors must answer. Volume types
   and quotas are shown as far as the cloud tells a project member.
   `POST .../connect` (`vm_connect`) takes the URL and the credential. With no
   credential, it reuses the stored one for the same URL. It signs in,
   discovers, fills what has a single answer, proposes `standard` and
   `large` sizes from the flavors when there are no sizes yet, and saves.
   Connecting does not change where sessions run. To lend the stored
   credential to this server-side work, the core's settings store gained
   `SettingsStore::credential`. It is for platform administrators only, like
   the rest of the store, and the secret never appears in a response.

3. **Readiness.** `POST .../readiness` (`vm_check`) runs every registered
   check in order, in the background (see item 6). `GET .../readiness` and
   `vm_setup_status` read the last report and whether a run is going on.
   The contract B and C implement is in
   `kits/vm-sessions/backend/src/readiness.rs`:

   - a check is a `readiness::Probe`, registered with
     `inventory::submit! { readiness::Registration { order, probe: &MyProbe } }`;
   - it has an `id()`, optionally `applies(&Settings)` (for a
     provider-specific check), and `run(&mut Context) -> Check`. The returned
     `Check { id, ok, detail, fix }` has a `fix` precise enough to act on:
     the value to set, or the request to send to the infrastructure team;
   - `Context` gives the settings being checked (mutable: a check sets the
     value it manages, and the run saves what the checks leave), the stored
     credential, an https-only HTTP client, a signed-in cloud session
     (`ctx.cloud()`), and the answers of earlier checks (`ctx.passed(id)`);
   - the order is: `cloud` at 0 (A: the credential signs in to the expected
     project), then the image (C) and the security group (B), then the
     probe of the backend → VM and VM → Studio paths (B), which needs both,
     and `settings` at 1000 (A: `launchable()`). A run is never green
     without at least one check;
   - the report `{checked_at, ok, fingerprint, checks}` is saved in the
     settings document under `readiness`, together with the derived values.
     Only the check writes it: an administrator's save keeps the stored
     report whatever the request carries. `fingerprint` is a hash of the
     settings without the runtime choice, the report itself, GPU grants and
     standby targets. A report made for other settings is outdated.

4. **Where sessions run is guarded.** `pods` can always be saved, and so can
   an unchanged choice, so a running installation is never locked out.
   `both` is refused with `409` unless the stored report is green and its
   fingerprint matches the settings being saved. `vms` also needs that
   report to be at most 30 minutes old and the request to carry
   `confirm_vms_only: true`, because no container starts after that. The
   reasons are `VM_READINESS_REQUIRED`, `VM_READINESS_FAILED`,
   `VM_READINESS_OUTDATED`, `VM_READINESS_STALE` and
   `VM_CONFIRMATION_REQUIRED`. `ide_session_runtime_set` and
   `ide_session_settings_set` take the same flag, so MCP and REST follow the
   same rule. On the screen, Both and VMs only stay disabled with the reason
   until the check is green. VMs only runs the check again when the green
   one is 30 minutes old or more. It then asks in a dialog that says all new
   sessions will run in VMs and containers will not start, and when the last
   green check ran.

5. **The screen.** ① Cloud (URL and credential; *connected · project
   <name>*). ② Readiness, which renders whatever checks the report holds,
   each with its fix, a Check button and a copyable request for the
   infrastructure team. ③ Sizes as rows (name, vCPU, memory, flavor picked
   from discovery). ④ Where sessions run (Containers / Both / VMs only).
   Advanced, collapsed, holds the network, volume type, root and workspace
   disks, GPU organizations, the egress allow-list, and overrides for the
   backend address and the gateway URL.

6. **B and C on this contract: one readiness flow.** The checks run in
   this order, each filling only what it manages:

   | Order | Check | Part | Fills |
   |---|---|---|---|
   | 0 | `cloud` | A | `provider.project` |
   | 100 | `image`: this release's guest image active in Glance; when it is missing the check starts the sync and fails with its progress | C | `provider.image`, `provider.sha512` |
   | 200 | `security_group`: Studio's own group created or reconciled | B | `provider.security_group` |
   | 500 | `backend_path` (the cloud API, the probe server, backend → VM on 3003, the backend's address as the VM sees it), then `gateway_path` and `egress_<n>` | B | `backend_ip` |
   | 1000 | `settings` | A | |

   - A check that fails leaves the settings as it found them, so a run
     that stops partway saves only what the passed checks produced. A
     probe may add answers after its own (`gateway_path`, `egress_<n>`)
     and the report's `request`: a plain-English request for the
     infrastructure team, which **Copy request** leads with.
   - The detected backend address is authoritative: it replaces a
     different stored `backend_ip`, and Studio's group follows it at once.
   - A filled value is still Studio's. A security group the settings name
     is Studio's when it is Studio's own group (its name and tags); any
     other is the administrator's and is only checked. An image is
     Studio's when it is a Studio guest image of this repository
     (`cf_studio_artifact`); after an upgrade the backend syncs the new
     release's image and launches move to it once it is pinned. An
     administrator's own image is checked and kept. A launch whose image
     is Studio's and not synced yet is refused with that reason.
   - The probe boots a server, so the run is in the background: the POST
     starts it or answers the running one; the GET says `running`;
     `vm_check` waits up to 90 seconds (MCP calls end at 120) and then
     answers `running: true`, and `result_only` follows it. One run at a
     time per backend replica. If an administrator saves while it runs,
     their settings stay and get only the report, which is then outdated.
   - MCP stays lean: the network check is `vm_check` (no separate tool or
     route), and the image sync is one tool, `vm_image_sync` with
     `action` `status`, `start` or `cancel`, over
     `/studio-kits/v1/session-image-sync`.

This amendment does not handle connecting to a different project while
sessions run in VMs: the runtime choice stays, so stop VM sessions first, as
for a provider change. Nor does a save turn a filled value back into
"Studio manages it": a request that leaves a value out keeps the stored one.

## More Information

### Phases

The shared pieces are built once; the two driver tracks run in parallel.

| Phase | Shared, built once | `openstack` | `kubevirt` | Depends on |
|---|---|---|---|---|
| 1 | The guest image and its pipeline (`containerDisk` by digest); the boot agent; `Booting`, `launch_fault`, readiness over HTTP; credstore for adopted tokens; `ide_session_open`, `ide_session`, `ide_session_stop`; the loader's machine step | The driver on Dev, one flavor; the Glance upload step; the session network and group; the Cinder volume | The driver on Dev, one instancetype; the RBAC and the chart's templates; the claim as a disk; the ingress policy | open question 1 for `openstack`; open questions 6 and 7 for `kubevirt` |
| 2 | The size catalogue, `size` on the launch, `GET /sizes`, `ide_session_sizes`, the per-size and GPU resources, prices per size; Test | flavors per size | instancetypes and preferences per size | 1; ADR-0085's client in place |
| 3 | The GPU image variant, the GPU allowance, GPU-seconds | GPU flavors | a GPU node pool, `permittedHostDevices`, the vendor's operator | 2; open questions 3 and 8 |
| 4 | The pool keeper, enrolment for every launch, the pool tools | Nova volume attach | `addvolume` with `HotplugVolumes` | 1 |
| 5 | Windows, in the shape the owner picks | a Windows image in Glance | the image imported by CDI and cloned per session | 2; open question 2 |

Independent of these, Kata Containers may come to the Kubernetes driver as a
`runtimeClassName`, for Linux-only isolation on a cluster that offers it.

### Open questions

For the owner, about OpenStack:

1. **The OpenStack project for Dev and Test:**
   - its quota: instances, vCPUs, RAM, volumes, gigabytes, ports, with room
     for a pool;
   - the session network and its route to and from each cluster, and the
     backend's source range as the VMs see it;
   - who creates the application credential and keeps the Secret;
   - whether CI has a runner with hardware virtualisation for Packer.

About both:

2. **Windows: what runs in it, how a person reaches it, and its licences.**
   - **An IDE in the browser**: a VS Code server built for Windows, behind
     the same gate on the session port. It keeps one port, the proxy and
     ADR-0080's bridge. Which server's licence allows that is to be checked.
   - **A remote desktop through a gateway** such as Apache Guacamole, which
     runs beside the backend and speaks RDP to the VM. The browser gets a
     desktop through the proxy. The VM then admits the gateway on RDP
     instead of the backend on the session port, and the IDE's bridge
     capabilities are all off.
   - **Licences:** Windows per VM (licence-included images or the
     organization's own), remote desktop access licences beyond
     administration, and any IDE installed in it.
3. **GPU:** which GPU flavors the cloud has, or which GPUs a node pool has
   (whole devices or shares), how many, and who pays for GPU hours: the
   platform, or the organization through its price list.
4. **Is a VM session per person or shared?** Recommended: per person (D12).
5. **Snapshots and backups of workspace volumes and claims**, and when an
   unused one is deleted. Recommended: none by default; a nightly backup
   for those used that day where the infrastructure has a backup service,
   kept for a week; deleted with their workspace.

About KubeVirt:

6. **Can the Dev and Test clusters get a node pool with hardware
   virtualisation**, bare metal or nested?
7. **Who installs and upgrades KubeVirt and CDI** on those clusters, and keeps
   the instancetypes and preferences the sizes name?
8. **Is there a GPU node pool**, and can its GPUs be given to VMs
   (passthrough or vGPU)?

Raised by this record:

9. **Registries for Docker inside a session:** none (recommended to start),
   or a mirror the installation runs.

## Traceability

- **PRD**: [PRD](../prd/constructor-studio.md)
- **DESIGN**: [sessions in virtual machines](../design/vm-sessions.md), [studio-session](../design/studio-session.md), [studio-usage](../design/studio-usage.md)

This decision directly addresses the following requirements or design elements:

* `cpt-studio-fr-ide-session`
* `cpt-studio-nfr-credential-isolation`
* `cpt-studio-nfr-session-bounds`
* `cpt-studio-component-session`
* `cpt-studio-component-session-image`
* `cpt-studio-component-session-drivers`
* `cpt-studio-design-vm-sessions`

Code this record reads, and the code its phases would change:

- The drivers: `studio-backend/src/studio_session/driver.rs`, `k8s.rs`,
  `docker.rs`, `gear.rs`, `config.rs`.
- The service and its runs: `service.rs`, `proxy.rs`, `ready_task.rs`,
  `reap_task.rs`, `metering.rs`.
- The metering port: `studio-backend/crates/studio-kit-ports/src/metering.rs`
  and the costs kit (`kits/org-costs/backend/src/types.rs`).
- The portal's loader: `studio-frontend/src-app/app/mfe/editorLaunchSteps.ts`.
- The chart: `deploy/helm/studio-web/templates/backend/sessions-netpol.yaml`,
  `sessions-rbac.yaml` and `values.yaml` (`backend.sessions`).
- The session image's build: `.github/workflows/studio-delivery.yml`.
- Related records:
  - [ADR-0003](0003-theia-sessions.md)
  - [ADR-0027](0027-a-desktop-session-keeps-the-secrets-on-the-server.md)
  - [ADR-0030](0030-a-shared-session-is-many-people-each-as-themselves.md)
  - [ADR-0080](0080-the-ide-is-a-kit-behind-a-core-port-theia-or-vs-code.md)
  - [ADR-0082](0082-an-agent-outside-studio-asks-the-ide-agent.md)
  - [ADR-0085](0085-an-organization-runs-within-limits-the-platform-sets.md)
  - [ADR-0093](0093-the-ide-is-a-micro-frontend-in-the-portals-document-not-a-frame.md)
  - [ADR-0094](0094-an-outside-client-drives-the-sessions-agent-through-studio.md)
