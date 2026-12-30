#!/usr/bin/env bash
# Publish a VM session guest image into an installation's Glance
# (docs/design/vm-sessions.md §9.3). For an installation that runs its
# sessions as OpenStack servers; the dev and test stands run sessions as Pods
# and never use this.
#
#   scripts/openstack/publish-session-image.sh <containerDisk ref> [--prune [--apply]]
#   scripts/openstack/publish-session-image.sh <containerDisk repository> --prune-only [--apply]
#
# <containerDisk ref> is what the delivery workflow's guest-image job printed,
# `<registry>/<repo>/cf-studio-session-vm[-<edition>]@sha256:<digest>` (a tag
# is resolved to its digest first). The script
#   1. pulls the containerDisk by digest and takes the disk out of it;
#   2. uploads it as a private Glance image (qcow2, bare) with the properties
#      cf_studio_artifact, cf_studio_session_image, cf_studio_revision and the
#      guest hints (QEMU guest agent, virtio disk and network, UEFI firmware
#      on a q35 machine); an active image of the same artifact whose hash
#      checks out is reused instead, so a rerun uploads nothing (it is given
#      the firmware hints where an older run left them out);
#   3. checks Glance's own SHA-512 against the one the build recorded; a new
#      image that fails the check is deleted;
#   4. prints the image id and the SHA-512: the vm-sessions kit's `image` and
#      `sha512` settings;
#   5. with --prune, lists this repository's images of releases older than
#      the previous two that no server boots from; --apply deletes them.
#      --prune-only does that alone, with no upload, and takes the repository
#      (a digest or tag on it is ignored); the newest two releases are kept.
#
# Authentication is an application credential only, from the environment:
#   OS_AUTH_URL, OS_APPLICATION_CREDENTIAL_ID, OS_APPLICATION_CREDENTIAL_SECRET
#   and, where the cloud has several, OS_REGION_NAME.
# Nothing here prints a secret. Needs python3, docker (logged in to the
# registry) and the openstack CLI; without one on PATH a pinned
# python-openstackclient is installed into a temporary virtualenv.
set -euo pipefail
umask 077

CLIENT_VERSION=7.0.0
KEEP_PREVIOUS=2

die() { printf 'publish-session-image: %s\n' "$*" >&2; exit 1; }

ref=""
prune=false
prune_only=false
apply=false
while [ $# -gt 0 ]; do
  case "$1" in
    --prune) prune=true ;;
    --prune-only) prune=true; prune_only=true ;;
    --apply) apply=true ;;
    -h|--help) sed -n '2,34p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option $1" ;;
    *) [ -z "$ref" ] || die "one image reference only"; ref="$1" ;;
  esac
  shift
done
[ -n "$ref" ] || die "usage: $0 <containerDisk ref> [--prune [--apply]] | <repository> --prune-only [--apply]"
[ "$apply" = false ] || [ "$prune" = true ] || die "--apply only goes with --prune or --prune-only"

for var in OS_AUTH_URL OS_APPLICATION_CREDENTIAL_ID OS_APPLICATION_CREDENTIAL_SECRET; do
  [ -n "${!var:-}" ] || die "$var is not set (an application credential, never a password)"
done
# The application credential is the only way in: drop anything that would
# make the client try another.
unset OS_PASSWORD OS_USERNAME OS_USER_DOMAIN_NAME OS_PROJECT_NAME OS_PROJECT_ID OS_TOKEN OS_CLOUD
export OS_AUTH_TYPE=v3applicationcredential OS_INTERFACE="${OS_INTERFACE:-public}" OS_IDENTITY_API_VERSION=3

command -v python3 >/dev/null || die "python3 is required"
[ "$prune_only" = true ] || command -v docker >/dev/null || die "docker is required"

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
  python3 -m venv "$work/venv"
  "$work/venv/bin/pip" install --quiet --disable-pip-version-check "python-openstackclient==$CLIENT_VERSION"
  os() { "$work/venv/bin/openstack" "$@"; }
fi

# A field of `openstack image show -f json`. Glance's own fields that the
# client does not know as columns (os_hash_algo, os_hash_value with client
# 7.x) and every custom property sit under `properties`; a top-level field of
# the same name wins. Prints nothing when the field is absent.
image_field() {
  python3 -c '
import json, sys
doc = json.load(sys.stdin)
key = sys.argv[1]
props = doc.get("properties") or {}
if isinstance(props, str):
    props = {}
value = doc.get(key, props.get(key, ""))
print("" if value is None else value)
' "$1"
}

# Glance's hash of image $1 is the build's SHA-512.
hash_matches() {
  local doc algo value
  doc=$(os image show "$1" -f json) || return 1
  algo=$(image_field os_hash_algo <<<"$doc")
  value=$(image_field os_hash_value <<<"$doc")
  [ "$algo" = sha512 ] && [ "$value" = "$want_sha512" ]
}

# The repository, with any digest or tag taken off.
repo="${ref%@*}"
last="${repo##*/}"
[[ "$last" != *:* ]] || repo="${repo%:*}"
edition="${repo##*/cf-studio-session-vm}"
edition="${edition#-}"
image_id=""

