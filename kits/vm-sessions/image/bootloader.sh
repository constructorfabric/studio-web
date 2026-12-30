#!/bin/sh
# Run inside the guest by build.sh (virt-customize --run), after everything is
# installed. The disk must boot whatever firmware the cloud starts it with:
#
# - BIOS. virt-resize lays the partitions out anew on the bigger disk, and the
#   boot code in the MBR keeps the sectors of GRUB's core image (in the BIOS
#   boot partition) where they were on the cloud disk: SeaBIOS jumps into
#   nothing and the serial console stays empty. GRUB is installed for BIOS
#   again, on the disk as it is now.
# - UEFI boots through the ESP, which virt-resize copies whole; it is left as
#   the distribution set it up (shim and the signed GRUB).
#
# Inside virt-customize the guest's disk is the appliance's first disk,
# /dev/sda, its partitions mounted where the guest's fstab says (/boot,
# /boot/efi). The kernel command line keeps a serial console, so a cloud's
# console log shows the boot (and the boot check in CI reads it).
set -eu
disk=/dev/sda
[ -b "$disk" ] || { echo "bootloader.sh: no $disk" >&2; exit 1; }
# The noble cloud disk sets console=tty1 console=ttyS0 in
# /etc/default/grub.d/50-cloudimg-settings.cfg; should a newer one not, the
# serial console is added here (sourced by update-grub after it).
cat > /etc/default/grub.d/99-studio-serial.cfg <<'CFG'
case " ${GRUB_CMDLINE_LINUX_DEFAULT:-} ${GRUB_CMDLINE_LINUX:-} " in
  *" console=ttyS0"*) ;;
  *) GRUB_CMDLINE_LINUX_DEFAULT="${GRUB_CMDLINE_LINUX_DEFAULT:-} console=tty1 console=ttyS0" ;;
esac
CFG
grub-install --target=i386-pc --recheck "$disk"
update-grub
grep -q 'console=ttyS0' /boot/grub/grub.cfg \
  || { echo "bootloader.sh: grub.cfg boots no serial console" >&2; exit 1; }
