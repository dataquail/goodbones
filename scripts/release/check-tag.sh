#!/bin/sh
# Refuses a release before anything is built: run in a checkout of the tag, with `origin/main`
# fetched. Prints what the later jobs build, as `version=` and `commit=` lines.
#
#   scripts/release/check-tag.sh v<x.y.z>

set -eu

refuse() {
  printf 'check-tag: %s\n' "$1" >&2
  exit 1
}

here=$(cd "$(dirname "$0")" && pwd)
tag=${1:-}
version=$("$here/version.sh" Cargo.toml)

[ "$tag" = "v$version" ] ||
  refuse "the tag is \"$tag\", but Cargo.toml's [workspace.package] version is $version, whose tag is v$version"

commit=$(git rev-parse --verify --quiet "refs/tags/$tag^{commit}") ||
  refuse "there is no tag $tag here"
[ "$commit" = "$(git rev-parse HEAD)" ] || refuse "$tag is at $commit, which is not what is checked out"

main=$(git rev-parse --verify --quiet refs/remotes/origin/main) || refuse "origin/main is not fetched"
git merge-base --is-ancestor "$commit" "$main" ||
  refuse "$tag is at $commit, which is not on main: merge it first, then tag the commit on main"

printf 'version=%s\ncommit=%s\n' "$version" "$commit"
