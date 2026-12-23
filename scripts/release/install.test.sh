#!/bin/sh
# Tests install.sh with small fake bins, so it needs no Rust, no release and no network. It runs
# wherever install.sh does: macOS, and bare alpine and debian containers.
#
#   scripts/release/install.test.sh
#   docker run --rm --network none -v "$PWD:/repo:ro" alpine /repo/scripts/release/install.test.sh

# shellcheck disable=SC2016 # The stubs are written in single quotes, for their own shell to expand.

set -eu

here=$(cd "$(dirname "$0")" && pwd)
# Another script to test, such as a copy with a fault planted in it.
INSTALL=${INSTALL:-$here/../../install.sh}
box=$(mktemp -d)
box=$(cd "$box" && pwd -P)
trap 'rm -rf "$box"' EXIT
trap 'exit 1' HUP INT TERM

passed=0
failed=0

case "$(uname -s) $(uname -m)" in
  "Darwin arm64") target=aarch64-apple-darwin ;;
  "Darwin x86_64") target=x86_64-apple-darwin ;;
  "Linux aarch64" | "Linux arm64") target=aarch64-unknown-linux-musl ;;
  *) target=x86_64-unknown-linux-musl ;;
esac

sum() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum <"$1"; else shasum -a 256 <"$1"; fi |
    cut -d ' ' -f 1
}

# --- Releases, laid out as GitHub serves them -------------------------------------------------

fake_bin() { # <file> <name> <version>
  printf '#!/bin/sh\n[ "$1" = --version ] && echo "%s %s"\n' "$2" "$3" >"$1"
  chmod 755 "$1"
}

release() { # <version>
  folder=goodbones-$1-$target
  at=$box/releases/download/v$1
  mkdir -p "$at" "$box/pack/$folder"
  fake_bin "$box/pack/$folder/goodbones" goodbones "$1"
  fake_bin "$box/pack/$folder/goodbones-lsp" goodbones-lsp "$1"
  echo MIT >"$box/pack/$folder/LICENSE"
  tar -czf "$at/$folder.tar.gz" -C "$box/pack" "$folder"
  {
    echo "0000000000000000000000000000000000000000000000000000000000000000  goodbones-$1-some-other-target.tar.gz"
    echo "$(sum "$at/$folder.tar.gz")  $folder.tar.gz"
    echo "0000000000000000000000000000000000000000000000000000000000000000  install.sh"
  } >"$at/SHA256SUMS"
}

release 0.2.0
release 0.3.0
mkdir -p "$box/releases/latest/download"
cp "$box/releases/download/v0.3.0/SHA256SUMS" "$box/releases/latest/download/"

# A release damaged in one way each.
damaged() { cp -R "$box/releases/download/v0.3.0" "$box/$1"; }
archive=goodbones-0.3.0-$target.tar.gz
damaged tampered && echo more >>"$box/tampered/$archive"
damaged unlisted && echo "$(sum "$box/unlisted/$archive")  goodbones-0.3.0-other.tar.gz" >"$box/unlisted/SHA256SUMS"
damaged absent && rm "$box/absent/$archive"
damaged truncated && head -c 60 "$box/releases/download/v0.3.0/$archive" >"$box/truncated/$archive" &&
  echo "$(sum "$box/truncated/$archive")  $archive" >"$box/truncated/SHA256SUMS"
damaged mislabelled && cp "$box/releases/download/v0.2.0/goodbones-0.2.0-$target.tar.gz" "$box/pack/old.tar.gz" &&
  mkdir "$box/pack/wrong" && cp -R "$box/pack/goodbones-0.2.0-$target" "$box/pack/wrong/goodbones-0.3.0-$target" &&
  tar -czf "$box/mislabelled/$archive" -C "$box/pack/wrong" "goodbones-0.3.0-$target" &&
  echo "$(sum "$box/mislabelled/$archive")  $archive" >"$box/mislabelled/SHA256SUMS"

# --- PATHs ------------------------------------------------------------------------------------

