#!/usr/bin/env bash
# Server-side dry run of a rendered release (stdin) in namespace $1, applied
# as `helm`, the field manager the upgrade itself uses.
#
# One kind of object it leaves out: a RoleBinding to a Role that the same
# manifest renders and the cluster does not hold yet. Kubernetes checks a
# binding against the rules of the Role it names (privilege escalation),
# and a dry run never stores the Role, so the binding fails with
# `rolebindings ... not found` although the upgrade, which creates the Role
# first, passes. The deployer holds no `bind` on purpose
# (deploy/k8s/studio-deployer/sessions-rbac.template.yaml), so this is what
# a namespace's first session Role (backend.sessions.enabled turned on)
# looks like. Each binding left out is named; once its Role exists, the
# next deploy checks it.
set -euo pipefail
ns=${1:?usage: dry-run-apply.sh <namespace> < rendered.yaml}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# One file per document; an index line "<n> <kind> <name> <roleRef kind> <roleRef name>".
awk -v dir="$work" '
  function flush() { if (n) printf "%d %s %s %s %s\n", n, kind ? kind : "-", name ? name : "-", rkind ? rkind : "-", rname ? rname : "-" > (dir "/index") }
  BEGIN { n = 0 }
  /^---/ { flush(); n++; kind = name = rkind = rname = sect = ""; next }
  n == 0 { flush(); n = 1 }
  { print > (dir "/doc-" n ".yaml") }
  /^[A-Za-z]/ { sect = $1 }
  /^kind: / { kind = $2 }
  sect == "metadata:" && /^  name: / && !name { name = $2 }
  sect == "roleRef:" && /^  kind: / { rkind = $2 }
  sect == "roleRef:" && /^  name: / { rname = $2 }
  END { flush() }
' "${2:-/dev/stdin}"
[[ -s $work/index ]] || { echo "dry-run-apply: nothing rendered" >&2; exit 1; }
awk '$2 == "Role" { print $3 }' "$work/index" > "$work/roles"
skip=" "
while read -r i kind name rkind rname; do
  [[ $kind == RoleBinding && $rkind == Role ]] || continue
  # Only a Role this manifest renders: a binding to a Role nobody creates
  # stays in, and fails as it should.
  grep -qxF -- "$rname" "$work/roles" || continue
  if [[ -z $(kubectl get role "$rname" -n "$ns" --ignore-not-found -o name) ]]; then
    echo "dry-run-apply: RoleBinding $name left out: its Role $rname is created by this deploy, and a dry run cannot check a binding to it" >&2
    skip+="$i "
  fi
done < "$work/index"
while read -r i _; do
  [[ $skip == *" $i "* || ! -s $work/doc-$i.yaml ]] && continue
  printf -- '---\n'
  cat "$work/doc-$i.yaml"
done < "$work/index" > "$work/apply.yaml"
kubectl apply --server-side --force-conflicts --dry-run=server \
  --field-manager=helm -n "$ns" -f "$work/apply.yaml" >/dev/null
