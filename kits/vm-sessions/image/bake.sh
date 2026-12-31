#!/usr/bin/env bash
# Load the session image into the guest disk's Docker storage, once, at build
# time, so no session ever runs `docker load` (docs/design/vm-sessions.md
# §9.2). On a real cloud the first boot's load of the ~8 GB archive, over a
# network block volume on 4 vCPUs, took longer than the 15 minutes a session
# start waits: every first session timed out on "Starting the virtual machine".
#
#   bake.sh <root.qcow2> <session.tar>
#
# Run by build.sh on the disk it has just customised (written in place, not on
# an overlay). QEMU boots the disk under UEFI (q35, OVMF), with KVM where
# /dev/kvm is open to this user, and with two extra read-only drives:
#   - the session image's archive (`docker image save`), as a raw virtio disk
#     with the serial studio-session-tar: the guest reads it from the device,
#     so the archive is never written onto the root filesystem and the disk
#     never holds it beside the loaded layers;
#   - a NoCloud seed, whose user-data writes the bake script into /run (tmpfs)
#     and starts it as a transient unit ordered after cloud-final, so it runs
#     once cloud-init has written everything it writes for an instance.
# The script in the guest, in order: `docker load` from the archive's device;
# `docker image inspect` of the tag in /opt/studio/image-ref, whose layer
# digests must equal /opt/studio/image-layers; removes
# /opt/studio/session.tar (absent: the build never uploads it); stops Docker;
# `cloud-init clean --logs`; leaves an empty /etc/machine-id, as machine-id.sh
# does; clears /var/lib/cloud, the DHCP leases, the journal, the logs written
# during this boot, the random seed and what cloud-init rendered for the
# bake's seed (netplan, SSH host keys); `fstrim -av`; prints
#   STUDIO-BAKE-DONE <image id>
# to the serial console and powers off. The seed's user-data creates no user,
# keeps the hostname and writes no APT sources (the build removed them); the
# first real boot on a cloud then finds no
# instance and runs cloud-init as a new instance, from its own ConfigDrive or
# NoCloud data. The network is QEMU's user network with restrict=on: DHCP
# answers, nothing is reachable.
#
# Fails on a STUDIO-BAKE-FAILED line, on QEMU exiting without the marker, or
# when the marker and QEMU's exit take longer than BAKE_TIMEOUT seconds
# (default 1200). Needs qemu-system-x86, ovmf, cloud-localds
# (cloud-image-utils) or genisoimage.
set -euo pipefail
die() { printf 'bake: %s\n' "$*" >&2; exit 2; }
disk=${1:-} tar=${2:-}
[[ -n $disk && -f $disk && -n $tar && -f $tar ]] || die "usage: $0 <root.qcow2> <session.tar>"
timeout=${BAKE_TIMEOUT:-1200}
[[ $timeout =~ ^[1-9][0-9]*$ ]] || die "BAKE_TIMEOUT is not a number of seconds"
accel=tcg cpu=max
if [[ -r /dev/kvm && -w /dev/kvm ]]; then accel=kvm cpu=host; fi
[[ $accel == kvm ]] || printf 'bake: no KVM: QEMU emulates the CPU and the load is many times slower; raise BAKE_TIMEOUT\n' >&2
smp=$(nproc); (( smp > 4 )) && smp=4
work=$(mktemp -d)
pid=""
stop() { if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; pid=""; fi; }
trap 'stop; rm -rf -- "$work"' EXIT

code=""
for f in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_CODE.fd; do
  if [[ -f $f && -f ${f/CODE/VARS} ]]; then code=$f; break; fi
done
[[ -n $code ]] || die "no OVMF firmware: install ovmf"
cp "${code/CODE/VARS}" "$work/vars.fd"

printf 'instance-id: studio-bake\n' > "$work/meta-data"
cat > "$work/network-config" <<'NET'
version: 2
ethernets:
  nic:
    match:
      driver: virtio_net
    dhcp4: true
NET
# The guest script. Quoted heredoc: nothing in it is expanded here.
cat > "$work/bake-guest.sh" <<'GUEST'
#!/bin/bash
set -euo pipefail
say() { printf '%s\n' "$*" > /dev/ttyS0; }
trap 'say "STUDIO-BAKE-FAILED at line $LINENO"; systemctl poweroff --no-block' ERR
booted=$(( $(date +%s) - $(cut -d. -f1 /proc/uptime) ))
# An ordering cycle makes systemd drop a job at random (studio.service once
# cycled with cloud-final): a disk whose units cycle fails here.
cycle=$(journalctl -b -o cat | grep 'ordering cycle' || true)
if [[ -n $cycle ]]; then say "STUDIO-BAKE ${cycle%%$'\n'*}"; false; fi
# From here on the journal is kept in /run only: nothing this boot logs
# reaches /var/log/journal.
journalctl --relinquish-var
systemctl stop studio.service apt-daily.timer apt-daily-upgrade.timer 2>/dev/null || true
dev=/dev/disk/by-id/virtio-studio-session-tar
for _ in {1..30}; do
  [[ -b $dev ]] && break
  dev=$(lsblk -dnpo NAME,SERIAL | awk '$2 == "studio-session-tar" { print $1 }')
  [[ -b $dev ]] && break
  sleep 1
