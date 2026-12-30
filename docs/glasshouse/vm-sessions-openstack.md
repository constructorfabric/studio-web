# VM sessions on OpenStack: the operator's checklist

How an installation runs its IDE sessions as OpenStack servers with the
`vm-sessions` kit (ADR-0096, [`../design/vm-sessions.md`](../design/vm-sessions.md)).
This applies **only to an installation inside an organization's own
infrastructure**, where Studio's backend can reach the OpenStack project's
network.

**The dev and test stands do not use this.** They run sessions in Kubernetes
(the Pod driver) and keep doing so:

- the delivery workflow builds the Glasshouse guest image on every push to
  `main` and of a `v*` tag, and the studio edition's only when a
  `Build and publish` dispatch asks for it (`session_vm_images`); no dev or
  test deploy uses either;
- the dev and test values and the default session driver do not change;
- publishing into Glance is a step for this installation's operator, run by
  hand (or from an explicit dispatch of the operator's own); it is not part
  of any dev or test deploy.

Every name below in angle brackets is a placeholder: the real values belong
in the installation's own notes and secrets, never in this repository.

## 1. An application credential for the service user

Studio authenticates to OpenStack only with a Keystone **application
credential**: never a password. It is bound to one user and one project, so
the kit's settings need no user name, password or domains.

1. Sign in as the installation's service user (`<service-user>` in
   `<user-domain>`), scoped to the project (`<project>` in
   `<project-domain>`).
2. Create the credential, with no roles beyond the ones the service user
   holds in the project and no expiry shorter than the rotation you plan:

   ```bash
   openstack application credential create studio-vm-sessions \
     --description "Studio VM sessions" -f value -c id -c secret
   ```

3. The secret is shown once. Put the id and the secret straight into the
   installation's secret store; do not paste them into a ticket, a chat or a
   file in a checkout.
4. Note the project's id (`openstack project show <project> -f value -c id`):
   the kit's settings take it.

The same credential serves the publish script below and the backend.

## 2. Build the guest image

The guest image is the edition's session image baked into an Ubuntu LTS cloud
disk (§9 of the design), shipped as a `containerDisk` OCI image. The session
image is already loaded into the guest's Docker at build time: a session's
first boot runs no `docker load` (on a real cloud that load of the ~8 GB
archive took longer than the 15 minutes a session start waited). The disk is
24 GiB virtual, so keep `boot_gib` at 24 or more (40 by default).

For the Glasshouse edition there is usually nothing to do: every push to
`main` and every `v*` tag publishes
`ghcr.io/constructorfabric/studio-web/cf-studio-session-vm-glasshouse:sha-<commit>`.
Build it by hand for a commit that lacks one (a run cancelled by a newer
push) and for the studio edition:

1. Run the **Studio Delivery** workflow with `operation: Build and publish`,
   the `source_ref` to release, and `session_vm_images` set to the edition the
   installation runs (`studio`, `glasshouse` or both). Asking for
   `glasshouse` builds the Glasshouse session image in the same run.
2. When it finishes, the job **Build VM session guest image** prints in its
   summary the containerDisk by digest,
   `<registry>/<repo>/cf-studio-session-vm[-<edition>]@sha256:<digest>`, the
   session image it holds and the disk's SHA-512, and scans it with the
   session image's severity gate. The job first bakes the session image
   into the disk (`kits/vm-sessions/image/bake.sh`: one boot that loads it
   and cleans every trace of that boot) and reports the disk's size without
   and with it. Before pushing, it boots the disk in QEMU under BIOS and
   under UEFI and waits for the guest to report on the serial console the
   IPv4 it took by DHCP and that Docker holds the session image
   (`kits/vm-sessions/image/boot-check.sh`): a guest image that does not
   boot to an address with its session image under both is never
   published.

The base disk is pinned in `kits/vm-sessions/image/base-image.env`; a newer
Ubuntu release is a reviewed change of that file. The guest has no network
to update from, so a security fix means a rebuild and a new publish.

## 3. Publish it into Glance

