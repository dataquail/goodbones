# 3. A Rust engine, and the polyglot fact model

Status: accepted, 2026-12-18. Records the decisions of epic
[#162](https://github.com/dataquail/goodbones/issues/162) and adds the ones a survey of the code
settles ([#163](https://github.com/dataquail/goodbones/issues/163)). Every later sub-issue of the
epic cites this ADR for the fact model and the crate boundaries, and does not reopen them.

## Context

goodbones is meant to check a repository in any language. Three things point to Rust as the
language that owns the engine. The first is distribution: one static binary needs no Node. The
second is where the parsers live: oxc, `oxc_resolver`, `syn`, Ruff's parser and tree-sitter are
all Rust crates. The third is one engine behind every host, including a language server that
sees every file at once. `dataquail/omni-template` had to re-implement its goodbones policy as an
11k-line `cargo xtask arch` (its ADR-0042, `xtask/`). A Rust pack makes that unnecessary, and the
xtask becomes the Rust pack's reference.

The TypeScript engine under `packages/` keeps running while the Rust one is built, and it is the
oracle: the Rust engine is correct where it answers as the TypeScript one does.

## Decision

### The epic's decisions (settled in #162, recorded here)

1. **Rust owns the engine, and the TypeScript engine is the oracle** until a cutover, which is
   outside the epic. No behaviour under `packages/*/src` changes, no npm package's public
   surface changes, and nothing is published or released. Dev-only differential scripts under
   `scripts/` that dump what the TypeScript engine computes are allowed.
2. **The layout.** A Cargo workspace at the repository root, under `crates/`, beside the Nx
   packages: a core, the families the core does not own as extensions, the language packs, the
   embedded JavaScript runtime, and the hosts (below).
3. **The parity contract.** For the same repository and manifest, the Rust `architecture` bin
   produces `--json` output equal as JSON values, the same exit code, the same violation
   fingerprints, and byte-identical files wherever it writes (the baseline, ledgers, sector
   records, `plan.json`). Prose should read the same and is not asserted. The e2e suite is the
   arbiter.
4. **ADR 2's model, in Rust idiom.** Modules of use-cases over a domain. Aggregates and
   repositories exist only for state goodbones owns and writes (ledgers, sector records, the
   plan, the baseline, the manifest). Clients cover what it only reads (the user's source, git,
   `report` commands, `fn` modules). Ports are traits passed as arguments; there is no DI
   framework. The Rust design follows ADR 2's end state, not the TypeScript packages' current
   file layout.
5. **Packs and families are compiled in, with no plugin ABI.** The one seam for user code is
   JavaScript. `fn` terms and `.mjs` manifests run in an embedded QuickJS (`rquickjs`) that
   reads only through the engine's own tree, never the disk, so base mode can evaluate the tree
   git holds at a ref. `report` terms stay subprocesses.
6. **The Rust conventions** (see "Rust conventions" below).
7. **The fact model is decided once,** here, and holds for the epic.
8. **No new rule vocabulary before parity.** Where the TypeScript behaviour looks wrong, the Rust
   engine reproduces it, and a separate issue names the behaviour.

### What in the ports and facts is TypeScript's

A survey of `packages/core/src/ports/`, `domain/facts.ts`, `ExportFix`, `ResolveScope` and
campaigns' `ports/`. Each item is an assumption that holds for TypeScript and not for a language
like Rust, and what this ADR does about it.

- **A specifier is a string the source writes** (`"./x.js"`, `"effect"`). Rust writes none: a
  Rust specifier is a path the pack builds from syntax (the fact model below).
- **The `default` binding kind, and `default` as an export name,** come from `export default`
  and `import x from`. No Rust form produces either.
- **`namespace` folds five whole-module forms into one binding** (`import * as`, `export *`,
  `import x = require()`, `import()`, `require()`). Rust has two whole-module forms: a glob
  `use m::*`, and `extern crate`. The `mod` declaration is a third (below).
- **A side-effect import is an edge with no bindings** (`import "server-only"`). Rust has no
  such form.
- **`ExportFix` is a rewrite in TypeScript's module syntax** (`subpath-namespace-import`). The
  Rust pack declares no fixes. The loader's existing refusal of a fix no loaded language
  implements covers a Rust-only policy that names one.
- **`DeclarationKind` is TypeScript's closed set:** `function`, `class`, `variable`, `type`,
  `interface`, `enum`, `expression`, `other`. `expression` is `export default <expr>`. Rust's
  declarations are mapped onto the set (below).
- **`MemberSubject: calls` reads called identifiers.** Rust adds method calls, which TypeScript
  reads the same way, and macro invocations, which it has no form for.
- **`members` reads type literals, interfaces and class bodies.** Rust has struct fields, trait
  items and `impl` blocks, and the members of a type are spread across `impl` blocks.
- **`ResolveScope.options` are `unrs-resolver`'s** (`tsconfig`, `extensions`,
  `conditionNames`, `mainFields`). A pack owns its options and refuses what it does not
  understand, so the Rust pack's options are its own.
- **`extensions`, `ignoredFiles`, `packageMarkers` and `sourceRoots`** are `.ts`/`.tsx`/
  `.mts`/`.cts`/`.svelte`, `.d.ts`, `package.json` and `src`. Svelte's script extraction is the
  TypeScript pack's alone.
- **`ResolvedTarget.path` is repo-relative,** including for a package under `node_modules/`, and
  a builtin is the runtime's name (`node:fs`). A Cargo registry crate lives outside the
  repository.
- **`tsconfig.resolve.json` and its extensionless `paths` targets** exist for the TypeScript
  resolver alone.
- **A syntax error yields empty facts,** because oxc returns an empty program. `syn` fails the
  whole file the same way.
- **`SourceFacts.bindings` is a JavaScript `Map`.** A `fn` term written against the TypeScript
  types reads `facts.bindings.get(…)`, so `goodbones-js` (#173) hands QuickJS a `Map`, not an
  object.
- **`SyntaxMatcher` and `SyntaxTree.anchorAt` are language-neutral in shape,** but the one
  matcher is ast-grep's napi build, which reads JavaScript and TypeScript. The Rust engine
  matches through `ast-grep-core` with the grammar of the file's language (#172).
- **`FileSystem`, `CampaignPredicate`, `CampaignMeasure` and `ReportSource`** are
  language-neutral as they stand.
- **The facts are position-free.** The oxlint plugin reports at the node each fact came from
  (`ReadFacts`). The Rust packs keep a span on every fact internally, for the LSP. `SourceFacts`
  is those facts with the spans stripped.

### The fact model

The model is precise enough that two pack authors produce identical facts. The TypeScript pack
in Rust (#167) answers exactly as `packages/typescript/src/extractor.ts` does. The Rust pack
(#170) answers as follows.

#### The shape does not change

`SourceFacts` keeps its four fields: `specifiers`, `bindings` (keyed by specifier, in the order
first written), `memberSites` and `exportSites`. `architecture facts --json` prints this:

```json
{
  "file": "…",
  "edges": [{ "specifier": "…", "bindings": [{ "symbol": "…", "kind": "named", "local": "…" }] }],
  "memberSites": [
    { "file": "…", "subject": "members", "name": "…", "in": "…", "declares": "interface" }
  ],
  "exportSites": [
    { "file": "…", "name": "…", "kind": "named", "declares": "function", "reexport": false }
  ]
}
```

Keys appear in that order, an absent optional key (`local`, `in`, `declares`) is omitted rather
than `null`, and the text is pretty-printed with two spaces, as `JSON.stringify(…, null, 2)`
writes it. For a TypeScript file, the Rust bin's `facts --json` equals the TypeScript bin's byte
for byte. The serde types carry their fields in that order, with
`skip_serializing_if = "Option::is_none"`.

The one addition is `limits` (below). It is a list the TypeScript pack never fills, and it is
omitted when empty, so no TypeScript output changes.

#### Rust specifiers

The Rust pack records one edge per path the file names.

- **Every leaf of every `use` tree.** Groups are expanded (`use a::{b, c::d}` is `a::b` and
  `a::c::d`), and so are renames (`use a::b as c` is `a::b`). `use a::{self}` is `a`. A glob
  `use a::*` is the specifier `a`.
- **Every qualified path of two or more segments** in an expression, a type, a pattern, an
  attribute, a `mod` declaration (below), or the body of a macro invocation. A macro body is read
  only when it parses as comma-separated expressions, as omni-template's `xtask/src/syntax.rs`
  does; one that does not parse is a limit.
- **`self::` and `super::` are made crate-absolute.** `super::x` in the file
  `crates/a/src/b/c.rs` is `crate::b::x`. `crate::` stays `crate::`: the resolver knows which
  crate the importing file belongs to.
  - A file's module path comes from the target root that owns it (from cargo metadata: a lib,
    bin, test, example, bench or build-script root) and the file layout below it. `foo.rs` and
    `foo/mod.rs` are both `foo`, and a target root is the crate itself.
  - A file under no target root keeps `self::`/`super::` as written, and records a limit.
- **`use` aliases are expanded** in every later path whose first segment is the alias:
  `use crate::a::b; b::f()` records `crate::a::b::f`.
- **A path that does not leave the file is no edge.** That is one whose first segment is an
  item the file declares at that scope (a struct, enum, trait, type, function, const, static or
  inline `mod`), `Self`, or a generic parameter in scope.
  - A one-segment path is never an edge, unless it is a `use` leaf (`use serde;`).
  - Every other first segment (an extern crate, `std`, a workspace crate) is kept as written,
    and the resolver decides what it is.
- **The specifier is the whole path,** `::`-joined (`crate::domain::Ledger`,
  `serde::Serialize`, `std::sync::Arc`). A path is not split into a module and an item at
  extraction: syntax cannot tell `a::b::C` (an item `C` in the module `a::b`) from `a::b::c`
  (a module). The resolver makes that split.
- **Edges are deduplicated** into `specifiers` in the order first written, exactly as the
  TypeScript pack's are.

#### Rust bindings

| Form                                          | `symbol`         | `kind`      | `local`                                                |
| --------------------------------------------- | ---------------- | ----------- | ------------------------------------------------------ |
| `use a::B;`, `use a::B as C;`                 | `B`              | `named`     | `B`, `C`                                               |
| `use a::*;`                                   | `*`              | `namespace` | absent                                                 |
| `extern crate a;`, `extern crate a as b;`     | `*`              | `namespace` | `a`, `b`                                               |
| `mod x;` (out of line)                        | `*`              | `namespace` | `x`                                                    |
| a qualified path in a body, type or attribute | its last segment | `named`     | absent (it binds no name, as `import("m")` binds none) |

`default` is never produced. The `mod` edge is the resolver's `crate::…::x`. An inline
`mod x { … }` is no edge: its contents are part of this file's facts.

**`mod x;` is an edge, parent to child.** It is the only way a Rust file is reached at all, so
without it the `graph` family's orphans and reach would call every submodule dead.

- The consequence is recorded and accepted. A child that writes `use super::Thing` names its
  parent, and with the parent's `mod` edge that closes a cycle, as a TypeScript barrel does with
  a child that imports it back.
- No vocabulary is added to avoid this (Decision 8). A policy over Rust writes its `graph.cycles`
  rules knowing it.
- omni-template's xtask is the reference #170 answers to. It checks reachability through `mod`
  declarations (`xtask/src/rules/layout.rs`, `ModTreeCheck::Declared`: every file is declared
  by its parent's `mod`), and does not check module cycles inside a crate. Its ADR-0042 says
  module cycles are legal Rust; only crate cycles, which Cargo refuses, are ruled out.

#### Rust declarations, on the existing kinds

Decision 8 keeps `DeclarationKind` closed until parity. Rust's declarations are mapped onto it,
and this is the parity-era mapping. Rust-only kinds (`struct`, `trait`, `module`, `constant`,
`macro`) are vocabulary for after cutover, added to both engines' schemas at once or to the Rust
one alone after the TypeScript engine retires. `architecture.schema.json` does not fork.

| Rust item                             | `declares`  |
| ------------------------------------- | ----------- |
| `fn`                                  | `function`  |
| `struct`, `union`                     | `class`     |
| `trait`, `trait` alias                | `interface` |
| `enum`                                | `enum`      |
| `type` alias                          | `type`      |
| `const`, `static`                     | `variable`  |
| `mod`, `macro_rules!`, `extern crate` | `other`     |
| a re-export (`pub use`)               | `other`     |

- **Export sites** are the file's top-level items with any visibility but private (`pub`,
  `pub(crate)`, `pub(super)`, `pub(in …)`), since each of those can be named from another file.
  They are read in source order with `kind: named`. A `pub use` leaf is a re-export under the
  name it binds (`reexport: true`, `declares: other`). A `pub use a::*` is the site `*` with
  `kind: namespace`, as `export *` is. `impl` blocks offer no names of their own.
- **Member sites (`subject: members`)** are:
  - a struct's named fields, under the struct's name, with `declares: class`;
  - a trait's items (functions, associated types and consts), under the trait's name, with
    `declares: interface`;
  - an `impl` block's items, inherent or of a trait, under the implementing type's last path
    segment. `declares` is what that type is declared as in this file, or `other` when it is
    declared elsewhere. This mirrors a TypeScript class body, which lists the methods it
    implements.

  Enum variants are not members, as a TypeScript enum's are not.

- **Calls (`subject: calls`)** are `f()`, `x.f()` and `a::b::f()`, each as `f`, and a macro
  invocation `m!(…)` as `m!`. The `!` keeps a macro from matching a function of the same name.
  It names a fact, not a manifest word: a `members` rule about calls names what it names.

#### `#[cfg(test)]`

The Rust pack skips every item under `#[cfg(test)]` (a test module's `use`s, paths, members,
calls and exports), and records each skipped item as a limit. It does not guess.

- A TypeScript policy tells tests apart by their paths, and an inline Rust test module has no
  path of its own. Skipping is what keeps a production layer's rules from firing on its own
  tests.
- One exception: an out-of-line `#[cfg(test)] mod x_test;` is still an edge. Without it the
  test file is an orphan, and omni-template's xtask requires exactly that declaration.
- #170 may add a Rust scope option to read test items. It is the pack's own option, not
  manifest vocabulary.

#### What a pack cannot see is a limit, never a guess

A **limit** is a fact the pack knows it could not read. It is listed on the file's facts with a
reason and a span (`{ "reason": "…", "line": …, "column": … }`), shown by `facts` and `explain`,
and never turned into an edge, a binding or a site. The Rust pack's limits are:

- the output of a procedural macro (an attribute or derive whose expansion is not in the
  source);
- a macro body that does not parse as comma-separated expressions;
- a file that does not parse (empty facts, as for TypeScript, plus this limit);
- a file under no target root (`self::`/`super::` left as written);
- a skipped `#[cfg(test)]` item.

Two forms are not limits but **unresolved edges**: `#[path = "…"] mod x;` and
`include!("…")`. Each is an edge (`crate::…::x`, and the literal path for `include!`) that the
resolver fails with a detail saying the form is unsupported. So `resolve.unresolved: error`
refuses it, as it refuses any edge no rule can police, and `ignoreUnresolved` admits it by
name. That is the existing vocabulary, not a new one.

#### A pack declares the kinds it can produce

The Rust `Language` trait carries, beside `fixes`, the binding kinds and the declaration kinds
its extractor can produce. The TypeScript pack declares every kind. The Rust pack declares
`named` and `namespace`, and every declaration kind but `expression`.

At load, every rule's probe is routed to a language by its file, as any file is (the scope
whose `files` matches). A rule is refused when that language cannot produce a binding kind or
declaration kind the rule names:

- `exports` `kinds` and its probe's `kind`;
- `surface` `kinds` and `declares`;
- `members` `declares`.

The refusal is the same `ConfigInvalid` sentence form as an unimplemented fix, and it names the
language and the kind. A rule naming `default` over Rust files would otherwise match nothing,
which is the silent vacuity the probes exist to refuse. The TypeScript pack produces every kind,
so no TypeScript manifest that loads today is refused, and the oracle's behaviour is unchanged.

#### Rust module resolution

- **The workspace is read once from `cargo metadata --format-version 1`**: each package, its
  library name, each target's root and kind, and each package's dependencies with their renames. `Cargo.toml` is the pack's package marker, and `src` its source root.
- **A specifier resolves by its first segment:**
  - `crate`: the importing file's own crate.
  - A workspace package's library name (`goodbones_core`), or a path dependency inside the
    repository: that crate, `local`.
  - `std`, `core`, `alloc`, `proc_macro`, `test`: `builtin`, with `path` the crate name.
  - Any other dependency of the importing package (registry, git, or a path outside the
    repository): `external`, with `package` the Cargo package name (not the library name, and
    after a `package = "…"` rename) and `path` that same name. The crate's source is outside the
    repository and has no repo-relative path.
  - Anything else: unresolved.
- **Inside a local crate, the rest of the path walks the `mod` tree** from the crate root
  (`lib.rs`, `main.rs`, or the target's root), one segment at a time:
  - `mod a;` in `x.rs` or `x/mod.rs` is the file `x/a.rs` or `x/a/mod.rs`, and both existing is
    an error, as rustc says.
  - An inline `mod a { … }` stays in the file that declares it.
  - The walk stops at the first segment that is not a module. The target is the file holding
    the deepest module reached, and the rest of the path is items inside it.
  - So `crate::domain::Ledger::new` resolves to `src/domain.rs` (or `src/domain/mod.rs`).
- **`#[path]` and `include!` are unresolved, as unsupported** (above). A `mod` behind a
  `#[cfg(…)]` other than `test` is walked: the tree is read as written, not per configuration.
- The scope's options are the Rust pack's, decoded strictly. At first that is the
  `Cargo.toml` to read the workspace from, defaulting to the root one. An option the pack does
  not know is refused.

#### The TypeScript pack in Rust

The TypeScript pack in Rust (#167) answers exactly as `packages/typescript/src/extractor.ts`
and `resolver.ts` do, including what looks wrong (Decision 8). It parses with `oxc_parser` at
the version paired with the TypeScript engine's `oxc-parser`, resolves with `oxc_resolver` (the
crate `unrs-resolver` wraps), and reads Svelte script blocks as `svelte.ts` does.

### The crates, and what each may name

| Crate                  | What it holds                                                                                           | May name (workspace crates)           |
| ---------------------- | ------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| `goodbones-core`       | the manifest, lowering, the per-file families, `graph`, `limits`, the baseline, and the ports as traits | none                                  |
| `goodbones-js`         | QuickJS (`rquickjs`) for `fn` terms and `.mjs` manifests                                                | core                                  |
| `goodbones-campaigns`  | the `campaigns` family, a `PolicyExtension`                                                             | core, js                              |
| `goodbones-cargo`      | the `cargo` family (what a `Cargo.toml` may say), a `PolicyExtension`                                   | core                                  |
| `goodbones-typescript` | the TypeScript pack (oxc)                                                                               | core                                  |
| `goodbones-rust`       | the Rust pack (`syn`, cargo metadata)                                                                   | core                                  |
| `goodbones-cli`        | the `architecture` bin, a drop-in for the npm one                                                       | every crate above, never another host |
| `goodbones-lsp`        | the language server                                                                                     | every crate above, never another host |

- **The core reaches no family, pack or host.** A `.mjs` manifest reaches it through a core port
  (a module reader) that the host fills with `goodbones-js`, as `fn` terms reach campaigns. So a
  build without QuickJS refuses a `.mjs` manifest with a sentence rather than failing to compile.
- **A family or a pack reaches only the core, and `goodbones-js` where it runs user code.**
- **The two hosts never reach each other.**

The scaffold's crates already name exactly these dependencies. #176 makes a goodbones policy over
`crates/` hold them.

### The parity contract, and how it is tested

- **The e2e suite is the arbiter (#164).** It learns to run against any bin, and it carries a
  parity list of the scenarios the Rust bin passes. The list only grows. A scenario specific to a
  TypeScript host (the oxlint plugin, the `bare-install` optional-peer scenario, which has no
  meaning where families are compiled in) is excluded with its reason. `e2e/src/profile.ts` gets
  a Rust profile in #170.
- **Assertions are on `--json`, the exit code, fingerprints and written files,** never on prose.
- **Facts are compared byte for byte.** A dev-only script under `scripts/` dumps the TypeScript
  engine's `facts --json` for a corpus, and the Rust pack's tests compare against it.
- **Where the oracle looks wrong, the Rust engine matches it,** and a separate issue names the
  behaviour (Decision 8).
- **In CI, both engines agree on this repository's own `check --json` and `conformance --json`**
  by the end of the epic (#176).

### Rust conventions

- **The toolchain is pinned** in `rust-toolchain.toml` (`1.100.1`, stable at the start), with
  rustfmt and clippy. Every crate is edition 2024.
- **No unsafe code.** `unsafe_code = "forbid"` workspace-wide, and `#![forbid(unsafe_code)]`
  heads every target root.
- **The engine never panics.**
  - clippy denies `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `string_slice`,
    `todo`, `unimplemented` and `unreachable` (`[workspace.lints.clippy]`).
  - `clippy.toml` exempts tests from the first four.
  - Errors are typed, with `thiserror`, and a failure is a value the host renders.
- **`cargo fmt`, and `cargo clippy -- -D warnings`.** Cargo's own unused-dependency warning is
  kept: a crate names only the dependencies it uses. The scaffold's skeletons name theirs with
  `use x as _;` until code uses them.
- **Every third-party crate is pinned exactly** (`=x.y.z`) in `[workspace.dependencies]`, by the
  change that first uses it. A crate names its dependencies with `.workspace = true`.
  `Cargo.lock` is committed, and `check:rust` runs with `--locked`.
- **Ports are traits passed as arguments,** and a fake per port lives beside the live adapter.
  A crate's modules follow ADR 2's layout in snake_case: `modules/<module>/domain`, `use_cases`,
  `infrastructure`.

### The YAML reader

The manifest reader needs YAML 1.2's core schema (`yes` and `on` are strings, `0o17` is octal),
merge keys (`<<`), refusal of duplicate keys and unknown tags, and a line and column for every
node, so a decode error can name `packages/core/architecture.yaml:12:5`. That is what the
TypeScript engine's `yaml` library is configured for (`packages/core/src/infrastructure/
manifest-file.ts`).

- **`saphyr-parser`, pinned `=0.4.1`, is the reader.** It is a YAML 1.2 parser, maintained, and
  the successor of `yaml-rust2` by the same maintainers. Its event API carries a `Span` (line and
  column markers) on every event, and a scalar's tag. A probe against 0.4.1 confirmed four
  things:
  - `yes` and `on` come through as plain scalars, which the core schema leaves as strings;
  - a custom tag (`!custom`) is visible on its scalar, so it can be refused;
  - `!!str` arrives as `tag:yaml.org,2002:str`;
  - `<<: *anchor` arrives as a plain `<<` key followed by an `Alias` event.

  So goodbones-core composes its own positioned node tree from the events. It resolves aliases,
  applies merge keys as the YAML merge-key spec (and the `yaml` library) does, resolves scalars
  by the core schema, and refuses duplicate keys and any tag outside the core schema. #165 owns
  that composer, and its tests compare the composed value with the TypeScript engine's for a
  corpus.

- **`saphyr`** (the loader over the parser) gives positioned nodes, but leaves `<<` as a key and
  resolves scalars by its own rules. It saves nothing over composing from events.
- **`serde_yaml`** is deprecated by its author, and its fork **`serde_yml`** is now an
  unmaintained shim.
- **`yaml-rust2`** is the same code as saphyr's, in maintenance mode.
- **`serde-saphyr` and `serde_norway`** deserialize to types and keep no position per node.

A parse error's text is the TypeScript engine's `yaml` library's (`DUPLICATE_KEY: …`). It is
prose, so the Rust reader says the same thing in its own words, with the same position.

## Consequences

- Every later sub-issue cites this ADR for the fact model, the crate graph, the parity contract
  and the conventions. A change to any of them is a new ADR, not an edit in a sub-issue.
- The Rust engine produces no fact and accepts no manifest word the TypeScript engine lacks,
  apart from `limits`, which only a Rust file can carry, and the Rust pack's own scope options.
- A Rust policy's `declares: [class]` means a struct. That reads oddly, and it is the price of
  one schema across both engines until cutover.
- `use super::…` closes a cycle through the parent's `mod` edge, so a Rust policy's cycle rules
  are written with the module tree in mind.
- The scaffold builds, lints and tests in `pnpm run check:rust`, which `precommit` and CI run.
  The root `architecture.yaml` stays scoped to `^packages/`, so the TypeScript engine never walks
  `crates/`. Governing `crates/` is #176.