if [ "$prune_only" = false ]; then
  # 1. The containerDisk, by digest.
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

  short="${revision:0:12}"
  name="cf-studio-session-vm${edition:+-$edition}-${short:-unknown}"

  # 2a. A rerun: an active image of this very artifact whose hash checks out
  # is the one to print, and nothing is uploaded.
  same_listing=$(os image list --private --status active \
    --property "cf_studio_artifact=$ref" -f value -c ID) \
    || die "looking for an image of $ref in Glance failed"
  mapfile -t same < <(printf '%s' "$same_listing" | sed '/^$/d')
  for id in "${same[@]}"; do
    if hash_matches "$id"; then
      image_id="$id"
      echo "Glance already holds $ref as image $image_id: reusing it."
      # An image an older run published lacks the firmware hints: set them
      # in place (the disk boots under UEFI wherever its BIOS path fails).
      # One that has both already is left alone: no update to be refused.
      doc=$(os image show -f json "$image_id") \
        || die "reading image $image_id from Glance failed"
      if [ "$(image_field hw_firmware_type <<<"$doc")" != uefi ] \
        || [ "$(image_field hw_machine_type <<<"$doc")" != q35 ]; then
        os image set "$image_id" \
          --property hw_firmware_type=uefi \
          --property hw_machine_type=q35 >/dev/null \
          || die "setting the firmware hints on image $image_id failed"
      fi
      break
    fi
    echo "image $id carries $ref but not its SHA-512: not reused" >&2
  done

  if [ -z "$image_id" ]; then
    container=$(docker create "$ref" none)
    docker cp "$container:/disk/session.qcow2" "$work/session.qcow2"
    got=$(sha512sum "$work/session.qcow2" | cut -d' ' -f1)
    [ "$got" = "$want_sha512" ] || die "the disk in the image does not match its recorded SHA-512"

    # 2b. Upload. The name says which build it is; the properties are what
    # the driver and an operator read.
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
      --property hw_firmware_type=uefi \
      --property hw_machine_type=q35 \
      --property os_type=linux \
      -f value -c id)
    [[ "$image_id" =~ ^[0-9a-f-]{36}$ ]] || die "Glance returned no image id"

    # 3. Glance's own hash of what it stored. A new image that is not active
    # or not the build's disk is deleted, so a failed run leaves nothing.
    discard() {
      if os image delete "$image_id" >/dev/null 2>&1; then
        die "$1; image $image_id was deleted"
      fi
      die "$1; deleting image $image_id failed too: delete it by hand"
    }
    status=""
    for _ in $(seq 1 60); do
      status=$(os image show "$image_id" -f value -c status) || status=""
      [ "$status" = active ] && break
      case "$status" in killed|deleted) discard "Glance marked image $image_id $status" ;; esac
      sleep "${PUBLISH_POLL_SECONDS:-5}"
    done
    [ "$status" = active ] || discard "image $image_id is ${status:-unreadable}, not active"
    hash_matches "$image_id" || discard "Glance did not store image $image_id with the build's SHA-512"
  fi

  # 4. What the vm-sessions kit's settings take.
  cat <<EOF
Published.
  image   $image_id
  sha512  $want_sha512
  name    $name
Set these as the vm-sessions kit's OpenStack \`image\` and \`sha512\`.
EOF
fi

# 5. Images of this repository's older releases that no server boots from.
# A release is one cf_studio_artifact (one containerDisk digest); the current
# one and the previous KEEP_PREVIOUS are kept whole, however many images each
# has. A server booted from a volume holds a copy of the image, so it does not
# keep the image; one booted from the image does.
if [ "$prune" = true ]; then
  # Candidates by the name this script gives, newest first: the edition's
  # prefix followed by the revision, so the studio prefix does not take
  # another edition's images. Ownership is then the artifact's repository.
  prefix="cf-studio-session-vm${edition:+-$edition}-"
  listing=$(os image list --private --sort created_at:desc -f value -c ID -c Name) \
    || die "listing the project's images failed: nothing pruned"
  mapfile -t named < <(awk -v p="$prefix" \
    'index($2, p) == 1 && substr($2, length(p) + 1) ~ /^[0-9a-f]+$|^unknown$/ {print $1}' <<<"$listing")
  current="${ref}"
  [ "$prune_only" = false ] || current=""
  keep_releases=$KEEP_PREVIOUS
  [ -n "$current" ] || keep_releases=$((KEEP_PREVIOUS + 1))
  declare -A kept=()
  for id in "${named[@]}"; do
    [ "$id" != "$image_id" ] || continue
    doc=$(os image show "$id" -f json) || die "reading image $id failed: pruning stopped"
    artifact=$(image_field cf_studio_artifact <<<"$doc")
    if [ "${artifact%@*}" != "$repo" ]; then
      echo "skip    $id (${artifact:-no cf_studio_artifact}: not $repo)"
      continue
    fi
    if [ "$artifact" = "$current" ] || [ -n "${kept[$artifact]:-}" ]; then
      continue
    fi
    if [ "${#kept[@]}" -lt "$keep_releases" ]; then
      kept[$artifact]=1
      continue
    fi
    if ! users=$(os server list --image "$id" -f value -c ID); then
      die "asking Nova which servers boot from image $id failed: pruning stopped"
    fi
    if [ -n "$users" ]; then
      echo "keep    $id (a server boots from it)"
      continue
    fi
    if [ "$apply" = true ]; then
      os image delete "$id"
      echo "deleted $id"
    else
      echo "would delete $id (rerun with --apply)"
    fi
  done
fi
