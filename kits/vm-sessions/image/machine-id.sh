#!/bin/sh
# Run inside the guest by build.sh (virt-customize --run), after
# `cloud-init clean --machine-id`. That leaves /etc/machine-id absent or
# holding "uninitialized", by cloud-init's version and the systemd it detects;
# the build wants what a stock Ubuntu cloud disk ships: an empty file, so
# systemd generates the guest's own id at first boot. An absent one breaks
# the network: systemd-networkd derives the DHCPv4 client's DUID and IAID from
# it, fails to configure DHCPv4 ("No such file or directory") and the server
# gets no IPv4. D-Bus reads the same id through its link.
set -eu
rm -f /etc/machine-id
: > /etc/machine-id
chmod 0444 /etc/machine-id
if [ -d /var/lib/dbus ]; then
  rm -f /var/lib/dbus/machine-id
  ln -s /etc/machine-id /var/lib/dbus/machine-id
fi
