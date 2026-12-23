#!/usr/bin/env bash
set -euo pipefail
# Cloud-init delivers launch data into tmpfs. Never evaluate it as shell.
cd /run/studio
read -r port < port
read -r backend < backend-ip
[[ $port =~ ^[1-9][0-9]{0,4}$ && $port -le 65535 ]]
[[ $backend =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]]
# Before Docker DNAT. Drop metadata traffic from the guest and its containers.
if ! nft list table inet studio >/dev/null 2>&1; then
  printf '%s\n' 'table inet studio {' \
    'chain inbound { type filter hook prerouting priority -150; policy accept;' \
    'ip daddr 169.254.169.254 drop' \
    'iifname "lo" accept' 'iifname "docker0" accept' \
    'ct state established,related accept' 'udp sport 67 udp dport 68 accept' \
    "ip saddr $backend tcp dport $port accept" 'drop' '}' \
    'chain local { type filter hook output priority -150; policy accept;' \
    'ip daddr 169.254.169.254 drop' '}' '}' | nft -f -
fi
if [[ -f enroll ]]; then
  python3 /opt/studio/enroll.py
fi
test -s session.env
read -r serial < workspace-serial
[[ $serial =~ ^[a-zA-Z0-9_-]{1,20}$ ]]
# Hotplug completion can follow the cloud API response.
for _ in {1..60}; do
  disk="/dev/disk/by-id/virtio-$serial"
  [[ -b $disk ]] && break
  disk=$(lsblk -dnpo NAME,SERIAL | awk -v id="$serial" '$2 == id { print $1 }')
  [[ -b $disk ]] && break
  sleep 1
done
test -b "$disk"
mkdir -p /workspace
if ! mountpoint -q /workspace; then
  # Never format an unrecognized or damaged filesystem.
  signatures=$(wipefs --noheadings --output TYPE "$disk")
  if [[ ! -s /run/studio/initialized && -f new-volume && -z $signatures ]]; then
    mkfs.ext4 -q "$disk"
    printf 'yes\n' > initialized
  fi
  [[ $(blkid -s TYPE -o value "$disk") == ext4 ]]
  mount -o nodev,nosuid "$disk" /workspace
  resize2fs "$disk"
  chown 1000:1000 /workspace
fi
read -r image < /opt/studio/image-id
docker image inspect "$image" >/dev/null 2>&1 || docker load -i /opt/studio/session.tar
exec docker run --rm --pull=never --name studio-session --env-file session.env \
  --group-add "$(stat -c %g /var/run/docker.sock)" \
  -v /workspace:/workspace -v /var/run/docker.sock:/var/run/docker.sock \
  -p "$port:$port" "$image"
