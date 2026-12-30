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
docker image save "$SESSION_IMAGE" -o "$work/session.tar"
docker image inspect --format '{{.Id}}' "$SESSION_IMAGE" > "$work/image-id"
# The cloud disk's root holds about 2.4G, less than the session image's
# archive alone: grow it before anything is installed or uploaded. The guest's
# cloud-init grows the root again to the flavor's disk at first boot, where the
# archive is loaded into Docker. virt-resize moves the partitions, which
# breaks the cloud disk's BIOS boot: bootloader.sh installs GRUB for BIOS
# again, last, so the disk boots under BIOS and UEFI alike (CI boots it both
# ways with boot-check.sh, through to a DHCP address, before anything is
# pushed).
qemu-img create -q -f qcow2 "$work/root.qcow2" "${DISK_SIZE:-16G}"
virt-resize --quiet --format qcow2 --output-format qcow2 --expand /dev/sda1 "$BASE_DISK" "$work/root.qcow2"
virt-customize --format qcow2 -a "$work/root.qcow2" \
  --run upgrade.sh \
  --install docker.io,qemu-guest-agent,nftables,cloud-init,e2fsprogs,python3-cryptography,grub-pc-bin \
  --uninstall openssh-server \
  --mkdir /opt/studio \
  --upload "$work/session.tar:/opt/studio/session.tar" \
  --upload "$work/image-id:/opt/studio/image-id" \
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
qemu-img convert -c -f qcow2 -O qcow2 "$work/root.qcow2" "$out/session.qcow2"
qemu-img check "$out/session.qcow2"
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
printf 'Local artifacts in %s\n' "$out"
