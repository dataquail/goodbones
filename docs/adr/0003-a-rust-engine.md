# 3. A Rust engine, and the polyglot fact model

Status: accepted, 2026-12-18. Records the decisions of epic
[#162](https://github.com/dataquail/goodbones/issues/162) and adds the ones a survey of the code
settles ([#163](https://github.com/dataquail/goodbones/issues/163)). Every later sub-issue of the
epic cites this ADR for the fact model and the crate boundaries, and does not reopen them.
Superseded in part by [ADR 4](0004-the-cutover.md): Decisions 1 and 8, the parity contract, the
schemas' owner, the crate graph (which gains `goodbones-browse`), and the policy of its own under
`crates/`. And by [ADR 6](0006-a-file-that-does-not-parse.md): what a file that does not parse is.
Amended by [ADR 7](0007-what-a-file-says-and-the-rules-over-it.md): what the fact model holds, what a
pack says it can produce, which regular expressions are JavaScript's, and, in rule 2 of "Which paths are
edges", what the function `alloc` is in the way of, and that the path of an attribute is looked up past the
generic parameters and past its own item. It decides as well what is read in a macro body that does not parse,
and in a `quote!`.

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
   git holds at a ref (see "The JavaScript sandbox"). `report` terms stay subprocesses.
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
  A host that carries several packs walks, and infers packages, by the markers and extensions of
  the languages the manifest's scopes name alone (its first pack, TypeScript, when they name
  none). So a manifest the TypeScript bin accepts is walked exactly as that bin walks it.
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
  matches through `ast-grep-core` with the grammar of the file's language (#172). `syntax` terms
  cover TypeScript's grammars only until a follow-up compiles the Rust grammar in; until then a
  `syntax` term probed on another language's file is refused at load.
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

#### The workspace index

The Rust pack is built over a **workspace index**, read once when the pack is made for a
repository (or for a ref, below), and shared by its extractor and its resolver.

- **The crates, from the `Cargo.toml` files, read through the core's `FileSystem` port.** The
  pack does not run `cargo metadata`. It reads the manifests itself:
  - the root manifest's `[workspace]` `members` and `exclude`, read as Cargo reads them: a
    member's path dependency under the root is a member too, and `exclude` does not take out a
    folder a `members` entry names outright;
  - each package's name, `[lib]` name (default: the package name with `-` as `_`), and targets
    (explicit `[lib]`/`[[bin]]`/`[[test]]`/`[[example]]`/`[[bench]]`, Cargo's auto-discovery
    under `src/`, `src/bin/`, `tests/`, `examples/` and `benches/` unless an `auto*` key turns it
    off, and `build.rs` or `package.build`);
  - each package's dependency tables, `[target.'…'.dependencies]` included, with
    `workspace = true` inherited from `[workspace.dependencies]`, under the name the package
    writes each one by: the key when `package = "…"` renames it, and otherwise the dependency's
    `[lib]` name, which is the key with `-` as `_` for a crate outside the repository. The
    `[workspace.dependencies]` are those of the package's own workspace, found as Cargo finds it
    (its own `[workspace]`, `package.workspace`, or the nearest root above that does not exclude
    it), not always the scope's;
  - the workspace root's `[patch]` and `[replace]`: a dependency whose source, package name and
    version one applies to is the crate its `path` names. One that Cargo would leave unused, for
    its version, is left unused. Cargo's own configuration (`.cargo/config.toml`) is not read.
  - A `path` dependency inside the repository is read in turn, whether or not it is a workspace
    member.

  A **crate identity** is an in-repository package's manifest directory, or a foreign package's
  name. Everything below is keyed on identity, never on how a path spells the crate.

- **Why not `cargo metadata`.** A subprocess reads the working tree, can touch the network, and
  can rewrite `Cargo.lock`. Read through `FileSystem`, the index needs none of that. At a ref (base
  mode, `readersAt(ref)`, `--base`), the pack is handed the ref's `FileSystem`, so the base side's
  crates, dependencies, extern prelude and `mod` tree all come from the same tree. #170 decides
  within these bounds:
  - the exact subset of Cargo's manifest format it reads;
  - that a key it cannot interpret is a limit on the manifest, not a guess.

  Its tests compare the index with `cargo metadata --locked --offline --format-version 1` over
  the fixtures (omni-template's `xtask/fixtures/workspace/` among them). Those are the only flags
  the pack ever runs cargo with, and only in tests.

- **The `mod` tree, for every target of every in-repository crate,** walked from the target root
  through each out-of-line `mod x;`, read through the same `FileSystem`. The file `mod x;` names
  is found as rustc finds it:
  1. Start from the declaring file's **module directory**. That is the file's own directory for
     a crate root or a `mod.rs`, and `foo/` beside `foo.rs` for any other file.
  2. Add one directory per inline `mod` enclosing the declaration. `#[path = "dir"]` on an inline
     `mod` gives that directory instead, relative to the enclosing inline `mod`'s directory, or
     to the file's own directory when there is none.
  3. The file is `x.rs` or `x/mod.rs` there; both existing is an error, as rustc says.

  So `mod inner { mod x; }` in `src/b.rs` is `src/b/inner/x.rs` (or `src/b/inner/x/mod.rs`). An
  inline `mod x { … }` is a module in the declaring file. A `mod` behind a `#[cfg(…)]` is walked:
  the tree is read as written, not per configuration. Two declarations of one name are the
  variants a `cfg` picks between: both are walked, and a path through the name reaches the one
  with a file of its own. An out-of-line `#[path = "…"] mod x;` is recorded as unsupported and
  not walked. A `mod x;` with no file is recorded as having none, so that a path into it is a
  limit, and never an edge to the module above it.

So a file's facts depend on the `mod` tree and `Cargo.toml`, not on its text alone. A host that
keeps facts (the LSP, #175) re-reads a crate's facts when a `mod` declaration or a `Cargo.toml`
in it changes. A probe snippet is read as if it sat at its `from` path.

- **A file's module path** is the path the `mod` tree reaches it at (`crate`, `crate::b`,
  `crate::b::c`). A file reached by more than one target takes the first in the index's
  order: the lib, then bins, tests, examples, benches and the build script, each by name.
  - A file under a target root that the tree does not reach (an orphan) takes the module path
    its layout gives (`foo.rs` and `foo/mod.rs` are both `foo`), and records a limit. It belongs
    to the package whose folder holds it most closely. A `mod x;` in it is a limit, not an edge,
    since the tree does not hold the child.
  - A file under no target root has no module path. Its `self::`, `super::` and `crate::` paths
    are no edges, and each records a limit.
- **The module path at a position** is the file's module path, followed by the names of the
  inline `mod` blocks enclosing the position. In `crates/a/src/b/c.rs` (module `crate::b::c`),
  inside `mod inner { … }`, it is `crate::b::c::inner`. So `super::Foo` there is
  `crate::b::c::Foo`, and `self::Foo` is `crate::b::c::inner::Foo`.

#### Which paths are edges

The Rust pack reads every leaf of every `use` tree, and every path of two or more segments, in
an expression, a type, a pattern, an attribute, or the body of a macro invocation. What a
`#[cfg_attr(…, …)]` applies is read as the attribute it applies (`cfg_attr(test, …)` is skipped,
as a `#[cfg(test)]` item is), and what follows a bare `<Type>`, as in `<u8>::max_value`, is a name
of the type, not a path. A macro body
is read only when it parses as comma-separated expressions, as omni-template's
`xtask/src/syntax.rs` does; one that does not parse is a limit. A `use` tree's groups and renames
are expanded (`use a::{b, c::d as e}` is the leaves `a::b` and `a::c::d`, bound as `b` and `e`);
`use a::{self}` is `a`.

**Scopes follow Rust's, not source order.** A scope is a module (the file's top level or an
inline `mod` body) or a block (a function body, or any `{ … }` that holds items or `use`s).

- A `use` and an item are in scope throughout the scope that holds them, before and after the
  line they are written on, and in every block nested inside it.
- They are not in scope in a nested `mod`, which starts a fresh scope, as in rustc.
- An inner scope's name shadows an outer one's.

So `fn f() { use crate::util::log; log::debug() }` expands `log` inside `f` only. A later
`fn g() { log::warn() }` reads `log` as the extern crate. And `use crate::a::Foo;` written below
`fn h() { Foo::new() }` still expands `Foo` in `h`. Generic parameters are in scope over the item
that declares them.

Each path is classified by its first segment, looked up in the scopes enclosing it, innermost
first, **in this order**. That is the order rustc's name lookup follows: a name in scope shadows
the preludes, and Rust 2018's uniform paths let a `use` start from any name in scope.

**Namespaces follow rustc's too.** The first segment of a path of two or more is looked up among
types, traits, modules and crates alone. A name known to be a function, const, static or macro
cannot start one, so in rules 2 and 3 such a name is passed over, and the lookup goes on to the
next scope and the next rule. A path of one segment (`use log;`) may name any of them.

1. **`Self`, or a generic parameter in scope:** no edge.
2. **A name a `use` binds in scope** (by its leaf or its rename): the alias is expanded, and the
   expanded path is classified again, in the scope of the `use`. `use crate::a::b; b::f()` reads as
   `crate::a::b::f`.
   - What the alias names is read off the index, through re-exports, when its target is in the
     repository. After `use crate::util::log;`, where `log` is a function, `log::warn!()` is the
     crate `log`.
   - Two `use`s that bind one name under different `cfg`s are both expanded.
   - When it cannot be known (the target is in a foreign crate, or behind a glob) and no crate in
     the extern prelude has the alias's name, the alias is the only reading, and is expanded.
   - When it cannot be known and a crate does have that name, the crate is read if both readings
     name the same crate: after `use anyhow::anyhow;`, `anyhow::Result` is `anyhow` with the
     binding `Result`. If they name different crates (`use tracing::log;` beside a dependency on
     `log`), the path is a limit. `alloc` competes with no alias, since rustc has it in the
     prelude only after `extern crate alloc`.
3. **A name an item declares in scope** (a struct, enum, union, trait, type, function, const,
   static, macro, or inline `mod`): no edge. The path stays inside the file. A function, const,
   static or macro is matched by a path of one segment alone (above). An **out-of-line
   `mod x;`** declared in scope reads as `self::x…`, an edge into the child's file. This holds
   in a `use` as in a body: `mod domain; pub use domain::Ledger;` and a call to
   `domain::open()` in `lib.rs` are both `crate::domain`, with the bindings `Ledger` and `open`.
   - **Then, in the same scope, a name a glob over an in-repository module brings in,** before any
     outer scope and before the extern prelude. The index says what such a module shows to the
     importing one, through its re-exports and its own globs. A module brought in so is an edge to
     that module: after `use super::*;`, `config::own()` is `crate::config` even beside a
     dependency on `config`. Anything else is no edge, since the glob's own carries it. Three
     cases go on to rule 5: a glob over a foreign crate, which cannot be read; a glob that brings
     in a crate by the name the target itself has for it; and an import's path, which rustc
     refuses when a glob and a crate both have its name (there the glob is asked after rule 5).
4. **`crate`, `self` or `super`:** made crate-absolute from the module path at the position (above).
   A `super` past the crate root is a limit.
5. **`::name`, or a name in the target's extern prelude:** an edge into that crate, by its
   identity. The extern prelude is the package's dependencies, by the names it writes them, and
   `std`, `core` and `alloc`; `proc_macro` in a proc-macro crate; and, in a bin, test, example or
   bench target, the package's own library by its library name. An `extern crate a as b;` at the
   crate root puts `b` there for every module, and `extern crate self as b;` makes `b` the crate
   itself.
6. **A name of the language prelude, the tool prelude, or a primitive type:** no edge, as a
   JavaScript global (`Array`, `Map`) is none for the TypeScript pack.
   - The tool prelude is `rustfmt`, `clippy`, `diagnostic`, `miri` and `rust_analyzer`. So
     `#[rustfmt::skip]`, `#[expect(clippy::too_many_arguments)]` and
     `#[diagnostic::on_unimplemented(…)]` are no edges, wherever their paths are read.
   - The language prelude is the names `std::prelude::rust_2024` re-exports for the pinned
     toolchain (`Vec`, `String`, `Box`, `Option`, `Some`, `None`, `Result`, `Ok`, `Err`,
     `ToString`, `Iterator`, `Default`, `From`, `Into`, …), listed in the pack as a constant
     beside the toolchain pin and changed with it.
   - The primitive types are `bool`, `char`, `str`, `i8` to `i128`, `isize`, `u8` to `u128`,
     `usize`, `f16`, `f32`, `f64` and `f128`.
   - So `Vec::new()`, `String::from(x)`, `Option::Some`, `u32::MAX` and `str::from_utf8(b)` are
     no edges.
7. **Anything else** is a name the pack cannot attribute.
   - With a glob `use m::*` in scope, it is taken to come through a glob, and is no edge: the
     glob's own edge (`m`, a `namespace` binding) already carries the dependency, as
     `import * as m` does. `use foo::*; Bar::new()` records the edge to `foo` once, from the
     `use`. Only a module of the repository is told apart (rule 3).
   - With no glob in scope, it is no edge and records a limit.

   It is never an unresolved edge, so `resolve.unresolved: error` does not fire on names the
   pack cannot see.

#### Specifiers and bindings: the path is split where the module ends

A crate-absolute path (from rules 4 and 5) is split into a **module** and the **rest**, and the
split is the index's, not a guess about naming:

- **Into an in-repository crate** (the importing target's own crate through `crate::`, or any
  crate the index holds a `mod` tree for, workspace member or not): the path walks that crate's
  tree from its root, one segment at a time, while each segment names a module. The module is
  the deepest one reached, and the rest is what follows.
- **Into any other crate** (registry, git, a path dependency outside the repository, or `std`,
  `core` and `alloc`): the index has no `mod` tree for it, so the module is the crate root, and
  the rest is what follows. `std::sync::Arc` is the module `std` with the rest `sync::Arc`. Finer
  rules over a foreign crate's inner modules are vocabulary for after cutover.

**The module is spelled by the crate's identity, not by the path:**

- `crate` for the importing target's own crate;
- an in-repository crate's library name, otherwise;
- a foreign crate's package name with `-` as `_`.

So `gb::manifest::lower()`, under `gb = { package = "goodbones-core", path = "…" }`, and
`goodbones_core::manifest::lower()` are both the specifier `goodbones_core::manifest` with the
binding `lower`. The split and the resolver use the same identity, so one dependency gives one
fact whatever it is written as.

**A module that is the importing file is no edge.** When the module a path splits at is held in
the importing file itself (the file's own module, or an inline module in it), the path stays
inside the file, as rule 3's do: no specifier and no binding. Examples are `use self::Kind::*;`
in `src/b.rs`, `crate::Foo::new()` in `lib.rs`, and `mod inner { use super::Foo; }`. That keeps
a Rust file from importing itself, which the `graph` family would count as a cycle of one.

The **specifier is the module**, and the **binding is the first segment of the rest**:

| Form                                                                                     | `specifier`              | `symbol`    | `kind`      | `local`                                                |
| ---------------------------------------------------------------------------------------- | ------------------------ | ----------- | ----------- | ------------------------------------------------------ |
| `use crate::domain::Ledger;`, `… as L;`                                                  | `crate::domain`          | `Ledger`    | `named`     | `Ledger`, `L`                                          |
| `use crate::domain::Ledger::new as mk;` (rest of two or more)                            | `crate::domain`          | `Ledger`    | `named`     | absent (`mk` is not `Ledger`)                          |
| `use crate::domain;`, `use crate::domain::{self};`, `… as d;`                            | `crate::domain`          | `*`         | `namespace` | `domain`, `d`                                          |
| `use crate::domain::*;`                                                                  | `crate::domain`          | `*`         | `namespace` | absent                                                 |
| `use crate::domain::Ledger::*;`                                                          | `crate::domain`          | `Ledger`    | `named`     | absent                                                 |
| `use serde::de::Deserialize;`                                                            | `serde`                  | `de`        | `named`     | absent (the rest is two segments)                      |
| `use serde::Serialize;`                                                                  | `serde`                  | `Serialize` | `named`     | `Serialize`                                            |
| `extern crate a;`, `extern crate a as b;`                                                | `a`                      | `*`         | `namespace` | `a`, `b`                                               |
| `mod x;` (out of line, at module `crate::b`)                                             | `crate::b::x`            | `*`         | `namespace` | `x`                                                    |
| a path in a body, type or attribute: `crate::domain::Ledger::new()`                      | `crate::domain`          | `Ledger`    | `named`     | absent (it binds no name, as `import("m")` binds none) |
| a path through a nested module: `crate::domain::helpers::f`, where `helpers` is a module | `crate::domain::helpers` | `f`         | `named`     | absent                                                 |

So `crate::domain::Ledger::new()` records `Ledger`, the name an `exports` rule with
`symbols: [Ledger]` speaks about, and never `new`. `local` is set only when the rest is exactly
one segment, or is empty, because only then is the bound name the binding's.

- **Edges are deduplicated** into `specifiers` in the order first written, and every binding is
  kept on its specifier in source order, as the TypeScript pack does: `use crate::domain::Ledger;`
  then `Ledger::new()` is one specifier with two `Ledger` bindings, the first with `local`.
- **The resolver's job is then exact.** An in-repository module resolves to the file the index
  holds it in. A foreign crate root resolves as "Rust module resolution" says. A specifier that
  walks into a `#[path]` module is `…::x` for that module, and resolves as unsupported.
- `default` is never produced. An inline `mod x { … }` is no edge: its contents are this file's
  facts.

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

The Rust pack skips whatever `#[cfg(test)]` is written on: an item (a test module's `use`s, paths,
members, calls and exports), a statement, a block, an expression, a field, a variant, a match arm
or a parameter. It records each as a limit. It does not guess.

- A TypeScript policy tells tests apart by their paths, and an inline Rust test module has no
  path of its own. Skipping is what keeps a production layer's rules from firing on its own
  tests.
- One exception: an out-of-line `#[cfg(test)] mod x_test;` is still an edge. Without it the
  test file is an orphan, and omni-template's xtask requires exactly that declaration. The same
  holds for an out-of-line `mod x;` nested inside an inline `#[cfg(test)]` module
  (`#[cfg(test)] mod tests { mod helpers; }`), whose other contents are still skipped. The test
  file's own contents are read, since its path tells it apart, with the dev-dependencies in its
  extern prelude. A file headed `#![cfg(test)]` is a test file however it is declared.
- #170 may add a Rust scope option to read test items. It is the pack's own option, not
  manifest vocabulary.

#### What a pack cannot see is a limit, never a guess

A **limit** is a fact the pack knows it could not read. It is listed on the file's facts with a
reason and a span (`{ "reason": "…", "line": …, "column": … }`), shown by `facts`,
and never turned into an edge, a binding or a site. The Rust pack's limits are:

- the output of a procedural macro (an attribute or derive whose expansion is not in the
  source);
- a macro body that does not parse as comma-separated expressions;
- the body of a `macro_rules!` definition, one limit per definition, naming the macro: its arms are
  patterns, not code, so a path or a call written in one is read neither there nor where the macro
  is used;
- a file that does not parse (empty facts, plus this limit; it fails `check` since
  [ADR 6](0006-a-file-that-does-not-parse.md));
- a file under a target root that the `mod` tree does not reach, and a file under no target root;
- a `super` past the crate root;
- a path whose first segment the pack cannot attribute, with no glob `use` in scope, or that may
  start at an alias or at a crate, when the pack cannot tell which. One such case is an import
  from a foreign crate whose kind is unknown, named as another dependency is: after
  `use test_strategy::proptest;` (a macro), `use proptest::prelude::*;` is the crate `proptest` to
  rustc, and a limit here, so that line gives no edge to `proptest`;
- a `mod x;` whose file does not exist, or whose declaring file the `mod` tree does not reach, and
  a path into a module whose file does not exist;
- whatever is skipped under `#[cfg(test)]`.

Two forms are not limits but **unresolved edges**: `#[path = "…"] mod x;` and
`include!("…")`. Each is an edge (`…::x` for the module, and the literal path for `include!`)
that the resolver fails with a detail saying the form is unsupported. So `resolve.unresolved: error`
refuses it, as it refuses any edge no rule can police, and `ignoreUnresolved` admits it by
name. That is the existing vocabulary, not a new one.

#### A pack declares the kinds it can produce

The Rust `Language` trait carries, beside `fixes`, the binding kinds and the declaration kinds
its extractor can produce. The TypeScript pack declares every kind. The Rust pack declares
`named` and `namespace`, and every declaration kind but `expression`.

At load, a rule is refused when a language it is routed to cannot produce a binding kind or a
declaration kind it names. **Every kind-typed field is checked:**

| Where                      | Fields                                                                                                 |
| -------------------------- | ------------------------------------------------------------------------------------------------------ |
| `exports` rule             | `kinds`; probe `kind`                                                                                  |
| `surface` rule             | `kinds`, `declares`; probe `sites[].kind`, `sites[].declares`                                          |
| `members` rule             | `declares`; probe `declares`                                                                           |
| `campaigns` detector terms | `exports: { kinds, declares }`, `members: { declares }`, at any depth of `all`, `any`, `not` and `has` |

The manifest's authored forms lower to these rules, so the check runs on the lowered rules, and
a kind an authored form defaults (`members`' deprecated `declares: [type, interface]`) is
checked like a written one.

**How a rule is routed to languages: by every file it can reach.** A rule or objective must be
answerable in every language its files are in, so it is routed to each language any of those
files routes to, through `resolve.scopes` as any file is. It is refused if any of them cannot
produce a kind it names.

- **At load, by the probes.** A core rule is routed by its probe's `from`. A campaigns detector
  is routed by the `path` of every probe (`fires` and `ignores`) of the objective or perimeter
  rule that holds it.
- **After the walk, by the files themselves.** Once the host knows the walked files, before any
  rule is evaluated, the check runs again:
  - a core rule, over every walked file its `from` and `fromNot` select;
  - a campaign's detectors, over every file in the campaign's scope;
  - a `sector` objective's `has`, over every file of every sector, the `shared` files included
    when `over: shared`.

  A refusal here is the same `ConfigInvalid`, with the same exit code, as one at load.

- **The oxlint plugin and the LSP.** The plugin, which sees one file at a time, has no Rust
  equivalent: the Rust engine's hosts are the CLI and the LSP. The LSP sees the whole workspace
  and runs the second check as the CLI does.

So a campaign over `crates/**` whose `sector: { has: { exports: { kinds: [default] } } }` loads
alongside the TypeScript pack is refused once its sectors' files are known to be Rust, rather
than read as done in every Rust sector. A core rule whose `from` spans TypeScript and Rust
files is checked against both. A rule that selects no file is checked by its probes alone;
reaching nothing is `coverage`'s concern, not this check's.

**The seam for families the core does not own.** The core hands every `PolicyExtension`'s
`load`, beside `describe`, a read-only view of the loaded languages' capabilities. That view
answers which language a path routes to and the kinds it produces, and it builds the refusal
sentence. The extension returns its refusals, and they are merged with the core's into the one
`ConfigInvalid`, as probe failures are merged today. So the campaigns extension (#172) applies
the same refusal to its own vocabulary without the core learning a word of it.

The refusal is the same `ConfigInvalid` sentence form as an unimplemented fix. It names the
rule, the field, the kind and the language. A rule or a campaign term naming `default` over Rust
files would otherwise match nothing, or, under `not`, everything. A campaign objective
`exports: { kinds: [default] }` over a Rust sector would read as done. That is the silent
vacuity the probes exist to refuse. The TypeScript pack produces every kind, so no TypeScript
manifest that loads today is refused, and the oracle's behaviour is unchanged.

#### Rust module resolution

`Cargo.toml` is the pack's package marker, and `src` its source root. A specifier (always a
module, above) resolves by its first segment:

- **`crate`:** the importing target's own crate. The module path is looked up in that crate's
  `mod` tree, and the target is the file holding the module (`local`). So `crate::domain` is
  `src/domain.rs` or `src/domain/mod.rs`, and an inline module is the file that declares it.
- **An in-repository crate's library name** (`goodbones_core`), whether it is a workspace member
  or a path dependency outside the workspace: the same lookup in that crate's tree, `local`.
- **`std`, `core`, `alloc`, `proc_macro`, `test`:** `builtin`, with `path` the crate name.
- **A foreign crate's name** (registry, git, or a path outside the repository): `external`, with
  `package` the Cargo package name (after a `package = "…"` rename) and `path` that same name. The crate's source is outside the
  repository and has no repo-relative path.
- **Unresolved:** a module behind `#[path]`, and an `include!("…")`, which is an edge whose
  specifier is the literal path. Each fails with a detail saying the form is unsupported (above).
  Nothing else the extractor produces is unresolved, because rules 6 and 7 of "Which paths are
  edges" keep prelude names, primitives and names the pack cannot attribute out of the edges.

The scope's options are the Rust pack's, decoded strictly. At first that is the `Cargo.toml` to
read the workspace from, defaulting to the root one. An option the pack does not know is refused.

#### The TypeScript pack in Rust

The TypeScript pack in Rust (#167) answers exactly as `packages/typescript/src/extractor.ts`
and `resolver.ts` do, including what looks wrong (Decision 8). It parses with `oxc_parser` at
the version paired with the TypeScript engine's `oxc-parser`. It resolves with the
`unrs_resolver` crate, pinned `=1.12.2`: the fork of `oxc_resolver` that the npm
`unrs-resolver` package binds, so the resolution is the same Rust code as the oracle's and
not a neighbour of it. It reads Svelte script blocks as `svelte.ts` does.

### The crates, and what each may name

| Crate                  | What it holds                                                                                           | May name (workspace crates)           |
| ---------------------- | ------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| `goodbones-core`       | the manifest, lowering, the per-file families, `graph`, `limits`, the baseline, and the ports as traits | none                                  |
| `goodbones-js`         | QuickJS (`rquickjs`) for `fn` terms and `.mjs` manifests                                                | core                                  |
| `goodbones-campaigns`  | the `campaigns` family, a `PolicyExtension`                                                             | core, js                              |
| `goodbones-cargo`      | the `cargo` family (what a `Cargo.toml` may say), a `PolicyExtension`                                   | core                                  |
| `goodbones-typescript` | the TypeScript pack (oxc)                                                                               | core                                  |
| `goodbones-rust`       | the Rust pack (`syn`, the Cargo manifests)                                                              | core                                  |
| `goodbones-cli`        | the `architecture` bin, a drop-in for the npm one                                                       | every crate above, never another host |
| `goodbones-lsp`        | the language server                                                                                     | every crate above, never another host |

- **The core reaches no family, pack or host.** A `.mjs` manifest reaches it through a core port
  (a module reader) that the host fills with `goodbones-js`, as `fn` terms reach campaigns. So a
  build without QuickJS refuses a `.mjs` manifest with a sentence rather than failing to compile.
- **A family or a pack reaches only the core, and `goodbones-js` where it runs user code.**
- **The two hosts never reach each other.**

The scaffold's crates already name exactly these dependencies. #176 makes a goodbones policy over
`crates/` hold them.

### The cargo family

Added by #171, within the exception Decision 8 makes for it. It says what the `Cargo.toml` files
of one workspace may say, in two places: a `cargo` key on a tree node, about the crates in that
folder, and a top-level `cargo`, about the workspace.

```yaml
cargo:
  manifest: Cargo.toml # the workspace's root manifest; this is the default
  checks: # each optional, each with its own message
    declared: { message: …, withinNot: ["."] } # every member is governed by a node stating `cargo`
    members: { message: …, within: ["crates/*"] } # every Cargo.toml there is a member
    noRenames: { message: … } # no `package =` on a workspace crate
    lints: { message: … } # `[lints] workspace = true` in every member
    workspaceForbidsUnsafe: { message: … } # [workspace.lints.rust] unsafe_code = "forbid"
    forbidUnsafe: { message: … } # `#![forbid(unsafe_code)]` in every target's root
  slack: { message: …, ceiling: 0 } # grants no crate uses
tree:
  "crates/modules/{module}/":
    layout: open
    children:
      "domain/":
        layout: open
        cargo:
          message: A domain is pure.
          package: "{module}-domain"
          workspace: [kernel] # workspace members, by package name
          external: [serde, sha2] # everything else
          devWorkspace: [test-support] # what dev-dependencies may add
          devExternal: [proptest]
          only: { sha2: { module: [auth] } } # a grant, held to values of a capture
          optional: { serde: [wire] } # only as an optional dependency of these features
          features: [{ dependency: kernel, forbid: [application], message: … }]
```

- **Which node governs.** A crate is held to the deepest node stating `cargo` at its folder or
  above it, as a file is to `imports`. Any `cargo` is such a rule, and `cargo: {}` grants nothing
  of its own. The exception is a node stating only `features`, with a `message` or without: that
  is a prohibition, which holds every crate beneath the node and leaves the allowlist above it in
  force. A node at `./` governs the root package, and no crate beneath it.
- **What is inherited.** The lists, `only` and `optional` add to the ancestors', a node's own
  `message` replaces theirs, and `reset: true` drops them all. `package` is the node's own.
- **Names.** Every crate name, in a list, `only`, `optional`, `features` or `package`, is a glob
  over the package's real name, whatever key it is taken under. So is every feature name, in
  `optional` and `forbid`. `{capture}` refers back to the node's path. The values under `only`
  are compared as they are written. A path dependency outside the workspace is `external`. Build dependencies are
  held to `workspace` and `external`.
- **Deny by default.** A list left out grants nothing. `["*"]` opens one list.
- **`only` and `optional` entries add up.** Where several name a dependency, a capture may hold
  any value one of them allows, and the dependency may come in through any feature one of them
  names. Two different captures must both hold.
- **`optional` counts the feature Cargo makes.** An optional dependency is a feature of its own
  name unless some feature says `dep:<key>`, so `serde: [wire]` wants `wire = ["dep:serde"]`.
  Another feature that implies `serde` is not judged for it: the feature `serde` is.
- **`features` sees** what the dependency entry turns on, `default` unless it is turned off, what
  those imply in a crate of this repository, and what the crate's own `[features]` forward
  (`kernel/application`, `kernel?/application`). `cqrs/x` on an optional dependency turns on the
  feature `cqrs` too, as in Cargo. What a registry crate's features imply is not
  known, so only those named are judged.
- **`within` and `withinNot`** are globs over crate folders, spelled as Cargo's `members` spells
  them: `crates/*` is the crates directly there, `crates/**` is `crates` and everything beneath
  it, `crates/**/x` is an `x` at any depth, `crates/x` included, and `.` is the repository's root.
  The walk for `members` skips hidden folders, `node_modules`, symbolic links, the workspace's own
  `target`, and any other build output by its `CACHEDIR.TAG`. A member listed through a link is
  known by where it is.
- **What holds no crate is silent.** A node whose folder has none judges nothing, and `declared`
  catches that: the crates it was meant for are undeclared. Nothing catches a `within` whose
  folders have none.
- **Unknown is no pass.** `forbidUnsafe` reports a root that does not parse, is missing or lies
  outside the repository, and says that it could not be read.
- **Findings** are violations of kind `cargo` on the `Cargo.toml` (on the root file for
  `forbidUnsafe`, and on the manifest for `slack`), one per rule, file and dependency. The
  baseline carries them as it does any other. They are judged over the whole workspace, whatever
  folders `check` was given.
- **Slack** is keyed by where a grant was written, a node or a `use` fragment, and each finding
  names both. Nodes are told apart by their keys, which a finding adds where two share a name.
  A grant whose crates take no dependency at all is vacant, and not reported.
- **Refused at load:** a rule that does not report its own generated probe, each `within` glob
  included; `cargo` on a file's node; a path outside the repository; an `only` naming a capture the path does not declare; and an `only` or `optional` naming
  a dependency no list grants.
- **A manifest that cannot be read fails the run.** A crate left out would be one nobody judged.

How it is built:

- **The node key needs a seam in the core**, `ManifestExtension::node_fields`, which claims none by
  default. The core takes the claimed fields off the tree, checks them in the same decode, and
  hands the family each node placed as lowering places it. The core still learns no word of a
  family's vocabulary, and a key no loaded family claims is refused as before.
- **The workspace reaches the family through a port**, `CargoWorkspaceClient`, with one method that
  returns a value object. The crate graph above is unchanged: `goodbones-cargo` names the core
  alone, and each host converts the index `goodbones-rust` reads
  (`goodbones-cli/src/infrastructure/cargo_workspace_live.rs` is the CLI's). The index is read
  through `FileSystem`, so a host in base mode hands in one over the tree git holds at a ref.
- **The schemas** are in `crates/goodbones-cargo/schema/`: the published `architecture.schema.json`
  and `conformance.schema.json` with the family's keys and kind added. A Rust test pins them, and
  `UPDATE_SCHEMA=1` regenerates them.

### The parity contract, and how it is tested

- **The e2e suite is the arbiter (#164).** It learns to run against any bin, and it carries a
  parity list of the scenarios the Rust bin passes. The list only grows. A scenario specific to a
  TypeScript host (the oxlint plugin, the `bare-install` optional-peer scenario, which has no
  meaning where families are compiled in) is excluded with its reason. `e2e/src/profile.ts` gets
  a Rust profile in #170.
- **Assertions are on `--json`, the exit code, fingerprints and written files,** never on prose.
- **A base tree is evaluated again on every run.** The TypeScript engine keeps a base tree's answer
  under `node_modules/.cache/goodbones/`; the contract is what it says on a cold cache, and this
  engine keeps none. The answer also depends on the manifest an absolute path names, on the tools
  that `report` and `command` terms run, and on the linked `node_modules`, and no cheap key covers
  them all: a stale answer passes the gate. The cost is that `campaigns status --changed --base`
  always runs the base's `report` and `command` terms, as does `--changed` without it where a
  campaign has phases, over HEAD's tree. One run evaluates that tree once.
- **A ref is a ref.** `--base` and `--since` name a commit. Both engines resolve
  the name to that commit first and give git the sha alone, so a name that is also a path, starts
  with `-` or holds shell code is never read as one. What names no commit is refused: a range, a
  tree, or a file at a ref.
- **Git is asked for one form of output.** Both engines pass the flags that fix it (the prefixes,
  `-M`, the algorithm, `core.quotePath=true` and the rest: `DIFF` and `PATHS` in each git client),
  so the configuration known to change a diff changes no verdict, and both read quoted paths. A
  path that is not UTF-8 is known by the name the walk gives it, its bad bytes replaced with
  U+FFFD. A header neither can read is an error that names the line.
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
  - `clippy.toml` exempts tests from `unwrap_used`, `expect_used`, `panic` and
    `indexing_slicing`. clippy has no such exemption for `string_slice`, so a `#[cfg(test)]`
    module that slices strings writes `#[allow(clippy::string_slice)]` on itself, and nowhere
    else may.
  - Errors are typed, with `thiserror`, and a failure is a value the host renders.
- **`cargo fmt`, and `cargo clippy -- -D warnings`.**
- **A crate names only the dependencies it uses.** `[workspace.lints.cargo]` sets
  `unused_dependencies = "deny"`. That is Cargo's own manifest lint, which `-- -D warnings` does
  not reach. In Cargo 1.100 it replaces rustc's `unused_crate_dependencies`, which no longer
  fires. A planted unused dependency fails `check:rust` with exit 101. The scaffold's skeletons
  name their allowed crates with `use x as _;` until code uses them.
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

### The JavaScript sandbox

`goodbones-js` (#173) runs `fn` terms and module manifests in QuickJS-ng, through `rquickjs`
pinned `=0.15.0`. A policy comes from a repository someone cloned, so the runtime is a security
boundary, which Node's `import()` is not: the TypeScript engine runs a module with everything the
user can do.

- **What a module sees.** The language, its relative siblings, and what it is handed (`file`,
  `text`, `facts`, `syntax`). No file, network, process, timer or clock.
- **When one runs.** At a policy load, once the manifest is read and before it is decoded, as the
  TypeScript host does, so a term in a `defs` fragment nothing uses is loaded too. A command that
  loads no policy runs none. `migrate` evaluates the module manifest it rewrites. Each load
  evaluates every module afresh; the TypeScript engine, in one process, keeps an edited sibling
  stale.
- **Which file is loaded.** Only a regular `.mjs`, `.js` or (with `type: "json"`) `.json` file,
  and only inside the repository once every symlink is followed. Files are read through the
  `ModuleFiles` port, so base mode can hand it the tree git holds at a ref; the TypeScript engine
  materializes that tree and loads the modules from it.
- **The bounds** are constants in `crates/goodbones-js/src/bounds.rs`: 10 s for one import or
  call, its `findAll` queries included; 16 MiB of stack; 512 MiB of memory; 64 MiB and 512 levels
  for a value handed back; 1 MiB of console output a load, then one line saying it was cut. An
  error names the bound and the module or `module#export`. `rquickjs` reads a stack limit above 16 MiB as none, and the process
  then dies on a recursion, so the limit may not be raised.
- **A `findAll` is bounded before it runs and left behind if it overstays.** ast-grep offers no
  way to stop a query while it looks at one node, which can take as long as the rule makes it. So the query runs on the module's own thread, over a shared handle to the
  tree (`SyntaxTree::shared`), and the caller stops waiting at the deadline. The matcher also
  recurses, and a stack overflow ends the process on any thread, so a rule is measured first: 64
  KiB of JSON, 64 levels, 32 `regex` (each may compile to 10 MiB), and 4 KiB for any one text in
  it, which bounds how deep a pattern's syntax can nest. In a debug build 16 KiB of pattern still
  fits that thread's stack and 32 KiB does not.
- **Some rules recurse over the file too**, and those are refused on a file that nests past 5,000
  levels. ast-grep compares the captures of a metavariable written twice (`f($A, $A)`) node by
  node, and a `has` whose `stopBy` is a rule calls itself for each level down; one such `has`
  inside another shares the 5,000 between them. A debug build spends up to about 3 KiB of stack on
  a level. Every other rule walks the file with a loop and answers however deep it is.
- **What a `findAll` finds is bounded at 128 MiB**, counted before it is copied, because it is held
  outside QuickJS's 512 MiB: every level around a large literal is a match holding its own copy of
  it. So is what the `$$$` names of a rule may hold inside ast-grep, estimated from the file's
  widest node. Between one node and the next the query looks at the deadline, so a thread left
  behind stops there.
- **A `findAll` past a bound fails the run**, whatever the module makes of the error: a module that
  catches it would otherwise pass where the TypeScript engine answers or fails. A rule ast-grep
  itself refuses is an error the module may catch, as in Node.
- **Promises.** What a module queues as it loads runs before its exports are read, and what a call
  queues runs before its answer is taken. A promise rejected and never handled fails the load or
  the call, as it ends a Node process. (Node runs what a call queued once the whole run is over,
  so a module whose later answers depend on such a job may answer differently here.)
- **One realm a load**, as in Node: a module that replaces a built-in replaces it for the others.
  What the engine itself reads with is captured before any module runs, so no module rewrites
  another's ledger keys.
- **A module that times out.** QuickJS looks at its interrupt between operations, and a few
  built-ins written in C (`new Array(2 ** 31).join("")`) never do, nor does a syntax query. So the engine runs on a thread
  of its own, and one that overstays is left behind, busy until it returns. After a
  timeout that load's engine refuses every further call at once with the same error. A host that
  loads policies for as long as it lives (the LSP, #175) keeps one `Quarantine` and gives it to
  every engine (`JsOptions::with_quarantine`): what timed out is then not run again until the
  module's file, a file it imports or the manifest changes. So an edit elsewhere starts no
  second stuck thread. A module that timed out as it was imported is not imported again, which
  refuses the policy, as `check` fails. One that timed out in a call is imported with the others
  and answers no call but a load's probes (`JsEngine::probe`), so in the LSP it stops its own
  campaigns, and the others go on in a fresh engine. The host may also let a module go
  (`Quarantine::lift`), and the LSP does when any document is saved and when the file a predicate
  timed out on changes on disk: neither is a keystroke, and `check` would run the module again
  then too. It cannot be let go while the thread it was left on still runs, so repeated saves
  start no second one; the LSP lets it go once that thread ends. A module that times out again
  goes straight back. However they arise, at most `STUCK_THREADS` (4) are left running: past
  that, no module is run until one ends, and the LSP keeps the last policy that loaded and each
  campaign's last findings, with a notice, until it can go on.
- **In the LSP an answer is used only for what it was made from.** A set of modules is a session,
  over as soon as one of their files has another stamp; an answer belongs to a session, and in it
  to the text and the facts it was given. A policy load keeps its number for as long as it waits,
  and no answer it asked for is let go of until it stands.

**Modules the TypeScript engine accepts and this one refuses**, each with a sentence:

- an import of a package, a `node:` module, an absolute path or a URL;
- a module, or a sibling, outside the repository, through a symlink or not. The sentence is the
  same whether the file exists, so a module cannot learn what else the machine holds;
- CommonJS (`.cjs`, `module.exports`, `require`), told to use `export`;
- TypeScript (`.ts`, `.mts`), which newer Nodes strip the types of;
- a specifier with a query, a fragment or a percent escape;
- anything of Node's or the platform's (`process`, `Buffer`, `URL`, timers, `fetch`, `Intl`);
- `Date`, `performance` and `Math.random`, since an answer may not depend on when it was computed;
  `WeakRef`, `FinalizationRegistry`, `SharedArrayBuffer` and `Atomics` are absent;
- `localeCompare` with a locale or options, `toLocaleString`, and `toLocaleUpperCase` and
  `toLocaleLowerCase` with a locale. Plain `localeCompare` orders as the host's locale does;
- a module manifest holding what YAML could not (a `Map`, a class instance, a `RegExp`,
  `undefined`, a function outside a `fn` term), where the TypeScript engine accepts it in a place
  its codec never reads;
- a call's `syntax` once the call has returned. Its `facts` stay readable, as in Node;
- anything past a bound.

**Where the two differ on purpose:**

- **`console`** writes to standard error. In the TypeScript engine `console.log` writes to
  standard output, into the middle of `--json`. The timers, the profiler and `clear` do nothing,
  and `table` and `dir` print their value as JSON.
- **Control characters** other than a newline and a tab are escaped (`\x1b`) in what a module
  prints and in the text of its errors. The TypeScript engine passes them to the terminal.
- **A subject's `range`** without a whole line at both ends is taken as no range. The ledger key is
  the same; where the TypeScript engine goes on to show the line it prints `NaN` or fails, and
  this one shows none.
- **A predicate's subject must be a string**, an exception to Decision 8. The TypeScript engine
  records one such hit as `src/a.ts#undefined` (or `#7`) in the ledger and passes `check`, and
  with two in a file fails with `left.key.localeCompare is not a function`. This one refuses the
  answer, naming the term and the file.

## Consequences

- Every later sub-issue cites this ADR for the fact model, the crate graph, the parity contract
  and the conventions. A change to any of them is a new ADR, not an edit in a sub-issue.
- The Rust engine produces no fact and accepts no manifest word the TypeScript engine lacks,
  with these exceptions:
  - `limits`, which only a Rust file can carry;
  - the Rust pack's own scope options;
  - **the `cargo` family**, the one explicit exception to Decision 8. It is settled in the epic
    (Decision 2, #171).
- **How the `cargo` exception stays contained.**
  - Its two keys, a top-level `cargo` and `cargo` on a tree node, are claimed by a
    `PolicyExtension`, `goodbones-cargo`, which only the Rust bin composes ("The cargo family"
    above; amended by #171, since this first said a top-level key alone).
  - The TypeScript bin keeps refusing both exactly as it refuses any key no extension claims
    today. Nothing under `packages/` changes (Decision 1).
  - Only the Rust bin's composed `architecture.schema.json` includes the keys. The TypeScript
    engine's generated schema stays byte-identical.
  - A manifest that uses either is Rust-engine-only. #176's both-engines-agree check runs over
    manifests that use neither (this repository's `packages/` policy). The `crates/` policy,
    which will, is evaluated by the Rust engine alone.
- A Rust policy's `declares: [class]` means a struct. That reads oddly, and it is the price of
  one schema across both engines until cutover.
- A Rust file's facts depend on its crate's `mod` tree and `Cargo.toml`, not on its text alone,
  because the module a path ends at is the index's to say. A host that caches facts invalidates
  them per crate.
- `use super::…` closes a cycle through the parent's `mod` edge, so a Rust policy's cycle rules
  are written with the module tree in mind.
- The scaffold builds, lints and tests in `pnpm run check:rust`, which `precommit` and CI run.
  The root `architecture.yaml` stays scoped to `^packages/`, so the TypeScript engine never walks
  `crates/`. Those are governed by a manifest of their own, `crates/architecture.yaml` (#176).