done
[[ -b $dev ]]
read -r image < /opt/studio/image-ref
systemctl start docker.service
say "STUDIO-BAKE loading $image from $dev"
start=$SECONDS
docker load -i "$dev"
docker image inspect "$image" > /dev/null || { say "STUDIO-BAKE the archive loaded, but Docker has no $image: $(docker image ls --format '{{.Repository}}:{{.Tag}} {{.ID}}' | tr '\n' ' ')"; false; }
loaded=$(docker image inspect --format '{{range .RootFS.Layers}}{{println .}}{{end}}' "$image")
[[ $loaded == "$(< /opt/studio/image-layers)" ]] || { say "STUDIO-BAKE $image loaded with other layers than the build saved"; false; }
say "STUDIO-BAKE loaded in $((SECONDS - start))s: $(docker image inspect --format '{{.Size}}' "$image") bytes"
rm -f /opt/studio/session.tar
systemctl stop docker.service docker.socket containerd.service
# Per-engine identity, regenerated by the next start.
rm -f /var/lib/docker/engine-id
cloud-init clean --logs
# As machine-id.sh: an empty file, so systemd writes the instance's own id.
rm -f /etc/machine-id
: > /etc/machine-id
chmod 0444 /etc/machine-id
if [[ -d /var/lib/dbus ]]; then
  rm -f /var/lib/dbus/machine-id
  ln -s /etc/machine-id /var/lib/dbus/machine-id
fi
# The seed's traces: the network cloud-init rendered for it (the first real
# boot renders its own), host keys, its state and leases. The random seed is
# saved by its unit's stop, so stop it before deleting the file; likewise the
# utmp unit writes wtmp's shutdown record.
systemctl stop systemd-random-seed.service systemd-update-utmp.service rsyslog.service syslog.socket 2>/dev/null || true
rm -rf /var/lib/cloud/* /etc/netplan/50-cloud-init.yaml /etc/ssh/ssh_host_*
rm -f /var/lib/dhcp/*.leases /var/lib/systemd/random-seed /var/lib/systemd/credential.secret
find /var/log/journal -mindepth 1 -delete 2>/dev/null || true
find /var/log -type f -newermt "@$booted" -exec truncate -s 0 {} +
sync
# Without discard on the drive the freed blocks keep their old bytes and the
# compressed disk keeps them too: a size issue, not a broken disk.
fstrim -av || say "STUDIO-BAKE fstrim exited $?"
say "STUDIO-BAKE-DONE $image"
systemctl poweroff --no-block
GUEST
{
  cat <<'UD'
#cloud-config
preserve_hostname: true
users: []
apt:
  preserve_sources_list: true
write_files:
  - path: /run/studio-bake.sh
    permissions: '0700'
    encoding: b64
UD
  printf '    content: %s\n' "$(base64 -w0 < "$work/bake-guest.sh")"
  cat <<'UD'
runcmd:
  - [systemd-run, --no-block, --unit=studio-bake, --property=After=cloud-final.service, --property=Type=oneshot, --property=TimeoutStartSec=infinity, /bin/bash, /run/studio-bake.sh]
UD
} > "$work/user-data"
seed="$work/seed.img"
if command -v cloud-localds >/dev/null; then
  cloud-localds -N "$work/network-config" "$seed" "$work/user-data" "$work/meta-data"
elif command -v genisoimage >/dev/null; then
  genisoimage -quiet -output "$seed" -volid cidata -joliet -rock \
    "$work/user-data" "$work/meta-data" "$work/network-config"
else
  die "no cloud-localds or genisoimage: install cloud-image-utils"
fi
[[ -z ${BAKE_SEED_ONLY:-} ]] || { cp "$work/user-data" "$BAKE_SEED_ONLY"; exit 0; }

log="$work/console.log"
: > "$log"
# shellcheck disable=SC2054 # commas inside QEMU options, not array separators
args=(-name studio-bake -m 4096 -smp "$smp" -cpu "$cpu"
  -machine "q35,accel=$accel"
  -drive "if=pflash,format=raw,unit=0,readonly=on,file=$code"
  -drive "if=pflash,format=raw,unit=1,file=$work/vars.fd"
  -display none -monitor none -no-reboot -serial "file:$log"
  -netdev user,id=net0,restrict=on -device virtio-net-pci,netdev=net0
  -drive "file=$disk,if=virtio,format=qcow2,discard=unmap,detect-zeroes=unmap"
  -drive "file=$tar,if=none,id=tar,format=raw,readonly=on"
  -device virtio-blk-pci,drive=tar,serial=studio-session-tar
  -drive "file=$seed,if=virtio,format=raw,readonly=on")
printf 'bake: booting %s under uefi (%s) to load %s (%s bytes), up to %ss\n' \
  "$disk" "$accel" "$tar" "$(stat -c %s "$tar")" "$timeout"
qemu-system-x86_64 "${args[@]}" &
pid=$!
start=$SECONDS
result="timed out"
while (( SECONDS - start < timeout )); do
  if grep -qa 'STUDIO-BAKE-FAILED' "$log"; then result="the guest's bake failed"; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then
    wait "$pid" 2>/dev/null || true
    pid=""
    if grep -qa 'STUDIO-BAKE-DONE' "$log"; then result=ok; else result="QEMU exited without STUDIO-BAKE-DONE"; fi
    break
  fi
  sleep 5
done
stop
grep -a 'STUDIO-BAKE' "$log" | tr -cd '\11\12\15\40-\176' || true
if [[ $result == ok ]]; then
  printf 'bake: the session image is loaded and the guest powered off in %ss\n' "$((SECONDS - start))"
  exit 0
fi
printf 'bake: %s after %ss; the console ended with:\n' "$result" "$((SECONDS - start))" >&2
tail -c 8000 "$log" | tr -cd '\11\12\15\40-\176' >&2
printf '\n' >&2
exit 1
