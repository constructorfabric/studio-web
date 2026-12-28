#!/bin/sh
# Run inside the guest by build.sh (virt-customize --run), before anything is
# installed. The pinned cloud disk ages; the guest takes every fix the
# distribution has published since, the kernel included. A kernel fix comes as
# a new ABI (new package names), which only dist-upgrade brings, and the old
# ABI's packages stay installed beside it: purge them, so the root filesystem
# carries one kernel and the image's scan sees no superseded one.
set -eu
export DEBIAN_FRONTEND=noninteractive
apt_opts='-q -y -o Dpkg::Options::=--force-confnew'
apt-get $apt_opts update
apt-get $apt_opts dist-upgrade
newest=$(ls /lib/modules | sort -V | tail -n 1)
abi=${newest%-generic}
old=$(dpkg-query -W -f '${Package}\n' 'linux-image-[0-9]*' 'linux-modules-[0-9]*' \
  'linux-modules-extra-[0-9]*' 'linux-headers-[0-9]*' 'linux-tools-[0-9]*' 2>/dev/null \
  | grep -v -- "$abi" || true)
if [ -n "$old" ]; then
  # shellcheck disable=SC2086
  apt-get $apt_opts purge $old
fi
apt-get $apt_opts autoremove --purge
