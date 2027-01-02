# 7. What a file says, and the rules over it

Status: accepted, 2026-12-26. Decides [#347](https://github.com/dataquail/goodbones/issues/347) for
epic [#346](https://github.com/dataquail/goodbones/issues/346), whose later sub-issues build what is written here and do not reopen it. Brought up to what they built, 2026-12-27. Amends the fact model, the capability check, the regular
expressions and, for the function `alloc`, the lookup of [ADR 3](0003-a-rust-engine.md), what [ADR 5](0005-javascript-and-declaration-files.md)
walks, and what [ADR 6](0006-a-file-that-does-not-parse.md) lets `check` fail on.

## Context

`dataquail/omni-template` holds its Rust workspace with an `xtask arch` of its own: 138 rules, and a
ceiling on unused grants. goodbones is to say all of them, exactly, so that the xtask can go. In 0.4.0
it cannot say what is about `unsafe`, `async`, an attribute, a `cfg`, a string, a trait's
implementations, the lines of a file, or a symbol of a foreign crate. It cannot refer to a capture
everywhere, and `goodbones test` judges imports and graphs alone.

Three things bound the answer. A manifest keeps its meaning. A weaker rule is not the rule. And the core
learns no word of SQL or of message buses.

## Decision

### 1. No new family: a few keys that every entry shares

Nearly every gap is "a file says X", which `members` judges already: a site with a `subject` and a
`name`, held by `match`, `matchNot` or `allow`. So each missing fact is a subject, and not a family with
its own codec, coverage and `explain`. These keys are then shared:

| Key      | On an entry of                                                                                          | Says                                                                                                                               |
| -------- | ------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| `id`     | `members`, `surface`, `requires`, `lines`, `imports.deny`, `cargo.features`, `cargo.cfg`; and on `name` | the rule's name (section 10)                                                                                                       |
| `files`  | the same but `name` and cargo's                                                                         | one or more globs below the node, which may declare captures. `**/` is any number of folders, none included                        |
| `except` | the same as `files`, and `cargo.cfg`                                                                    | what the entry is not about: a path from the repository's root, and not below the node as `files` is. Captures and filters fill it |
| `tests`  | `members`, and `surface` with `items`                                                                   | `true`: also what is under `#[cfg(test)]`. Left out: not, as today                                                                 |

**What a pattern over paths is about is decided once, for every key that takes one** (#371): the path itself,
what is beneath it, and a file of that name with any extension, since a module is often a file beside its folder.
It is never about a name that only begins so.

| Pattern               | Is about                                             | And not                         |
| --------------------- | ---------------------------------------------------- | ------------------------------- |
| `src/db`, `src/db/**` | `src/db.rs`, `src/db.test.ts`, all beneath `src/db/` | `src/dbx.rs`, `src/db.old/x.rs` |
| `src/db/`             | all beneath `src/db/`                                | `src/db.rs`                     |
| `src/a.ts`            | `src/a.ts`                                           | `src/a.tsx`                     |
| `src/db*`             | all that begins so                                   | `src/a/db.rs`                   |

- **The keys** are `match`, `matchNot` and `allow` of `imports` and of the root `deny`, `importedBy.allow`, `module` of
  `exports`, every `except`, every key of `graph`, `limits.outside`, and in a campaign `scope`, `legacy`, `shared`,
  `oneHost`, a path in an `imports` term, and what a marker `owns`.
- **`files` is the exception:** a pattern there is the whole path below the node, so `db/**` is what is beneath `db/`
  and not `db.rs`, and an entry that means both states both. A tree key selects whole paths too. cargo's `within` and
  `withinNot`, and the `except` of `cargo.cfg`, are about the folders of crates.
- **An exception for a folder ends in `/`** where the file beside it is to be judged: `except: acl/**` leaves out
  `acl.rs` too.
- **A `**/` in such a pattern needs a folder,** at its start or inside it, unlike the one in `files`. A rule that is to
  hold the folder itself states both, `src/*_live.rs` beside `src/**/*_live.rs`
  ([#299](https://github.com/dataquail/goodbones/issues/299) stays open).

### 2. The facts

```rust
pub struct Binding {
    // symbol, kind, local, and:
    pub path: Option<String>, // below the module of the target's file: `time::SystemTime::now`, `zz::HttpClient`. None when it is `symbol`
    pub glob: bool,           // `use a::b::*`
}
pub struct MemberSite { /* file, subject, name, in, declares, and: */ pub kind: Option<SiteKind> }
pub struct Site {
    pub subject: SiteSubject,
    pub name: String,
    pub in_: Option<String>,
    pub declares: Option<DeclarationKind>,
    pub kind: Option<SiteKind>,
    pub test: bool,
}
pub struct ItemSite { pub name: String, pub item: ItemKind, pub visibility: Option<ItemVisibility>, pub test: bool }
pub struct SourceFacts { /* as it is, and: */ pub sites: Vec<Site>, pub items: Vec<ItemSite> }
```

**`path` starts at the module of the target's file.** `use platform_infra::runtime::zz::HttpClient;`, with `zz`
inline in `runtime/mod.rs`, has the path `zz::HttpClient`. `symbol` stays what it is there, `HttpClient`, so no
fingerprint moves, and what `facts` printed is still there beside the new key.

**A name is without its `r#`,** as rustc reads it: `r#create_todo_handler` is `create_todo_handler`, and
`r#target_arch` is `target_arch`.

- `ItemKind`: function, struct, union, enum, trait, type, constant, static, module, use, impl, macro (a
  call), macroDefinition, externCrate, externBlock, other. Every top-level item is one.
- `ItemVisibility`: public (a plain `pub`, and a `macro_rules!` with `#[macro_export]`), restricted (`pub(..)`),
  private. An impl, a macro call, an extern block and an `other` have none.
- **An item without a name of its own has one all the same.** A `use` is one item for each name it binds, `*` for a
  glob and `_` for none; an impl has the last segment of its type, or `_`; a macro call is `thread_local!`; an extern
  block is its ABI. A finding on one has its kind before the name, as `impl Todo`, and `match` meets `Todo`.

| Subject           | `name`                                                                                 | `in`                                                                         | `kind`                                                                                                                                                                                    | In macro bodies                                                                                            |
| ----------------- | -------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `members`, as now | as now                                                                                 | as now                                                                       | function, field, type, constant                                                                                                                                                           | no                                                                                                         |
| `calls`, as now   | as now; a value by its last segment                                                    | none                                                                         | function (`f()`), method (`x.f()`), path (`a::f()`), macro; and value, a path that is no callee (#405)                                                                                    | where the body parses, as now, but not in a `quote!` (#415); elsewhere a method, a path and a macro (#407) |
| `keywords`        | `unsafe`, `async`                                                                      | none                                                                         | function, block, closure, impl, trait, extern, type, attribute, macro                                                                                                                     | `unsafe`, as tokens, of kind macro. In the arguments of an attribute too, of kind attribute                |
| `attributes`      | the path as written; `doc` for a doc comment; `cfg_attr`, and each it applies          | none                                                                         | inner, outer                                                                                                                                                                              | as tokens, but not in the pattern of a `macro_rules!`                                                      |
| `cfg`             | the name of each predicate, through `not`, `all` and `any`                             | none                                                                         | predicate, macro                                                                                                                                                                          | see below                                                                                                  |
| `literals`        | the value of a string, raw ones included. A byte string and a C string are none        | the attribute that holds it; for one in an `unsafe(..)` the attribute within | code; doc (a doc comment, and `#[doc = ..]` however it is written); nameValue (`#[name = ..]`, also inside a macro there); list (in an attribute's list, a `cfg_attr` or an `unsafe(..)`) | as tokens, each of kind code                                                                               |
| `implementations` | the last segment of the type. `&X` and `(X)` are `X`, and a type without a name is `_` | the last segment of the trait                                                | none                                                                                                                                                                                      | no. In function bodies and `const` blocks, yes                                                             |
| `macroNames`      | each identifier in a top-level macro call, once                                        | the last segment of the macro                                                | none                                                                                                                                                                                      | it is one                                                                                                  |
| `modules`         | the name in a `mod`                                                                    | none                                                                         | file (`mod x;`), inline (`mod x { .. }`)                                                                                                                                                  | as tokens, but not in what a macro matches                                                                 |

**Where a `cfg` is read.** Predicates are read in `#[cfg(..)]`, in the arguments of an attribute, in `cfg!(..)` and
`cfg_select!`, and in `cfg_attr(..)` wherever it stands among tokens. `true` and `false` are two of them, so what
`cfg_attr(true, ..)` applies is read, what `cfg_attr(false, ..)` holds is not, and an item under
`cfg(any(test, false))` is test code. That misses a predicate handed to a macro, which compiles:

```rust
macro_rules! only { ($($c:tt)*) => { #[cfg($($c)*)] fn f() {} } }
only!(target_arch = "wasm32");
```

So one of rustc's own `target_*` names is a `cfg` site of kind `macro` wherever else it stands among the tokens of a
macro or in the arguments of an attribute, with or without an `=` after it, since `only!(target_arch, "wasm32")` can
do the same. A bare `cfg(..)` among other tokens is a call of a function, and the pattern of a `macro_rules!` applies
nothing, so there too only a `target_*` name is a site. A variable of that name printed by a macro is one as well,
and `kinds: [predicate]` leaves those out.

**The pattern and the guard of a `matches!`** are read where its arguments are not comma-separated expressions
(#227). The paths in them are edges, and the calls and macros in them are sites.

**A function that is passed and not called** is a site of `calls`, of kind `value` (#405): the `Option::unwrap` of
`x.map(Option::unwrap)`. It is a path expression of more than one segment, or with a `<T>::` or a `::` before it,
that is not the callee of a call. A bare `x` is nearly always a local variable, so it is none. A callee in
parentheses, `(Option::unwrap)(x)`, was no call and stays none, so it is a value. A path in a pattern is no
expression, and so none, also where syn reads the pattern as one: the ends of a range, and the pattern of a
`matches!`, an `assert_matches!` or a `debug_assert_matches!`. What another macro takes for a pattern or a type, as
`offset_of!(a::Pair, b)`, is a value where it parses as an expression. A variant or a constant, `Color::Red`, is a
value.

It is a fact that only one who asks is given, so that nothing that reads calls changes. It goes to `sites` and
never to `memberSites`, a rule without `kinds` passes it over whether it has a `match`, a `matchNot` or an `allow`, and
a `listedIn`, which has no `kinds`, does not list it. An entry over calls that could report
none is refused at load, whether or not it lists `value` (section 9).

**The module tree is no fact of a file.** The resolver answers `is_build_target(file)`, and the edges
hold the rest (section 7). Lines are none either: they are counted from the text, for any language.

**`facts --json`** leaves each new key out when it is absent, false or empty, so what it prints for
TypeScript does not change by a byte:

```json
{
  "edges": [
    {
      "specifier": "std",
      "bindings": [{ "symbol": "time", "kind": "named", "path": "time::SystemTime::now" }]
    }
  ],
  "memberSites": [{ "file": "a.rs", "subject": "calls", "name": "expect", "kind": "method" }],
  "exportSites": [],
  "sites": [
    { "subject": "cfg", "name": "target_arch", "kind": "predicate", "test": true },
    { "subject": "implementations", "name": "SignInCommand", "in": "Message" }
  ],
  "items": [{ "name": "TodoRoot", "item": "struct", "visibility": "public" }]
}
```

`memberSites` holds what it held. A member or a call under `#[cfg(test)]` goes to `sites`, with
`test: true`, and so does every `value`, so a campaign's `fn` that counts `memberSites` counts as before.

**A pack that cannot say** is found at load. `Language::vocabulary()` lists the subjects, site kinds, item
kinds and visibilities a pack produces, what each kind of declaration can hold, and whether it has paths below a
target and build targets. Its default is `members` and `calls` without kinds, which is TypeScript's answer.
`Language::may_name()` says which names it can read. All that is new above is the Rust pack's. What is refused by
them is in section 9.

**Literals are read only where a rule, a `listedIn` or an end state asks for them,** and by `goodbones facts`.

**Limits.** A trait or a macro taken under another name (`use Message as M`) goes by the name written. A derive is
no `implementations`. A function passed by a bare name is no `value`, whether as `x.map(swap)`, as `swap::<u8>` or
called as `(swap)(x)`. Where a `use` brings it in, `imports.deny` can refuse that. One of the prelude, as `drop`,
or of the same module has none, and no rule sees it. What is called or passed in the arguments of an attribute is
no site either. What a foreign glob import brings in is no edge.

**The language server** pays one pass over macro tokens beside the one parse there is, and holds the
facts as now: by the text's hash, and for Rust by the workspace index too. Rust's facts are read over that
index, so another file can change them, and the server drops those of every Rust file when an edit moves the
index. The text alone would not do. It evaluates the whole tree from held facts at each change, so no rule
needs an invalidation of its own, only its files held and watched. These look past one file: `requires`
with `content`, `listedIn`, `graph.orphans` and `layout: strict`. A file that only one of them reads is
held and joins `matters()`, and `watched_by` in the browser, also where no walk takes it in. `lines` and `content`
judge the text as it stands, parsed or not, and so do a campaign's objectives on `content` and `measure: lines` and
the text of its markers. Every other rule keeps the last facts that parsed.

### 3. `members` and `surface`

```yaml
"crates/ | xtask/src/": # the xtask holds both
  members:
    - { id: no-unsafe-code, message: No unsafe., subject: keywords, match: unsafe, tests: true }
    - id: target-cfg-only-in-runtime
      message: "`{name}` is the runtime crate's to ask."
      subject: cfg
      match: [target_arch, target_family, target_os, target_env]
      tests: true
      except: "crates/platform-worker/"
    - { id: no-allow, message: Expect it instead., subject: attributes, match: allow }
"crates/modules/{module}/":
  members:
    - id: domain-is-synchronous
      message: The domain awaits nothing.
      files: "domain/src/**"
      except: ["crates/modules/*/domain/src/ports/", "crates/modules/**/*_test.rs"]
      subject: keywords
      kinds: [function]
      match: async
    - {
        id: test-modules-are-cfg-test,
        message: Gate it.,
        files: "*/src/**",
        subject: modules,
        kinds: [file],
        match: "*_test",
      }
```

**A rule that denies files does not see an inline module,** since the path a `match` judges is that of the file around
it. `pub mod root_ops { .. }` in a `mod.rs` would be a way round. So a module may not write a tier inline, and a
handler no module at all:

```yaml
"crates/modules/{module}/":
  members:
    - id: a-tier-is-a-file
      message: &tier "`{name}` is a file, so that the rules on its path hold."
      files: "*/src/**"
      except: "**/*_test.rs"
      subject: modules
      kinds: [inline]
      match:
        # prettier-ignore
        [
          root_ops, "*_entity_ops", "*_aggregate_ops", "*_value_object_ops", commands, command,
          queries, event_handlers, sagas, policies, ports, repositories, clients, client_live,
          client_fake, acl, id, errors, events, endpoint_groups, platform, handler, endpoint,
          "*_repository", "*_client", "*_acl", "*_util", http, cli
        ]
    - {
        id: a-tier-is-a-file,
        message: *tier,
        files: "**/handler.rs",
        subject: modules,
        kinds: [inline],
      }
```

The kernel takes the same entry with `ddd`, `ids`, `ports` and `testing`, and platform-infra with `*_live`, `auth`,
`config`, `cqrs_runtime`, `daily_capped_mailer`, `database`, `email`, `events`, `http`, `observability` and `runtime`.
These are the names in each `deny` and each `files` of the policy, and of each node with a `deny` of its own. A name
that only an `except` has is left out, since an inline one is not excepted. The real tree has no inline module of any of
these names, and others, such as its `mod samples`, are not refused.

**Nor does it see a module that a `use` gives the name of a tier,** as `pub use inner as commands;` in a `lib.rs`: a use of
`crate::commands` leads to the file that `inner` is in. The xtask goes by the text of the path. So the three nodes take a
`surface` entry too, over the same names:

```yaml
"crates/modules/{module}/":
  surface:
    # In a lib.rs or a mod.rs a private `use` counts too: every module below sees it.
    - id: a-tier-has-one-name
      message: &one-name "Any import under `{name}`, the name of a tier, counts here, whatever it leads to."
      files: ["*/src/lib.rs", "*/src/**/mod.rs"]
      items: [use, externCrate]
      match: *tiers # the names of a-tier-is-a-file
    - id: a-tier-has-one-name
      message: *one-name
      except: ["**/lib.rs", "**/mod.rs", "**/*_test.rs"]
      items: [use, externCrate]
      visibility: [public, restricted]
      match: *tiers
```

`surface` goes by the name that a `use` binds, and not by what it leads to. So a tier re-exported under its own name is
refused too, and in a `lib.rs` or a `mod.rs` so is a plain `use crate::config;` or `use axum::http;`: import the item, or
give another name. And it reads the top level of a file, so a name given in an inline module, in a macro or by a glob is
not seen. Entries over `symbols` on each use would see more of those, and would refuse a plain
`use todos_domain::todo::id::*` in return. platform-infra leaves out `*_live`, which
`lives-only-at-composition-roots` denies by its name.

`kinds` narrows any subject. On `calls` it tells `x.expect()` from a free `expect()`, and `value` widens it: left
out, `kinds` is every kind but that one. Without `tests`, an
entry sees no gated module, so any `mod x_test;` that the last one sees is the violation.

`surface` gains `items`, `itemsNot` and `visibility`. An entry that states one of them speaks of every
top-level item instead of the exports, and takes no `kinds`, `declares` or `reexport`. The others are
what they were.

```yaml
"handler.rs":
  surface:
    - id: one-handler-per-file
      message: &one A handler file declares one public handler, named for its folder.
      items: [function]
      visibility: [public]
      tests: true
      match: "*_handler"
      count: { min: 1, max: 1 }
    - id: one-handler-per-file
      message: *one
      items: [function]
      visibility: [public]
      tests: true
      match: "*_handler"
      allow: "{concept}_handler"
"root.rs":
  surface:
    - id: root-named-for-subdomain
      message: root.rs declares the root its folder names.
      items: [struct, enum, type]
      visibility: [public]
      tests: true
      match: "{subdomain|pascal}Root"
      count: { min: 1 }
"lib.rs": # of a module's exports crate
  surface:
    - { id: grants-only, message: &grants Only grants., itemsNot: [module], tests: true }
    - {
        id: grants-only,
        message: *grants,
        items: [module],
        visibility: [restricted, private],
        tests: true,
      }
    - id: grants-only
      message: *grants
      items: [module]
      visibility: [public]
      tests: true
      convention: { regex: "^{module}(_[a-z]+)*_access_(queries|commands|domain_events|errors)$" }
```

### 4. `imports.deny` and `exports` name symbols

```yaml
"crates/modules/{module}/":
  imports:
    unrestricted: true
    deny:
      - id: domain-no-ambient-io
        files: "domain/src/**"
        message: "`{name}` is ambient."
        builtin: [std]
        symbols:
          [
            "fs::**",
            "net::**",
            "env::**",
            "process::**",
            "thread::**",
            "io::stdin",
            "time::SystemTime::now",
            "time::Instant::now",
          ]
      - {
          id: bus-factories,
          message: Built at a root.,
          external: [omni-cqrs],
          symbols: ["**::make_command_bus"],
        }
      - {
          id: no-whole-library-imports,
          message: Name it.,
          external: [omni-cqrs, omni-unit-of-work, omni-authz],
          symbols: ['**::\*'],
        }
      - id: helpers-only
        files: "infrastructure/src/**"
        message: &helpers Take the helpers and nothing else.
        match: "crates/platform-infra/src/runtime/mod.rs"
        symbolsNot: [HttpClient, HttpClientError]
      - id: helpers-only
        files: "infrastructure/src/**"
        message: *helpers
        match: "crates/platform-infra/src/database/mod.rs"
        symbolsNot: [criteria_to_where, ColumnMap, WhereFragment]
      - id: helpers-only
        files: "infrastructure/src/**"
        message: *helpers
        match: "crates/platform-infra/src/**"
        matchNot:
          ["crates/platform-infra/src/runtime/mod.rs", "crates/platform-infra/src/database/mod.rs"]
```

**What is denied:**

- A denial states one of `match`, `external` and `builtin`. The last two are whole names, as `imports.external` is, and
  take no captures. The top-level `deny` takes none of the new keys.
- With `symbols` or `symbolsNot` it judges names, one finding for each. The subject is the target, `#` and the whole
  path. The target is its name for `external` and `builtin`, as `std#fs::read`, and the path of the file for `match`.
  The target's own namespace is `*`, as `exports` writes it, and a glob of it `\*`. An inline module is a part of the
  path, `zz::HttpClient`.
- A pattern is a glob over `::` segments. `**` is none or more, and `\*` is a glob import. `symbols` refuses a path when
  it matches the path or a leading part of it; `symbolsNot` lets go only what it matches whole. Both err towards
  refusing.
- **A target or a name that no import can have is refused at load,** where no scope that the node can hold has an answer
  for the two together: `fs` for `node:fs`, or `omni_cqrs` for the dependency `omni-cqrs`. A package that is absent
  loads.

**What an import takes,** where it does not say so by name:

| Import                                                                         | `symbols`                                                                 | `symbolsNot`                       |
| ------------------------------------------------------------------------------ | ------------------------------------------------------------------------- | ---------------------------------- |
| a glob, `use a::time::*`                                                       | refused where a pattern may have a name in it, as `time::SystemTime::now` | refused                            |
| the target's own namespace in Rust, `use a;`, `use a as _;`, `extern crate a;` | passes, since each path below it is read by itself                        | refused                            |
| `mod a;`, which declares the module and takes nothing of it, and `use a::{};`  | passes                                                                    | passes                             |
| TypeScript's `import * as`, `export *`, `require()` and `import()`             | refused                                                                   | refused                            |
| `import "x"`, which binds nothing                                              | refused                                                                   | refused                            |
| the default import of a package or a builtin, which is the module whole        | refused                                                                   | refused, unless it lists `default` |

`default` is a name like any other for a file of the repository. The finding says why such an import is refused.

**In Rust a path is whole however it is written:** after `use std::time::SystemTime;`, `SystemTime::now()` is
`time::SystemTime::now`, also through a `use` of the same file that `super::`, `self::`, `crate::` or a glob leads to. A
module or a type and a `use` of one name are two names, unless a `cfg` picks between them: then a path is followed
through both. A re-export counts by the name and the module that the import writes, and not by where it comes from.

**`exports.symbols`** takes a glob over one name, as `*Live`. A bare `*` there stays the namespace, and is refused where
`kinds` has no `namespace`. `exports` goes on judging and writing the first segment (`std#time` for `SystemTime::now()`),
so no baseline moves, and a pattern with `::` or `\*` is refused there.

**Limits:** a type alias and a `use` in another file; a macro that `#[macro_use] extern crate` brings in; an `external`
that names a package of the same npm workspace, which never reports
([#382](https://github.com/dataquail/goodbones/issues/382)); and a module that `std` got after Rust 1.100.1, whose table
the pack has.

### 5. `requires`, `lines`, `layout: strict`, `name`

```yaml
requires:
  - id: repository-port-adapters
    message: A port owes its adapters.
    files: "domain/src/ports/repositories/{port}_repository.rs"
    paths:
      - "crates/modules/{module}/infrastructure/src/repositories/{port}/repository_live.rs"
      - "crates/modules/{module}/infrastructure/src/repositories/{port}/repository_fake.rs"
      - "crates/modules/{module}/infrastructure/src/repositories/{port}/repository_live_integration_test.rs"
  - id: test-has-subject
    message: A test sits beside its subject.
    files: "**/{subject}_test.rs"
    except: "**/*_integration_test.rs"
    paths: ["{dir}/{subject}.rs"]
  - id: login-logout-endpoint-unit-token
    message: The unit test says why it is one.
    files: ["interface/src/*/login/endpoint.rs", "interface/src/*/logout/endpoint.rs"]
    paths: ["{dir}/endpoint_test.rs"]
    content: { regex: '^\s*//[^\n]*coverage', flags: i }
```

- A string in `requires` stays what it is: relative to the file, with `{base}` its whole stem. It gains
  the captures of the node. The `paths` of an entry are repo-relative, with `{dir}`, and
  `{base}` stands in them too, as the whole stem. On a folder key only an entry can
  stand, since a string there judges nothing.
- **An entry asks for a file, by its name in its own case, on every disk.** A folder of that name does not satisfy
  it. A string keeps what 0.4.0 does.
- `requiresNot` is about the strings of `requires` alone, and is refused where there is none. An entry says `except`.
- **`content` is searched in the whole text of each required file.** Its `^` is the start of the text, so the one above
  is "the first line that is not blank is a comment with this word". A file that is missing is reported at the one that
  asks. One that is there and does not match is reported itself, with the subject `<asker>, by <rule>`, so its baseline
  entry goes stale when the asker moves or the rule is renamed. An expression that an empty file matches is refused.
- **In a campaign** such a holdout is `<file>#<asker>, by <rule>`, the file relative to the sector, or with its whole path
  after a `/` where it is outside. `status --changed` counts a file that an end state requires as one of the sector.
- **`lines: [{ id: handler-size-ceiling, max: 120, message: Split it. }]`** counts every line, the last one with or
  without a line end, and an empty file has none. The message has the count and the ceiling. The finding has no
  subject, so a file that is in the baseline may grow.
- Both are of the `structure` family. A `lines` entry over a file that nothing judges makes it unread (section 12), and
  an entry about no file is vacant.
- **`layout: strict`** closes a folder, and those beneath until one states a `layout`, to every file and
  not only to source. `closed` names today's default. A stray folder is reported once for each file in it,
  by the nearest strict folder above it, and a strict root as `/layout`. Elsewhere the taxonomy reports as now, so no
  fingerprint moves. These files join no count.
  - A file that is no source is left out where a `.gitignore` names it; a source is judged though ignored (ADR 5). A
    link is one entry and is not followed. Names are compared as the disk lists them.
  - **A folder no walk enters (`build`, `dist`, #330) is one finding where git keeps a file in it,** by the strict folder
    it is in, or else by a strict key of its own. A key that is `open` or `closed` allows it, and it is not looked in. As
    a root it is walked, and may be strict.
  - **Beside a strict key an `open` one opens nothing,** and the names of both add up. For `closed` the hole of `src/*/`
    open beside `src/{m}/` stays ([#386](https://github.com/dataquail/goodbones/issues/386)).
  - It is refused on a file key; with `partial` in it or directly beneath it; on a folder no walk enters that is beneath
    another strict one; on a key inside such a folder, unless that folder is strict itself or a capture stands above; and
    in an `endState` ([#385](https://github.com/dataquail/goodbones/issues/385)).
- **`name`** is judged on a file key, on the stem up to the first dot, as one on a folder is on the files in
  it (#304). A file key's own convention or regex, and `name: off`, end the folder's rule, its own or inherited, for
  the files they select, and no other: another key that selects the file still judges it, and so does a `like`. So a file that
  only the folder's rule refused now passes. On a key that names one exact file `name` is refused, `like`
  included, except for `off`; an inherited `like` stays as it is.
- **`name: { regex, message?, id?, whole? }`**: `whole: true` changes what is judged of a file, and the schema's
  text says it so. Without it, that is the name up to its first dot (`foo` of `foo.Bar_test.rs`, which
  passes for snake case); with it, up to its last (`foo.Bar_test`). A folder is judged by its whole name
  either way. Beside `like` it is refused. #348 builds it with #304.

### 6. Captures and filters

`{x}` is a back-reference in every pattern of `members`, `surface` (`convention.regex` too), `requires`,
`lines` and `imports`. One that no path declares is refused at load. `{x|filter}` takes `pascal`, `camel`,
`snake`, `kebab`, `lower`, `upper`, or a table of the manifest, whose missing keys pass unchanged:

```yaml
filters: { schema: { role: platform } }
```

`pascal` and `camel` part a name at `_` and `-` and keep the other letters; `camel` lowers its first word. `snake`
and `kebab` part it at a capital too, and a run of capitals is one word. A digit begins no word. A name that is in
the case already does not change, and one of `_` and `-` alone stays as it is. A table passes a value that it does
not name unchanged, and several values may stand for one, since a filter is only applied forwards. An empty value is
refused at load, since a pattern filled with nothing matches too much; so is a table with the name of a case, or with
a name no pattern can write. The tables that an end state names are part of its phase's hash.

- **Tree keys, `files`, `like` and `importedBy.matchNot` take no filter:** they read the name, and a pattern cannot
  undo a filter. Refused, with that sentence. `graph` takes no captures, and so no filter. `{base}` and `{dir}` are not
  captures, and take none either.
- **`{name}` in the `regex` of a convention is the text the capture holds,** never a pattern. `\{`, a class and a
  quantifier (`{2,3}`) are the regex's own.
- **A capture may be a part of a name,** as `{port}_repository.rs`, in a tree key and in `files`. It is never empty and
  never crosses a `/`, and the first one takes the most: `{a}_{b}.rs` over `x_y_z.rs` gives `x_y` and `z`.
- **A name, of a capture or a filter, is letters and digits and begins with a letter.** Any other brace is refused at
  load in every glob, and in a `regex` where a name follows it. A folder with a brace in its name is written with
  classes, `src/routes/[{]-$locale[}]/`, and the refusal writes the pattern so.

### 7. `graph.orphans` and `cargo.cfg`

```yaml
graph:
  orphans:
    - {
        name: declared-modules,
        message: No mod declares it.,
        within: "crates/modules/*/*/src/**",
        buildTargets: true,
      }
```

`buildTargets` makes the root of every Cargo target an entry, `src/bin/` and build scripts included, and
`entry` optional. It is refused where no scope's language has targets. **The rule relies on what is true today:** a plain `mod x;` is an edge from the
parent to the child, also under `#[cfg(test)]` and in an inline module, where nothing else of a test is read, and
in the arguments of a macro that is called among the items (#418);
and a file no tree reaches has no such edge into it. **`#[path]` stays unsupported,** and its file is an orphan,
which is the xtask's verdict too. So is a file that only an `include!` names, or a `mod` in a `macro_rules!`, in a `quote!` or in a function. #358 holds each of these with a
test, because a change to one would break this rule in silence.

`cargo: { cfg: [{ id: target-cfg-only-in-runtime, forbid: [target_arch, target_family, target_os, target_env], message: .., except: "crates/platform-worker" }] }`
says which predicates a node's `[target.'cfg(…)']` tables may not name. **`triples: true`**, beside `forbid` or in its
place, refuses a table for a target by its name too, whichever it is
([#406](https://github.com/dataquail/goodbones/issues/406)); without it, `[target.wasm32-unknown-unknown.dependencies]`
passes. An entry with neither is refused at load. A `cfg` makes no allowlist by itself, and its
`except` is about folders alone, since a crate is one. The finding has the subject `cfg(<name>)`, or `target.<triple>`,
which no package's name can be. A target key that Cargo refuses makes the `Cargo.toml` one that does not parse, by ADR 6, with a rule on `cfg` or without.

### 8. The two rules that look like a domain's

**The schema a statement addresses** (#360). `extract` turns a site into the names found in it, and the
rest of the entry judges those:

```yaml
"crates/modules/{module}/":
  members:
    - id: no-cross-schema-sql
      message: "`{name}` is not in the schema this module owns."
      subject: literals
      kinds: [code, doc, nameValue] # as the xtask reads them: not `#[error("Update failed")]`
      except: "crates/modules/**/*_test.rs"
      extract:
        when: { regex: '^\s*(?:SELECT|INSERT|UPDATE|DELETE|WITH)\s', flags: i }
        drop: [{ regex: "--.*$", flags: m }, { regex: '/\*[\s\S]*?\*/' }]
        find:
          regex: '\b(?:(?<reads>FROM|JOIN)|INSERT\s+INTO|UPDATE|DELETE\s+FROM)\s+(?:"?(?<schema>[a-z_][a-z0-9_]*)"?\s*\.\s*)?"?(?<table>[a-z_][a-z0-9_]*)"?(?<call>\s*\()?'
          flags: i
          unless: [reads, call]
          as: "{schema|lower}.{table|lower}"
        known:
          regex: '\b(?:WITH(?:\s+RECURSIVE)?|,)\s+(?<table>[a-z_][a-z0-9_]*)\s+AS\s*\('
          flags: i
          as: ".{table|lower}"
      allow:
        [
          "{module|schema}.*",
          "excluded.*",
          .unnest,
          .values,
          .generate_series,
          .jsonb_to_recordset,
          .set,
          .lateral,
        ]
      probe: { source: 'const Q: &str = "SELECT * FROM other.t";', name: other.t }
```

- **`extract` and `literals` need each other:** a name is short, and a text is not. `in` is the attribute that holds the
  string, so `in` beside `kinds: [code]` alone is refused.
- `when` picks the texts. `drop` cuts, in order. `find` gives the names, passing over a match in which every group of
  `unless` took part, here a function that is read from. A group that took no part is empty, so an unqualified table is
  `.t`. `known` is what the same text declares itself. Only `find` is required. The captures of the node are not filled
  into these expressions, and a match whose name is empty gives none.
- **A name is one finding a file, with or without an `id`.** `match`, `matchNot`, `allow`, `listedIn` and `probe` are about
  the name as it is. The subject is one line: a line end in it is `\n` and a `\` is `\\`, and one over 120 characters is cut
  and ends in a digest of the whole.
- **Beside an `extract`, `match`, `matchNot` and `allow` run in linear time too,** since a name may be a whole string. A
  `**` there takes a line end, and a class that the two syntaxes read apart is refused.

**A type is named where its kind is wired** (#359). `listedIn` is a demand in the place of `allow`:

```yaml
- id: messages-belong-to-a-group
  message: "`{name}` is in no group, so no bus routes it."
  files: "application/src/{side}/**"
  except: "crates/modules/**/*_test.rs"
  subject: implementations
  in: Message
  listedIn:
    {
      file: "crates/modules/{module}/application/src/{side}/mod.rs",
      subject: macroNames,
      in: "*_group",
    }
```

`file` is one path with its captures filled, through filters too, and no wildcard. A list that is absent or does not parse
lists nothing, and one that does not parse holds a campaign that reads it. A list under `cfg(test)` lists only for test
code. A type without a name is in no list. A list of `literals` is each whole string of the file, with no `extract`.
Refused at load: `listedIn` beside `allow`, and a `file` that no pack reads.

**Why neither is a `fn` module.** JavaScript could say both. It would put QuickJS, its time bounds and the
server's quarantine into the per-file pass, where only campaigns use them; `explain` could not say what
the rule holds; and `listedIn` would have to be handed a second file's facts. The price is two keys, which
name neither SQL nor messages. A third rule that fits neither is the time to reopen this.

**These regular expressions run in linear time.** `JsRegex` bounds nothing: its engine backtracks, and
`^(a+)+$` over 26 letters took it 1.4 s, about double for each letter more. It is given names and paths,
which are short, but `extract` and `content` read text of any length. So these two are compiled by the
`regex` crate, with a compiled size of 10 MiB at most. One search takes time linear in the text, and finding every match is quadratic at worst.
Look-around and back-references are refused at load, and so is a pattern that compiles past that size. The syntax is that crate's, and the schema says so; `flags` are `i`, `m` and `s`. The bin
links the crate already, through ast-grep, and the core comes to name it, pinned by the change that first
uses it. The patterns that `JsRegex` has
stay with it, as ADR 3 decides, and are not bounded by this
([#364](https://github.com/dataquail/goodbones/issues/364)).

**What proves `extract`:** #360 ran the port against the xtask's own code over the oracle's real tree. Each file judged as
by each of seven modules gave 770 names, the same in both.

### 9. The probe an entry gets when it states none

An entry must report its own probe, or the load fails. 0.4.0 builds a name from the first `match` and adds to
it, so that an exact name such as `match: unwrap` fails. From now on:

- **A name** is built on the first `match`, with the captures filled by what they have in the path of the probe,
  through the filter. Where the pattern does not select a name that goes on, the pattern itself gives the name, with
  `zz` for a wildcard (`zz_handler` for `*_handler`). `in` is made the same way. That admits what was refused and
  refuses nothing more. An entry with a `match` and a `convention` still states its own probe.
- **`kinds`, `items` and `visibility`** give their first word, `itemsNot` the first kind of item it does not list,
  and `count` one site too many or none. A `max` of one or more over a `match` that has no second name, as `useCart`, still needs a stated probe. A probe is not under `#[cfg(test)]`.
- **`symbols`** gives its first pattern, with `zzprobe` for a wildcard and a glob import for `\*`. `symbolsNot`
  gives `zzprobe`, or the namespace where a pattern lets that go. `exports.symbols` gives the first of its names and
  kinds that can report.
- **`requires`** gives the file without its siblings, and with `content` an empty one beside it. **`listedIn`** gives a
  name and no list. **`lines`** gives one line more than `max`. **`strict`** gives a file of no key, and `orphans` one
  that nothing imports. **`cargo.cfg`** gives a table with its first `forbid`, and one for a triple where
  it states `triples`.
- **`extract` has none, and must state a `probe`,** since no name can be made from a regular expression.
- What still does not report its probe is refused, and an entry can state one for any subject.

**A rule that could never report is refused at load too, with the form to write.** That is a word its language does not
have, a pair of words that cannot be (`items: [impl]` with a `visibility`, `declares: [interface]` with `kinds: [field]`),
keys that do not go together (`items` beside `kinds`, `declares`, `reexport` or `itemsNot`), an `except` that leaves
nothing of `files`, and a pattern that no name of any language it reaches can meet: `target-os` for a predicate,
`thread_local` for a macro call, or a pattern beside an `extract` that no name of its `as` can meet.

**Over calls that is asked of each pattern of `match`, whole:** whether any string it takes is a name that a call can
have, in any language that `resolve.scopes` names, whatever files are there. One with an open end is no exception, so `a-*`, `un wrap*` and `a/*` are refused
(#409). The entry loads if one of its patterns takes one. A pattern without a `*` at its end, in an entry without `kinds`, goes by less, as on 0.5.0: `vec!`, `*!` and `$?` are
refused also where no file of the run that the entry is about is of a language that has such a name. Of several patterns
the first tells which of the two it is. Nothing holds a call, so an `in` or a `declares` over calls is
refused too. Three things are not looked for, and such an entry loads:

- what `matchNot` and `allow` leave: `match: [a-*, go]` with `allow: go` can report nothing;
- what a capture holds, which counts as any text;
- a class with an escape, or with a character beyond ASCII, which counts as taking a letter.

`self`, `Self`, `super` and `crate` are names of calls. `Self(x)` is one, `self()` is where the type is a function, and a
macro may be handed `crate(x)`. An entry with its own `probe` is proved by that.

Over `members` without `kinds`, and over the exports, a pattern with an open end, as `a/*` over Rust, loads as on 0.4.0.

**An end state is held to the same.** It goes by the files of the sector that the rule selects, and by the rule's probe
where it selects none.

### 10. What `id` names

- **Without one, a rule keeps its generated name,** and every fingerprint with it. Giving an entry an `id`
  renames the rule, so its baseline entries go stale and come back under the new name.
- **An `id` holds no `/`.** Every generated name does, so the two cannot meet. The `name` of a rule under
  `graph` or the root `exports` is the user's and may hold none: an `id` equal to one is refused at load.
- **Entries may share an `id` only if they are one rule, and that is: only if they have one `message`,** to
  the byte. Otherwise the load fails and names both places. That is the collision of #298, refused where
  the user chooses the name. A fragment used at many nodes, or a rule in both `members` and `cargo.cfg`,
  shares its `id` freely.
- **One `id`, one file and one subject are one finding,** whichever entries made it. They have one
  fingerprint and one message, so nothing is lost. The kind stays in the fingerprint, so entries of two
  families never merge.
- **What the engine keys by rule name today, vacancy and slack among it, keys an entry by its place,** so
  that an entry that judges nothing is not hidden by another of its `id`.
- **A `layout` takes no `id`.** Its name is the folder's path and `/layout`. It has no index to shift, no
  other rule can have it unless #298 lets two nodes have one name, and it says where to look. The same
  goes for allowlists and cargo's checks. `name` takes one, because a convention is inherited by every
  folder below, each with a generated name.

### 11. Expectations that plant

A third list in `architecture.test.yaml` (#349). `imports` and `graph` are what they were.

```yaml
over: xtask/fixtures/workspace # a folder taken as the root; `.`, the default; or `nothing`. Also on one entry
roots: [crates, xtask] # what `check` would be given; `.`, the default. Also on one entry
plants:
  - name: an endpoint calls root ops
    plant:
      - {
          append: crates/modules/todos/interface/src/http/create_todo/endpoint.rs,
          text: "use todos_domain::todo::root_ops as _;\n",
        }
    refused: [root-ops-only-from-command-handlers, endpoints-reach-use-cases]
    allowed: [interface-encodes-in-utils]
  - name: a query handler's crate takes serde_json
    plant:
      - {
          replace: crates/modules/todos/application/Cargo.toml,
          text: "[dependencies]\n",
          with: "[dependencies]\nserde_json.workspace = true\n",
        }
    allowed: ["crates/modules/{module}/application/cargo"]
```

- **The operations are `write`, `append`, `replace` and `remove`.** `replace` wants its `text`
  exactly once. A dependency added, renamed or dropped and a dropped `[lints]` are a `replace`, and a new
  crate is two `write`s, so the core learns no word of Cargo.
  One that leaves the tree as it was is refused.
- **An `allowed` that holds means that the rule looked at what was planted and found nothing.** The points
  below follow from it.
- **`refused` lists rules that must each report something that the unplanted tree does not. `allowed` lists
  rules that must report nothing new.** One of the two is stated, and a name that no rule has is refused.
  What a rule reports is counted before findings are merged, so one more of a fingerprint that is there
  already, or in the baseline, is new.
- **`allowed` is `vacuous`, and fails, unless the rule has a say in what was planted:** it selects a planted
  file, or exempts one through `except`. Of the rules over the layout, only the one that would report the
  file does. A rule of cargo has a say in the members of the workspace alone, and a rule of its features in a
  planted manifest where it selects that package, or where the manifest names the crate the rule is about,
  read with what the rule captures from the crates it selects.
  Without a plant, the rule must select something, and the slack of the workspace always does. All of the
  oracle's own `Allows` cases pass this wording, read one by one.
- **`allowed` fails where a planted import resolves to nothing,** whatever `resolve.unresolved` or the rule
  that covers the file says: no rule was asked about it. One that `ignoreUnresolved` names holds, with a
  note, since a virtual module has no file to plant.
- **An entry that passes says what it did not prove:** a planted file that is not walked, an import that
  `ignoreUnresolved` names, or a planted macro body that is not read whole. The xtask reads no path in
  such a body. #372 reads those that are sure, and the entry still says so, since the rest is not read.
- An empty folder cannot be planted, since it is never a finding. The xtask's probes for `module-root`,
  `module-crate` and `snake-case` plant one, and here they plant a file in it.
- A planted file that does not parse fails its expectation. A failure prints the planted files' `limits`,
  which is where an import that was not read shows.
- It is the pass `check` makes, cargo included, over a layer in memory on the `FileSystem` port. Nothing is
  written. `check` over the same files on the disk is the measure: links are followed as there, and a root is
  what `check` would be given. One entry that cannot be judged fails alone.
- **Campaigns are the exception.** One compares a tree with a ledger and not with a rule, and its own probes
  prove its detectors. An expectation that names a campaign is refused, and not passed.

**The budget: all of omni-template's cases within 60 s on a CI runner with 4 cores.** It rests on whole
passes and not on reuse inside one:

- the cases are shared out over threads, each with its own lowered policy, since that is `Rc` all through;
- each unplanted tree is judged once for each `over`;
- the musl build allocates with `mimalloc`.

While #349 was planned, 221 passes, 42 of them repeats, took 6.6 s so on 4 threads in an arm64 container,
and 110 s with musl's own allocator. A GitHub runner is not measured yet, and the PR of #349 does that. **Facts are
not kept from one case to the next by the hash of a text:** for Rust that is unsafe, for the reason in
section 2.

### 12. What can fail a repository that passes on 0.4.0

All else here is opt-in. #362 gathers these as the upgrade notes of 0.5.0, after a run over the
maintainer's own repositories.

| Change                                                                                                                                                                                                                                                                                                                                                              | On 0.4.0                                                                                                                                                                     | What to do                                                                                                                                                                                                                                              |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| #338: `check` fails on a file that a node's own `imports`, `members` or `surface` selects and no pack reads, also one that was left out of the scopes because it does not parse                                                                                                                                                                                     | the rule judged nothing there, and the run passed, though `goodbones test` refused such a file                                                                               | cover the file with a scope of its language, which cannot lose anything; or exempt the file at the node, as the docs of `check` describe, with what each form can lose                                                                                  |
| #304: a convention or regex on a file key is judged, on the names that vary in the key, and in place of the folder's                                                                                                                                                                                                                                                | it judged nothing, and the folder's judged the file                                                                                                                          | rename the file, or write `name: off`. A file that only the folder's refused passes                                                                                                                                                                     |
| #304: a `name` that judges nothing, or that nothing proves, is refused at load: in any form but `off`, `like` too, on a key that names one exact file; on a file key that no name can be found to break; on a folder where every file tried belongs to a key with a `name` of its own, or where a `*` states one and no folder lies beneath to inherit the folder's | it loaded. Beside such a `*` the folder's was the one judged                                                                                                                 | drop the `name` of an exact file, or write `off`; keep one of the two; or narrow the key                                                                                                                                                                |
| #365: an `endState` is refused for what `tree` is refused for                                                                                                                                                                                                                                                                                                       | it loaded, judged nothing, and could report the campaign complete                                                                                                            | mend it as the error says                                                                                                                                                                                                                               |
| #365: the root of a campaign's sector is a real path, so a sector whose folder is written like a glob, as `src/[slug]/` with `src/*/` as the perimeter, is judged by its `endState`                                                                                                                                                                                 | it was read as a character class, so no rule of the end state held its files and nothing said so. `src/{id}/` was read as a capture, and could be a holdout for its own name | mend the holdouts that appear, or `objectives concede` them. The one of `src/{id}/` for its own name goes, and `objectives clear` takes it out of the ledger                                                                                            |
| #365: a tree key that ends in `/**` takes no capture number, so a `name` on it or beneath it, and a `{capture}` in a pattern beneath it, is judged on the right segment. With `name: snake_case` on `p/**` under `src/`, `src/p/Bad.rs` is refused                                                                                                                  | it was judged on the wrong segment, and passed; some patterns with a capture were refused at load                                                                            | rename the file, or write `name: off`; for a pattern with a capture, mend what it finds                                                                                                                                                                 |
| #197: a literal key hides no longer a key with a `{capture}` that it is a leading part of, as written, as `crates/` did `crates/modules/{module}/`. A key of wildcards alone, as `crates/**/`, stays hidden                                                                                                                                                         | most such manifests were refused at load, and the rest left the captured node silent                                                                                         | read what the captured node says. A file that only a closed literal refused passes where the captured key admits it. Where a captured key takes every folder beneath a closed literal, the load fails and names it: open the literal, or narrow the key |
| #226: the probe of a root `exports` rule is proved in the guarded module's language, at `packages/zzprobe/` first where that is it, or at `probe.from`. A `kinds` that this language cannot produce is refused at load                                                                                                                                              | it was proved by the wrong pack                                                                                                                                              | state `probe.from`; drop the kind                                                                                                                                                                                                                       |
| #227: the pattern and the guard of a `matches!` are read where its arguments are not comma-separated expressions. The paths in them are edges, and the calls and macros in them are sites                                                                                                                                                                           | all three were a limit, so no rule judged them                                                                                                                               | allow it, or mend it                                                                                                                                                                                                                                    |
| #355: `*Live` in `exports.symbols` is a glob                                                                                                                                                                                                                                                                                                                        | it loaded and matched no import                                                                                                                                              | mend what it finds, or drop it                                                                                                                                                                                                                          |
| #355: a name in `exports.symbols` that can never report is refused at load: with a `::`, a `\*`, a stray brace or a class that no name can meet, and a bare `*` where `kinds` has no `namespace`                                                                                                                                                                    | it loaded and matched nothing                                                                                                                                                | write the name, or the path in the `symbols` of an `imports.deny`                                                                                                                                                                                       |
| #355: a path through the file's own `use`s is an import. After `use crate::a;`, `super::a::b::C` in an inline module is one of `a/b.rs`. A module and a `use` of one name are two names                                                                                                                                                                             | the first was not read, and the second was taken for the `use`                                                                                                               | allow it, or mend it                                                                                                                                                                                                                                    |
| #355: the Rust pack knows the public modules of `std`, so `time::Instant::now()` after `use std::time;` is an import of `std` in a crate that depends on `time` too                                                                                                                                                                                                 | it was a limit, or an import of `time`                                                                                                                                       | drop the allowance of `time` where `limits.conformance.slack` goes up                                                                                                                                                                                   |
| #353: `true` and `false` in a `cfg` are predicates. What `cfg_attr(true, ..)` applies is read, its paths as edges, and an item under `cfg(any(test, false))` or `cfg(all(test, true))` is test code                                                                                                                                                                 | the `cfg_attr` was a limit, and the item was judged                                                                                                                          | allow the import, or mend it; write the baseline again where a finding goes                                                                                                                                                                             |
| #354: a target key that Cargo refuses, as `[target.'cfg(unix windows)']`, makes the `Cargo.toml` a file that does not parse, so `check` fails                                                                                                                                                                                                                       | it passed                                                                                                                                                                    | mend the key                                                                                                                                                                                                                                            |
| #352: an end state whose `kinds` or `declares` the language of its files does not have is refused                                                                                                                                                                                                                                                                   | it could never report, so the phase read as complete                                                                                                                         | drop the word, or state the entry over files of a language that has it; then read the sectors of that phase again                                                                                                                                       |
| #356: `campaigns status --changed` counts a rename under both names, as deleted and as touched                                                                                                                                                                                                                                                                      | it counted none for a rename alone, and the new name for one with an edit                                                                                                    | a diff that moves a holdout to where it is new exits 1, as `check` does: mend it, or `objectives concede` it                                                                                                                                            |
| #351: a `{name}` in `match`, `matchNot`, `allow` and `in` of `members` and `surface`, and in `convention.regex`, is a capture                                                                                                                                                                                                                                       | it stood for itself or for a group nothing filled, and matched nothing: `match: ["zz*", "{m}_x"]` begins to report `todo_x`                                                  | mend what it finds                                                                                                                                                                                                                                      |
| #350: a string of `requires` or `requiresNot` that names a capture its path declares is filled with it. Below `src/{module}/`, `requiresNot: ["{module}.ts"]` exempts `src/a/a.ts`, and `requires: ["{module}.txt"]` asks for `src/a/a.txt`                                                                                                                         | the braces were text: `src/a/a.ts` was reported, and the file asked for was `src/a/{module}.txt`                                                                             | write the baseline again, since the fingerprint of the second moves; drop the `requiresNot` if the file is to be reported                                                                                                                               |
| #350, #351: a `{name}` that no path declares is refused at load in a string of `requires` and in `convention.regex`, as it was in every other pattern                                                                                                                                                                                                               | it was read as text there                                                                                                                                                    | declare it, or write the name                                                                                                                                                                                                                           |
| #351: a brace that is no `{capture}` is refused at load in every glob, and in `convention.regex` where a name follows it                                                                                                                                                                                                                                            | it was text: `{a\|b}`, `{a,b}` and `{module_name}` matched nothing, and a folder really named so, as `src/routes/{-$locale}/`, did match                                     | write a list of patterns, or the capture's name. For a real brace write the class, `src/routes/[{]-$locale[}]/`, which the refusal gives ready to paste, and in a `regex` write `\{`                                                                    |
| #351: `importedBy.matchNot` takes captures                                                                                                                                                                                                                                                                                                                          | `{m}.ts` let nothing through                                                                                                                                                 | nothing: it only removes findings                                                                                                                                                                                                                       |
| #351: a `$1` in `imports.allow` is text                                                                                                                                                                                                                                                                                                                             | it was read as the first capture                                                                                                                                             | write the `{capture}`                                                                                                                                                                                                                                   |
| #351: `count: { max: n }` with an n of one or more over `kinds: [default]` alone is refused at load. With a `min` it loads                                                                                                                                                                                                                                          | it loaded and could never report, since a file has one default export at most                                                                                                | write `max: 0` to allow none, or `min: 1` to ask for one                                                                                                                                                                                                |
| #351: `goodbones infer` writes a folder's name as a glob that selects that folder                                                                                                                                                                                                                                                                                   | it wrote `[slug]` as a class, which took other names and not its own                                                                                                         | correct such a key in a manifest that `infer` wrote                                                                                                                                                                                                     |
| #350: a string in `requires` on a folder key is refused at load                                                                                                                                                                                                                                                                                                     | it loaded and judged nothing                                                                                                                                                 | write an entry with `files` and `paths`, or put it on the file key                                                                                                                                                                                      |
| #350: `requiresNot` with no string in `requires` is refused at load                                                                                                                                                                                                                                                                                                 | it loaded and exempted nothing                                                                                                                                               | remove it, or say `except` in the entry                                                                                                                                                                                                                 |
| #371, #351: a pattern over paths takes the path, what is beneath it, and a file of that name with any extension, in every key of section 1 and so in `except`                                                                                                                                                                                                       | it took every path that began with it: `foo/**` held `foobar/`, `a.ts` held `a.tsx`, and `except: src/gen/**` left out `src/generated.ts`                                    | write `foo*` for the old meaning, and `*.ts*` for that of `*.ts`; write `foo/` for the folder without `foo.rs`. Read below in which order                                                                                                               |
| #371: the match of a campaign's `perimeter: { glob }` stops where a name does, at a folder's end or an extension                                                                                                                                                                                                                                                    | `src/billing` took `src/billing-legacy/` into its sector                                                                                                                     | write `src/billing*`; or keep the two sectors, in the order below                                                                                                                                                                                       |
| #371: an alias for the root is about the paths that begin there                                                                                                                                                                                                                                                                                                     | `~/lib/**` was `/lib/**`, about no file                                                                                                                                      | mend what the rules written so begin to find                                                                                                                                                                                                            |
| #371: a key `within`, `from` or `to` of `graph` that selects no file is vacant                                                                                                                                                                                                                                                                                      | nothing said so                                                                                                                                                              | correct the pattern, or raise `limits.conformance.vacant`                                                                                                                                                                                               |

**#371 makes findings stop, and nothing says so.** So the upgrade has an order:

1. On the old version, have `check` pass, with the ledgers cleared.
2. Compare what `check --json` gives on the old and on the new version: the violations, and the sectors of the
   campaigns with their number of files.
3. Read the difference, and only then run `objectives clear` or `baseline`, with every root that `check` has: they
   drop the entries of a root that is left out ([#379](https://github.com/dataquail/goodbones/issues/379)).

- **A baseline's entries that went are stale,** and `check` fails on them as if the code were fixed. A cycle has its
  members as its fingerprint, so one that lost some is stale and comes back as new.
- **A sector that parts moves its hits.** `clear` takes them where the ledger does not have the new name yet. Where it
  does, they are growth, which `clear` does not settle, and so are the hits of a file that `scope`, `legacy`, `shared`
  or `oneHost` lost. Write the `*`, or `objectives concede` them.
- **Some findings begin,** since `allow`, `matchNot`, `except`, `entry`, `via` and `oneHost` let `foobar/` through too.
- **No comparison shows a rule that held `foobar/` and had nothing to report.** Look for names that begin with one
  that a pattern names.

**These load, and 0.4.0 refused them:** a `match` of whole names or with a leading `*` without a `probe` (#351), where
a stated one still counts; a key that is part capture in a closed folder, and `requires` on a key with a character
class (#350).

**Only a key with a `{capture}` is lifted out of the hiding (#197).** A key of wildcards alone, as `crates/**/`, stays
hidden, and a literal that is one value of the capture still takes its files, so that a carve-out such as
`crates/app/` beside `crates/{c}/src/` keeps working. Where two keys then hold one folder their layouts add up,
so a file that only the literal's refused can pass: `src/foo/x.ts` does with `src/{m}/` open beside a closed
`src/`. None of the engine's 203 cases recorded before #365 changes.

**What no pack reads (#338) is any of three:** a file no scope covers; one whose covering scope belongs to a
pack that does not read its ending; and one of an ending that some pack of the bin reads and none of the
manifest's does, which today is not even walked. A `.rs` file under a lone TypeScript scope of `files: ""`
is the last: 0.4.0 passes it without counting it. `check` names the folder and the node, and `--json` has them
in `unread`. It is no violation, so no baseline takes it. A file that `unparsed` names already is not named
twice. Root `deny` and `exports` select every file and do not count, and neither do `importedBy`, a layout and
a rule of `graph`. An emitted ending that `.gitignore` names is left out, as in ADR 5.

**Files of a language the manifest never reaches are looked for in a walk that leaves out all that git ignores,**
and not only the emitted endings. ADR 5 judges an ignored source file because it always was judged, and that
does not hold for a pack the manifest does not reach. A generated file would make a built checkout fail
where CI passes.

**While a file is unread, the baseline treats it as an unparsed one:** none of its entries is stale, and
`goodbones baseline` refuses to write, since what was not read is not known to be fixed. Campaigns are not
held, as ADR 6 has it for a file that the scopes leave out.

### What can fail a repository that passes on 0.5.0

| Change                                                                                                                                                                                                                                                                              | On 0.5.0                                                                                                                                                               | What to do                                                                                                                                                                                                  |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| #377: the path of an attribute on a `use`, an `extern crate` or a `macro_rules!` is an import, and so is each path that a `derive` or a `cfg_attr` there names. `#[other::a] use std::fmt;` is one of `other`                                                                       | only the name of the attribute was read, and no rule over imports saw the path                                                                                         | allow it, which for a published crate, as `rustversion`, is its name in `external`; or mend it. What is no finding of a rule, as a campaign whose probe holds one and no longer loads, is below             |
| #372: in the arguments of a macro that are no comma-separated expressions, a path that starts with `crate`, `self`, `super` or the name of a crate is an import, and so is a `use`. In a `macro_rules!`, one that starts with `$crate` is. `m! { x => other::a }` is one of `other` | the body was a limit in `facts`, and no rule over imports saw its paths                                                                                                | allow it, by its name in `external` for a published crate; or mend it. A cycle that a `$crate` closes, and what is no finding of a rule, as a campaign whose probe holds one and no longer loads, are below |
| #409: an entry over `calls` that can never report is refused at load: with a `match` of which no pattern takes a name that a call can have in any language of the manifest, as `a-*`, or with an `in` or a `declares`                                                               | it loaded and reported nothing                                                                                                                                         | write the name that the call goes by, as `unwrap*` for `Option::unwrap*`; leave `in` and `declares` out                                                                                                     |
| #417: the function `alloc` of `std` and `alloc` leaves the crate its name. `use alloc::alloc::{alloc, dealloc};` is `alloc::alloc::dealloc`                                                                                                                                         | the second leaf was read as `alloc::alloc::alloc::dealloc`, so a rule over `symbols` missed it. After `use std::alloc::alloc;`, a path into `alloc` was one into `std` | mend it, or allow `alloc` beside `std`. A finding on the wrong path stops, and its baseline entry is stale                                                                                                  |
| #411: the path of an attribute is looked up without the generic parameters in scope, and past its own item, where nothing else in scope can give the name. `#[other::a] mod other {}` and `#[other::a] fn f<other>() {}` name the crate `other`                                     | it was no import there. On `mod other;` it was one of that module's file                                                                                               | allow it, or mend it. Write the baseline again where a finding on that file goes, as below                                                                                                                  |
| #415: in the body of a `quote!`, a `quote_spanned!`, a `parse_quote!`, a `parse_quote_spanned!` or a `stringify!` no path, no call, no value and no member is read, also where it parses as expressions. `quote!(other::a())` is only a call of `quote!`                            | a body that parses as expressions was read as code of the file                                                                                                         | write the baseline again and run `goodbones objectives clear` where a finding stops. New findings, and a campaign that grows or no longer loads, are below                                                  |
| #418: a `mod x;` in the arguments of a macro that is called among the items is an import of its file, and paths go through the module. `cfg_if! { if #[cfg(unix)] { mod x; } }` declares `x.rs`                                                                                     | the file was an orphan, a path through the module was one of the crate's root or a lost import, and what the file declares was reached by nothing                      | allow it, or mend it. A cycle with the parent, a `#[path]`, and a file that does not parse and fails `check` for the first time are below                                                                   |
| #414: in the arguments of a macro that are no expressions, a path that starts at a name which a `use` or an `extern crate` binds is an import, as in ordinary code. After `use std::time;`, `time::SystemTime::now()` in a `tokio::select!` is `std` with `time::SystemTime::now`   | the `use` alone was an import, so a rule over `symbols`, or over a file below the one that the `use` names, missed the path                                            | allow it, or mend it. What is no finding of a rule is as for #372, below                                                                                                                                    |
| #407: in the arguments of a macro that are no expressions, `.name(`, `a::name(` and `name!` are calls, of kind `method`, `path` and `macro`. The `v.unwrap()` of `tokio::select! { v = rx.recv() => { v.unwrap(); } }` is a call of `unwrap`                                        | the body was a limit in `facts`, and no rule over calls saw what is in it                                                                                              | mend it, or carry it in the baseline. What is no finding of a rule, as a campaign that grows or no longer loads, is below                                                                                   |

**Why #377 changes what an existing manifest finds.** [ADR 3](0003-a-rust-engine.md) says that a path in an
attribute is an edge, and names no kind of item where it is none. On every other item it was one. So the same
attribute was refused on a `fn` and passed on the `use` beside it, and nothing said so: a rule that was silently
weaker than it reads. No key asks for the old reading, since nobody would write it.

- **Every rule over imports can report it:** `imports` with its `deny`, `importedBy`, `exports`, and `cycles` and
  `reach` of `graph`.
- **It can be an unresolved import,** which no rule reports and `check` fails on: where the path goes through a module
  that another crate declares with `#[path]`. Name its specifier in `ignoreUnresolved`.
- **An entry of the baseline can be stale,** and `check` fails on it until `goodbones baseline` writes the file again.
  A finding of `orphans` stops where the attribute is the one import of a file. A cycle that grows by the attribute is
  another finding, since its members are its fingerprint: the old entry is stale, and the new one is to be mended
  or carried.
- **A campaign with an `imports` term can gain a holdout, and under a `not` lose one.** `check` fails on the stale
  entry of the ledger, which `goodbones objectives clear` takes out.
- **A campaign can be refused at load, with `ConfigInvalid`,** since its `probes` are judged each time from their
  `source`. Under an `imports` term, a probe of `ignores` that holds such a path, as `#[serde::a] use std::fmt;` with
  `edges` that resolve it to what the term asks for, now fires. Under a `not`, one of `fires` no longer does. Move the
  probe to the other list, in the change that takes the new version, since 0.5.0 refuses it there. Or take the path
  out of its `source`, which loads in both. `fires` needs one probe at least.
- **An expectation of `architecture.test.yaml` can fail.** An `allowed` does on the new import, or on a path that names no crate,
  since such an import reaches no rule. `check` lists the second as a limit and does not fail on it. A `refused` does
  where the attribute imports the planted file that `orphans` was to report.
- **An unused allowance can become a used one.** That lowers `limits.conformance.slack`. Where several nodes share
  the allowance by `use`, it can raise `concentration`.
- **Nothing changes** for an attribute of the compiler or of a tool, as `#[allow(..)]` and `#[rustfmt::skip]`, for one
  without a `::`, and for what is under `#[cfg(test)]` or in a `cfg_attr(test, ..)`. The sites of `members` are the same.

**Why #411 changes what an existing manifest finds.** ADR 3 says that a path in an attribute is an edge. rustc looks
it up among the items and the crates, and never among the generic parameters. It runs the macro before the item is
there, so the name that the item binds does not stand for the crate's. goodbones read both names, and a rule over
`other` was silent. No key asks for the old reading, since nobody would write it.

- **The path is the crate's only where nothing else can give the name:** no other item in scope, also under another
  `cfg`; no glob `use` in scope, whatever it is over; and no `extern crate … as` of the crate root. The crate is no
  optional dependency, which a build may not have, and not `alloc`. rustc then reads the crate, or refuses the code as
  ambiguous (E0659) or as unknown.
- **In every other case it is read as any other path,** with the generic parameters in scope. What else has the name may
  be what is meant, and a pack that looked past it lost imports that it had right. So some are still missed, with no
  limit ([#434](https://github.com/dataquail/goodbones/issues/434)): one item of the name is enough, as
  `#[cfg(any())] mod other {}` beside `#[other::a] struct S;`.
- **One form is read as the crate and is not of it,** in #434 too. `other` is a dependency of a `[target.…]` table that is
  not in the build, a macro writes a `mod other` that leads to another crate, and the attribute deletes an item of that
  name: `k!(); #[other::wipe] use plain as other;`. rustc runs `plain::wipe`. The index does not keep which
  dependencies are of a target. An optional one is left out for this reason.
- **The attribute on what is in the item** is read as any other path too. rustc reads the crate for `#[other::a]` in
  `#[other::rename] trait other { #[other::a] fn f(); }`, and goodbones the trait.
- **A rule can report what it did not,** and all that is said of #377 above can happen: to a baseline, a ledger, a probe
  of a campaign, an expectation and `limits`. It changes no import in 36,714 files of crates.io sources.
- **What follows the item sees the name.** After `#[other::wipe] mod other {}`, `use other::a;` is read as one of the
  module, since only the macro knows that it deletes it. `facts` has the macro as a limit.
- **The path of a macro call is not read so:** `fn f<other>() { other::m!(); }` gives no edge
  ([#430](https://github.com/dataquail/goodbones/issues/430)).

**Why #372 changes what an existing manifest finds.** The same path was refused in a `vec![other::a()]` and
passed in a `vec![other::a(); 3]`: the macro takes both, and only the first parses as a list of expressions.
The body of a `tokio::select!` was a place where a rule over imports did not hold. The pack said so in
`facts`, which `check` does not show. No key asks for the old reading, since nobody would write it.

**Only what is sure is read,** since the meaning of such tokens is the macro's.

- **A path counts by its start:** `crate`, `self`, `super`, a crate that the target can name, or a name that a `use`
  binds (#414, below), and two segments or more. A `use` and an `extern crate` count whole, by the same start. A name
  that an item of the body declares does not count anywhere in the same module of the body, nor does a crate's that a
  glob beside it may bring in, or that stands beside more than 32 globs. What only a test declares takes no name.
- **A path counts as far as it is written out.** `other::{a, b}`, `other::a::$x` and `use other::{a, b}` without its
  `;` are of `other` whatever follows, and so is each whole leaf of a `use` beside a `$x`. In this crate the end may
  matter: `crate::$x` is read only where no module below the part that is written has a file of its own, since `$x`
  may name that module.
- **What is in doubt is no edge and no lost import.** A path that names nothing the pack knows is left to the
  limit of the body, so an `allowed` does not fail on it.
- **A path is read whether or not it names something.** `crate::gone` is one of the crate's root, as in
  ordinary code.
- **In a `macro_rules!` only `$crate` is sure.** Any other path is resolved where the macro is called. The
  patterns are not read, and neither is a `$$crate`.
- **The `quote!` family and `stringify!` are not read,** whose tokens are code for elsewhere, or text. #415 is below.
- **What is under `#[cfg(test)]` in the body is not read,** and neither is the arm of a `cfg_select!` or a
  `cfg_if!` that asks for a test. The attribute is on what it would be on in code: an item, a statement, or one
  element of a list, with the other attributes of that. An item whose braces open with a `#![cfg(test)]` is test code
  whole.
- **The parser says where that ends.** It is given the next tokens, 256 at most, with every group emptied, since what
  is in a group says nothing about where the code around it ends. So it costs the same for each attribute, and
  no depth of nesting reaches the parser. In a `macro_rules!` something of the same kind stands for each `$x`.
- **Where the parser can read none of it,** as in a syntax of the macro's own, the end is told by the shape of the
  tokens: a `;`, a `,` outside a `<…>`, or closing braces. Where that leaves two ends, the later one is taken. Too
  late leaves a path unread that is no test code, and too early refuses code that is, and what is in doubt is no edge.
  The limit says so.
- **A `,` in the `<…>` of a type is no end,** also where the parser takes the type for two comparisons, since the type
  is cut or a syntax of the macro's own follows it: `a: Map<K, V> = x(),`. They are two values where a value follows
  the `>`, and where a field or an arm is before the `,`, another one is after it. So `a = Map<K, V> b,` ends at its first `,`, since
  its tokens are those of two values in Rust. A `<…>` of more than 1,024 tokens is not looked through.
- **After a field, a `name:` right after the `,` is the next one.** After an attribute or a name alone, as in
  `#[cfg(test)] a: x < y, b, #[c] d: other::a() > z`, it is only where the parser takes all that follows for fields and
  no name and no operator such as `?` stands right before the `>`. `#[cfg(test)] get: get<K, V, Q: other::Borrow>(&self), len: len(&self)`
  has a name there, so it is one row.
- **Test code can still be refused** where the `<…>` of a syntax of the macro's own has a bound
  ([#441](https://github.com/dataquail/goodbones/issues/441)). `a: A<K, Q: other::T> b` has the tokens of two fields of a
  literal, and is read as them. Further on the parser is asked whether all that follows is fields, and it can take a bound
  for one too, as in `a: A<K, V, F: Fn(other::T)> b, c: u8`. A row can also end at braces in its type
  ([#438](https://github.com/dataquail/goodbones/issues/438)), as in `a: n! { x } other::T`, since in `m! { a } b();` they end
  a statement.
- **Code can be left unread after a comparison with `<`,** where a later element compares with `>`. In ordinary code it is
  read. What follows the `>` can follow a type too, as in `#[cfg(test)] a < b, other::a() > ::d::E`, or what stands before it
  can end a bound, as in `b, c: other::N > d`. So it is where the parser cannot take all that follows, or gets more than its
  256 tokens. Each form of both is on the page of the language, under "Paths in the arguments of a macro".
- **`f(a < b, c > ::d::E)` is read as two values,** so `::d::E` is an import. `A<B, C>::d::E` as a type has the same
  tokens, but there `d` would have to be an associated type with the name of a crate. After a `#[cfg(test)]` the same
  tokens are one type, `A<B, C>::D`, since that is what a field may be of.
- **A body is read as the same code would be.** A test holds the reader of tokens to the parser's, over items,
  statements and lists with and without a `#[cfg(test)]`.
- **The calls in such a body** are for #407, below. The `sites` of other subjects that `members`
  judges are the same, but for two rare shapes that 0.5.0 misread. An attribute in the pattern of a `macro_rules! $name` inside
  another macro is no site of `attributes`. A `mod x;` in an arm of a `cfg_select!` without braces is no site of
  `modules` where the arm asks for a test. A finding there stops, and its baseline entry is stale.
- **The reader does not recurse,** and what it does grows with the number of tokens, however deep they nest and
  however many globs there are. The parser before it does recurse: a file nested 20,000 deep overflows the stack of
  the bin there, as on 0.5.0, and one nested 8,000 deep is read.

**What it cannot tell:** a `$crate::$x` is not read where `$x` may be a module with a file, nor is a `::other::a`
right after a word that is no keyword, which reads as one path with it. Nor is a path right after a `#` or a single
`.`, nor what is in more than 64 `mod`s of one body, each in the other. A generic parameter with a crate's name
([#449](https://github.com/dataquail/goodbones/issues/449)), `x::y` in a syntax of the macro's own, where `x` is a
dependency or a name that a `use` binds, and a macro that quotes under another name are read as imports.

**What can fail by it** is each thing listed for #377 above: a finding of any rule over imports, an unresolved
import, a stale entry of a baseline or of a campaign's ledger, a new holdout, a campaign refused for its probe, as
one with `m! { x => serde::a }` in `ignores`, an `allowed` or a `refused`, and the slack. Two differ:

- **A `$crate::helper!` can close a cycle with `lib.rs`.** A macro under `#[macro_export]` is at the root of
  its crate, so the path is an import of `lib.rs`, which declares the module that says it. A
  `crate::helper!()` in ordinary code did so already. Leave the root out of the rule by
  `withinNot: "crates/*/src/lib.rs"`, or carry the finding in the baseline.
- **An `allowed` fails on the new import only,** and not on a path that names no crate, which is no lost
  import here.

**Why #409 refuses what loaded.** Such an entry reads as a rule and holds nothing, whatever a file of any language in the manifest says. An exact name that
no call has, as `a-b`, was refused already, and the same name with a `*` behind it, or beside `kinds`, was not. So nothing
that was found before is lost.

- **Only the load can fail,** with `ConfigInvalid`, and every command that reads the manifest fails with it. No finding
  comes or goes, so a baseline and a ledger stay as they are.
- **An end state is held to it,** since it would read as complete. A `members` term of a campaign is not: its `fires` shows
  that it can.
- **`campaigns status --changed --base` reads the manifest of the base,** and fails while that holds such an entry. Mend it in
  a change before the one that takes the new version. What to write instead loads on 0.5.0 too.
- **Taking an entry out renames those after it,** in the baseline and in expectations, unless they have an `id`. Write
  another pattern in its place, or give them one.
- **It goes by the languages of the manifest,** and not by the files of a run, a sector or a root, but for the one pattern
  of section 9 that went by them on 0.5.0 already.
- **Some entries load that 0.5.0 refused:** one whose first pattern no call meets and whose second one does, and a name with a
  combining mark.

**Why #417 changes what an existing manifest finds.** A rule with `symbols: ["alloc::dealloc"]` refused
`use alloc::alloc::dealloc;` and passed `use alloc::alloc::{alloc, dealloc};`, which rustc reads as the same import. The
path was wrong, and no limit said so. No key asks for the old reading.

[ADR 3](0003-a-rust-engine.md) passes over a name that is known to be a function, a const, a static or a macro, as
rustc does, since none can start a longer path. Where that is not known, it reads the crate if both readings are of
one crate. It left `alloc` out of that, which is a crate only after an `extern crate`. So the function `alloc` was
read as a module. This amends its rule 2: `alloc::alloc::alloc` and `std::alloc::alloc` are known to be functions. They
are all that `std`, `core` and `alloc` have by the name of one of the three and that is no module. So a path of two
segments or more that begins with the name is one of the crate: in the same `use`, in another, and in the code.

**`use alloc as a;` beside the function takes the crate too,** so `a::vec::Vec` is `alloc::vec::Vec`. The `use` itself is
read as one of the function alone.

**A name that is known to be a type or a module stays in the way,** in the same `use` too, since it does in rustc.
`use alloc::{alloc, dealloc};` compiles in edition 2018 and later, and is `alloc::alloc::dealloc`. To read each leaf
from the crate would have let it pass.

**The table of modules does not answer more.** What it lacks may be a type, which a path of two segments can go
through, or a module of a later Rust.

**What it cannot tell** stays as it was, and no limit of `facts` names it:

- a name of unknown kind, as one that a foreign crate has, or another item that a `use` renames to `alloc`. After
  `use foo::x::alloc;`, `alloc::vec::Vec` is read as one of `foo`. The same `use` is no exception: in
  `use alloc::{format as alloc, vec};` the second leaf is read as `alloc::format::vec`, since
  `use {std::cmp::Ordering, Ordering::Less};` compiles and goes through its first leaf
  ([#431](https://github.com/dataquail/goodbones/issues/431));
- edition 2015, where every `use` starts at the crate root, so that a module is in no way
  ([#423](https://github.com/dataquail/goodbones/issues/423)).

**What can fail by it** is each thing listed for #377 above, by `symbols` above all. Four things are its own:

- **A finding on the path as 0.5.0 read it stops,** and leaves a stale entry of a baseline or a ledger.
- **An allowlist with `std` and without `alloc`** refuses what was read as a path of `std`.
- **A probe changes sides** with `use std::alloc::alloc; use alloc::vec::Vec;` in `ignores` under a term over `alloc`.
- **`limits` does not move** by a crate that the compiler ships, whose allowance is no slack.

**Why #415 changes what an existing manifest finds.** `quote! { other::a(); }` was a limit, and `quote!(other::a())` an
import and a call of the file that writes it. The tokens are the same, and the code runs where the macro is
expanded, in another crate. So a rule over a proc-macro crate refused code that is not its own, and only where it happened to be
a list of expressions. No key asks for the old reading.

- **The body is never parsed,** so the same tokens say the same whether or not they parse. The macro is a call, as
  before.
- **Words are still read,** from the tokens: `unsafe`, attributes, the predicates of a `cfg`, `mod`s and strings. What
  a proc macro emits is what a rule such as `no-unsafe-code` is there for, and no file has it in another form.
- **A word can change its side of a `#[cfg(test)]`,** as it stood already in a body that is not parsed.
  - No attribute is test code by it. The `allow` of `quote!(#[cfg(test)] #[allow(x)] { 1 })` was for a rule with
    `tests: true`, and is now for each.
  - A `mod` is, by a `#[cfg(test)]` before it with no `;` and no `{ … }` between, or around it. That is not always what
    the attribute is on. In `quote!(#[cfg(test)] g(), { mod b {} })` the `mod` is test code now, and a finding on it
    stops. In `quote!({ #[cfg(test)] if a { } else { mod b {} } })` it is no longer, and can be a finding
    ([#436](https://github.com/dataquail/goodbones/issues/436)).
- **The macro goes by the last segment of its path,** as it did where the body did not parse: the pack cannot follow
  a `use` to a foreign macro. So a `quote!` or a `stringify!` of the user's own is not read either.
- **`facts` has a limit for each such body** that is not empty.

**What it cannot tell:** the span before the `=>` of a `quote_spanned!` is code of the file, and is not read, as on 0.5.0
([#433](https://github.com/dataquail/goodbones/issues/433)). To read it would add findings, and this only takes
code away that is not the file's. A `quote!` that a `use` renames is read as any macro.

**What can fail by it:**

- **A finding that stops** leaves a stale entry of a baseline or of a campaign's ledger.
- **A new finding:** of `orphans` for a file that only such a path imported; of `cycles`, where a cycle gets smaller and so
  has other members; of `members` with `listedIn`, where the list wrote the name in such a body; and of `attributes` and
  `modules`, as above.
- **A campaign can grow,** where it wants what is quoted: under a `not`, with `holdout: sector`, or as a scalar that goes
  up. `goodbones objectives clear` records no rise. `goodbones objectives concede` does, or the code goes outside the macro.
- **A campaign is refused at load** where a probe of `fires` holds such a body alone, or under a `not` one of `ignores`, and
  so is the `probe` of a rule. The code without the `quote!` loads in both versions.
- **An allowance that nothing else used** raises `limits.conformance.slack`. Take it out. `concentration` can move too.
- **A `refused` of `architecture.test.yaml`** fails on such a plant, and an `allowed` where the plant makes one of the new
  findings. An `allowed` of a rule over imports or calls holds, with the note that a part was not judged.

**Why #418 changes what an existing manifest finds.** A `mod x;` is an import of its file, and the one in a `cfg_if!` is
compiled as any other. Yet `orphans` reported the file, `cycles` and `reach` missed the edge, and a rule over `x.rs`
passed `crate::x::S`, which was read as a path into the crate's root. No key asks for the old reading.

**It is read as the same code outside the macro would be.** A test holds each form to that: the tree, the edge, and the
paths through the module, from the file, from the module and from what it declares.

- **Any macro that is called where an item stands counts,** whatever its name, in any brackets, and one within another:
  `cfg_if!`, `cfg_select!`, and a `cfg_rt!` of one's own. What tells is that the file is there.
- **`mod y { mod x; }` in the arguments is `y/x.rs`.** `y` is a module of the tree only where a file is below it.
- **Several arms that declare it** are one file and one module, as two `mod x;` under two `cfg`s are. The first counts, and the widest
  visibility of them all.
- **Under `#[cfg(test)]` it is still an edge,** and the file is test code: by the attribute on the `mod`, around it or on
  the macro, and by an arm that asks for test.
- **`#[path = ".."] mod x;` is an unresolved import,** as in ordinary code.
- **The index and the facts ask one function,** which reads each token once, parses no body and does not recurse.

**What is in doubt is no edge and no lost import.** It differs from ordinary code in three things:

- **A `mod x;` whose file is not there, or is there twice,** is no module. `facts` has a limit, and nothing fails. In
  ordinary code it is a lost import, which an `allowed` fails on. Here it may be another platform's arm, or a syntax of
  the macro's own.
- **A crate, a `use` or a glob that gives the same name keeps it.** With `mod libc;` in one arm, `libc::c_int` is of
  the crate. Which arm holds is not known, and this is what 0.5.0 answers. In ordinary code under a `cfg` the module
  would take the name. A glob keeps it only where the index sees that it gives the name, so not one over a published
  crate. `self::libc` and `crate::libc` are of the module. So is the name where the `use` or the glob only leads to or
  through the module itself, as `pub use x::x;`. A glob that leads to another module of the name too keeps it. Past 64
  steps from module to module, as of 33 modules that the root globs and that glob it back, a glob is not followed to
  its end, and the name is what 0.5.0 answers.
- **A path into the braces of a `mod y { … }` in the arguments is a lost import,** unless it leads to a module with a
  file. The rest of what the braces hold is not read. That is for a path that begins with the name, as `y::z::c`, in a
  module without a glob, and is as 0.5.0 has it: an `allowed` does not hold over it. `use y::*;` and a path from
  `self::y` say nothing.

**What is not read:** a `mod x;` in a `quote!` and its family, in a `stringify!`, in a `macro_rules!`, in a function, where
rustc takes one only with a `#[path]`, one that the macro names, as `mod $x;`, and what is in more than 64 `mod`s, each in the other.

**What it cannot tell:**

- **Where the macro puts the module.** One that puts it elsewhere, or drops it, gets an edge where a file happens to be
  at the usual place, and `orphans` does not report that file.
- **That the module is always there.** Beside a `m! { mod dep; }` of no `cfg`, rustc takes the module for a path
  outside a `use`, as `dep::f()`, in the edition 2015 for a `use dep::f;` too, and for `use alloc::S;` beside a `mod
alloc;`. Here each is of the crate. rustc takes it before a glob too: of `m! { mod sys; } use super::*;`, `sys::f()`
  is of the module, and here of what the glob gives. `self::` says which is meant.
- **What the other arm gives through a glob over the module that holds both.** After `use super::*;` in a child, a
  `sys::f()` is of the module, as in ordinary code, also where a `use other::sys;` stands beside the macro.

**What can fail by it** is each thing listed for #377 above, and these:

- **A cycle from the parent to the child and back,** by a `use super::S;` in the child. As in ordinary code, leave the
  parent out by `withinNot`, or carry the finding.
- **The edge itself,** under an allowlist of the parent or an `importedBy` of the child. A path through the module is now
  one of its file, and no longer one of the crate's root, so a finding can move from one to the other.
- **A `#[path]` in a macro,** by `unresolved: error`. Name its specifier in `ignoreUnresolved`, as `^crate::x$`.
- **A file that does not parse** ([ADR 6](0006-a-file-that-does-not-parse.md)). The index reads what the module tree
  reaches, also outside the roots of `check`, and it reaches more files. Mend the file.
- **A path through `use super::*;`** to a name that a macro's module and a `use` beside it both have. It was one of the
  parent, and is now one of the module's file. Allow that file, or name the `use`'s own path.
- **A finding that stops:** an orphan, and a path `crate::$x` in a macro, where the module is the first of the crate with a
  file of its own. Write the baseline again.

**Why #414 changes what an existing manifest finds.** `time::SystemTime::now()` after `use std::time;` was refused in
ordinary code and passed in a `tokio::select!`. The `use` itself was judged, so a rule over the whole of `std` held. One
over `symbols` did not, and neither did one over files: after `use crate::y;`, `y::z::A` is an import of `y/z.rs`, which the
`use` does not name. No key asks for the old reading, since nobody would write it.

**A name that a `use` or an `extern crate` binds is as sure a start as a crate's,** and from there the path is read as in
ordinary code, by the same lookup: through a `use` of another `use`, to each that a `cfg` picks between, and to a type,
a trait or an enum as to a module. A name that a `use` binds comes before a crate of that name.

- **The nearest that has the name gives it.** An item, a `mod` or a generic parameter of the file hides a `use` further
  out, and a `let` hides nothing. No `mod` sees what is bound outside it.
- **A `use` in the body binds in its group,** and in those within it.
- **A name that a `use` of the file binds and that is a crate's too keeps the rules of a crate's name,** those of #372.
  `other::read` after `use std::fs as other;` is of `std`, but what is said below of such a bound name is only of one that
  the body binds, or that is no crate's.
- **A generic parameter in the body puts such a bound name in doubt** in the whole group that its item stands in, since how far
  the item goes is not told. So `m::q` is not read in `fn a<m>() {} fn b() { m::q() }`. A crate's name it leaves alone.
- **A glob in the body never gives such a bound name.** Where it may give the name as well, by what the index knows or since
  something in another module of the body has it, the path is not read, unless the `use` stands in the glob's own group
  or nearer. A crate's name it gives only to its own group, and beside that puts it in doubt.
- **Beside its group it is in doubt,** since the braces may be a block or an arm of a `cfg_if!`: in
  `{ use a::x; } x::y` the path is not read, also where a `use` of the file gives `x`. `{ use other::other; } other::x`
  is one of the crate, as before.
- **An item of the body hides the name in all of its module** of the body, and in no other. The `type` of an `impl` or a
  `trait` counts as an item, since what an `impl` begins is not sure among tokens. What a `use` takes from a hidden name
  is in doubt with it: after `mod key; use key::Key;` in a body, `Key::new` is not read, since `key` may be a crate or
  what another `use` binds as well.
- **A `use` under `#[cfg(test)]` binds nothing,** as in ordinary code, and no import in inline test code is read.
- **In a `macro_rules!`** still only `$crate` is sure.
- **More than 64 groups that bind something around a path through such a bound name, or more than 32 `use`s on its way,** leave
  it unread, so that the cost stays in proportion. Those of the file count, and one that is gone through twice counts
  twice. What starts at a crate is read at any depth. In ordinary code there is no such bound
  ([#443](https://github.com/dataquail/goodbones/issues/443)).
- **No path through such a bound name is unresolved.** After `use other as o;`, `o::shared::x()` may go into a `#[path]` module
  that `other` declares. In ordinary code that fails under `unresolved: error`. A macro says nothing of it, since what it
  makes of the tokens is not known and the `use` is resolved.

**What it cannot tell:** a path through a `mod x;` or an item that the file declares, and one through a name that only a
glob brings in and that is no crate, are not read. Each is under the limit of the body. Where a `use` of the file binds
the name of a crate, a glob in the body can give the name instead: with an `other` in `y`, `use std::fs as other;` and
`m! { @ use crate::y::*; other::read(1) }` are an import of `crate::y::other`, and rustc takes the `use`. Such a path
can be unresolved as well, and no bound holds for it ([#447](https://github.com/dataquail/goodbones/issues/447)).

**What can fail by it** is each thing listed for #372 above, by a path that #372 did not read. None of
those paths is an unresolved import.

**Why #407 changes what an existing manifest finds.** `v.unwrap()` was refused in ordinary code and passed in a
`tokio::select!`, where much of the code of an async program is. So did a `panic!`, and the `f!(x.unwrap())` in a
`vec![…; 3]`. `facts` named the body as a limit, which `check` does not show. So a rule against `unwrap` was silently weaker
than it reads. No key asks for the old reading, since nobody would write it.

**What is surely a call is read, by its tokens:** `.name(..)` is a `method`, `a::name(..)` a `path` and `name!` a `macro`, each
also with a turbofish. Where the whole body parses as expressions nothing changes, and each kind is read.

- **A bare `name(..)` is none,** since in a syntax of the macro's own it is as often a variant, a keyword or a rule. Nor is
  an `a::name` that is passed, of kind `value`. Both are in the limit that `facts` names.
- **A macro in such a body is read by the same three forms,** also where its own arguments are expressions: in
  `m! { @ vec![f(), x.g()] }` the `g` is a call and the `f` is not. Otherwise what a reader could say of a body would
  depend on each macro in it.
- **A pattern is no call where it surely is one,** which is in five places: after `let` or `for`; a parameter of a closure;
  one of a `fn`; the second argument of a `matches!`; and the start of an element before a single `=` or an `if`, as in `Some(Message::Text(t)) = ws.next() => …`, or
  in the braces of a `match` also before a `=>`. The parser has to take all of it for a pattern, in 256 tokens at most,
  but in a `matches!`.
- **The second argument of a `matches!`,** an `assert_matches!` or a `debug_assert_matches!` is a pattern, whatever it holds,
  up to the first `if`, `=>` or `,` after it. What follows that is read: the guard, the arm of an `assert_matches!`, and its message. So `matches!(x, a::B(y))` gives no `B` there, where ordinary code, which reads that as an expression, gives a call `B`.
- **The cells of a table can read as a closure,** as in `| a::B(1) | 2 |`. What stands between two `|`s where a value may begin may be
  taken for the parameters of a closure, and its calls are then missed. The other way, a pattern among the parameters of a
  closure that begins an element, and that reads as cells too, as `|a::B(x)| x | y`, may be taken for a call.
- **A type is no call where it surely is one:** an `Fn`, an `FnMut`, an `FnOnce` or an `AsyncFn…` after an `ops::`, or before a `->`.
- **In doubt it is a call,** since a call that is passed over in silence is what #407 is about. `a::B(x) => …` outside a `match` is
  the key of a table as often as an arm, and is read as a call. So is a pattern with a `$x` in it, and a longer one.
  So is a word before a `!` that is an operator of the macro's own: `requires !(a)` is a call of `requires!`, since tokens say
  the same of `requires!(a)`.
- **`a::B(x) = y` is a pattern at the start of an element,** though ordinary code may say it too, as an assignment that takes
  `y` apart, and there `B` is a call. In a macro it is nearly always the arm of a `select!`.
- **What is under `#[cfg(test)]` is a call in test code,** as in ordinary code: only an entry with `tests: true` judges it.
  Where the attribute ends is told as for a path, so a call after it can count as test code where the end is in doubt. One
  such place is the last parameter of a closure, `|#[cfg(test)] a: T| b.c()`: what follows it there counts as test code
  ([#446](https://github.com/dataquail/goodbones/issues/446)).
- **The arms of a `macro_rules!` and the body of a `quote!` stay unread,** a limit each.
- **Against the same code outside a macro,** the files of 1,333 crates, each whole in the arguments of one, give every
  method, path and macro call that the code gives, but for the second argument of a `matches!`. What they give beside it is a pattern of more than 256 tokens, and
  what is in an `include!(..)`. After `#[cfg(test)] self.a = b.c();` the macro is right and the code is not
  ([#444](https://github.com/dataquail/goodbones/issues/444)).

**What can fail by it,** each on a call that 0.5.0 did not read:

- **A `members` entry over calls** reports it, one with an `allow` or a `matchNot` also where it names no such call.
- **A `listedIn` with `subject: calls`** lists more, so a finding of it can stop, and its baseline entry is stale.
- **A campaign with a `members` term over calls** gains a holdout, and under a `not` loses one. A scalar that counts calls
  rises. `check` fails on both until the code is mended, or `goodbones objectives concede` or `clear` is run.
- **A campaign is refused at load** where such a body is the `source` of a probe that changes sides, as for #377 above.
- **An expectation of `architecture.test.yaml`** meets it: an `allowed` over calls can fail, and a `refused` can begin to hold.
- **A name can be both in `macroNames` and in `calls`:** the `create` of `group! { @ a::create() }` at the top level of a file.

No import changes, and no other fact.

### 13. Where this differs from the xtask

**A difference that is in none of these lists goes back to the epic for a decision.**

**Accepted by the maintainer, 2026-12-26,** in
[the epic](https://github.com/dataquail/goodbones/issues/346#issuecomment-8100821636). goodbones refuses less in the first
seven. One accepted case is not used: a file declared by `#[path]` stays refused, as the xtask has it (section 7).

1. **A path into a crate that the package does not depend on** is a limit and no edge. rustc refuses it
   (E0433). An expectation plants the dependency with it.
2. **A plain identifier named `target_arch`,** outside a `cfg` and outside a macro, and a `check-cfg` line of
   a `Cargo.toml`, are no predicate.
3. **An empty folder** is no finding. Git does not hold one.
4. **What `.gitignore` names** is not seen by `layout: strict`. The case that matters is a file git tracks all
   the same (#335). Asking git's index is unreasonable here: it is a format with versions, split and sparse
   forms to read at every walk, or a git to run, which ADR 5 decided against, and a source archive has none,
   so one tree would get two answers. omni-template tracks no such file. A negated pattern brings one
   back, and #335 stays open for both walks.
5. **A method, field or statement under its own `#[cfg(test)]`** is not read. The xtask skips whole items only.
6. **`#[cfg(test)] impl Message for X`** is no message to route. The xtask skips test modules only.
7. **The module tree is rustc's.** `a.rs` beside `a/` declares the files of `a/`, which the xtask refuses. A file
   that only an orphan declares is an orphan, which the xtask passes.
8. **`not(test)` and `any(test, …)`** are read, since what they gate exists outside tests. The xtask skips
   whatever names `test`.
9. **`FooLive::new`** is refused where `FooLive` is. The xtask matches whole paths.
10. **A group macro under `#[cfg(test)]`** lists nothing.

**Accepted by the maintainer, 2026-12-28,** in
[a second list there](https://github.com/dataquail/goodbones/issues/346#issuecomment-8101203958), with the reason of each.
goodbones refuses less in 11 to 29:

11. **`pub(in crate::x)`** is no edge. A visibility names a parent and depends on nothing, and an edge would close new cycles in repositories that pass.
12. **A folder the walk never enters** (`build`, `dist`, `coverage`, `node_modules`, `storybook-static`, `.next`, #330) is not looked in. In a strict folder one that git does not ignore is a stray.
13. **A raw identifier** is the name without its `r#`, so `r#create_todo_handler` is named rightly.
14. **`std::fs::read()` in a file with a `mod std` of its own** means that module.
15. **Text in a `Cargo.toml` that says `cfg(target_…)` and asks for no target** is no predicate, as `cfg(feature = "target_os")`.
16. **A `Cargo.toml` that is no member of the workspace** is reported by `workspace-member` alone, and not by `target-cfg-only-in-runtime` too.
17. **A file that is not UTF-8** is read with a replacement character, so it can pass. The xtask stops with an error.
18. **A handler over the ceiling that does not parse** is reported for both, where the xtask names the parse error alone.
19. **A stray file or folder in a module's crate** is reported by fewer rules, often one, and by the xtask under each whose pattern it meets. For a `src/mod.rs` beside `lib.rs` the xtask reports its siblings too.
20. **A folder with a bad name that holds no Rust source,** as `crates/modules/zZ/README.md` alone, is reported as soon as a source is in it.
21. **A workspace that Cargo refuses,** as by a feature that names a dependency which is not there, is read from its files. The xtask reports the error of `cargo metadata`.
22. **The `.git` file of a submodule** in a folder that is described is not seen.
23. **A dangling link, a link to its own folder, a source that cannot be read, and a name that is not UTF-8** end the run with an error, and are no finding of a rule.
24. **A file declared in an inline module, or by `main.rs` beside a `lib.rs`, and a root that only `Cargo.toml` names** are declared, as rustc and Cargo have it.
25. **A file that no `mod` declares and that does not parse** is reported for both, where the xtask names the parse error alone.
26. **A denied path below a module that does not exist** is an item of the nearest module that does, which may be allowed. rustc refuses it.
27. **A test file with no subject under `crates/modules/.keep/`** is reported by `modules-keep` and `declared-modules`, and by the xtask under `test-has-subject` as well.
28. **A reserved name that only an inline module, a macro or a glob shows,** as `pub mod zz { pub use super::inner as zz_entity_ops; }`, `cfg_if! { … pub use inner as sagas; … }` or `pub use foo::*;` over a `foo/ports.rs`, is not refused where it is used (section 3). The crate must also lack the real folder of that name.
29. **`super::super::x` in an inline module** starts from that module, as in rustc. The xtask starts from the file, and can report `subdomain-isolation` wrongly.

and more in 30 to 46:

30. **What is in a folder named `fixtures` or `target`,** and a `.DS_Store` that git does not ignore, is judged.
31. **The traits and the `mod x_test;` of an inline module, and a trait in a function's body,** are judged. The xtask reads the top level.
32. **A path, a call or a macro in a `matches!` whose pattern is no expression** is judged (#227).
33. **`<X>::unwrap(x)`** is a call that panics. The xtask counts the segments of its path and passes it.
34. **`#[cfg(r#target_arch = "…")]`, and a target table whose key has a `#` in a string before the predicate,** are predicates.
35. **A name reached through an alias** that is bound in a function or an inline module, by `extern crate`, or further down the file, is that name.
36. **`X::new()` of any `X` that is forbidden, a path inside a `derive`, and `r#std::r#fs`** are uses.
37. **A glob import that may bring in a forbidden name** is refused, as `use std::time::*` is where `SystemTime::now` is.
38. **An undeclared file that the xtask passes by its name** is an orphan: a `lib.rs`, a `main.rs` or one in `src/bin/` that Cargo builds nothing from, `zz.rs` beside `zz/mod.rs`, and one whose `#[path]` names its usual place.
39. **An `impl Message` in a function's body or a `const` block, for `&X`, or for a type without a name** has to be in a group.
40. **SQL in syntax that the parser keeps as tokens,** as the unstable `pub macro`, is read.
41. **An attribute in a macro's body** is one to `handler-attributes`.
42. **An inline module in a handler, or one named for a tier,** is refused (section 3), though the xtask passes some such code, use and all.
43. **A message in a group called with a name of its own,** `x_group! foo { Zz }`, is in no list.
44. **An allowed path below a module that does not exist** is an item of the nearest module that does, which may be denied. rustc refuses it.
45. **A `use` or `extern crate` that gives the name of a tier to something else** is refused also when nothing uses the name (section 3). The xtask refuses only its use, where a rule forbids that.
46. **A module imported under the name of a tier where it is one** is refused by the same rule, as `pub use a::commands;`, or a private `use axum::http;` or `use crate::config;` in a `lib.rs` or a `mod.rs`. The xtask passes these.

**A bug of the xtask that the port repeats,** so that both give one answer: it refuses `WITH a AS (..), b AS (..) SELECT *
FROM b`, since the `\b` before the comma in its expression keeps the second name from being known, and `WITH a (x) AS (..)`
and `WITH "a" AS (..)` likewise. Once the xtask is gone, `known` of `no-cross-schema-sql` is the one line to mend.

### 14. The 138 rules and the slack

"now" is said by the keys of 0.4.0. The last column is what `refused` and `allowed` write. Paths assume the
nesting `crates/`, `modules/`, `{module}/`, which `layout: strict` allows and #197 no longer stands
against. `except` leaves `*_test.rs` out wherever the xtask does, and is not repeated. An `except` for a folder ends in `/`:
the xtask's `acl/**` is about `acl/` and not about `acl.rs` beside it, and here that takes the `/` (section 1). Where the
xtask's `/**/` is about the folder itself too, the rule states both patterns. A string in
`requires`, and an entry without an `id`, go by their generated name. The last
column is as the policy of #361 has it. A row that denies files of this
repository is joined by `a-tier-is-a-file` and `a-tier-has-one-name` (section 3).

| omni rule                                | Key                                                                                                                                   | Name in an expectation                                                                                                                                                                     |
| ---------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `module-domain`                          | now: `cargo` of the node                                                                                                              | `crates/modules/{module}/domain/cargo`                                                                                                                                                     |
| `module-application`                     | now: `cargo` of the node                                                                                                              | `crates/modules/{module}/application/cargo`                                                                                                                                                |
| `module-infrastructure`                  | now: `cargo` of the node                                                                                                              | `crates/modules/{module}/infrastructure/cargo`                                                                                                                                             |
| `module-interface`                       | now: `cargo` of the node                                                                                                              | `crates/modules/{module}/interface/cargo`                                                                                                                                                  |
| `module-imports`                         | now: `cargo` of the node                                                                                                              | `crates/modules/{module}/imports/cargo`                                                                                                                                                    |
| `module-exports`                         | now: `cargo` of the node                                                                                                              | `crates/modules/{module}/exports/cargo`                                                                                                                                                    |
| `module-module`                          | now: `cargo` of the node                                                                                                              | `crates/modules/{module}/module/cargo`                                                                                                                                                     |
| `kernel`                                 | now: `cargo` of the node                                                                                                              | `crates/kernel/cargo`                                                                                                                                                                      |
| `database`                               | now: `cargo` of the node                                                                                                              | `crates/database/cargo`                                                                                                                                                                    |
| `contracts`                              | now: `cargo` of the node                                                                                                              | `crates/contracts/cargo`                                                                                                                                                                   |
| `platform-infra`                         | now: `cargo` of the node                                                                                                              | `crates/platform-infra/cargo`                                                                                                                                                              |
| `app`                                    | now: `cargo` of the node                                                                                                              | `crates/app/cargo`                                                                                                                                                                         |
| `platform-worker`                        | now: `cargo` of the node                                                                                                              | `crates/platform-worker/cargo`                                                                                                                                                             |
| `platform-native`                        | now: `cargo` of the node                                                                                                              | `crates/platform-native/cargo`                                                                                                                                                             |
| `client`                                 | now: `cargo` of the node                                                                                                              | `crates/client/cargo`                                                                                                                                                                      |
| `cli`                                    | now: `cargo` of the node                                                                                                              | `crates/cli/cargo`                                                                                                                                                                         |
| `mcp`                                    | now: `cargo` of the node                                                                                                              | `crates/mcp/cargo`                                                                                                                                                                         |
| `test-support`                           | now: `cargo` of the node                                                                                                              | `crates/test-support/cargo`                                                                                                                                                                |
| `jobs`                                   | now: `cargo` of the node                                                                                                              | `crates/jobs/cargo`                                                                                                                                                                        |
| `xtask`                                  | now: `cargo` of the node                                                                                                              | `xtask/cargo`                                                                                                                                                                              |
| `workspace-forbids-unsafe`               | now: `cargo.checks.workspaceForbidsUnsafe`                                                                                            | `cargo/workspaceForbidsUnsafe`                                                                                                                                                             |
| `crate-kind-declared`                    | now: `cargo.checks.declared`, `within` without `xtask/fixtures`                                                                       | `cargo/declared`                                                                                                                                                                           |
| `workspace-member`                       | now: `cargo.checks.members`, `within` without `xtask/fixtures`                                                                        | `cargo/members`                                                                                                                                                                            |
| `no-renamed-workspace-deps`              | now: `cargo.checks.noRenames`                                                                                                         | `cargo/noRenames`                                                                                                                                                                          |
| `lints-workspace`                        | now: `cargo.checks.lints`                                                                                                             | `cargo/lints`                                                                                                                                                                              |
| `forbid-unsafe-code`                     | now: `cargo.checks.forbidUnsafe`                                                                                                      | `cargo/forbidUnsafe`                                                                                                                                                                       |
| `domain-kernel-without-application`      | now, but for its `id`: `cargo.features`                                                                                               | `domain-kernel-without-application`                                                                                                                                                        |
| `modules-root`                           | `layout: strict`                                                                                                                      | `crates/modules/layout`                                                                                                                                                                    |
| `modules-keep`                           | `layout: strict`                                                                                                                      | `crates/modules/.keep/layout`                                                                                                                                                              |
| `module-root`                            | `layout: strict`                                                                                                                      | `crates/modules/{module}/layout`                                                                                                                                                           |
| `module-crate`                           | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/layout`, and so for `application`, `infrastructure`, `interface`, `imports`, `exports` and `module`                                                        |
| `domain-src`                             | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/src/layout`                                                                                                                                                |
| `domain-subdomain`                       | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/src/{subdomain}/layout`                                                                                                                                    |
| `domain-value-objects`                   | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/src/{subdomain}/value_objects/layout`                                                                                                                      |
| `domain-ports`                           | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/src/ports/layout`                                                                                                                                          |
| `domain-ports-repositories`              | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/src/ports/repositories/layout`                                                                                                                             |
| `domain-ports-clients`                   | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/src/ports/clients/layout`                                                                                                                                  |
| `domain-ports-acl`                       | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/src/ports/acl/layout`                                                                                                                                      |
| `domain-services`                        | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/src/domain_services/layout`                                                                                                                                |
| `domain-service`                         | `layout: strict`                                                                                                                      | `crates/modules/{module}/domain/src/domain_services/{service}/layout`                                                                                                                      |
| `application-src`                        | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/layout`                                                                                                                                           |
| `application-commands`                   | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/commands/layout`                                                                                                                                  |
| `application-command`                    | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/commands/{concept}/layout`                                                                                                                        |
| `application-queries`                    | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/queries/layout`                                                                                                                                   |
| `application-query`                      | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/queries/{concept}/layout`                                                                                                                         |
| `application-event-handlers`             | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/event_handlers/layout`                                                                                                                            |
| `application-event-handler`              | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/event_handlers/{concept}/layout`                                                                                                                  |
| `application-event-triggers`             | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/event_handlers/triggers/layout`                                                                                                                   |
| `application-sagas`                      | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/sagas/layout`                                                                                                                                     |
| `application-saga`                       | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/sagas/{concept}/layout`                                                                                                                           |
| `application-policies`                   | `layout: strict`                                                                                                                      | `crates/modules/{module}/application/src/policies/layout`                                                                                                                                  |
| `infrastructure-src`                     | `layout: strict`                                                                                                                      | `crates/modules/{module}/infrastructure/src/layout`                                                                                                                                        |
| `infrastructure-repositories`            | `layout: strict`                                                                                                                      | `crates/modules/{module}/infrastructure/src/repositories/layout`                                                                                                                           |
| `infrastructure-repository`              | `layout: strict`                                                                                                                      | `crates/modules/{module}/infrastructure/src/repositories/{concept}/layout`                                                                                                                 |
| `infrastructure-clients`                 | `layout: strict`                                                                                                                      | `crates/modules/{module}/infrastructure/src/clients/layout`                                                                                                                                |
| `infrastructure-client`                  | `layout: strict`                                                                                                                      | `crates/modules/{module}/infrastructure/src/clients/{concept}/layout`                                                                                                                      |
| `infrastructure-acls`                    | `layout: strict`                                                                                                                      | `crates/modules/{module}/infrastructure/src/acl/layout`                                                                                                                                    |
| `infrastructure-acl`                     | `layout: strict`                                                                                                                      | `crates/modules/{module}/infrastructure/src/acl/{concept}/layout`                                                                                                                          |
| `interface-src`                          | `layout: strict`                                                                                                                      | `crates/modules/{module}/interface/src/layout`                                                                                                                                             |
| `interface-protocol`                     | `layout: strict`                                                                                                                      | `crates/modules/{module}/interface/src/http/layout`                                                                                                                                        |
| `interface-endpoint`                     | `layout: strict`                                                                                                                      | `crates/modules/{module}/interface/src/http/{concept}/layout`                                                                                                                              |
| `interface-events`                       | `layout: strict`                                                                                                                      | `crates/modules/{module}/interface/src/events/layout`                                                                                                                                      |
| `interface-event-adapter`                | `layout: strict`                                                                                                                      | `crates/modules/{module}/interface/src/events/{publisher}/layout`                                                                                                                          |
| `imports-src`                            | `layout: strict`                                                                                                                      | `crates/modules/{module}/imports/src/layout`                                                                                                                                               |
| `exports-src`                            | `layout: strict`                                                                                                                      | `crates/modules/{module}/exports/src/layout`                                                                                                                                               |
| `module-src`                             | `layout: strict`                                                                                                                      | `crates/modules/{module}/module/src/layout`                                                                                                                                                |
| `declared-modules`                       | `graph.orphans`, `buildTargets`                                                                                                       | `declared-modules`, its `name`                                                                                                                                                             |
| `test-modules-are-cfg-test`              | `members`, `subject: modules`, `kinds: [file]`                                                                                        | `test-modules-are-cfg-test`                                                                                                                                                                |
| `root-ops-test`                          | now: `requires`                                                                                                                       | `crates/modules/{module}/domain/src/{subdomain}/root_ops.rs/requires`                                                                                                                      |
| `events-test`                            | now, but for its `id`: `requires`                                                                                                     | `events-test`                                                                                                                                                                              |
| `specification-test`                     | now, but for its `id`: `requires`                                                                                                     | `specification-test`                                                                                                                                                                       |
| `constituent-ops-test`                   | `requires` entry, `files` with a capture                                                                                              | `constituent-ops-test`                                                                                                                                                                     |
| `domain-service-test`                    | now: `requires`                                                                                                                       | `crates/modules/{module}/domain/src/domain_services/{service}/domain_service.rs/requires`                                                                                                  |
| `command-handler-test`                   | now: `requires`                                                                                                                       | `crates/modules/{module}/application/src/commands/{concept}/handler.rs/requires`                                                                                                           |
| `event-handler-test`                     | now: `requires`                                                                                                                       | `crates/modules/{module}/application/src/event_handlers/{concept}/handler.rs/requires`                                                                                                     |
| `query-handler-integration-test`         | now: `requires`                                                                                                                       | `crates/modules/{module}/application/src/queries/{concept}/handler.rs/requires`                                                                                                            |
| `saga-test`                              | now: `requires`                                                                                                                       | `crates/modules/{module}/application/src/sagas/{concept}/saga.rs/requires`                                                                                                                 |
| `endpoint-integration-test`              | `requires` entry, `except` for the login and logout endpoints                                                                         | `endpoint-integration-test`                                                                                                                                                                |
| `login-logout-endpoint-unit-token`       | `requires` entry, `content`                                                                                                           | `login-logout-endpoint-unit-token`                                                                                                                                                         |
| `util-test`                              | now: `requires`                                                                                                                       | `crates/modules/{module}/interface/src/http/*_util.rs/requires`                                                                                                                            |
| `event-adapter-test`                     | now: `requires`                                                                                                                       | `crates/modules/{module}/interface/src/events/{publisher}/event_adapter.rs/requires`                                                                                                       |
| `repository-port-adapters`               | `requires` entry, `files` with a capture                                                                                              | `repository-port-adapters`                                                                                                                                                                 |
| `client-port-adapters`                   | `requires` entry, `files` with a capture                                                                                              | `client-port-adapters`                                                                                                                                                                     |
| `acl-port-adapters`                      | `requires` entry, `files` with a capture                                                                                              | `acl-port-adapters`                                                                                                                                                                        |
| `test-has-subject`                       | `requires` entry, `files` with a capture                                                                                              | `test-has-subject`                                                                                                                                                                         |
| `integration-test-has-subject`           | `requires` entry, `files` with a capture                                                                                              | `integration-test-has-subject`                                                                                                                                                             |
| `snake-case`                             | `name: { regex, whole }`; and `name: off` at `.keep/`                                                                                 | generated at each folder and file: `<node>/naming-folder` and `<node>/naming`                                                                                                              |
| `root-named-for-subdomain`               | `surface`, `items`, `{subdomain\|pascal}Root`, `tests`                                                                                | `root-named-for-subdomain`                                                                                                                                                                 |
| `one-handler-per-file`                   | `surface`, `items`, `visibility`, `{concept}_handler`, `tests`                                                                        | `one-handler-per-file`                                                                                                                                                                     |
| `exports-declare-grants-only`            | `surface`, `items`, `itemsNot`, `convention` with a capture, `tests`                                                                  | `exports-declare-grants-only`                                                                                                                                                              |
| `ports-declare-types-only`               | `surface`, `items: [function, constant, static, impl, macro, macroDefinition]`, `tests`                                               | `ports-declare-types-only`                                                                                                                                                                 |
| `repository-vocabulary`                  | `members`, `declares: [interface]`, `kinds: [function]`, `allow`, `tests`                                                             | `repository-vocabulary`                                                                                                                                                                    |
| `platform-reexports-only`                | `surface`, `itemsNot: [use]`, `tests`                                                                                                 | `platform-reexports-only`                                                                                                                                                                  |
| `no-unsafe-code`                         | `members`, `subject: keywords`, `tests`                                                                                               | `no-unsafe-code`                                                                                                                                                                           |
| `target-cfg-only-in-runtime`             | `members`, `subject: cfg`, `tests`; and `cargo.cfg`                                                                                   | `target-cfg-only-in-runtime`                                                                                                                                                               |
| `domain-no-panics`                       | `members`, `subject: calls`, `kinds: [method, path, macro]`                                                                           | `domain-no-panics`                                                                                                                                                                         |
| `module-code-no-panics`                  | `members`, `subject: calls`, `kinds: [method, path, macro]`                                                                           | `module-code-no-panics`                                                                                                                                                                    |
| `domain-is-synchronous`                  | `members`, `subject: keywords`, `kinds: [function]`                                                                                   | `domain-is-synchronous`                                                                                                                                                                    |
| `handler-size-ceiling`                   | `lines`                                                                                                                               | `handler-size-ceiling`                                                                                                                                                                     |
| `handler-attributes`                     | `members`, `subject: attributes`, `allow`                                                                                             | `handler-attributes`                                                                                                                                                                       |
| `handler-imports`                        | now: `imports.allow`, and `external` for the omni libraries; and `members`, `subject: modules`, `kinds: [inline]`                     | `crates/modules/{module}/application/src/commands/{concept}/handler.rs/imports`; `crates/modules/{module}/application/src/event_handlers/{concept}/handler.rs/imports`; `a-tier-is-a-file` |
| `query-handler-imports`                  | now: `imports.allow`, and `external` for the omni libraries; and `members`, `subject: modules`, `kinds: [inline]`                     | `crates/modules/{module}/application/src/queries/{concept}/handler.rs/imports`; `a-tier-is-a-file`                                                                                         |
| `queries-read-models-only`               | now, but for its `id`: `imports.deny`                                                                                                 | `queries-read-models-only`                                                                                                                                                                 |
| `commands-no-database`                   | now, but for its `id`: `imports.deny`                                                                                                 | `commands-no-database`                                                                                                                                                                     |
| `event-handlers-like-commands`           | now, but for its `id`: `imports.deny`                                                                                                 | `event-handlers-like-commands`                                                                                                                                                             |
| `sagas-bus-only`                         | now, but for its `id`: `imports.deny`                                                                                                 | `sagas-bus-only`                                                                                                                                                                           |
| `policies-read-models-only`              | now, but for its `id`: `imports.deny`                                                                                                 | `policies-read-models-only`                                                                                                                                                                |
| `infrastructure-imports-only-in-acl`     | now, but for its `id`: `imports.deny`                                                                                                 | `infrastructure-imports-only-in-acl`                                                                                                                                                       |
| `repositories-dumb-persistence`          | now, but for its `id`: `imports.deny`                                                                                                 | `repositories-dumb-persistence`                                                                                                                                                            |
| `interface-imports-only-in-events`       | now, but for its `id`: `imports.deny`                                                                                                 | `interface-imports-only-in-events`                                                                                                                                                         |
| `endpoints-reach-use-cases`              | now, but for its `id`: `imports.deny`                                                                                                 | `endpoints-reach-use-cases`                                                                                                                                                                |
| `event-adapters-translate`               | now, but for its `id`: `imports.deny`                                                                                                 | `event-adapters-translate`                                                                                                                                                                 |
| `subdomain-isolation`                    | now, but for its `id`: `imports.deny`                                                                                                 | `subdomain-isolation`                                                                                                                                                                      |
| `domain-no-ambient-io`                   | `imports.deny`, `builtin`, `symbols`                                                                                                  | `domain-no-ambient-io`                                                                                                                                                                     |
| `root-ops-only-from-command-handlers`    | now, but for its `id`: `imports.deny`                                                                                                 | `root-ops-only-from-command-handlers`                                                                                                                                                      |
| `bus-factories-at-composition-roots`     | `imports.deny`, `external`, `symbols`                                                                                                 | `bus-factories-at-composition-roots`                                                                                                                                                       |
| `no-whole-library-imports`               | `imports.deny`, `external`, `symbols` with `\*`                                                                                       | `no-whole-library-imports`                                                                                                                                                                 |
| `lives-only-at-composition-roots`        | `imports.deny`: `match` for the `*_live` files, at `src/` and below it, and `match` with `symbols` for `*Live` and an inline `*_live` | `lives-only-at-composition-roots`                                                                                                                                                          |
| `endpoint-groups-wire-client-ports`      | now, but for its `id`: `imports.deny`                                                                                                 | `endpoint-groups-wire-client-ports`                                                                                                                                                        |
| `interface-utils-are-leaves`             | `imports.deny`, `match`; and `match` with `symbols`                                                                                   | `interface-utils-are-leaves`                                                                                                                                                               |
| `constituent-ops-are-domain-private`     | now, but for its `id`: `imports.deny`                                                                                                 | `constituent-ops-are-domain-private`                                                                                                                                                       |
| `acl-adapters-translate-only`            | now, but for its `id`: `imports.deny`                                                                                                 | `acl-adapters-translate-only`                                                                                                                                                              |
| `clients-no-persistence`                 | now, but for its `id`: `imports.deny`                                                                                                 | `clients-no-persistence`                                                                                                                                                                   |
| `infrastructure-platform-infra-helpers`  | `imports.deny`: `match` with `symbolsNot` for `runtime` and for `database`, and `match` for the rest of the crate                     | `infrastructure-platform-infra-helpers`                                                                                                                                                    |
| `platform-surface-only-at-roots`         | now, but for its `id`: `imports.deny`                                                                                                 | `platform-surface-only-at-roots`                                                                                                                                                           |
| `platform-reexports-no-adapters`         | now, but for its `id`: `imports.deny`                                                                                                 | `platform-reexports-no-adapters`                                                                                                                                                           |
| `application-no-ambient-io`              | `imports.deny`, `builtin`, `symbols`                                                                                                  | `application-no-ambient-io`                                                                                                                                                                |
| `kernel-ddd-is-domain-safe`              | now, but for its `id`: `imports.deny`                                                                                                 | `kernel-ddd-is-domain-safe`                                                                                                                                                                |
| `kernel-ids-are-leaves`                  | now, but for its `id`: `imports.deny`                                                                                                 | `kernel-ids-are-leaves`                                                                                                                                                                    |
| `platform-config-is-a-leaf`              | now, but for its `id`: `imports.deny`                                                                                                 | `platform-config-is-a-leaf`                                                                                                                                                                |
| `platform-seams-name-no-persistence`     | now, but for its `id`: `imports.deny`                                                                                                 | `platform-seams-name-no-persistence`                                                                                                                                                       |
| `mail-cap-wraps-any-transport`           | now, but for its `id`: `imports.deny`                                                                                                 | `mail-cap-wraps-any-transport`                                                                                                                                                             |
| `sdks-only-in-clients`                   | now, but for its `id`: `imports.deny`                                                                                                 | `sdks-only-in-clients`                                                                                                                                                                     |
| `domain-digests-only-in-domain-services` | now, but for its `id`: `imports.deny`                                                                                                 | `domain-digests-only-in-domain-services`                                                                                                                                                   |
| `base64-only-where-secrets-are-minted`   | now, but for its `id`: `imports.deny`                                                                                                 | `base64-only-where-secrets-are-minted`                                                                                                                                                     |
| `interface-encodes-in-utils`             | now, but for its `id`: `imports.deny`                                                                                                 | `interface-encodes-in-utils`                                                                                                                                                               |
| `no-cross-schema-sql`                    | `members`, `subject: literals`, `kinds`, `extract`, `filters`                                                                         | `no-cross-schema-sql`                                                                                                                                                                      |
| `messages-belong-to-a-group`             | `members`, `subject: implementations`, `listedIn`                                                                                     | `messages-belong-to-a-group`                                                                                                                                                               |
| `allowlist-slack`                        | now: `cargo.slack`, `ceiling: 0`                                                                                                      | `cargo/slack`                                                                                                                                                                              |

## Consequences

- `members` is wide: nine subjects under one key. The load check keeps that honest where a pack lacks one.
- `extract` is a small language. It has four steps and no nesting, and should get no fifth.
- A manifest has two dialects of regular expression. The alternative was an engine that can hang the
  server on a string.
- A new pack states its vocabulary, or gets the default and an error that says what it lacks.
- The crate graph of [ADR 4](0004-the-cutover.md) does not change. The core gains one direct dependency.
- `id` makes the message of a shared rule one text. Two entries that want two messages are two rules.