# Only what install.sh may count on: a new tool it reaches for fails here first.
mkdir "$box/tools"
for tool in sh uname tr od cp mkdir mktemp tar gzip chmod mv rm sleep touch cat find; do
  ln -s "$(command -v "$tool")" "$box/tools/$tool"
done
if command -v sysctl >/dev/null 2>&1; then ln -s "$(command -v sysctl)" "$box/tools/sysctl"; fi
# macOS's shasum is a perl script that finds perl itself; its /sbin/sha256sum is not in every release.
mkdir "$box/sums"
for tool in sha256sum shasum openssl; do
  if command -v "$tool" >/dev/null 2>&1; then
    ln -s "$(command -v "$tool")" "$box/sums/$tool"
    break
  fi
done

stub() { # <folder> <name>, its body on stdin
  mkdir -p "$box/$1"
  { echo '#!/bin/sh' && cat; } >"$box/$1/$2"
  chmod 755 "$box/$1/$2"
}
serve='case $url in https://github.com/dataquail/goodbones/releases/*) ;; *) exit 9 ;; esac
file='$box'/releases/${url#https://github.com/dataquail/goodbones/releases/}
echo "$url" >>'$box'/asked
[ -f "$file" ] || exit 22
cp "$file" "$out"'
stub curl curl <<END
case "\$*" in *"--proto =https "*"--speed-limit "*"--speed-time "*) ;; *) exit 8 ;; esac
while [ \$# -gt 0 ]; do case \$1 in -o) out=\$2; shift ;; https:*) url=\$1 ;; esac; shift; done
$serve
END
for name in wget careless; do
  stub $name wget <<END
[ "\$1 \$2 \$3 \$4 \$5 \$6" = "-q -t 3 -T 30 -O" ] || exit 8
[ $name = wget ] || echo "wget: note: TLS certificate validation not implemented" >&2
out=\$7 url=\$8
$serve
END
done
for name in curl wget; do
  echo "echo '$name was run' >>$box/asked; exit 7" | stub offline "$name"
done
# Fetches the first file, then hangs a moment, half way through the archive.
stub slow curl <<END
while [ \$# -gt 0 ]; do case \$1 in -o) out=\$2; shift ;; https:*) url=\$1 ;; esac; shift; done
case \$url in *.tar.gz) echo half >"\$out"; touch $box/downloading; sleep 2; exit 0 ;; esac
$serve
END

# --- The harness ------------------------------------------------------------------------------

online=$box/curl:$box/tools:$box/sums
offline=$box/offline:$box/tools:$box/sums

# run <PATH> <argument>...: leaves `code`, and stdout and stderr in $box/out and $box/err.
run() {
  path=$1
  shift
  rm -f "$box/asked"
  code=0
  (cd "$box" && PATH=$path HOME=$box/home "$box/tools/sh" "$INSTALL" "$@" >"$box/out" 2>"$box/err") || code=$?
}

check() { # <what> <command>...
  what=$1
  shift
  if "$@"; then
    passed=$((passed + 1))
  else
    failed=$((failed + 1))
    printf 'FAILED %s: %s\n' "$case" "$what"
    printf '  exit %s\n' "$code"
    sed 's/^/  out: /' "$box/out"
    sed 's/^/  err: /' "$box/err"
  fi
}
exits() { check "exits $1" [ "$code" = "$1" ]; }
holds() { # <folder> <version>
  check "goodbones is $2" [ "$("$1/goodbones" --version 2>&1)" = "goodbones $2" ]
  check "goodbones-lsp is $2" [ "$("$1/goodbones-lsp" --version 2>&1)" = "goodbones-lsp $2" ]
  leaves_nothing "$1"
}
leaves_nothing() { # Nothing of the working folder.
  check "no working folder is left" [ -z "$(find "$1" -name '.goodbones*' 2>/dev/null)" ]
}
says() { check "says \"$1\"" grep -qF -- "$1" "$box/out" "$box/err"; }
asked() { check "asked for $1 files" [ "$(cat "$box/asked" 2>/dev/null | wc -l | tr -d ' ')" = "$1" ]; }

# --- Installing -------------------------------------------------------------------------------

case="fresh, through curl"
run "$online" --version 0.2.0 --to "$box/a/bin"
exits 0 && holds "$box/a/bin" 0.2.0 && asked 2
says "installed goodbones 0.2.0 in $box/a/bin"

case="a repeat"
run "$offline" --version 0.2.0 --to "$box/a/bin"
exits 0 && holds "$box/a/bin" 0.2.0 && asked 0
says "goodbones 0.2.0 is already in"

case="an upgrade, to the latest"
run "$online" --to "$box/a/bin"
exits 0 && holds "$box/a/bin" 0.3.0 && asked 2

case="the latest, already there"
run "$online" --to "$box/a/bin"
exits 0 && holds "$box/a/bin" 0.3.0 && asked 1
says "goodbones 0.3.0 is already in"

case="a downgrade, with a v"
run "$online" --version v0.2.0 --to "$box/a/bin"
exits 0 && holds "$box/a/bin" 0.2.0

case="only one of the two is there"
rm "$box/a/bin/goodbones-lsp"
run "$online" --version 0.2.0 --to "$box/a/bin"
exits 0 && holds "$box/a/bin" 0.2.0 && asked 2

case="a mixed pair"
fake_bin "$box/a/bin/goodbones-lsp" goodbones-lsp 0.1.0
run "$online" --version 0.2.0 --to "$box/a/bin"
exits 0 && holds "$box/a/bin" 0.2.0

case="a bin of another platform is replaced and never run"
# The start of an ELF file on macOS, of a Mach-O one elsewhere: no kernel here runs it, and a shell
# then takes it for a script.
case $target in *darwin) magic='\177ELF\n' ;; *) magic='\317\372\355\376\n' ;; esac
# shellcheck disable=SC2059 # The magic is a format.
{ printf "$magic" && echo "echo ran >$box/ran" && echo 'echo goodbones 0.2.0'; } >"$box/a/bin/goodbones"
chmod 755 "$box/a/bin/goodbones"
run "$online" --version 0.2.0 --to "$box/a/bin"
exits 0 && holds "$box/a/bin" 0.2.0
check "it was not run" [ ! -e "$box/ran" ]

