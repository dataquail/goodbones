# 5. JavaScript and declaration files are source

Status: accepted, 2026-12-23. Decides
[#317](https://github.com/dataquail/goodbones/issues/317). Supersedes the `extensions` and
`ignoredFiles` of the TypeScript pack in [ADR 3](0003-a-rust-engine.md) ("What in the ports and
facts is TypeScript's"). Superseded in part by [ADR 6](0006-a-file-that-does-not-parse.md): the
consequence that names #332.

## Context

The TypeScript pack walked `.ts`, `.tsx`, `.mts`, `.cts` and `.svelte`, and dropped `.d.ts`. A
stray `.js` file in a closed folder was held by no rule, and nothing said so. The oxlint plugin did
judge those files, so when it went ([ADR 4](0004-the-cutover.md)) its users lost a rule they had.

Walking them all has a cost that was measured on repositories that use goodbones. A compiler writes
these files, often beside the source it read. One repository has 26 findings from files that its
install generates, and 5,400 once each source has its output beside it. Git ignores every one of
them. oxlint never saw them, because it reads `.gitignore`.

## Decision

1. **The TypeScript pack walks `.js`, `.jsx`, `.mjs`, `.cjs`, `.d.ts`, `.d.mts` and `.d.cts`,** with
   no key to ask for it. The defect was the silence, and an opt-in would keep it for whoever does
   not know to ask.
2. **A pack names the endings a tool may write** (`Language::emitted_endings`, in place of
   `ignored_files`), and the core knows no language's. TypeScript's are the seven above. Rust has
   none.
3. **The walk leaves a file of such an ending out where a `.gitignore` names it,** or a folder it is
   in. A source file of any other ending is walked whatever git says of it.
4. **Every file that was judged before this change is judged after it.** That is why there are two
   rules: applied to all files, a `.gitignore` would let a tracked `.ts` leave the policy in
   silence, which is the fault being fixed. It holds for a campaign too: one whose
   `scope.extensions` names `.js` still sees every `.js` file, ignored or not, and the campaigns
   beside it do not. The same goes for what is read in a file and what an import resolves to: 7 and
   8 are tried in the order that keeps it.
5. **Only what is committed counts.** The `.gitignore` files are read from the repository's top
   down, also when the manifest is in a folder below it. The user's global excludes and
   `.git/info/exclude` are not read, so every machine walks the same files, and no git is run. A
   root named on the command line is walked though a pattern ignores that folder, as `dist` is; a
   pattern for what is in it still counts.
6. **A declaration file gets the answer JavaScript gets.** Its imports are edges, and its interfaces
   and exports are read. An ambient one is imported by nothing, so an `orphans` rule wants it as an
   `entry`. That is documented and not excused by the engine, which cannot tell it from a dead one.
7. **A JavaScript file is parsed as TypeScript without JSX, as every one was before, and as
   JavaScript with JSX only where that is refused.** A campaign that named `.js` read annotations,
   `import type` and `call<string>(1)` in one. The other order would lose the last in silence:
   JavaScript accepts it, as two comparisons.
8. **An import resolves as it did, and only one that did not is tried again:** `./x.js` as `x.jsx`
   and `x.d.ts`, `./x.jsx` as `x.tsx` and `x.d.ts`, `./x` as `x.d.ts`, and the module endings with
   theirs. It is a second resolver and not a longer list for the first, which tries a file before a
   folder's index, and a `paths` pattern before a package.
9. **No new key leaves a file out.** `.gitignore`, a node of its own, an orphan `entry` and
   `limits.outside` say it already.

## Consequences

- A policy can fail on files it never saw, and a campaign's ledger can grow by them. Each is fixed
  at its node.
- **A tracked `.js` or `.d.ts` file that a `.gitignore` pattern also matches is left out,** and
  nothing says so ([#335](https://github.com/dataquail/goodbones/issues/335)). Only git's index
  knows of one.
- A little JavaScript means something else as TypeScript, and is read as that: `f(a < b, c > (d))`
  calls `a`. JSX can be a cast where all that its element holds also reads as an expression, such as
  `<b>word</b>`, `<b>{x}</b>` or `<b>fn(1)</b>`, and a `/` comes later on the line. The text from the
  closing tag to that `/` is then a regular expression, and a call or an export in it is lost:
  `const v = <li>{x}</li>; export const Z = 1; // z` exports nothing. What the element holds is read as
  code, so a call can appear that is not there: `const v = <b>fn(1)</b>; // note` calls `fn`. In 51,855
  distinct JavaScript files, those of installed packages included, and 119 JSX files, neither order
  found a fact that the other did not.
- A file that neither parse accepts, as most Flow with JSX is, is held by its place and name alone
  ([#332](https://github.com/dataquail/goodbones/issues/332)).
- `module.exports` is not read as an export, and some `require` forms are no edge
  ([#331](https://github.com/dataquail/goodbones/issues/331)).
- A file that no resolve scope covers has its imports unread, in silence
  ([#338](https://github.com/dataquail/goodbones/issues/338)). That is older, and now holds for these
  files too.
- A hand-written `x.d.ts` beside `x.js` is imported by nothing, since the import is one of `x.js`.
- A pack to come says which of its files a tool writes, and gets the same treatment.
