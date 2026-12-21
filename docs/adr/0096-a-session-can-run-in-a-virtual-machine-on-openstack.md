---
type: adr
status: proposed
date: 2026-12-21
---

# ADR-0096: A Studio session can run in a virtual machine on OpenStack, through a third session driver

**ID**: `cpt-studio-adr-vm-sessions`

Status: **proposed** (2026-12-21: the owner decided that sessions may run in a virtual machine on OpenStack, through a third session driver, and that Kata Containers and KubeVirt are not that driver; the rest is recommended) · Date: 2026-12-21 · Builds on `cpt-studio-adr-theia-sessions` (ADR-0003: the driver behind one contract), `cpt-studio-adr-a-desktop-session-keeps-the-secrets-on-the-server` (ADR-0027), `cpt-studio-adr-a-shared-session-is-many-people-each-as-themselves` (ADR-0030), `cpt-studio-adr-ide-runtime-port` (ADR-0080: the IDE is a kit behind a core port), `cpt-studio-adr-organization-limits` (ADR-0085), `cpt-studio-adr-the-ide-is-a-micro-frontend-of-the-portal` (ADR-0093) and `cpt-studio-adr-an-outside-client-drives-the-sessions-agent-through-studio` (ADR-0094: one door into a session) · Amends ADR-0003 (a third driver) · Design: [`docs/design/vm-sessions.md`](../design/vm-sessions.md)