**The backend does this itself.** With the cloud connected and no `image`
set in the kit's settings, the backend publishes the guest image of its own
release into the project's Glance, verifies Glance's SHA-512 against the
build's, pins it for launches and prunes releases older than the previous
two that no server boots from (`docs/design/vm-sessions.md` §9.3). It needs:

- the containerDisk of this release in a registry it can find. **Set the
  chart value `backend.vmSessions.guestImageRepository`** to the repository
  the guest images are published under, and the backend adds
  `/cf-studio-session-vm[-<edition>]:sha-<its own commit>`, so each upgrade
  moves the guest image with it and nobody pins an address:

  ```yaml
  backend:
    vmSessions:
      # ghcr.io directly (public, anonymous pulls) ...
      guestImageRepository: ghcr.io/constructorfabric/studio-web
      # ... or the installation's pull-through proxy of ghcr.io, e.g.
      # guestImageRepository: <registry>/<proxy-project>/constructorfabric/studio-web
  ```

  This is the setting to use when the session image comes from a mirror
  that does not hold the guest images. Unset, the backend looks beside the
  session image (its registry, path and tag); `backend.vmSessions.guestImage`
  pins one exact reference instead, which an upgrade does not move;
- the registry reachable from the backend, anonymously or with a pull
  credential in the appSecrets key `vm_guest_registry_auth`
  (`<user>:<token>`);
- the cloud's image API reachable from the backend (the same identity
  endpoint and application credential as the sessions).

### Clouds whose Glance refuses uploads

Some clouds' Glance policy keeps `upload_image` from the project's roles
(even `project_admin`): `PUT /v2/images/{id}/file` answers 403 *You are not
authorized to complete upload_image action*, which a client streaming
gigabytes sees as a connection reset mid-upload. Cinder's upload of a volume
to an image (`openstack image create --volume`) still works there, so the
backend takes that way instead: it writes the disk onto a temporary volume
from a one-shot helper VM in the session network, has Cinder upload the
volume to Glance as a qcow2 image (raw where the cloud refuses qcow2), and
deletes the helper, its port, its
temporary security group and the volume afterwards
(`docs/design/vm-sessions.md` §9.3). By default (`auto`) the backend tests
an upload with one byte and switches by itself; the chart value
`backend.vmSessions.guestImageImport` forces `direct` or `volume`. This way
needs:

- Cinder's upload-to-image for the project (`os-volume_upload_image`), and
  quota for one more small server, a port and two volumes (the helper's
  root and the image's, the guest disk's virtual size rounded up);
- outbound access from the session network to the registry (a router with
  SNAT is enough; the helper gets its own group that opens egress for it
  alone), and a registry the VM can pull from anonymously or through a
  token service: the helper runs the anonymous token flow itself, or gets
  the short-lived token the backend's pull minted, never the pull
  credential;
- a public Debian or Ubuntu cloud image to boot the helper from, and the
  session network chosen (Advanced, or discovery);
- an image store that hashes (`os_hash_value`): a Glance backed by Cinder
  itself records none, and the import refuses.

