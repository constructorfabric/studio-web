#!/usr/bin/env bash
# Boot a built guest disk in QEMU and wait for the login prompt on its serial
# console, once per firmware a cloud may start it with:
#   bios  an i440fx machine with SeaBIOS (a cloud's default),
#   uefi  a q35 machine with OVMF (hw_firmware_type=uefi, hw_machine_type=q35).
# A disk that does not boot fails here, before it is pushed. The run is on a
# throwaway overlay: the disk itself is not written.
#
#   boot-check.sh <session.qcow2> [bios] [uefi]     (both when none is named)
#
# BOOT_TIMEOUT is the wait per firmware in seconds (default 300). KVM is used
# where /dev/kvm is open to this user; without it QEMU emulates the CPU, which
# is several times slower: raise BOOT_TIMEOUT. Needs qemu-system-x86 and, for
# uefi, ovmf.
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
failed=()
for fw in "$@"; do
  log="$work/$fw.log"
  : > "$log"
  # shellcheck disable=SC2054 # commas inside QEMU options, not array separators
  args=(-name "boot-check-$fw" -m 2048 -smp 2 -cpu "$cpu"
    -display none -monitor none -no-reboot -serial "file:$log"
    -nic user,model=virtio-net-pci
    -drive "file=$disk,if=virtio,format=qcow2,snapshot=on")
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
    if grep -qa 'login:' "$log"; then result=ok; break; fi
    if ! kill -0 "$pid" 2>/dev/null; then result="QEMU exited (a panic or a reboot)"; break; fi
    sleep 2
  done
  stop
  if [[ $result == ok ]]; then
    printf 'boot-check: %s boots to a login prompt in %ss\n' "$fw" "$((SECONDS - start))"
    continue
  fi
  failed+=("$fw")
  if [[ ! -s $log ]]; then
    printf 'boot-check: %s: %s, and the serial console stayed empty: the firmware or the boot loader never reached the kernel\n' "$fw" "$result" >&2
  else
    printf 'boot-check: %s: %s before a login prompt; the serial console ended with:\n' "$fw" "$result" >&2
    tail -c 6000 "$log" | tr -cd '\11\12\15\40-\176' >&2
    printf '\n' >&2
  fi
done
(( ${#failed[@]} == 0 )) || { printf 'boot-check: the disk does not boot under: %s\n' "${failed[*]}" >&2; exit 1; }
