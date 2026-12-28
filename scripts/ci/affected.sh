#!/usr/bin/env bash
# Which jobs of ci.yml the files of a change can affect. Takes one path a line, and prints
# `<group>=true|false` for each group of jobs:
#
#   git diff --name-only --no-renames main... | scripts/ci/affected.sh
#
# It lists what is safe to skip: a path it does not name runs every job, and so does no path at all.
# A job that begins to read `docs/`, `website/` or `e2e/` is added to the case of that folder.
set -euo pipefail

page=false check=false rust=false e2e=false seen=false

while IFS= read -r path || [[ -n "$path" ]]; do
  [[ -n "$path" ]] || continue
  seen=true
  case "$path" in
    # Prose, which no job reads.
    docs/* | AGENTS.md | CLAUDE.md | README.md | RELEASE.md) ;;
    # `check` builds the site, and checks its links.
    website/*) check=true ;;
    e2e/*) page=true check=true e2e=true ;;
    *) page=true check=true rust=true e2e=true ;;
  esac
done

if [[ "$seen" == false ]]; then
  page=true check=true rust=true e2e=true
fi

printf '%s\n' "page=$page" "check=$check" "rust=$rust" "e2e=$e2e"
