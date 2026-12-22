#!/bin/sh
# Installs an archive through install.sh and runs what it holds, as a user on this machine would:
# with no network, Node or Rust. Runs on macOS, and in bare alpine and debian containers.
#
#   scripts/release/smoke.sh <folder holding an archive and its SHA256SUMS>

set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
dist=$(cd "$1" && pwd)
version=$("$root/scripts/release/version.sh" "$root/Cargo.toml")
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT

fail() {
  printf 'smoke: FAILED %s\n' "$1" >&2
  [ ! -s "$box/said" ] || sed 's/^/  /' "$box/said" >&2
  exit 1
}
ok() { echo "ok  $1"; }

# expect <exit code> <what> <text said, or nothing> <command>...
expect() {
  code=$1 what=$2 text=$3
  shift 3
  got=0
  "$@" >"$box/said" 2>&1 </dev/null || got=$?
  [ "$got" = "$code" ] || fail "$what: exit $got, not $code"
  [ -z "$text" ] || grep -qF -- "$text" "$box/said" || fail "$what: it does not say \"$text\""
  ok "$what"
}

bin=$box/bin
expect 0 "install.sh installs it" "installed goodbones $version" \
  sh "$root/install.sh" --version "$version" --from "$dist" --to "$bin"
expect 0 "goodbones --version" "goodbones $version" "$bin/goodbones" --version
expect 0 "goodbones-lsp --version" "goodbones-lsp $version" "$bin/goodbones-lsp" --version
if [ "$(uname -s)" = Darwin ]; then
  # package.sh signs both. Apple silicon refuses to run one whose signature is broken.
  expect 0 "their signatures" "" codesign --verify --strict "$bin/goodbones" "$bin/goodbones-lsp"
fi

# --- A policy in YAML -------------------------------------------------------------------------

mkdir -p "$box/yaml/src/domain" "$box/yaml/src/web" "$box/js/src"
cd "$box/yaml"
cat >architecture.yaml <<'END'
resolve:
  scopes:
    - { files: "", language: typescript, options: { tsconfig: tsconfig.json } }
  unresolved: "off"
tree:
  src/:
    children:
      domain/: { layout: open, imports: { allow: ["src/domain/**"], message: "the domain names nothing else" } }
      web/: { layout: open }
END
echo '{ "compilerOptions": {} }' | tee tsconfig.json >"$box/js/tsconfig.json"
echo 'export const price = 1;' >src/domain/price.ts
echo 'import { price } from "../domain/price.js"; export const page = price;' >src/web/page.ts
expect 0 "check passes" "" "$bin/goodbones" check src
echo 'import { page } from "../web/page.js"; export const bad = page;' >src/domain/bad.ts
expect 1 "check fails on a violation" "src/domain/bad.ts" "$bin/goodbones" check src
rm src/domain/bad.ts

# The page is in the bin, and written with the documents beside it.
expect 0 "browse build" "" "$bin/goodbones" browse build --out "$box/site" --no-nudge src
for file in index.html __goodbones/atlas.json; do
  [ -s "$box/site/$file" ] || fail "browse build wrote no $file"
done
[ ! -e "$box/site/license.md" ] || fail "the page carries license.md"

# --- One in JavaScript, with a campaign: QuickJS and tree-sitter, the C in the bin ---------------

cd "$box/js"
cat >architecture.config.mjs <<'END'
const campaign = (pattern, source) => ({
  why: "why", how: "how", scope: ["src/**"],
  objectives: { it: { holdout: "match", match: { syntax: { pattern } }, probes: { fires: [{ path: "src/p.ts", source }] } } },
});
export default {
  resolve: { scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }], unresolved: "off" },
  campaigns: { "no-throw": campaign("throw new Error($$$)", "throw new Error('x');") },
  tree: { "src/": { layout: "open", children: {} } },
};
END
echo 'export const f = () => { throw new Error("x"); };' >src/a.ts
expect 1 "a campaign counts what it finds" "(1 hit)" "$bin/goodbones" check src
expect 0 "objectives clear records it" "" "$bin/goodbones" objectives clear no-throw src
expect 0 "check passes with the ledger" "" "$bin/goodbones" check src
