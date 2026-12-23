#!/bin/bash
# Runs the steps of release.yml's `publish` job, as they are written there, against a stub of `gh`
# that records what it was asked. It refuses to run them against any other, so nothing here can
# reach GitHub. Needs GNU sha256sum, as the job does.
#
#   scripts/release/publish.test.sh

set -euo pipefail

workflow=$(cd "$(dirname "$0")/../.." && pwd)/.github/workflows/release.yml
# A few small files, left to the system's own cleaning of its temporary folder.
box=$(mktemp -d)
cd "$box"
mkdir stub release

cat >stub/gh <<'END'
#!/bin/sh
echo "$*" >>"$LOG"
case "$*" in
  "api repos/o/r/commits/refs/tags/v0.2.0 "*) echo "$AT" ;;
  *"select(.draft | not)"*) printf '%s\n' "${RELEASED:-}" ;;
  "api repos/o/r/releases?per_page=100 "*) [ -z "$FOUND" ] || printf '%s\n' "$FOUND" ;;
  "api --method DELETE repos/o/r/releases/"*) ;;
  "release create v0.2.0 "*" --draft --verify-tag "*) exit "${CREATE:-0}" ;;
  "release view v0.2.0 "*) printf '%s\n' "$ASSETS" ;;
  "release edit v0.2.0 --draft=false --latest") ;;
  *) echo "stub gh: not expected: $*" >&2 && exit 99 ;;
esac
END
chmod 755 stub/gh

# Each step's script, in a file of its own: `run: |` with its block, or `run:` with one line.
awk '
  /^  [a-z]+:$/ { job = $1 }
  job != "publish:" { next }
  /^        run: \|$/ { step++; block = 1; next }
  /^        run: / { step++; block = 0; sub(/^        run: /, ""); print > ("step" step); next }
  block && /^          / { print substr($0, 11) > ("step" step); next }
  block && NF { block = 0 }
' "$workflow"
steps=$(find . -name 'step*' | wc -l | tr -d ' ')
[ "$steps" = 5 ] || { echo "expected 5 steps in the publish job, found $steps" >&2 && exit 1; }

export PATH=$box/stub:$PATH LOG=$box/log GH_TOKEN=none GH_REPO=o/r TAG=v0.2.0 VERSION=0.2.0 COMMIT=abc
[ "$(command -v gh)" = "$box/stub/gh" ] || { echo "gh is not the stub" >&2 && exit 1; }

names='SHA256SUMS
goodbones-0.2.0-a.tar.gz
install.sh'
failed=0

# expect <what> <published: yes or no> <drafts deleted> <text said>, with AT, FOUND, RELEASED, ASSETS
# and CREATE from the environment. As the runner does, each step is its own `bash -e`, and one that
# fails ends the job.
expect() {
  echo archive >release/goodbones-0.2.0-a.tar.gz
  echo script >release/install.sh
  (cd release && sha256sum goodbones-0.2.0-a.tar.gz install.sh >SHA256SUMS)
  [ -z "${DAMAGE:-}" ] || echo more >>release/goodbones-0.2.0-a.tar.gz
  : >log
  : >said
  code=0
  for step in 1 2 3 4 5; do
    bash -e "step$step" >>said 2>&1 || { code=$? && break; }
  done
  published=no
  if grep -q -- '--draft=false' log; then published=yes; fi
  deleted=$(grep -c DELETE log || :)
  if [ "$published" = "$2" ] && [ "$deleted" = "$3" ] && grep -qF -- "$4" said log &&
    { [ "$code" = 0 ] || [ "$2" = no ]; } && ! grep -q 'not expected' said; then
    echo "ok      $1"
  else
    failed=1
    printf 'FAILED  %s (exit %s, published %s, deleted %s)\n' "$1" "$code" "$published" "$deleted"
    sed 's/^/  said: /' said
    sed 's/^/  gh: /' log
  fi
}

AT=abc FOUND='' ASSETS=$names expect "a first run" yes 0 "--generate-notes"
AT=abc FOUND='7 true' ASSETS=$names expect "the draft of a run that failed" yes 1 "releases/7"
AT=abc FOUND='7 true
8 true' ASSETS=$names expect "two of them" yes 2 "releases/8"
AT=def FOUND='' ASSETS=$names expect "a tag that moved" no 0 "was moved to def"
AT=abc FOUND='' ASSETS=$names RELEASED='@goodbones/cli@0.9.0
v0.1.9
v9
v0.1.10' expect "a version above those released" yes 0 "--latest"
AT=abc FOUND='7 true' ASSETS=$names RELEASED='v0.1.0
v0.10.0' expect "a version below one released" no 0 "v0.10.0 is already released"
AT=abc FOUND='7 false' ASSETS=$names expect "a version already released" no 0 "already released"
AT=abc FOUND='' ASSETS='SHA256SUMS
install.sh' expect "a draft short of a file" no 0 "goodbones-0.2.0-a.tar.gz"
AT=abc FOUND='' ASSETS=$names CREATE=1 expect "an upload that fails" no 0 "release create"
DAMAGE=yes AT=abc FOUND='' ASSETS=$names expect "a file that is not what was built" no 0 "FAILED"

[ "$failed" = 0 ]
