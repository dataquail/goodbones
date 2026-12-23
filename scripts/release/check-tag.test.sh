#!/bin/sh
# Tests check-tag.sh and version.sh in throwaway repositories. Nothing leaves this machine.
#
#   scripts/release/check-tag.test.sh

set -eu

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT

# Under a git hook these point at the repository being committed to.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX 2>/dev/null || :
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com

failed=0
expect() { # <what> <exit code> <text said> <tag>
  code=0
  said=$("$here/check-tag.sh" "$4" 2>&1) || code=$?
  case "$code $said" in
    "$2 "*"$3"*) echo "ok      $1" ;;
    *)
      failed=1
      printf 'FAILED  %s\n  exit %s: %s\n' "$1" "$code" "$said"
      ;;
  esac
}

manifest() { # <version>
  printf '[workspace]\nmembers = []\n\n[workspace.package]\nedition = "2024"\nversion = "%s"\n\n[workspace.dependencies]\nversion = "9.9.9"\n' "$1" >Cargo.toml
}

git init -q -b main "$box/origin"
cd "$box/origin"
manifest 0.2.0
git add . && git commit -qm one
git clone -q "$box/origin" "$box/clone"
cd "$box/clone"
commit=$(git rev-parse HEAD)

expect "a tag that does not exist" 1 "there is no tag" v0.2.0
git tag v0.2.0
expect "the version's tag, on main" 0 "commit=$commit" v0.2.0
expect "another version's tag" 1 "whose tag is v0.2.0" v0.3.0
expect "the version without its v" 1 "whose tag is v0.2.0" 0.2.0
expect "no tag" 1 "whose tag is v0.2.0" ""
git tag -f -m annotated v0.2.0 >/dev/null
expect "an annotated tag" 0 "commit=$commit" v0.2.0

git commit -q --allow-empty -m two
expect "a tag elsewhere than what is checked out" 1 "not what is checked out" v0.2.0
git tag -f v0.2.0 >/dev/null
expect "a commit that is not on main" 1 "not on main" v0.2.0
git push -q origin HEAD:refs/heads/other
git fetch -q
expect "a commit on another branch" 1 "not on main" v0.2.0

git checkout -q "$commit"
git tag -f v0.2.0 >/dev/null
(cd "$box/origin" && git commit -q --allow-empty -m three)
git fetch -q
expect "a commit main has moved past" 0 "commit=$commit" v0.2.0

for wrong in 0.2.0-rc.1 0.2 v0.2.0 01.2.0 ""; do
  manifest "$wrong"
  expect "the version \"$wrong\"" 1 "not x.y.z" "v$wrong"
done

[ "$failed" = 0 ]
