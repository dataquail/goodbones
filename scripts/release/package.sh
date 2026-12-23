#!/bin/sh
# Packs what was built for one target as the archive install.sh takes (its header says what every
# release keeps to), with a SHA256SUMS of its own beside it.
#
#   scripts/release/package.sh <target> <folder of the bins> <THIRD-PARTY-LICENSES> <out folder>

set -eu

target=$1
bins=$2
licenses=$3
out=$4

root=$(cd "$(dirname "$0")/../.." && pwd)
version=$("$root/scripts/release/version.sh" "$root/Cargo.toml")
name=goodbones-$version-$target

mkdir -p "$out"
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
mkdir "$staging/$name"
cp "$bins/goodbones" "$bins/goodbones-lsp" "$root/LICENSE" "$staging/$name/"
[ -s "$licenses" ] || {
  printf 'package: %s is missing or empty\n' "$licenses" >&2
  exit 1
}
cp "$licenses" "$staging/$name/THIRD-PARTY-LICENSES"
chmod 755 "$staging/$name/goodbones" "$staging/$name/goodbones-lsp"
case $target in
  *-apple-darwin)
    # Apple's linker signs an arm64 bin ad hoc and leaves an x86_64 one unsigned. Both are signed
    # here, so that the two archives are alike and smoke.sh can hold both to it.
    codesign --force --sign - "$staging/$name/goodbones" "$staging/$name/goodbones-lsp"
    ;;
esac

# macOS's tar otherwise adds a `._` file for each extended attribute.
COPYFILE_DISABLE=1 tar -czf "$out/$name.tar.gz" -C "$staging" "$name"
cd "$out"
if command -v sha256sum >/dev/null 2>&1; then
  sum=$(sha256sum <"$name.tar.gz")
else
  sum=$(shasum -a 256 <"$name.tar.gz")
fi
printf '%s  %s\n' "${sum%% *}" "$name.tar.gz" >SHA256SUMS
