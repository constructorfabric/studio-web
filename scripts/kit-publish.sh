#!/usr/bin/env bash
# Publish a packed kit (scripts/kit-pack.mjs) as one commit on the kit
# repository's `kit-dist` branch (#1154). A shelf pointed at that branch
# (`ref: kit-dist`, `path`: the kit's directory there) pins the commit, so
# what Studio serves is exactly what was packed.
#
#   scripts/kit-publish.sh <packed dir> [<branch>] [<path in the branch>]
#
# Run inside a clone of the kit repository, with push rights. The branch is
# created as an orphan the first time; each publish replaces `<path>` (the
# root by default) and keeps the rest, so one repository may publish several
# kits side by side. The commit message names the source commit and the
# kit's version; a tag `<slug>-v<version>` is added when the version is set
# and the tag is new.
set -euo pipefail

packed=$(cd "${1:?packed directory}" && pwd)
branch=${2:-kit-dist}
path=${3:-.}
[ -f "$packed/kit.json" ] || { echo "kit-publish: $packed has no kit.json" >&2; exit 1; }

slug=$(node -e 'process.stdout.write(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).slug)' "$packed/kit.json")
version=$(node -e 'process.stdout.write(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).version||"")' "$packed/kit.json")
source_sha=$(git rev-parse HEAD)

repo=$(pwd)
work=$(mktemp -d)
orphan="kit-publish-$$"
cleanup() {
  git -C "$repo" worktree remove --force "$work" >/dev/null 2>&1 || rm -rf "$work"
  git -C "$repo" worktree prune >/dev/null 2>&1 || true
  git -C "$repo" branch -D "$orphan" >/dev/null 2>&1 || true
}
trap cleanup EXIT

git fetch --quiet origin "$branch" 2>/dev/null || true
if git rev-parse --verify --quiet "origin/$branch" >/dev/null; then
  git worktree add --quiet --detach "$work" "origin/$branch"
else
  git worktree add --quiet --detach "$work"
  (cd "$work" && git checkout --quiet --orphan "$orphan" && git rm -rq --cached . && git clean -fdxq)
fi

target="$work/$path"
if [ "$path" = "." ]; then
  find "$work" -mindepth 1 -maxdepth 1 ! -name .git -exec rm -rf {} +
else
  rm -rf "$target"
fi
mkdir -p "$target"
cp -R "$packed"/. "$target"/

cd "$work"
# The bundle's bytes are served as committed: no line-ending conversion.
git -c core.autocrlf=false -c core.safecrlf=false add -A -- "$path"
if git diff --cached --quiet; then
  echo "kit-publish: $slug is unchanged on $branch"
  exit 0
fi
git commit --quiet -s -m "kit($slug): ${version:-unversioned} from ${source_sha:0:12}" \
  -m "Packed from $source_sha by scripts/kit-pack.mjs."
git push --quiet origin "HEAD:refs/heads/$branch"
if [ -n "$version" ] && ! git ls-remote --exit-code --tags origin "refs/tags/$slug-v$version" >/dev/null 2>&1; then
  git tag -a -m "$slug $version" "$slug-v$version" && git push --quiet origin "refs/tags/$slug-v$version"
fi
echo "kit-publish: $slug ${version:-} -> $branch@$(git rev-parse --short HEAD)"
