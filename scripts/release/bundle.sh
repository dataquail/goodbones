#!/bin/sh
# Puts a release's files together: exactly the four archives of this version, install.sh, and a
# SHA256SUMS over all five. Fails when an archive is missing or a file is there that is not one.
#
#   scripts/release/bundle.sh <folder holding the archives>

set -eu

cd "$(dirname "$0")/../.."
root=$PWD
version=$(scripts/release/version.sh)
cd "$1"
rm -f SHA256SUMS

expected=$(
  for target in aarch64-apple-darwin aarch64-unknown-linux-musl \
    x86_64-apple-darwin x86_64-unknown-linux-musl; do
    printf 'goodbones-%s-%s.tar.gz\n' "$version" "$target"
  done
)
found=$(find . -mindepth 1 | sed 's|^\./||' | LC_ALL=C sort)
[ "$found" = "$expected" ] || {
  printf 'bundle: expected exactly\n%s\nbundle: and found\n%s\n' "$expected" "$found" >&2
  exit 1
}

cp "$root/install.sh" .
for file in $expected install.sh; do
  if command -v sha256sum >/dev/null 2>&1; then
    sum=$(sha256sum <"$file")
  else
    sum=$(shasum -a 256 <"$file")
  fi
  printf '%s  %s\n' "${sum%% *}" "$file"
done >SHA256SUMS
cat SHA256SUMS
