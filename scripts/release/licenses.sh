#!/bin/sh
# Writes THIRD-PARTY-LICENSES: the notices of all that the two bins carry and goodbones did not
# write. Generated for each release and never committed. Needs cargo-about 0.9.3, and fails when a
# part is missing rather than leave it out.
#
#   scripts/release/licenses.sh <the page's license.md, from Vite> <out file>

set -eu

page=$1
out=$2
cd "$(dirname "$0")/../.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fail() {
  printf 'licenses: %s\n' "$1" >&2
  exit 1
}

# The page: what Vite bundled, a heading for each package and its licence's text below.
[ -s "$page" ] || fail "$page is missing or empty: build the page first"
for package in react react-dom; do
  grep -q "^## $package - " "$page" || fail "$page does not name $package, which the page bundles"
done
# What the packages follow below. Without it there would be nothing to cut them out by.
grep -q '^The app bundles' "$page" || fail "$page does not begin as Vite writes it"
bare=$(awk '
  /^## .* - [0-9]/ { if (package && !text) print package; package = $0; text = 0; next }
  NF { text = 1 }
  END { if (package && !text) print package }
' "$page")
[ -z "$bare" ] || fail "$page has no licence text for: $bare"

# The crates, and QuickJS and the tree-sitter grammars with the crates that carry them. Offline
# once they are fetched, so the same tree gives the same file.
cargo fetch --locked --quiet
cargo about generate --workspace --all-features --frozen --fail -o "$work/crates" about.hbs
[ -s "$work/crates" ] || fail "cargo-about wrote nothing"

# Rust's own notices for its standard library, as text.
library=$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html
[ -s "$library" ] || fail "the toolchain has no $library"
sed -e 's/<[^>]*>//g' -e 's/&lt;/</g' -e 's/&gt;/>/g' -e 's/&quot;/"/g' -e "s/&#x27;/'/g" \
  -e "s/&#39;/'/g" -e 's/&amp;/\&/g' "$library" | cat -s >"$work/library"

part() { printf '\n%s\n%s\n%s\n\n' "$rule" "$1" "$rule"; }
rule='================================================================================'

mkdir -p "$(dirname "$out")"
{
  echo "goodbones is under the MIT licence, in LICENSE. Its two bins also carry the software below,"
  echo "each part under its own licence."
  part "1. Crates, with the C code some of them carry"
  # A crate that ships no licence file gets the standard text, whose blank names its authors.
  sed 's/^Copyright (c) <year> <copyright holders>$/Copyright (c) the authors named above/' "$work/crates"
  part "2. The page of \`goodbones browse\`"
  sed '1,/^The app bundles/d' "$page"
  # Of musl 1.2.5, which Rust 1.100.1 carries for its musl targets.
  part "3. musl, in the Linux bins"
  cat scripts/release/musl-COPYRIGHT
  part "4. The Rust standard library"
  cat "$work/library"
} >"$work/all"
# The page's part, as it was written and not as it was read.
sed -n '/^2\. The page of/,/^3\. musl/p' "$work/all" >"$work/page"
for package in react react-dom; do
  grep -q "^## $package - " "$work/page" || fail "the file written does not name $package"
done
mv "$work/all" "$out"