The image Glance then holds is Cinder's qcow2 of the volume: the zeroed
space is left out, so it is a few GiB rather than the volume's full size,
and each boot volume copies only that. Its SHA-512 (what `provider.sha512`
records and launches check) is the one Glance computed, not the build's
qcow2 SHA-512: the helper checked the build's before writing, and the image
keeps it as `cf_studio_disk_sha512`, beside `cf_studio_raw_sha512`, the
helper's hash of the volume it wrote. Where the cloud refuses a qcow2
upload, the import retries once as raw (the image is then the volume's full
size, and its hash must be the helper's).

An installation whose image an older release imported as raw keeps it until
the next release replaces it. To replace it now, delete that image in Glance
and press **Check**: the sync imports it again, as qcow2.

Booting from a large image is slow wherever Cinder copies it from Glance
for each volume. Optionally, ask the infrastructure team to enable Cinder's
image-volume cache (`image_volume_cache_enabled` on the volume backend):
every later boot volume of the same image is then a fast clone. **Copy
request** includes this as an optional line.

A VM session waits for that copy: its start may take five minutes plus a
minute per 2 GiB of the guest image (at most 30; 17 minutes for the
24 GiB Glasshouse guest image) before it fails, and the loader says *Creating the virtual
machine's disk from the guest image*, then *Starting the virtual machine*,
then *Starting the editor*. Nova has its own limit on waiting for a boot
volume (`block_device_allocate_retries`, 180 s by default): a cloud that
keeps it and copies more slowly fails the server with that fault, which
the image-volume cache or a larger Nova setting fixes.

The readiness check (**Check** on the Virtual machines screen, `vm_check`)
starts it when this release's image is missing and records the image and
its checksum once it is in place; its `image` line shows the progress
meanwhile. The MCP tool `vm_image_sync` (`action`: `status`, `start`,
`cancel`) and REST `/studio-kits/v1/session-image-sync` follow or drive the
sync directly. After an upgrade the backend syncs the new release's image by
itself and launches move to it once it is in place.

### Fallback: the script

Where the backend cannot reach the registry or Glance, publish by hand (or
with the `vm-image-glance` workflow), from a machine that reaches the
project's identity endpoint and the registry, with Docker logged in to the
registry, and set the printed id and SHA-512 as the kit's `image` and
`sha512`:

```bash
export OS_AUTH_URL=<identity-endpoint>/v3
export OS_REGION_NAME=<region>            # where the cloud has several
export OS_APPLICATION_CREDENTIAL_ID=<from the secret store>
read -rs OS_APPLICATION_CREDENTIAL_SECRET && export OS_APPLICATION_CREDENTIAL_SECRET

scripts/openstack/publish-session-image.sh \
  <registry>/<repo>/cf-studio-session-vm-<edition>@sha256:<digest>
```

The script (`scripts/openstack/publish-session-image.sh --help`):

- pulls the containerDisk by digest and checks the disk against the SHA-512
  the build recorded;
- uploads it as a **private** image (`qcow2`, `bare`) with the properties
  `cf_studio_artifact`, `cf_studio_session_image`, `cf_studio_revision`,
  `hw_qemu_guest_agent=yes`, `hw_disk_bus=virtio`, `hw_vif_model=virtio`,
  and the firmware hints `hw_firmware_type=uefi`, `hw_machine_type=q35`
  (see "Firmware" below);
- waits for it to be active and compares Glance's `os_hash_value` with the
  SHA-512, and deletes the new image when it does not match;
- on a rerun with the same reference, reuses the active image of that
  containerDisk once its hash checks out, and uploads nothing (it sets the
  firmware hints on it where an older run left them out);
- prints the **image id** and the **SHA-512**: the kit's `image` and `sha512`.

It reads the credential from the environment only and prints no secret. With
no `openstack` CLI on the path it installs a pinned `python-openstackclient`
into a temporary virtualenv.

Old images: `--prune` lists this repository's images of releases older than
the previous two that no server boots from, and deletes nothing; `--prune
--apply` deletes them. `--prune-only` (with the repository, no upload) does
the same and keeps the newest three releases. A server that booted from a volume holds its own copy,
so it does not keep an image alive.

### Firmware

Studio's guest image must boot with **UEFI** on a q35 machine:
`hw_firmware_type=uefi`, `hw_machine_type=q35` on the Glance image. Studio
and the script set both on every image they publish, and on an image of
theirs an older release published without them. With a cloud's default BIOS
firmware an older build's disk went ACTIVE in seconds with an empty console
log; current builds boot under BIOS as well (CI checks both), but the hints
stay. An image you publish yourself and name under Advanced needs them too:

```sh
openstack image set --property hw_firmware_type=uefi \
  --property hw_machine_type=q35 <image-id>
```

Without `hw_firmware_type` the readiness check `image` passes with a warning
that says so. A server whose console log stays empty for minutes after it
goes ACTIVE is the sign of a firmware the disk does not boot with; a
console log with `Failed to configure DHCPv4 client` and no IPv4 is an
older build without `/etc/machine-id` (rebuild and publish a current one).

## 4. The kit's settings

### From Studio (ADR-0096 amendment 2026-12-29)

A platform administrator can do all of this on **Platform → Virtual
machines**, or through MCP:

1. **Cloud.** Enter the identity URL and the application credential from
   step 1, then press **Connect** (`vm_connect`). Studio signs in, reads the
   project, and picks the network if the project has only one. It picks a
   volume type too: a type with no quota left is not offered, and of the
   rest Studio takes the only one, else the cloud's default type, else one
   named like `standard`, else the first by name. It also proposes sizes
   from the flavors. The screen then shows *connected · project
   &lt;name&gt;*. `vm_discover` lists what the project offers.
2. **Readiness.** Press **Check** (`vm_check`). In order: the cloud
   sign-in, the volume type (`volume_type`: it must have quota left for a
   root volume; unset, Studio picks one as Connect does and records it, and
   a type with no quota fails as *volume type X has no quota* rather than
   as Nova's error), this release's guest image in Glance (synced when missing), the
   Studio-managed security group, and the network paths a short-lived probe
   VM tests (backend → VM on 3003, VM → Studio's gateway, each egress
   entry), then, on this edition, **closed egress** (`closed_egress`: the
   session API listener is on, `egress_allow` is set, `gateway_url` lies
   inside it, and the session security group lets out nothing more; it
   names the rule that does, typically Neutron's default open egress rule,
   and gives an example `egress_allow` from the subnet's DNS servers and
   `gateway_url`), then whether every value a launch needs is set. The probe boots
   from the smallest Ubuntu, Debian or other cloud-init image the project
   has, and from the Studio guest image only when there is none. It waits
   five minutes plus a minute per 2 GiB of the image it boots (at most 30),
   since Cinder copies the image onto the boot volume; the screen follows
   it and shows where the probe is (its boot volume being made from the
   image, the VM booting, the wait on 3003). `vm_check` waits 90 seconds,
   then call it again with `result_only`; `vm_setup_status` shows `phase`.
   Each check comes back with a fix when it fails.
   **A slow boot is a warning.** If the probe is still building when its
   wait ends, `backend_path` says *the probe VM did not finish booting
   within &lt;n&gt; min (boot volume from a &lt;size&gt; GiB image)* as a
   warning (amber), the paths after it are *not tested*, and there is
   nothing to ask the infrastructure team for: it is the cloud's pace, not
   the network. A warning does not block Both or VMs only; sessions then
   just take longer to start. Run the check again later to test the paths.
   Only a probe that is up and still does not answer on 3003 fails with the
   route to request. **Copy request** puts the network check's request and the
   other failing checks into a text you can send to the infrastructure
   team. The guest image (with its checksum), the security group and the
   backend address are values Studio manages, and passed checks fill them
   in; the gateway URL comes from the chart (§13.6 of the design). Until
   they are known, only VM launches are refused, and the refusal names what
   is missing.
3. **Sizes.** Edit the sizes as rows: a name, and a flavor picked from the
   list, which fills in vCPUs and memory.
4. **Where sessions run.** Containers, Both, or VMs only. Both and VMs only
   unlock once the check has no failure (warnings, such as a slow probe
   boot, do not count). VMs only also needs a check that is less
   than 30 minutes old, and an explicit confirmation, because containers no
   longer start after that (`confirm_vms_only: true` on
   `ide_session_runtime_set`).

The network, the volume type, the disks, GPU organizations and the egress
allow-list are under **Advanced**. The table below lists every setting for
an installation that sets them by hand (`ide_session_settings_set`). It
also covers what a save keeps: a value Studio derives that the request
leaves out keeps its stored value.

### By hand

A platform administrator can also set the values on the same screen or with
the MCP tool `ide_session_settings_set`, together with the application
credential's id and secret. If a later change omits the credential, the
stored one is kept.

| Setting | Value |
|---|---|
| `provider.driver` | `openstack` |
| `provider.auth_url` | `<identity-endpoint>/v3` |
| `provider.project` | the project's id from step 1 |
| `provider.network` | the id of the network the sessions get their address on (`<session-network>`); it must route to and from the backend |
| `provider.security_group` | unset: Studio creates and keeps its own group (the check records its id); set only to use a group of your own that lets in the backend's address (`backend_ip`/32) on the session's port, which the driver checks before each launch and never changes |
| `provider.image`, `provider.sha512` | unset: Studio publishes and pins this release's image (step 3); set only to pin an image by hand, the id and the SHA-512 the publish script printed |
| `provider.boot_gib` | the root volume's size, 10–2048 GiB (default 40) |
| `provider.volume_type` | a Cinder type the project **has quota for**; unset, Connect and the check pick one with quota left, so the probe and the launches always name a type |
| `backend_ip` | unset: the check detects it; else the backend's private address, as the sessions reach it; the backend's traffic to the session network must leave from it (a fixed source address). A check that detects another address records that one |
| `backend_cidr` | optional, yours alone: a private IPv4 network, at most a /16 (`10.0.30.0/23`), that the session group (and the guest's firewall) admits on 3003 instead of `backend_ip`/32. For a backend whose source address moves: on Kubernetes the nodes SNAT a Pod's traffic to their own address, so the address changes when the backend Pod moves to another node. When the check sees the address change, `backend_path` says so and suggests a value (the subnet Neutron shows the address in, else its /23); Studio never sets it. A save that leaves it out keeps it; `""` clears it |
| `gateway_url` | the backend's session API (port 8091) as a VM reaches it, on a stable address an internal load balancer or a NodePort gives it: `http://<session-api-address>:8091/cf`. Every Studio URL of the session's environment moves onto it. Required where session egress is closed; there an IPv4 address that is `backend_ip` or in a TCP entry of `egress_allow` ([vm-sessions §13.6](../design/vm-sessions.md#136-how-a-vm-session-reaches-studio)) |
| `sizes.<id>.flavor` | a flavor per size |
| `workspace_gib` | each session's workspace volume |
| `runtime` | where sessions run: `pods` (default: the VM settings are kept but unused), `vms`, or `both` (the person opening a session picks a Pod or a VM size). Set it to `both` for the verification (§5), so a VM size can be picked while Pods go on; once the VMs verify, keep `both` or set `vms`. It applies at the next launch, no restart. Running sessions stay where they started ([vm-sessions §15.1](../design/vm-sessions.md#151-where-sessions-run-adr-0096-amendment-2026-12-28)) |
| `egress_allow` | where the edition closes session egress (Glasshouse, #1224): the destinations a session may reach beside the backend, e.g. `[{"cidr": "<dns-resolver>/32", "protocol": "udp", "ports": [53]}, {"cidr": "<git-host>/32", "ports": [443]}, {"cidr": "<model-proxy>/32", "ports": [443]}]`. Leave it out to keep egress open |

Points that catch an installation out:

- **Flavors without a local disk.** Servers always boot from a volume Nova
  creates from the image (`boot_gib`), deleted with the server, so a flavor
  with a 0 GB disk is fine.
- **The volume type.** The cloud's default type often has no quota in the
  project (0 GB), and Nova then refuses the root volume
  (`VolumeSizeExceedsAvailableQuota ... gigabytes_default`). Connect and
  the check therefore never leave `volume_type` to the cloud when a type
  with quota exists, and a type set by hand that has no quota left fails
  the `volume_type` check. It is used for the root and the workspace
  volumes.
- **The backend's address moves.** On Kubernetes the VM sees the backend
  connect from its node's address (SNAT), which changes when the backend
  Pod is rescheduled, for example by a deploy. A session group that admits
  one address then drops the backend's connections. Ask for one fixed
  source address (SNAT or an egress gateway), or set `backend_cidr` to the
  nodes' network as the check suggests.
- **No floating IPs.** The backend reaches each server at its fixed address
  on the session network; nothing is exposed and the project needs no
  floating IP quota.
- **Domains.** None to configure: the application credential carries its
  user and project.
- **Closed egress.** Where the edition guarantees it (Glasshouse), a session
  starts only if the security group lets out nothing beyond `egress_allow`
  and the backend's address. Neutron gives a new group "allow all" egress
  rules for IPv4 and IPv6: delete both, then add one egress rule per entry
  (its network, protocol and each port). Name addresses: neither the group nor
  the guest's firewall matches a host name, so a Git host or a model proxy
  behind a changing address needs a fixed one or a proxy on the session
  network. The guest applies the same list with nftables. The list refuses
  `0.0.0.0/0`, entries without ports and the metadata range.

## 5. Verify

1. `ide_session_settings` shows the settings and `credential_set: true`.
2. Glance: `openstack image show <image-id> -f json` gives `status`
   `active`, `visibility` `private`, and `os_hash_algo` `sha512` with
   `os_hash_value` the printed SHA-512. python-openstackclient 7.x puts those
   two hash fields under `properties`, beside `cf_studio_artifact`; asking
   for them as columns (`-c os_hash_algo`) fails there.
3. With `runtime` set to `both`, start a session in a project of the
   installation and pick a VM size. In the project a server
   `cf-studio-…` and its root volume appear, of the configured type; the
   session reaches **ready** (the backend gets `204` from the VM's
   `/__studio_session_ready__`).
4. Stop the session: the server and its root volume go; the workspace volume
   stays for the next start.
5. If a launch fails, the session's stage says which step: an image check
   (wrong `sha512` or an inactive image), the security group check, or the
   cloud's refusal (quota of the volume type, flavor, network).
6. Where egress is closed: a session that answers 503 "IDE sessions are off"
   means the group lets out more than `egress_allow` (often Neutron's default
   egress rules are still there) or could not be read. Inside a running
   session, `curl https://example.com` fails and the listed destinations
   answer.

## When a new release comes

With the image left to Studio, the backend syncs the new release's image by
itself and records the pin (`provider.image`, `provider.sha512`, and
`last_good_image` with its release) in the settings when the sync ends,
whether or not a check ran. A backend restart
(each deploy) finds that image again: it boots it at once, and the sync
takes the image already active in Glance with the build's SHA-512 instead
of downloading it again. An upload a restart cut short is deleted before
the next one starts. `vm_image_sync` shows the sync from the moment the
backend starts.

### Nightly promotions

An installation redeployed from `main` every night gets a new release, and
so a new guest image, each time. Sessions do not wait for it: until the new
image is synced (several GB), or when that commit's image was never built
or its sync failed, launches boot the last good image, the last one Studio
synced and verified. The readiness check `image` says so as a warning,
which blocks neither `both` nor `vms`:

- `syncing sha-<new> (…) into Glance, …; launches use sha-<previous>'s image (<id>)`;
- `sha-<new>'s guest image is not published; launches use sha-<previous>'s image (<id>)`:
  run the delivery workflow's `session_vm_images` for that commit, or
  choose an image (below);
- `the last sync of sha-<new> failed (…); …; launches use …`: the sync's
  error is in `vm_image_sync`.

It fails only when no image can boot at all (a new cloud whose first sync
has not finished). Pruning never deletes the last good image or a chosen
one.

### Choosing an image

On the Virtual machines screen, **Guest image** lists this repository's
guest images in the project's Glance (release, date, size, format, status;
the one in use, the chosen one, this version's and the last good one
marked) and your own image if the settings name one. *Follow this Studio
version* is the default. *Use a chosen image* and **Use** on a row pin that
image: every new session boots it whatever the release, until you follow
the release again. Studio checks it first: active, with a SHA-512, and for
a Studio image the SHA-512 its build records, where the registry still has
it. The release's image keeps syncing in the background; the check `image`
says which image is chosen and when this version's is available. Running
sessions keep the image they started on. An agent does the same with
`vm_images` and `vm_image_choose` (`mode: pinned`, `image_id`), or REST
`GET /studio-kits/v1/session-images` and
`PUT /studio-kits/v1/session-images/choice`.

### By hand

Build (step 2) with the release's `source_ref`, publish (step 3), put the new
`image` and `sha512` into the settings (step 4), then prune with `--prune`
and, after reading the list, `--prune --apply`. Rerunning with the same
reference uploads nothing: the active image of that containerDisk is reused
once its hash checks out. To prune with no release at hand, give the
repository and `--prune-only` (then `--prune-only --apply`): the newest
three releases are kept. Retention counts releases (containerDisk digests),
not images, and touches only images whose `cf_studio_artifact` is in the
repository given; if Nova cannot say which servers boot from an image,
pruning stops.
