#!/usr/bin/env bash
# Publish a VM session guest image into an installation's Glance
# (docs/design/vm-sessions.md §9.3). For an installation that runs its
# sessions as OpenStack servers; the dev and test stands run sessions as Pods
# and never use this.
#
#   scripts/openstack/publish-session-image.sh <containerDisk ref> [--prune [--apply]]
#
# <containerDisk ref> is what the delivery workflow's guest-image job printed,
# `<registry>/<repo>/cf-studio-session-vm[-<edition>]@sha256:<digest>` (a tag
# is resolved to its digest first). The script
#   1. pulls the containerDisk by digest and takes the disk out of it;
#   2. uploads it as a private Glance image (qcow2, bare) with the properties
#      cf_studio_artifact, cf_studio_session_image, cf_studio_revision and the
#      guest hints (QEMU guest agent, virtio disk and network);
#   3. checks Glance's own SHA-512 against the one the build recorded;
#   4. prints the image id and the SHA-512: the vm-sessions kit's `image` and
#      `sha512` settings;
#   5. with --prune, lists the images of the same repository older than the
#      previous two that no server boots from; --apply deletes them.
#
# Authentication is an application credential only, from the environment:
#   OS_AUTH_URL, OS_APPLICATION_CREDENTIAL_ID, OS_APPLICATION_CREDENTIAL_SECRET
#   and, where the cloud has several, OS_REGION_NAME.
# Nothing here prints a secret. Needs docker (logged in to the registry) and
# the openstack CLI; without one on PATH a pinned python-openstackclient is
# installed into a temporary virtualenv.
set -euo pipefail
umask 077

CLIENT_VERSION=7.0.0
KEEP_PREVIOUS=2

die() { printf 'publish-session-image: %s\n' "$*" >&2; exit 1; }

ref=""
prune=false
apply=false
while [ $# -gt 0 ]; do
  case "$1" in
    --prune) prune=true ;;
    --apply) apply=true ;;
    -h|--help) sed -n '2,29p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option $1" ;;
    *) [ -z "$ref" ] || die "one image reference only"; ref="$1" ;;
  esac
  shift
done
[ -n "$ref" ] || die "usage: $0 <containerDisk ref> [--prune [--apply]]"
[ "$apply" = false ] || [ "$prune" = true ] || die "--apply only goes with --prune"

for var in OS_AUTH_URL OS_APPLICATION_CREDENTIAL_ID OS_APPLICATION_CREDENTIAL_SECRET; do
  [ -n "${!var:-}" ] || die "$var is not set (an application credential, never a password)"
done
# The application credential is the only way in: drop anything that would
# make the client try another.
unset OS_PASSWORD OS_USERNAME OS_USER_DOMAIN_NAME OS_PROJECT_NAME OS_PROJECT_ID OS_TOKEN OS_CLOUD
export OS_AUTH_TYPE=v3applicationcredential OS_INTERFACE="${OS_INTERFACE:-public}" OS_IDENTITY_API_VERSION=3

command -v docker >/dev/null || die "docker is required"

work=$(mktemp -d)
container=""
cleanup() {
  [ -z "$container" ] || docker rm -f "$container" >/dev/null 2>&1 || true
  rm -rf -- "$work"
}
trap cleanup EXIT

if command -v openstack >/dev/null; then
  os() { openstack "$@"; }
else
  command -v python3 >/dev/null || die "neither the openstack CLI nor python3 is available"
  python3 -m venv "$work/venv"
  "$work/venv/bin/pip" install --quiet --disable-pip-version-check "python-openstackclient==$CLIENT_VERSION"
  os() { "$work/venv/bin/openstack" "$@"; }
fi

# 1. The containerDisk, by digest.
repo="${ref%@*}"
last="${repo##*/}"
[[ "$last" != *:* ]] || repo="${repo%:*}"
if [[ "$ref" != *@sha256:* ]]; then
  docker pull -q "$ref" >/dev/null
  ref=$(docker image inspect --format '{{index .RepoDigests 0}}' "$ref")
