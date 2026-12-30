#!/usr/bin/env bash
# Run from this directory with packer init . && packer build .
set -euo pipefail
umask 077
: "${BASE_DISK:?local Ubuntu cloud qcow2}" "${BASE_SHA256:?base checksum}" "${SESSION_IMAGE:?local image pinned by digest}"
[[ $BASE_SHA256 =~ ^[a-f0-9]{64}$ && $SESSION_IMAGE =~ ^[a-z0-9./:_-]+@sha256:[a-f0-9]{64}$ ]] || exit 2
[[ $(sha256sum < "$BASE_DISK" | cut -d' ' -f1) == "$BASE_SHA256" ]] || exit 3
out=$(mktemp -d ./session-build.XXXXXXXX)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# The guest finds the image by a fixed local tag, never by its id: an image's
# id depends on the engine's image store (the config digest in the classic
# store, the manifest digest in the containerd one), so the runner's id is
# not the guest's. The archive is saved by that tag, so `docker load` tags
# it; its layer digests, the same in either store, prove it is this image.
local_ref=cf-studio/session:vm
docker image tag "$SESSION_IMAGE" "$local_ref"
docker image save "$local_ref" -o "$work/session.tar"
printf '%s\n' "$local_ref" > "$work/image-ref"
docker image inspect --format '{{range .RootFS.Layers}}{{println .}}{{end}}' "$local_ref" > "$work/image-layers"
[[ -s $work/image-layers ]] || { echo "build.sh: $SESSION_IMAGE has no layers" >&2; exit 4; }
# Opt-in for CI runners short of disk: the archive is all the build needs.
# By id with --force: every tag the image has goes, not the digest name alone.
if [[ ${DROP_SESSION_IMAGE:-} == 1 ]]; then
  docker image rm --force "$(docker image inspect --format '{{.Id}}' "$local_ref")" >/dev/null
fi
# The cloud disk's root holds about 2.4G, far less than the session image's
# layers: grow it before anything is installed. bake.sh loads the image into
# the disk's Docker storage (the OS, ~3.5G, and the loaded layers, ~8-10G for
# the Glasshouse image, with headroom: 24G); the boot volume a cloud creates
# from it (boot_gib, 40 GiB by default) must be at least DISK_SIZE, and
# cloud-init grows the root to it at first boot. virt-resize moves the
# partitions, which breaks the cloud disk's BIOS boot: bootloader.sh installs GRUB for BIOS
# again, last, so the disk boots under BIOS and UEFI alike (CI boots it both
# ways with boot-check.sh, through to a DHCP address, before anything is
# pushed).
qemu-img create -q -f qcow2 "$work/root.qcow2" "${DISK_SIZE:-24G}"
virt-resize --quiet --format qcow2 --output-format qcow2 --expand /dev/sda1 "$BASE_DISK" "$work/root.qcow2"
virt-customize --format qcow2 -a "$work/root.qcow2" \
  --run upgrade.sh \
  --install docker.io,qemu-guest-agent,nftables,cloud-init,e2fsprogs,python3-cryptography,grub-pc-bin \
  --uninstall openssh-server \
  --mkdir /opt/studio \
  --upload "$work/image-ref:/opt/studio/image-ref" \
  --upload "$work/image-layers:/opt/studio/image-layers" \
  --upload boot.sh:/opt/studio/boot.sh \
  --upload enroll.py:/opt/studio/enroll.py \
  --upload studio.service:/etc/systemd/system/studio.service \
  --run-command 'systemctl enable studio.service docker.service' \
  --run-command 'printf "datasource_list: [ ConfigDrive, NoCloud ]\n" > /etc/cloud/cloud.cfg.d/99-studio.cfg' \
  --run bootloader.sh \
  --run-command 'cloud-init clean --logs --machine-id && apt-get clean && rm -f /etc/apt/sources.list /etc/apt/sources.list.d/*' \
  --run machine-id.sh
# The guest must get its machine id at first boot: systemd-networkd derives the
# DHCPv4 client's DUID and IAID from it, and without /etc/machine-id DHCPv4
# fails ("No such file or directory") and the server has no IPv4.
[[ $(guestfish --ro --format=qcow2 -a "$work/root.qcow2" -i filesize /etc/machine-id) == 0 ]] \
  || { echo "build.sh: /etc/machine-id is not an empty file" >&2; exit 4; }
size() { du -h --apparent-size "$1" | cut -f1; }
summary() { printf '%s\n' "$*"; if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then printf -- '- %s\n' "$*" >> "$GITHUB_STEP_SUMMARY"; fi; }
summary "session image archive: $(size "$work/session.tar")"
qemu-img convert -c -f qcow2 -O qcow2 "$work/root.qcow2" "$work/unbaked.qcow2"
summary "guest disk without the session image, compressed: $(size "$work/unbaked.qcow2")"
rm -f "$work/unbaked.qcow2"
# The session image goes into the disk's Docker storage now, not at each
# session's first boot (docs/design/vm-sessions.md §9.2): bake.sh boots the
# disk once, loads it, cleans every trace of that boot and powers off.
bash bake.sh "$work/root.qcow2" "$work/session.tar"
rm -f "$work/session.tar"
# What the first real boot must find: the image loaded, no archive, no
# instance of cloud-init's, an empty machine id, the data sources unchanged.
baked=$(guestfish --ro --format=qcow2 -a "$work/root.qcow2" -i <<'GF'
exists /opt/studio/image-ref
exists /opt/studio/session.tar
exists /var/lib/cloud/instance
filesize /etc/machine-id
cat /etc/cloud/cloud.cfg.d/99-studio.cfg
GF
)
[[ $baked == $'true\nfalse\nfalse\n0\ndatasource_list: [ ConfigDrive, NoCloud ]' ]] \
  || { printf 'build.sh: the baked disk is not as the first boot needs it:\n%s\n' "$baked" >&2; exit 5; }
# Compressed again: the blocks the archive's load and the bake's cleanup
# freed were trimmed, so they are dropped here.
qemu-img convert -c -f qcow2 -O qcow2 "$work/root.qcow2" "$out/session.qcow2"
qemu-img check "$out/session.qcow2"
summary "guest disk with the session image loaded, compressed: $(size "$out/session.qcow2") (virtual ${DISK_SIZE:-24G})"
sha512sum "$out/session.qcow2" > "$out/SHA512SUMS"
docker buildx build --network none --file Containerfile \
  --label "org.opencontainers.image.revision=$(git rev-parse HEAD)" \
  --label "studio.session.image=$SESSION_IMAGE" \
  --label "studio.disk.sha512=$(cut -d' ' -f1 "$out/SHA512SUMS")" \
  --annotation "manifest:org.opencontainers.image.revision=$(git rev-parse HEAD)" \
  --annotation "manifest:studio.session.image=$SESSION_IMAGE" \
  --annotation "manifest:studio.disk.sha512=$(cut -d' ' -f1 "$out/SHA512SUMS")" \
  --output "type=oci,dest=$work/containerdisk.tar" "$out"
mv "$work/containerdisk.tar" "$out/"
summary "containerDisk archive: $(size "$out/containerdisk.tar")"
printf 'Local artifacts in %s\n' "$out"