case="through wget"
run "$box/wget:$box/tools:$box/sums" --version 0.2.0 --to "$box/w/bin"
exits 0 && holds "$box/w/bin" 0.2.0 && asked 2

case="prepare, with node_modules/.bin already there"
mkdir -p "$box/project/node_modules/.bin" "$box/project/scripts"
cp "$INSTALL" "$box/project/scripts/install-goodbones.sh"
echo other >"$box/project/node_modules/.bin/other"
prepare() {
  rm -f "$box/asked"
  code=0
  (cd "$box/project" && PATH=$1 "$box/tools/sh" scripts/install-goodbones.sh --version 0.2.0 --to node_modules/.bin \
    >"$box/out" 2>"$box/err") || code=$?
}
prepare "$online"
exits 0 && holds "$box/project/node_modules/.bin" 0.2.0
check "the other bins stay" [ -f "$box/project/node_modules/.bin/other" ]
prepare "$offline"
exits 0 && asked 0

case="prepare, with no node_modules"
rm -rf "$box/project/node_modules"
prepare "$online"
exits 0 && holds "$box/project/node_modules/.bin" 0.2.0

case="a path with spaces and a leading dash"
run "$online" --version 0.2.0 --to "-a b/c d"
exits 0 && holds "$box/-a b/c d" 0.2.0
run "$offline" --version 0.2.0 --to "-a b/c d"
exits 0 && asked 0

case="the default folder"
run "$online" --version 0.2.0
exits 0 && holds "$box/home/.local/bin" 0.2.0
says "is not on your PATH"

case="from a folder"
run "$offline" --from "$box/releases/download/v0.3.0" --to "$box/f/bin"
exits 0 && holds "$box/f/bin" 0.3.0 && asked 0

case="two at once"
pids=''
for n in 1 2 3 4; do
  (PATH=$online "$box/tools/sh" "$INSTALL" --version 0.2.0 --to "$box/many/bin" >"$box/many.$n" 2>&1) &
  pids="$pids $!"
