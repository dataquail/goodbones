# 6. A file that does not parse fails the check, and holds what depends on it

Status: accepted, 2026-12-24. Decides
[#332](https://github.com/dataquail/goodbones/issues/332). Supersedes, in
[ADR 3](0003-a-rust-engine.md), what a file that does not parse is ("empty facts, as for
TypeScript, plus this limit"), and the consequence of
[ADR 5](0005-javascript-and-declaration-files.md) that names #332.

## Context

A file its pack could not parse had no facts, and nothing told it apart from a file that holds
nothing. Three things followed, all in silence:

- `check` passed. No rule about imports, members, surface or the graph has a say over no facts.
- `baseline` dropped the entries of the file, and `check` called them fixed.
- `objectives clear` took the file's holdouts for cleared. With the ledger saved, `check` passed; and
  the file, once it was mended, brought its holdouts back as growth.

The TypeScript engine did the same, which was the reason to keep it. That engine is gone.

What it would cost to say so was measured. Over the sources that repositories using goodbones name
in a scope, no file was refused. Of about 127,000 files of installed npm packages the TypeScript pack
refused 20, 18 of which TypeScript's own parser refuses too. Of 26,395 Rust files of published crates
the Rust pack refused 9, 4 of them valid only in an edition before 2021.

## Decision

1. **A pack says whether it could parse a file, beside the facts it read** (`Extraction::unparsed`).
   It is no fact and no limit: a limit says what a pack does not see in a file it read. A pack answers
   `true` only for source it was sure to have in front of it.
2. **`check` names every such file and fails,** in the text and in `unparsed` of `--json`. There is no
   key to allow it. The way out is the one there is for a file goodbones is not to read: a
   `resolve.scopes` pattern that does not cover it. The message says that goodbones could not parse
   the file, not that the file is wrong: some are valid in a dialect no pack reads.
3. **Only a file of an ending some loaded pack reads can be unparsed.** A campaign's
   `scope.extensions` may bring in any other, such as `.vue`, which nobody said could be parsed. A `.js` file that the first scope to match hands to
   the Rust pack is one, though: its content was read by nobody, and a scope of its own mends that.
4. **What is not known is not called fixed.** While a file is unparsed, no baseline entry is stale and
   `baseline` writes nothing. That is so for every entry, because a cycle's names one file and is cut
   in another.
5. **A campaign that needs what is in the file is held.** `check` fails for it and compares it with no
   ledger. `clear`, `concede`, `attest`, `note` and `status --changed`, with `--hotfix` or without, refuse
   before they write a byte. `status`, `conformance`, `explain` and the page still show it, and say that
   its numbers are not whole.
6. **It is held by any file in its own scope,** also one that `check` does not list because only the
   campaign's `scope.extensions` takes it in.
7. **A campaign needs what is in a file if one of its terms can be answered otherwise by a refused
   parse:**
   - `imports`, `exports`, `members` and `fn` read the facts, and an end state is made of the first
     three. One of `structure` alone reads only where files are.
   - `syntax` reads another parser's tree, which recovers from errors. What it finds in a broken file
     may be right, and it may be moved or lost, so holding is the cautious choice.
   - `report` reads another tool's output, but keys each diagnostic by the declaration around it, which
     it asks that same tree for. So it holds at `holdout: declaration` and `match`, and not at `file`
     or as a measure.
   - `path`, `requires`, `content`, `lines`, `files` and `command` read no parse, and never hold.
8. **A base tree that holds a campaign does not hold the head.** `status --changed --base` judges that
   campaign by its ledgers, as it does without `--base`, and says so. So a change can mend a file, and
   a holdout it adds with the repair is still caught.
9. **An open document keeps the last facts that parsed,** as before, and does not hold its campaign
   meanwhile: most documents do not parse halfway through a line. One that never parsed holds it as
   the disk's does.

## Consequences

- A policy can fail that passed: on a file nobody could read, which no rule had judged.
- One broken file in a large scope stops the ledgers of every campaign over it that reads facts. It is
  one file to mend, and the alternative loses holdouts for good.
- A Svelte component is parsed one `<script>` at a time, and only those at its head are certainly its
  own. One behind markup, `<svelte:options>` or `<style>` may be a string or a block of data, so where
  it does not parse, nothing says so. In 2,408 components with a script, all but one begin with it.
- `<script lang="coffee">`, Flow that neither parse accepts, and Rust that only an edition before
  2021 accepts are reported, and are left out by a scope. A file left out has its imports unread, in silence
  ([#338](https://github.com/dataquail/goodbones/issues/338)).
- An error a parser goes on after, such as a name declared twice, leaves the facts whole, and is for the
  compiler to report.
