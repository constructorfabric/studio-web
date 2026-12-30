#!/usr/bin/env bash
# Boot a built guest disk in QEMU, as a cloud would, and wait until it reports
# its DHCP IPv4 address on the serial console, once per firmware a cloud may
# start it with:
#   bios  an i440fx machine with SeaBIOS (a cloud's default),
#   uefi  a q35 machine with OVMF (hw_firmware_type=uefi, hw_machine_type=q35).
# The guest gets a NoCloud seed (the image's cloud-init reads ConfigDrive and
# NoCloud): network-config v2 with DHCPv4 on the virtio NIC, QEMU's user
# network answering, and user-data whose runcmd prints
#   STUDIO-BOOTCHECK-IPV4 <address> image=<ok|missing>
# to the serial console, image= telling whether Docker holds the session image
# tagged as /opt/studio/image-ref names it (bake.sh loaded it at build time). A disk that does
# not boot, boots without an IPv4 (as one without /etc/machine-id did:
# systemd-networkd's DHCPv4 failed) or without the session image, fails here,
# before it is pushed. The run is on a throwaway overlay: the disk
# itself is not written.
#
#   boot-check.sh <session.qcow2> [bios] [uefi]     (both when none is named)
#
# BOOT_TIMEOUT is the wait per firmware in seconds (default 300). KVM is used
# where /dev/kvm is open to this user; without it QEMU emulates the CPU, which
# is several times slower: raise BOOT_TIMEOUT. Needs qemu-system-x86,
# cloud-localds (cloud-image-utils) or genisoimage, and, for uefi, ovmf.
set -euo pipefail
die() { printf 'boot-check: %s\n' "$*" >&2; exit 2; }
disk=${1:-}
[[ -n $disk && -f $disk ]] || die "usage: $0 <disk.qcow2> [bios] [uefi]"
shift
(( $# )) || set -- bios uefi
timeout=${BOOT_TIMEOUT:-300}
[[ $timeout =~ ^[1-9][0-9]*$ ]] || die "BOOT_TIMEOUT is not a number of seconds"
accel=tcg cpu=max
if [[ -r /dev/kvm && -w /dev/kvm ]]; then accel=kvm cpu=host; fi
work=$(mktemp -d)
pid=""
stop() { if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; pid=""; fi; }
trap 'stop; rm -rf -- "$work"' EXIT

# The NoCloud seed, as a cloud's config drive would carry it.
marker=STUDIO-BOOTCHECK-IPV4
printf 'instance-id: boot-check\nlocal-hostname: boot-check\n' > "$work/meta-data"
cat > "$work/network-config" <<'NET'
version: 2
ethernets:
  nic:
    match:
      driver: virtio_net
    dhcp4: true
NET
cat > "$work/user-data" <<UD
#cloud-config
runcmd:
  - |
    addr=\$(ip -4 -o addr show scope global | awk '{print \$4}' | head -n 1)
    img=missing
    systemctl start docker.service && docker image inspect "\$(cat /opt/studio/image-ref)" >/dev/null 2>&1 && img=ok
    echo "$marker \${addr:-none} image=\$img" > /dev/ttyS0
UD
seed="$work/seed.img"
if command -v cloud-localds >/dev/null; then
  cloud-localds -N "$work/network-config" "$seed" "$work/user-data" "$work/meta-data"
elif command -v genisoimage >/dev/null; then
  genisoimage -quiet -output "$seed" -volid cidata -joliet -rock \
    "$work/user-data" "$work/meta-data" "$work/network-config"
else
  die "no cloud-localds or genisoimage: install cloud-image-utils"
fi

failed=()
for fw in "$@"; do
  log="$work/$fw.log"
  : > "$log"
  # shellcheck disable=SC2054 # commas inside QEMU options, not array separators
  args=(-name "boot-check-$fw" -m 2048 -smp 2 -cpu "$cpu"
    -display none -monitor none -no-reboot -serial "file:$log"
    -netdev user,id=net0 -device virtio-net-pci,netdev=net0
    -drive "file=$disk,if=virtio,format=qcow2,snapshot=on"
    -drive "file=$seed,if=virtio,format=raw,readonly=on")
  case $fw in
    bios) args+=(-machine "pc,accel=$accel") ;;
    uefi)
      code=""
      for f in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_CODE.fd; do
        if [[ -f $f && -f ${f/CODE/VARS} ]]; then code=$f; break; fi
      done
      [[ -n $code ]] || die "no OVMF firmware: install ovmf"
      cp "${code/CODE/VARS}" "$work/vars.fd"
      args+=(-machine "q35,accel=$accel"
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$code"
        -drive "if=pflash,format=raw,unit=1,file=$work/vars.fd") ;;
    *) die "unknown firmware '$fw' (bios or uefi)" ;;
  esac
  printf 'boot-check: booting %s under %s (%s), up to %ss\n' "$disk" "$fw" "$accel" "$timeout"
  qemu-system-x86_64 "${args[@]}" &
  pid=$!
  start=$SECONDS
  result="timed out"
  while (( SECONDS - start < timeout )); do
    if grep -qaE "$marker [0-9]{1,3}(\.[0-9]{1,3}){3}(/[0-9]+)? image=ok" "$log"; then result=ok; break; fi
    if grep -qaE "$marker [0-9./]+ image=missing" "$log"; then result="it booted without the session image in Docker"; break; fi
    if grep -qa "$marker none" "$log"; then result="it booted with no IPv4 (DHCPv4 failed)"; break; fi
    if ! kill -0 "$pid" 2>/dev/null; then result="QEMU exited (a panic or a reboot)"; break; fi
    sleep 2
  done
  stop
  if [[ $result == ok ]]; then
    printf 'boot-check: %s boots, takes an IPv4 by DHCP and has the session image in %ss: %s\n' "$fw" "$((SECONDS - start))" \
      "$(grep -aoE "$marker [0-9./]+ image=ok" "$log" | head -n 1)"
    continue
  fi
  failed+=("$fw")
  if [[ ! -s $log ]]; then
    printf 'boot-check: %s: %s, and the serial console stayed empty: the firmware or the boot loader never reached the kernel\n' "$fw" "$result" >&2
  else
    seen="no login prompt"
    grep -qa 'login:' "$log" && seen="a login prompt"
    printf 'boot-check: %s: %s (the console shows %s); it ended with:\n' "$fw" "$result" "$seen" >&2
    tail -c 6000 "$log" | tr -cd '\11\12\15\40-\176' >&2
    printf '\n' >&2
  fi
done
(( ${#failed[@]} == 0 )) || { printf 'boot-check: the disk does not boot to an IPv4 with the session image under: %s\n' "${failed[*]}" >&2; exit 1; }