done
for pid in $pids; do
  code=0
  wait "$pid" || code=$?
  exits 0
done
holds "$box/many/bin" 0.2.0

case="a killed run's folder, a day later"
left=$box/w/bin/.goodbones
mkdir "$left.oldrun" "$left.newrun" "$left.others" "$left.oldrun.1"
touch "$left.oldrun/of-install-goodbones" "$left.newrun/of-install-goodbones" "$left.oldrun.1/of-install-goodbones"
touch -t 202001010000 "$left.oldrun" "$left.others" "$left.oldrun.1"
run "$online" --version 0.3.0 --to "$box/w/bin"
exits 0
check "it is removed" [ ! -e "$left.oldrun" ]
check "a recent one stays" [ -d "$left.newrun" ]
check "one that no run marked stays" [ -d "$left.others" ]
check "one of another name stays" [ -d "$left.oldrun.1" ]
rm -r "$left.newrun" "$left.others" "$left.oldrun.1"
holds "$box/w/bin" 0.3.0

# --- Failing, and leaving what was there ------------------------------------------------------

mkdir -p "$box/kept"
fake_bin "$box/kept/goodbones" goodbones 0.2.0
fake_bin "$box/kept/goodbones-lsp" goodbones-lsp 0.2.0

for how in "tampered|the checksum of $archive is wrong" "unlisted|SHA256SUMS lists no" \
  "absent|there is no $archive in" "truncated|could not unpack" "mislabelled|does not run here"; do
  case="a release that is ${how%%|*}"
  run "$offline" --version 0.3.0 --from "$box/${how%%|*}" --to "$box/kept"
  exits 1 && holds "$box/kept" 0.2.0 && says "${how#*|}"
done

for with in curl wget; do
  case="an unknown version, through $with"
  run "$box/$with:$box/tools:$box/sums" --version 9.9.9 --to "$box/kept"
  exits 1 && holds "$box/kept" 0.2.0
  says "there is no release 9.9.9: see https://github.com/dataquail/goodbones/releases"
done

case="a wget that takes any certificate"
run "$box/careless:$box/tools:$box/sums" --version 0.3.0 --to "$box/kept"
exits 3 && holds "$box/kept" 0.2.0
says "does not check who it downloads from"

# Another run, of 0.2.0, that moves its goodbones-lsp in just after this one has moved both.
real_mv=$(command -v mv)
stub meddler mv <<END
$real_mv "\$@" || exit
case \$3 in */goodbones) cp "$box/pack/goodbones-0.2.0-$target/goodbones-lsp" "\$3-lsp" ;; esac
END
case="another version put there at the same time"
run "$box/meddler:$online" --version 0.3.0 --to "$box/mixed"
exits 1 && says "another run was installing into" && leaves_nothing "$box/mixed"
run "$online" --version 0.3.0 --to "$box/mixed"
exits 0 && holds "$box/mixed" 0.3.0

case="two versions at once"
silent=0
for n in 1 2 3 4 5 6 7 8 9 10; do
  codes=''
  for v in 0.2.0 0.3.0; do
    (
      code=0
      PATH=$online "$box/tools/sh" "$INSTALL" --version "$v" --to "$box/race" >/dev/null 2>&1 || code=$?
      echo "$code" >"$box/race.$v"
    ) &
  done
  wait
  codes="$(cat "$box/race.0.2.0") $(cat "$box/race.0.3.0")"
  one=$("$box/race/goodbones" --version) && two=$("$box/race/goodbones-lsp" --version)
  if [ "${one#* }" != "${two#* }" ] && [ "$codes" = "0 0" ]; then silent=$((silent + 1)); fi
done
check "a mixed pair is never silent" [ "$silent" = 0 ]
leaves_nothing "$box/race"

case="no network"
run "$offline" --version 0.3.0 --to "$box/kept"
exits 1 && holds "$box/kept" 0.2.0
says "could not download"

case="a latest release of something else"
mv "$box/releases/latest" "$box/releases/later"
run "$online" --to "$box/kept"
exits 1 && holds "$box/kept" 0.2.0
says "name one with --version"
mv "$box/releases/later" "$box/releases/latest"

