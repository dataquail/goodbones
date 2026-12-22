#!/bin/sh
# Prints the version of `[workspace.package]` in a Cargo.toml, and refuses one that is not x.y.z:
# install.sh takes no other, and a prerelease would become the latest release.
#
#   scripts/release/version.sh [<Cargo.toml>]

set -eu

manifest=${1:-Cargo.toml}
version=$(awk '
  /^[[:space:]]*\[/ { inside = ($0 ~ /^[[:space:]]*\[workspace\.package\][[:space:]]*(#.*)?$/) }
  inside && /^[[:space:]]*version[[:space:]]*=/ { split($0, part, "\""); print part[2]; exit }
' "$manifest")

printf '%s\n' "$version" | grep -Eqx '(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)' || {
  printf 'version: the [workspace.package] version of %s is "%s", not x.y.z\n' "$manifest" "$version" >&2
  exit 1
}
printf '%s\n' "$version"