fi
[[ "$ref" =~ ^[a-z0-9./:_-]+@sha256:[a-f0-9]{64}$ ]] || die "not an image pinned by digest: $ref"
docker pull -q "$ref" >/dev/null

label() { docker image inspect --format "{{ index .Config.Labels \"$1\" }}" "$ref"; }
session_image=$(label studio.session.image)
want_sha512=$(label studio.disk.sha512)
revision=$(label org.opencontainers.image.revision)
[[ "$want_sha512" =~ ^[a-f0-9]{128}$ ]] || die "the image carries no studio.disk.sha512 label: not a guest image build"
[[ "$session_image" == *@sha256:* ]] || die "the image carries no pinned studio.session.image label"

container=$(docker create "$ref" none)
docker cp "$container:/disk/session.qcow2" "$work/session.qcow2"
got=$(sha512sum "$work/session.qcow2" | cut -d' ' -f1)
[ "$got" = "$want_sha512" ] || die "the disk in the image does not match its recorded SHA-512"

# 2. Upload. The name says which build it is; the properties are what the
# driver and an operator read.
short="${revision:0:12}"
edition="${repo##*/cf-studio-session-vm}"
edition="${edition#-}"
name="cf-studio-session-vm${edition:+-$edition}-${short:-unknown}"
echo "Uploading $name to Glance…"
image_id=$(os image create "$name" \
  --private \
  --disk-format qcow2 \
  --container-format bare \
  --file "$work/session.qcow2" \
  --property "cf_studio_artifact=$ref" \
  --property "cf_studio_session_image=$session_image" \
  --property "cf_studio_revision=$revision" \
  --property hw_qemu_guest_agent=yes \
  --property hw_disk_bus=virtio \
  --property hw_vif_model=virtio \
  --property os_type=linux \
  -f value -c id)
[[ "$image_id" =~ ^[0-9a-f-]{36}$ ]] || die "Glance returned no image id"

# 3. Glance's own hash of what it stored.
status=""
for _ in $(seq 1 60); do
  status=$(os image show "$image_id" -f value -c status)
  [ "$status" = active ] && break
  case "$status" in killed|deleted) die "Glance marked image $image_id $status" ;; esac
  sleep 5
done
[ "$status" = active ] || die "image $image_id is $status, not active"
algo=$(os image show "$image_id" -f value -c os_hash_algo)
value=$(os image show "$image_id" -f value -c os_hash_value)
if [ "$algo" != sha512 ] || [ "$value" != "$want_sha512" ]; then
  die "Glance stored image $image_id with $algo $value, not the build's SHA-512: delete it and look at the upload"
fi

# 4. What the vm-sessions kit's settings take.
cat <<EOF
Published.
  image   $image_id
  sha512  $want_sha512
  name    $name
Set these as the vm-sessions kit's OpenStack \`image\` and \`sha512\`.
EOF

# 5. Older images of the same repository, beyond the previous two, that no
# server boots from. A server booted from a volume holds a copy of the image,
# so it does not keep the image; one booted from the image does.
if [ "$prune" = true ]; then
  # This repository's images, newest first, by the name this script gives.
  # The edition's prefix is followed by the revision, so the studio prefix
  # does not take another edition's images: those carry the edition next.
  prefix="cf-studio-session-vm${edition:+-$edition}-"
  mapfile -t ours < <(os image list --private --sort created_at:desc -f value -c ID -c Name \
    | awk -v p="$prefix" 'index($2, p) == 1 && substr($2, length(p) + 1) ~ /^[0-9a-f]+$|^unknown$/ {print $1}')
  kept=0
  for id in "${ours[@]}"; do
    if [ "$id" = "$image_id" ]; then continue; fi
    if [ "$kept" -lt "$KEEP_PREVIOUS" ]; then kept=$((kept + 1)); continue; fi
    if [ -n "$(os server list --image "$id" -f value -c ID)" ]; then
      echo "keep    $id (a server boots from it)"
      continue
    fi
    if [ "$apply" = true ]; then
      os image delete "$id"
      echo "deleted $id"
    else
      echo "would delete $id (rerun with --prune --apply)"
    fi
  done
fi