for signal in HUP TERM; do
  case="$signal, half way through a download"
  rm -f "$box/downloading"
  PATH=$box/slow:$box/tools:$box/sums "$box/tools/sh" "$INSTALL" --version 0.3.0 --to "$box/kept" \
    >"$box/out" 2>"$box/err" &
  pid=$!
  tries=0
  while [ ! -e "$box/downloading" ] && [ "$tries" -lt 20 ]; do
    sleep 1
    tries=$((tries + 1))
  done
  kill -s "$signal" "$pid"
  code=0
  wait "$pid" || code=$?
  if [ "$signal" = HUP ]; then exits 129; else exits 143; fi
  holds "$box/kept" 0.2.0
done

case="a folder where the bin goes"
mkdir -p "$box/folder/goodbones"
run "$online" --version 0.2.0 --to "$box/folder"
exits 1 && says "is a folder" && leaves_nothing "$box/folder"

case="a folder that cannot be made"
echo file >"$box/file"
run "$online" --version 0.2.0 --to "$box/file/bin"
exits 1 && says "could not create"

# --- What it cannot do here -------------------------------------------------------------------

echo 'case $1 in -s) echo FreeBSD ;; -m) echo amd64 ;; esac' | stub freebsd uname
case="a platform with no bin"
run "$box/freebsd:$online" --version 0.2.0 --to "$box/none"
exits 3 && says "FreeBSD on amd64" && says "cargo install --locked --git https://github.com/dataquail/goodbones --tag v0.2.0"
says "from ~/.cargo/bin to $box/none"
check "nothing was made" [ ! -e "$box/none" ]

case="a platform with no bin, and one built there"
run "$box/freebsd:$offline" --version 0.2.0 --to "$box/kept"
exits 0 && says "goodbones 0.2.0 is already in" && asked 0
run "$box/freebsd:$offline" --version 0.3.0 --to "$box/kept"
exits 3 && holds "$box/kept" 0.2.0

mkdir "$box/built"
case="a platform with no bin, and a bin of another platform"
# shellcheck disable=SC2059 # The magic is a format.
{ printf "$magic" && echo "echo ran >$box/ran"; } >"$box/built/goodbones"
chmod 755 "$box/built/goodbones"
run "$box/freebsd:$offline" --version 0.2.0 --to "$box/built"
exits 3
check "it was not run" [ ! -e "$box/ran" ]

echo 'case $1 in -s) echo MINGW64_NT-10.0 ;; -m) echo x86_64 ;; esac' | stub windows uname
case="Windows"
run "$box/windows:$online" --version 0.2.0 --to "$box/none"
exits 3 && says "WSL"

echo 'case $1 in -s) echo Darwin ;; -m) echo x86_64 ;; esac' | stub rosetta uname
echo 'echo 1' | stub rosetta sysctl
case="a shell under Rosetta"
run "$box/rosetta:$online" --version 0.7.0 --to "$box/none" --from "$box/tampered"
says "goodbones-0.7.0-aarch64-apple-darwin.tar.gz"

case="nothing to download with"
run "$box/tools:$box/sums" --version 0.2.0 --to "$box/none2"
exits 3 && says "install curl, and ca-certificates"
check "nothing was made" [ ! -e "$box/none2" ]

case="nothing to check a sum with"
run "$box/curl:$box/tools" --version 0.2.0 --to "$box/none2"
exits 3 && says "SHA-256"

# --- Usage ------------------------------------------------------------------------------------

for wrong in "--version" "--version --to" "--version 0.2" "--version 1.2.3.4" "--version 0.2.0-rc.1" \
  "--version latest" "--to" "--from" "--wat" "0.2.0"; do
  case="usage: $wrong"
  # shellcheck disable=SC2086 # Several arguments in one string.
  run "$offline" $wrong
  exits 2 && says "usage: install.sh" && asked 0
done
case="--help"
run "$offline" --help
exits 0 && says "usage: install.sh"

printf '%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" = 0 ]
