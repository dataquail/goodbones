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
   `resolve.scopes` pattern that does not cover it, and, since [ADR 7](0007-what-a-file-says-and-the-rules-over-it.md),
   no node's `imports`, `members` or `surface` over it. The message says that goodbones could not parse
   the file, not that the file is wrong: some are valid in a dialect no pack reads. A manifest has no
   such way out, since no scope pattern is about one: it has to be mended.
3. **Where facts are read, what the pack says is believed,** whatever the file's ending. The files read
   are the walked ones of an ending some loaded pack names, and those of any ending that a campaign's
   `scope.extensions` takes in, each where a scope hands it to a pack. So a `.vue` file that a scope
   hands to the TypeScript pack, and a `.js` file handed to the Rust pack, are unparsed: their content
   was read by nobody. A file that no scope covers is never opened for this.
4. **What is not known is not called fixed.** While a file is unparsed, no baseline entry is stale and
   `baseline` writes nothing. That is so for every entry, because a cycle's names one file and is cut
   in another.
5. **A campaign that needs what is in the file is held.** `check` fails for it and compares it with no
   ledger. `clear`, `concede`, `attest`, `note` and `status --changed`, with `--hotfix` or without, refuse
   before they write a byte. `status`, `conformance`, `explain` and the page still show it, and say that
   its numbers are not whole.
6. **It is held by any file of the evaluation that was refused,** and not only by those in its scope.
   Where an import leads can be decided by a file far from the one that states it: a Rust module that
   declares others, a member's `Cargo.toml`, a `package.json` or a `tsconfig.json`. To follow which
   file decided what would be a rule for each case. This one has none, and costs little, since `check`
   is red until the file is mended anyway. What a resolver reads by itself counts too, though no root
   holds it (`ModuleResolver::unparsed`): `check` names it by its path, which starts with `../` where
   the file is above the policy's root, and `baseline` refuses. A `package.json` is judged by the
   parser the resolver has, so one that a stricter parser refuses passes. An empty one does not: the
   resolver answers no import that leads through it, and its holdouts would be lost. The
   exception is the way out: a source that the scopes leave out holds nothing.
7. **A campaign needs what is in a file if one of its terms can be answered otherwise by a refused
   parse,** and is held only then:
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

10. **What may have been the component's own script holds its ledger entries, and fails nothing by
    itself.** Only the scripts at the head of a Svelte component are certainly its own; comments and
    `<svelte:options>` may stand before them. A refused one there, or one whose tag never ends, is
    unparsed. One behind markup, `<style>` or text may be data in a valid component, and so may a
    `</script>` that nothing opens, which is what `<scrpt>` leaves. `check` does not report those, for
    it would be wrong of valid components. But if a ledger or baseline entry in such a component would
    otherwise go stale, or a record be surpassed, the campaign is held, or the baseline not written,
    and each entry is named with the reason. Such a component may be valid and the entry gone for good,
    so the way through is to edit the ledger or the baseline by hand, which the message says how to do.
    `concede` is no way through: it adds holdouts, and it writes nothing while the campaign is held.

## Consequences

- A policy can fail that passed: on a file nobody could read, which no rule had judged.
- One broken file stops the ledgers of every campaign of the repository that reads facts, also of one
  that it could not have changed. It is one file to mend, and the alternative loses holdouts for good.
- Each walked file that a scope covers is parsed, whether or not a rule asks for its facts. Under a
  policy whose rules read no facts, that is a parse that was not made before.
- Holdouts can still be lost, in silence, where every file that was read parses:
  - both tags of a script are mistyped (`<scrpt>` … `</scrpt>`), which is markup to every reader; a
    head script is given a `type` that says it holds data; or an unclosed comment swallows a script;
  - a component is renamed, and its script broken behind markup, in one change: no entry names it by
    its new path;
  - a source that the scopes leave out does not parse, or stops parsing: it is not judged, and an
    import that leads through it may resolve otherwise;
  - a manifest parses and says something else, as an emptied `tsconfig.json` does, or something
    goodbones cannot take in, as a `Cargo.toml` without a name;
  - a file is missing, and not broken, as when `node_modules` is not installed and an import leads
    through a package or a `tsconfig.json` from there ([#343](https://github.com/dataquail/goodbones/issues/343)).
- The Rust limit on editions reaches every file of the `mod` trees and targets of the workspace, also
  outside the roots, such as a bench. A scope that names only the sources, such as `^src/`, leaves
  the others out.
- `<script lang="coffee">`, Flow that neither parse accepts, and Rust that only an edition before
  2021 accepts are reported, and are left out by a scope. A file left out has its imports unread, and `check` fails where a node states a rule
  over it ([#338](https://github.com/dataquail/goodbones/issues/338)).
- An error a parser goes on after, such as a name declared twice, leaves the facts whole, and is for the
  compiler to report.
