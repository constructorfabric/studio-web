#!/usr/bin/env bash
set -euo pipefail
# systemd restarts a failed start every few seconds; say where it failed on
# the console, the one log an operator reads from the cloud API.
trap 'echo "STUDIO-BOOT failed at line $LINENO: $BASH_COMMAND" > /dev/console' ERR
# Cloud-init delivers launch data into tmpfs. Never evaluate it as shell.
cd /run/studio
read -r port < port
read -r backend < backend-ip
[[ $port =~ ^[1-9][0-9]{0,4}$ && $port -le 65535 ]]
[[ $backend =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]]
# Where the backend's address moves (Kubernetes nodes SNAT a Pod's traffic),
# the session port admits the network it moves within: backend_cidr.
admit=$backend
if [[ -f backend-cidr ]]; then
  read -r admit < backend-cidr
  [[ $admit =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}/(1[6-9]|2[0-9]|3[0-2])$ ]]
fi
# Closed egress (#1224): with an egress file, the guest and its containers
# reach the backend and the listed destinations only. Each line is checked
# before a rule is written from it; the session security group or the
# namespace's policy is the authority, this is the second layer.
outbound=()
if [[ -f egress ]]; then
  outbound=('chain outbound { type filter hook postrouting priority 100; policy drop;'
    'oifname "lo" accept' 'oifname "docker0" accept'
    'ct state established,related accept' 'udp sport 68 udp dport 67 accept'
    "ip daddr $backend accept")
  while read -r proto cidr ports extra; do
    [[ -z ${proto:-} ]] && continue
    [[ -z ${extra:-} && $proto =~ ^(tcp|udp)$ ]]
    [[ $cidr =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}/([1-9]|[12][0-9]|3[0-2])$ ]]
    [[ $ports =~ ^[1-9][0-9]{0,4}(,[1-9][0-9]{0,4}){0,15}$ ]]
    outbound+=("ip daddr $cidr $proto dport { $ports } accept")
  done < egress
  outbound+=('}')
fi
# Before Docker DNAT. Drop metadata traffic from the guest and its containers.
if ! nft list table inet studio >/dev/null 2>&1; then
  printf '%s\n' 'table inet studio {' \
    'chain inbound { type filter hook prerouting priority -150; policy accept;' \
    'ip daddr 169.254.169.254 drop' \
    'iifname "lo" accept' 'iifname "docker0" accept' \
    'ct state established,related accept' 'udp sport 67 udp dport 68 accept' \
    "ip saddr $admit tcp dport $port accept" 'drop' '}' \
    'chain local { type filter hook output priority -150; policy accept;' \
    'ip daddr 169.254.169.254 drop' '}' "${outbound[@]}" '}' | nft -f -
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
read -r image < /opt/studio/image-ref
# The build loads the session image into Docker (bake.sh): a first-boot
# `docker load` of the archive took longer than a session start waits on a
# real cloud. A disk that still carries the archive loads it; one with
# neither cannot start a session, said where an operator looks.
if ! docker image inspect "$image" >/dev/null 2>&1; then
  if [[ -f /opt/studio/session.tar ]]; then
    docker load -i /opt/studio/session.tar
  else
    msg="studio: the session image $image is not in Docker and the disk has no /opt/studio/session.tar; the guest image was built without it: rebuild it (kits/vm-sessions/image/build.sh)"
    printf '%s\n' "$msg" >&2
    printf '%s\n' "$msg" > /dev/console 2>/dev/null || true
    exit 1
  fi
fi
exec docker run --rm --pull=never --name studio-session --env-file session.env \
  --group-add "$(stat -c %g /var/run/docker.sock)" \
  -v /workspace:/workspace -v /var/run/docker.sock:/var/run/docker.sock \
  -p "$port:$port" "$image"