Numbered 0096 as the next free number on 2026-12-21; it may be renumbered at merge.

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Decision Drivers](#decision-drivers)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [D1. A third driver, `openstack`, behind the same contract](#d1-a-third-driver-openstack-behind-the-same-contract)
  - [D2. The workspace is a Cinder volume, kept across sessions](#d2-the-workspace-is-a-cinder-volume-kept-across-sessions)
  - [D3. Two image families, built in CI and pinned](#d3-two-image-families-built-in-ci-and-pinned)
  - [D4. Sizes are Nova flavors, and an organization's allowances say who may use which](#d4-sizes-are-nova-flavors-and-an-organizations-allowances-say-who-may-use-which)
  - [D5. Metering counts VM time at the flavor's size](#d5-metering-counts-vm-time-at-the-flavors-size)
  - [D6. Start time: the stages in the loader, and a warm pool per size](#d6-start-time-the-stages-in-the-loader-and-a-warm-pool-per-size)
  - [D7. Network: a tenant network, one port, only from the backend](#d7-network-a-tenant-network-one-port-only-from-the-backend)
  - [D8. Credentials: the cloud's stay on the server, the session's go in user-data](#d8-credentials-the-clouds-stay-on-the-server-the-sessions-go-in-user-data)
  - [D9. A VM session is one person's](#d9-a-vm-session-is-one-persons)
  - [D10. Everything through MCP](#d10-everything-through-mcp)
  - [What this changes in earlier records](#what-this-changes-in-earlier-records)
  - [Consequences](#consequences)
  - [Confirmation](#confirmation)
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

The owner wants sessions that run in a virtual machine on OpenStack, for five
reasons:

1. **Docker inside the session.** A person runs containers in their
   workspace. An unprivileged Pod cannot run a Docker daemon, and a privileged
   one is root on its node.
2. **Isolation of code we do not trust.** A VM is the boundary, not a kernel
   shared with every other Pod on the node.
3. **GPU.**
4. **More resources** than a Pod gets. A Pod is bounded by its node and by the
   namespace quota.
5. **Windows** sessions.

Kata Containers or KubeVirt in the existing cluster (a `runtimeClassName` on
the session Pod, or VM objects in the cluster) would cover 1 and 2 cheaply.
They do not cover Windows on the clusters Studio runs on, and they cover GPU
only with effort (Considered Options).

The question: **how does a session run in a VM on OpenStack without changing
what the portal, the REST surface, the proxy and the reaper already do, and
what does the VM get, keep and expose?**

## Decision Drivers

- **One contract.** ADR-0003 put the runtime behind a driver so that "the
  gear's REST surface and the portal flow do not change". A VM is a third
  runtime, not a second session system.
- **One door into a session** (ADR-0094). The VM publishes one port, the
  gate's, and only the backend reaches it. The browser never reaches a VM.
- **The cloud's secrets stay on the server** (ADR-0027), and **nothing
  personal goes into the session** (ADR-0030 §1). The VM holds no cloud
  credential and no person's token.
- **What runs is pinned.** A VM image is named by an id whose bytes cannot
  change, and it records the session image digest it carries.
- **An organization is held to limits the platform sets** (ADR-0085), and a
  GPU is a separate allowance.
- **Everything through MCP.** An agent can open a session at a size, see how
  far its VM has come and stop it.
- **The repository is public.** Nothing of an installation's cloud (its
  endpoints, project, network or credentials) is in the repository; all of it
  is the deployment's configuration.

## Considered Options

1. **Pods as today, with a privileged Docker daemon beside the IDE.** It
   gives reason 1 at the price of reason 2: a privileged container is root
   on its node, over every other tenant's Pod. **Rejected.**
2. **Docker inside an unprivileged Pod** (a rootless daemon, or a runtime
   such as Sysbox). It gives reason 1 within limits (no nested cgroups on
   many nodes, storage drivers that are slow without privileges). The kernel
   is still shared (reason 2), and reasons 3 to 5 are untouched. Not a
   substitute; it may stay a cheap option for the Kubernetes driver.
3. **Kata Containers** (`runtimeClassName: kata` on the session Pod). Each Pod
   runs in a light VM with its own kernel, so a Docker daemon runs inside and
   untrusted code meets a hypervisor (reasons 1 and 2). The driver change is
   one key. But:
   - the nodes need hardware virtualisation (bare metal, or nested
     virtualisation on VM nodes, which is slow and often not offered);
   - the cluster's administrators must install the runtime and the
     RuntimeClass, which a cluster Studio does not own may refuse;
   - no Windows (Kata runs Linux guests);
   - GPU needs device passthrough into the light VM, with a narrow set of
     supported setups;
   - the size is still bounded by the node and the namespace quota.

   **Not chosen** (owner, 2026-12-21). It stays a later option for Linux-only
   isolation on a cluster that offers it, through the Kubernetes driver.
4. **KubeVirt** (VMs as cluster objects). It runs full VMs, Windows guests
   included, through the cluster's API. But the cluster then has to be a
   hypervisor: an operator with privileged components on every node, and
   hardware virtualisation on the nodes, which VM nodes give only through
   nested virtualisation. A GPU has to be passed through twice, to the node
   and to the guest. The size is bounded by the node. **Not chosen**: on the
   clusters Studio runs on, it brings OpenStack's job into Kubernetes, done
   worse.
5. **A third session driver, `openstack`** *(chosen)*. A Nova server per
   session, a Cinder volume per workspace, a Glance image per release, all in
   an OpenStack project the deployment names. It covers all five reasons. It
   costs a VM's start time (D6), a second image pipeline (D3) and a cloud
   project with its network route (D7).

**Chosen: 5.** It is the only option that gives Windows and full-size GPU
sessions, and it changes nothing above the driver.

## Decision Outcome

### D1. A third driver, `openstack`, behind the same contract

- **Decided** (owner, 2026-12-21): `driver: openstack` in the
  `studio-session` configuration selects a third implementation of
  `SessionDriver`, in `studio_session/openstack.rs`. A deployment runs one
  driver, as today.
- **Unchanged:**
  - `studio-session`'s REST surface, the portal's flow, the IDE proxy, the
    `session.await_ready` run and the `session.reap` run;
  - the session's contract with its image (`STUDIO_*`, the gate and its
    token, `/__studio_session_ready__`) and ADR-0080's IDE runtime port;
  - the `ide_agent_*` tools (ADR-0082, ADR-0094), which reach a VM session
    as they reach a Pod.
- **What a session is in OpenStack:**
  - **A Nova server**, booted from the pinned Glance image (D3) at the
    size's flavor (D4), on the session network (D7), with the workspace's
    Cinder volume mapped at boot (D2). It is named like the Pod,
    `cf-studio-session-<session directory>`.
  - **A Neutron port** the driver creates first, so the session's address is
    known before the server boots. The launch answers
    `SessionAddress::Service { host: <the port's fixed IP>, port: <the IDE
    runtime's port> }`, which the proxy already dials.
  - **Its record is the server.** The tag `cf-studio-session` marks it, and
    its metadata carries the keys a Pod's labels carry (`cf.studio.workspace_id`,
    `cf.studio.tenant_id`, `cf.studio.launch_id`, `cf.studio.ide`,
    `cf.studio.owner`, `cf.studio.limit_org`, and from phase 2
    `cf.studio.size`). Adoption lists the tagged servers and reads them back,
    so the runtime stays the registry.
- **Each call of the trait:**

  | Call | OpenStack |
  |---|---|
  | `image_present` | the pinned Glance image is `active` |
  | `refresh_image` | nothing: an image is published, not pulled (D3) |
  | `launch` | ensure the volume (D2), create the port, create the server; answer the port's address |
  | `is_running` | the server is `BUILD` or `ACTIVE` and not being deleted |
  | `is_reachable` | the gate's readiness path (`/__studio_session_ready__`) answers 204. A Pod's Service routes only once the Pod's readiness probe passes, so a TCP connect is enough there; nothing stands in front of a VM's port, and the splash holds it before the gate does |
  | `destroy` | delete the server and its port; the volume stays (D2) |
  | `list_adoptable` | the servers tagged `cf-studio-session` |
  | `launch_stage` | from the server's state and the port (D6) |

- **No capacity.** Nova's quota refusal, Cinder's and Neutron's are
  `NoCapacity`, answered 503 with the quota named, as a full namespace is
  today. A server that was accepted and then found no host ("no valid host",
  common for GPU flavors) is no capacity too. Today the trait cannot say so
  after `launch` has returned, so it gains `launch_fault(handle)`, defaulting
  to none, and the readiness run reports that sentence instead of "stopped
  before it became ready".
- **No local binds.** Like the Kubernetes driver, it refuses local folder
  sources: the backend has no filesystem in the VM.

### D2. The workspace is a Cinder volume, kept across sessions

- **One volume per session directory** (`LaunchSpec::workspace_dir`: the
  workspace for a shared session, the workspace and the person for a
  one-person one, ADR-0080 §7). It is created on the first launch, at the
  configured size and volume type, named `cf-studio-workspace-<session
  directory>`, and carries the session's workspace, tenant and owner in its
  metadata.
- **Mapped at boot, never deleted with the server.** The server is created
  with the volume in its block device mapping and `delete_on_termination:
  false`. Inside, the boot agent finds it by its serial, formats it on first
  use, grows the filesystem when the volume has grown, and mounts it at
  `/workspace`.
- **One session at a time.** A Cinder volume attaches to one server, as a
  `ReadWriteOnce` claim to one node. The service already admits one live
  session per session directory. A relaunch waits for the volume to be
  `available` again after the previous server is deleted, as the Kubernetes
  driver waits for the previous Pod.
- **How it maps to today's choice:**

  | Kubernetes today | `openstack` |
  |---|---|
  | `emptyDir` (the default) | `openstack_workspace_persistent: false`: `/workspace` on the server's root disk, gone with the server |
  | a per-workspace claim (`k8s_workspace_persistent`) | **the default**: a Cinder volume per session directory |
  | a claim the backend shares (`k8s_workspace_shared_claim`) | none: the backend cannot mount a volume attached to a VM, so artifact-ingest keeps its own clone, as it does with the other two modes |

  Persistent is the default for VMs, unlike Pods. A VM already takes a minute
  to start, and a fresh clone of a large repository on top of every start is
  the larger part of the wait. The volume is also the only state a
  one-person VM keeps.
- **Reclaim.** Nothing deletes a workspace's volume yet, as nothing deletes
  its claim today. Deleting a workspace should delete both. Snapshots and
  backups are open question 5.

### D3. Two image families, built in CI and pinned

- **Linux (phase 1).** One image per edition and release:
  - a distribution's cloud image, pinned by checksum;
  - Docker Engine, **rootful inside the VM**. That is acceptable because the
    VM is the boundary (reason 2): what a person does as root in their VM
    reaches only that VM;
  - the edition's session image (Theia or VS Code, ADR-0080), **pre-pulled by
    digest**;
  - the boot agent, which mounts the volume, starts the session image as a
    container with `/workspace` and the Docker socket, and publishes the
    gate on the session port. The IDE's terminal then has `docker`;
  - cloud-init, no SSH server, no password, no cloud credential.

  The session therefore runs the same image it runs in a Pod. ADR-0080's
  runtimes, the entrypoint, the gate and the bridge do not fork.
- **How it is built.** Packer, in this repository's CI, on a runner with
  hardware virtualisation, in the job after the session image. The output is
  a disk image published as an OCI artifact beside the session images, by
  digest, annotated with the session image digest and the source revision.
  It is rebuilt when the session image changes, and on a schedule for the
  operating system's updates. It is scanned with the same severity gate as
  the session image.
- **Pinned.** A deploy uploads the artifact into the installation's Glance,
  after checking its digest, as a private image with properties naming the
  artifact digest, the session image digest and the revision. Glance does not
  let an image's data change once uploaded, so the configuration pins the
  **Glance image id**, and the id names fixed bytes. The driver refuses an
  image without those properties, and warns when the session image it carries
  is not the configured `image`.
- **Who publishes.** Building is the Studio team's, in this repository's CI,
  as for the session image. Publishing into a cloud is the installation's
  deploy, with the installation's own credential, as for its chart values.
  Nothing of the installation's cloud is in the repository.
- **GPU (phase 3).** A variant of the Linux image with the GPU guest driver
  and the container toolkit, so `docker run --gpus` works. It is a separate
  image, because the driver is large and its licence may restrict where it is
  published.
- **Windows (phase 5).** Open question 2. Whatever runs in it, its image
  cannot be built and published from a public CI (its licence), so it comes
  from a private pipeline into the installation's Glance, pinned the same way.

### D4. Sizes are Nova flavors, and an organization's allowances say who may use which

- **A size** is an entry in a catalogue the deployment configures: an id, a
  label, vCPUs, memory, GPUs, and what it means to the driver. For
  `openstack` that is a Nova flavor, GPU flavors included. For Kubernetes it
  may later be the four `k8s_session_*` numbers. One size is the default.
  Phase 1 has one size, the configured flavor.
- **Set by the platform.** The catalogue is the deployment's (the chart's
  `backend.sessions.sizes`), maintained by the platform's operator, because a
  flavor is a fact of the cloud.
- **Chosen by the person who opens the session**, among the sizes the
  organization may use. A running session keeps its size. Changing it is a
  stop and a new start, and the volume keeps the files.
- **Allowances are ADR-0085 quantities**, set by a platform administrator or
  an account manager as quota-enforcement policies:
  - `studio.sessions.running` (exists): sessions at once;
  - `studio.sessions.running.<size>`: sessions of that size at once. A size
    with no policy of its own is held only by the line above; a policy of 0
    means the size is not offered to that organization;
  - `studio.sessions.gpus.running`: GPUs held at once, **the separate GPU
    allowance**. It is 0 until a platform administrator grants it, so a GPU
    size is offered to nobody by default;
  - beside ADR-0085 §2's session hours and CPU-seconds, GPU-hours.

  Over a limit, the launch answers ADR-0085's 429
  `ORGANIZATION_LIMIT_EXHAUSTED` naming the resource. A cloud with no room
  is D1's 503.
- **REST, from phase 2, additive only:** an optional `size` on
  `POST /studio-session/v1/sessions`, the size on the session's answer, and
  `GET /studio-session/v1/sizes?workspace_id=` with each size, whether the
  caller's organization may use it, and why not. The portal offers a choice
  only when more than one size is allowed.

### D5. Metering counts VM time at the flavor's size

- **The sweep is unchanged** (`metering.rs`): every reaper pass records the
  five-minute windows each running session has completed, keyed by launch and
  window.
- **A VM session's record** carries:
  - `provider: openstack`;
  - the flavor's vCPUs (as millicores) and memory, read from the server: what
    the hypervisor holds for it whether busy or not, as a Pod's requests are;
  - its GPUs, a new field of the metering port's `Runtime` (a minor version
    of `studio-kit-ports`), counted by a new GPU-seconds counter in the costs
    kit;
  - its size's id, so the price list can price a size by the hour. A size's
    hourly price replaces the per-core and per-GiB prices for its records;
    a size without one is priced as a Pod is.
- **Time runs from the server's creation**, as a Pod's runs from its own, to
  the last completed window. As today, the window a session ends in is lost.
- **A pooled VM (D6) is metered to nobody until it is claimed.** From the
  claim on, its windows count from the claim time, which the claim writes to
  the server's metadata. The pool's idle time is the platform's cost, shown
  by the pool's own metric.

### D6. Start time: the stages in the loader, and a warm pool per size

- **A VM is slow to start.** It takes 30 to 90 s to boot, against a few
  seconds for a Pod on a warm node. The readiness run's three-minute attempt
  covers it; a longer start is a retry, as today.
- **The stages** the readiness run reports, for the portal's loader:

  | Stage | VM | Loader step |
  |---|---|---|
  | `scheduling` | Nova is placing the server and wiring its port | Starting the workspace |
  | `attaching_volume` | Nova maps the workspace volume to the server (the launch call created it, on first use) | Attaching the workspace volume |
  | `booting` **(new)** | the guest boots; the boot agent mounts the volume and starts the session container | Starting the machine **(new)** |
  | `starting_editor` | the session port answers, the gate not yet: the workspace is prepared and the IDE starts | Starting the editor |

  The loader puts the new step after the volume's, and shows it only once a
  `booting` stage arrives, so a Pod session never shows it. A portal that
  does not know the stage keeps its previous step (`launchStageOf` answers
  `null`), so deploying the backend first breaks nothing.
- **A warm pool, as an option per size** (phase 4, recommended where start
  time matters):
  - A pool keeper keeps `ready` servers of a size booted from the image,
    with no volume and no session. It runs as a scheduled run beside the
    reaper, and tops up right after each claim. A schedule may keep the pool
    only in working hours.
  - A launch of that size claims a pooled server. It hot-attaches the
    workspace volume, writes the session's metadata and hands the session its
    environment (D8). The expected start is 10 to 25 s, mostly the volume
    attach and the IDE's own start.
  - **A pooled server serves one session and is deleted with it.** It never
    goes back to the pool, so nothing crosses from one session or person to
    the next.
  - **Its cost** is `ready` × the flavor's hourly price for every hour the
    pool is kept, 24 × 7 unless a schedule cuts it. Pooled servers also use
    the OpenStack project's quota, which must leave room for them. A GPU
    size has no pool unless the owner asks for one.

### D7. Network: a tenant network, one port, only from the backend

- **The session network** is an OpenStack tenant network in the
  installation's project. It is routed to the cluster both ways: the backend
  dials the VM's fixed IP, and the VM reaches the backend's gateway address
  (the `gateway_url` a VM session gets is an address on that route, not the
  in-cluster Service name).
- **No floating IP.** A VM has no public address. **The browser never reaches
  a VM**: it goes through `/studio/{id}/` and the backend's proxy, as for a
  Pod, so the gate, the device check and presence work unchanged.
- **One security group**, the session group, and nothing else on the port.
  The project's `default` group is never attached: it admits every member of
  the group, so two sessions would reach each other.
  - **Ingress:** TCP on the session port, from the backend's source range
    only. Nothing else: no SSH, no ICMP. Two VMs on the session network
    therefore cannot reach each other.
  - **Egress, the policy Pods get today** (`templates/backend/sessions-netpol.yaml`
    in the chart): DNS to the subnet's resolvers; the backend's gateway
    address on its API port; and the deployment's list of Git hosts on 443
    and 22 (`backend.sessions.networkPolicy.egressCidrs`). **The same list
    feeds both**, so the two policies match by construction.
  - **One addition, empty by default:** the registries Docker inside a VM
    may pull from (a mirror the installation names). With it empty, a person
    runs the images the VM already has.
  - **Not the metadata service.** No egress rule admits its link-local
    address. cloud-init reads a config drive instead (D8).
- **The group applies at the VM's port**, so it holds for every container a
  person runs inside: Docker's bridge leaves through the same port. The boot
  agent also drops the session port from anything but the backend's range
  inside the VM, as a second wall.
- **"Only the backend" means the backend's source range.** Seen from the
  tenant network, a Pod's traffic usually leaves through its node's address,
  so the group admits the cluster's egress range, and the gate's token is the
  second lock. Where the cluster's network plugin offers an egress gateway
  with a fixed address for the backend, the group admits that address alone
  (recommended).
- **Port security stays on**, so a VM cannot claim another's address.
- The security group and the network are created by the installation's
  operator, from the deployment's values, with the operator's own rights.
  The driver checks them at start and refuses to launch on a group that
  admits more than the session port from the backend's range. Its own
  credential cannot change them.

### D8. Credentials: the cloud's stay on the server, the session's go in user-data

- **The cloud's credential** is an OpenStack application credential:
  - for the sessions project only, with the `member` role, unable to create
    other credentials, and narrowed by access rules to the calls the driver
    makes where the cloud supports them;
  - kept in the deployment's Secret (or credstore), read by the backend as
    environment, as `STUDIO_REGISTRY_TOKEN` is; never in the repository and
    **never in a VM**;
  - rotated by creating a new one, updating the Secret and deleting the old
    one.
- **The session's own tokens** reach the VM through cloud-init user-data
  (phase 1). That is the gate token, the control token and the repository
  tokens of the workspace's sources: the same environment a session Pod gets
  today, with nothing personal in it (ADR-0030 §1).
- **The tokens the backend needs back on adoption** (the gate token and the
  control token) are kept in credstore under the launch. The backend writes
  them at launch, and deletes them on destroy and, for launches no server
  carries any more, in the reaper's pass. Nova keeps user-data, but only
  cloud administrators can read it back, and server metadata is readable by
  every member of the project, so neither is used.
- **What is readable from inside the VM, and why that is acceptable:**

  | What | Where | Read by |
  |---|---|---|
  | The session's environment (the three kinds of token above) | user-data, on the config drive | root in the VM, which is the person (D3), and a container they run with privileges or with the Docker socket. Not an unprivileged container: it has no block device and no route to the metadata service |
  | Identifiers: workspace, tenant, launch, owner, organization, size | server metadata, on the config drive | the same |
  | Any cloud credential | nowhere | nobody |
  | Another VM's data | nowhere: the metadata service answers each server only for itself, and it is closed (D7) | nobody |

  It is acceptable because these are the values the IDE process already holds
  in its environment, which the person's terminal can read today in a Pod
  (same user). Nothing reaches the person that they did not have. What is
  new is that the config drive keeps them for the server's life, which is the
  session's life, and that the cloud's administrators can read user-data, as
  a cluster's administrators can read a Pod's environment.
- **How it is avoided where it matters.** A pooled server (D6) boots before
  its session exists, so user-data cannot carry the session's environment.
  Phase 4 therefore moves it to a **one-time enrolment**:
  - user-data carries only a single-use enrolment token;
  - the backend hands the session's environment to the boot agent over the
    session port, once;
  - the environment lives in the VM's memory, and the config drive holds a
    spent token.

  From phase 4, cold launches enrol the same way. The phase 1 code keeps the
  hand-over in one place, so that the switch stays local.

### D9. A VM session is one person's

- **Recommended:** a session on the `openstack` driver is a one-person
  session, whatever its IDE, with the person in `cf.studio.owner` as ADR-0080
  §7 already does for VS Code. The service sets the owner when the driver
  asks for one-person sessions, as it does when the IDE runtime lacks
  `shared_session`.
- **Why.** ADR-0030 §4 accepts that one person in a shared container can read
  another's processes. With rootful Docker, a person in a VM is root over the
  IDE the others type in, and can change it, not only read it. A size and a
  GPU are also a person's allowance more naturally than a workspace's.
- **The cost** is a VM per person per workspace. Open question 4 asks the
  owner.

### D10. Everything through MCP

- **Today studio-mcp cannot open a session.** `ide_agent_ask` tells the agent
  to "open its IDE once if Studio says there is none". That is a gap whatever
  the driver, and a VM's minute-long start makes it worse. This record adds
  `studio-session` tools:
  - `ide_session_open`: open or reuse the project's session, with an
    optional `size`. It answers the session's state, size and `ready_run_id`,
    never its URL, which carries the gate token;
  - `ide_session`: one session's state, size, driver, stage, and its
    start and last-seen times;
  - `ide_session_stop`;
  - `ide_session_sizes`: the sizes the caller's organization may use in a
    project, and why not the others (one size in phase 1).
- **The stage** is also the readiness run's phase, which `task_run` reads
  with the `ready_run_id`.
- **The warm pool** (phase 4), for platform administrators:
  `ide_session_pools`, `ide_session_pool_set` (`ready` and the schedule per
  size).
- **The allowances** (D4) are ADR-0085's limits. Its screen and
  quota-enforcement's REST set them, but no tool does. This record needs
  `organization_limits` and `organization_limit_set` from the `quotas` kit.

### What this changes in earlier records

Flagged as `docs/agents/domain.md` asks. Each is amended when its phase lands.

- **ADR-0003** names Docker and a Kubernetes successor. A third driver joins
  them, and its decision 2's "one container per (tenant, workspace)" reads
  "one runtime: a container, a Pod or a VM".
- **ADR-0030 §4** (the trust boundary is the workspace, one OS user): it does
  not hold inside a VM with rootful Docker, which is why D9 recommends
  one-person VM sessions.
- **ADR-0080 §1** lists the drivers the core keeps as "Docker, Kubernetes";
  `openstack` joins them in the core, and the IDE kits do not change. A
  Windows session (phase 5) is either a new IDE runtime or a desktop runtime
  that flags no bridge capability.
- **ADR-0085 §2 and §11:** the per-size and GPU resources, and GPU-hours.
- **ADR-0093:** a VM session is reached on the portal's origin through the
  proxy, so it can be mounted like a Pod's. A Windows desktop can only be
  framed.
- **ADR-0094** ("one door into a session") holds: the VM publishes one port.
- **The metering port** (`studio-kit-ports`, `metering::Runtime`) gains
  `gpus`, and the costs kit a GPU-seconds counter and its price
  ([studio-usage](../design/studio-usage.md)).
- **The studio-session design**: the drivers component, the deployment
  topology, and "A host without a runtime still boots", which then also
  covers an unreachable Keystone. The glossary's "Session" row then reads
  "a container, Pod or virtual machine".

### Consequences

- **Good:**
  - A person gets Docker, a kernel of their own, a GPU, more than a node's
    worth of resources and, later, Windows, from the same Open button.
  - Nothing above the driver forks. The proxy, the gate, presence, the reaper,
    metering's sweep and the IDE runtime port serve a VM as they serve a Pod.
  - Untrusted code meets a hypervisor and a security group, not a shared
    kernel and a NetworkPolicy.
  - The workspace survives every stop, by default.
- **Bad:**
  - A cold start is 30 to 90 s, and only a pool that costs money all day
    makes it short.
  - A second image pipeline: a disk image per release, built on a runner
    with hardware virtualisation, uploaded into every installation's Glance.
  - Each installation needs an OpenStack project with a route to and from
    its cluster, an operator to keep it, and quota beside the namespace's.
  - A VM per person costs more than a shared Pod, even idle (the reaper's
    idle stop matters more).
  - The trait grows: a stage, `launch_fault`, and a size on the spec and the
    adopted session.
  - Volumes accumulate until workspace deletion reclaims them.

### Confirmation

- A Docker or Kubernetes deployment behaves as before, and the
  `k8s_session_*` footprint test still passes.
- On Dev with `driver: openstack`:
  - a project's IDE opens from the portal; the loader shows the volume, the
    machine and the editor; the IDE answers through `/studio/{id}/`;
  - `docker run` of an image the VM has works in the IDE's terminal;
  - from inside the VM, the metadata service does not answer, nothing but the
    backend, DNS and the listed hosts is reachable, and another session's VM
    answers on no port;
  - from the cluster, only the session port answers, and only from the
    backend's range;
  - Stop deletes the server and its port and leaves the volume `available`;
    the next open of the same workspace finds its files;
  - a backend restart adopts the session, and the open IDE keeps working;
  - a project at its Nova quota refuses with 503 naming the quota; a flavor
    with no host free fails the readiness run with "no room";
  - the usage records carry `openstack` and the flavor's size.
- Through MCP alone, an agent opens a session, follows its stage, asks its
  agent and stops it.

## More Information

### Phases

| Phase | Delivers | Depends on |
|---|---|---|
| 1 | The `openstack` driver behind configuration, on Dev: one size (one flavor); a volume per session directory; the Linux image built by CI and uploaded to Dev's Glance; user-data with a config drive; the session network and group; the `booting` stage and `launch_fault`; `NoCapacity` from the cloud's quotas; credstore for the adopted tokens; `ide_session_open`, `ide_session`, `ide_session_stop` | open question 1 |
| 2 | Sizes, flavors and allowances: the size catalogue, `size` on the launch, `GET /sizes`, `ide_session_sizes`, the per-size resources, prices per size; Test | 1; ADR-0085's client in place |
| 3 | GPU: GPU flavors, the GPU image variant, the GPU allowance and GPU-seconds | 2; open question 3 |
| 4 | The warm pool: the pool keeper, enrolment over the session port (for cold launches too), the pool tools | 1 |
| 5 | Windows | 2; open question 2 |

Independent of these, Kata Containers may come to the Kubernetes driver as a
`runtimeClassName`, for Linux-only isolation on a cluster that offers it.

### Open questions

For the owner:

1. **The OpenStack project for Dev and Test:**
   - its quota: instances, vCPUs, RAM, volumes, gigabytes, ports, with room
     for a pool;
   - the session network and its route to and from each cluster, and the
     backend's source range as the VMs see it;
   - who creates the application credential and keeps the Secret;
   - whether CI has a runner with hardware virtualisation for Packer, or
     Packer runs inside the project.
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
3. **GPU:** which GPU flavors the cloud has (whole devices or shares), how
   many, and who pays for GPU hours: the platform, or the organization through
   its price list.
4. **Is a VM session per person or shared?** Recommended: per person (D9).
5. **Snapshots and backups of workspace volumes**, and when an unused volume
   is deleted. Recommended: none by default; a nightly backup for volumes
   used that day where the cloud has a backup service, kept for a week;
   volumes deleted with their workspace.

Raised by this record:

6. **Registries for Docker inside a session:** none (recommended to start),
   or a mirror the installation runs.

## Traceability

- **PRD**: [PRD](../prd/constructor-studio.md)
- **DESIGN**: [sessions in virtual machines on OpenStack](../design/vm-sessions.md), [studio-session](../design/studio-session.md), [studio-usage](../design/studio-usage.md)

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
- The chart: `deploy/helm/studio-web/templates/backend/sessions-netpol.yaml`
  and `values.yaml` (`backend.sessions`).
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
