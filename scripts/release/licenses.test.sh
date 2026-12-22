#!/bin/sh
# Tests that licenses.sh fails rather than leave a part out, with stubs of cargo and rustc: no
# cargo-about, no toolchain and no network.
#
#   scripts/release/licenses.test.sh

set -eu

here=$(cd "$(dirname "$0")" && pwd)
# A few small files, left to the system's own cleaning of its temporary folder.
box=$(mktemp -d)
mkdir -p "$box/bin" "$box/sysroot/share/doc/rust"

cat >"$box/bin/cargo" <<'END'
#!/bin/sh
[ "$1" = about ] || exit 0
while [ "$1" != -o ]; do shift; done
printf 'MIT License, for:\n  one 1.0.0\n\nCopyright (c) <year> <copyright holders>\n' >"$2"
END
printf '#!/bin/sh\necho "%s"\n' "$box/sysroot" >"$box/bin/rustc"
chmod 755 "$box/bin/cargo" "$box/bin/rustc"
echo '<p>The Rust &amp; Standard Library</p>' >"$box/sysroot/share/doc/rust/COPYRIGHT-library.html"

# As Vite 8 writes it.
page() {
  printf '# Licenses\n\nThe app bundles dependencies which contain the following licenses:\n'
  for package in react react-dom scheduler; do
    printf '\n## %s - 19.3.0 (MIT)\n\nMIT text of %s\n' "$package" "$package"
  done
}

failed=0
expect() { # <what> <exit code> <text said, or in the file>, over $box/page.md
  code=0
  : >"$box/out"
  PATH=$box/bin:$PATH "$here/licenses.sh" "$box/page.md" "$box/out" >"$box/said" 2>&1 || code=$?
  if [ "$code" = "$2" ] && grep -qF -- "$3" "$box/said" "$box/out"; then
    echo "ok      $1"
  else
    failed=1
    printf 'FAILED  %s (exit %s)\n' "$1" "$code"
    sed 's/^/  /' "$box/said"
  fi
}

page >"$box/page.md"
expect "all four parts" 0 "MIT text of scheduler"
for text in "MIT text of react-dom" "Copyright (c) the authors named above" "Rich Felker" "The Rust & Standard Library"; do
  expect "it holds: $text" 0 "$text"
done
page | sed 's/^The app bundles/This app contains/' >"$box/page.md"
expect "Vite words its first lines otherwise" 1 "does not begin as Vite writes it"
page | sed '/^## react-dom/,/^MIT/d' >"$box/page.md"
expect "react-dom is not named" 1 "does not name react-dom"
page | sed '/^MIT text of scheduler/d' >"$box/page.md"
expect "a package without its text" 1 "no licence text for: ## scheduler"
# Named above the sentence, so read but not written.
{ page | sed -n '/^##/p' && echo && page | sed -n '1,3p' && printf '\n## other - 1.0.0\n\ntext\n'; } |
  awk '{ print } /^##/ { print "text" }' >"$box/page.md"
expect "react is lost on the way" 1 "the file written does not name react"
: >"$box/page.md"
expect "no page" 1 "build the page first"
page >"$box/page.md"
: >"$box/sysroot/share/doc/rust/COPYRIGHT-library.html"
expect "a toolchain without its notices" 1 "the toolchain has no"

[ "$failed" = 0 ]
