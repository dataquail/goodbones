# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Architecture-policy tooling: a policy written as one manifest of the repository
(`architecture.yaml`), enforced by one Rust binary, `goodbones`. It checks the five per-file
families (`imports`, `exports`, `members`, `surface`, `structure`), the `graph` family (cycles,
orphans, transitive reach), the `limits` ratchets, `cargo` and `campaigns`.

- **`crates/`** is the engine and its two hosts, the bin and the language server: see "Rust
  workspace" below.
- **`browser/`** (`goodbones-page`) is the page `goodbones browse` serves: the Architecture
  Browser (the tree with every edge drawn beside it and `architecture.yaml` rendered line for line)
  and the Campaign Browser (every campaign's ladder of phases, objectives and sectors). An Astro page
  with two React islands, built into `browser/build/site` and embedded in the bin.
- **`e2e/`** (`goodbones-e2e`) runs the bin as a user does, over generated repositories.
- **`website/`** (`goodbones-website`) is the Astro + Starlight docs site, deployed to GitHub Pages at
  <https://dataquail.github.io/goodbones>.
- **`schema/`** holds the published JSON Schemas.

The TypeScript engine and its npm packages were deleted in #279, and nothing new is published to
npm. The npm versions stay on the registry.

**The campaigns family tracks a refactor as an object.** A campaign (`campaigns.<id>` in the
manifest; the design is `docs/scratch/DESIGN-campaigns.md`) owns `objectives`, each a detector —
`match`: `all`/`any`/`not` over `path`, `imports`, `exports`, `members`, `requires`, `content`,
`syntax` (an ast-grep rule), `report` (another program's diagnostics — `tsc`, `eslint`/`oxlint` JSON,
or a `regex` — run once per process) and `fn` (`module#export`) terms; or `sector`: `has`,
`oneRoot`, `oneHost` over a sector's files — with a `holdout` (`file`, `declaration`, `match`,
`sector`), probes, and a ledger under `.architecture-campaigns/<campaign>/<objective>.json` of every
place the pattern still occurs, per sector, keyed relative to the sector's root. A **sector** is born
by the campaign's `perimeter` (`marker`, `glob`, `match`, `file`, `nx`; the scope itself when there is
none, named `scope`; the unclaimed remainder is `legacy`, pinned at the first phase). A campaign's `shared` globs name the files every sector shares and none
owns: taken out before any sector is born, on no phase, ledgered under the reserved sector name
`shared`; an objective with `over: shared` is a prerequisite, and a phase naming one holds every
sector there until the shared files meet it. **Phases** are ordered groups of objectives, defined or open (intent only, and
then last); a sector's phase is derived (first phase with residue), `until` opens
a window, `attested: true` is left by `campaigns attest`, and the per-sector record
(`sectors/<sector>.json`: `reached`, attestations, notes) plus `plan.json` are written by
`objectives clear`. A phase is hashed by what it asks, never by its index, so inserting one changes
no other; `plan.json` is version 2, a version 1 plan is compared with the old positional digest, and
a phase moved past another is a change. A phase's `grows` names scalars it is expected
to raise: for a sector the ledgers place there, `check` reports a rise as stale and `clear` records
it with a concession naming the phase — `onTouch` governs the nudge only. The ledger only shrinks on its own: `objectives clear` reconciles (stale leave,
drift rewritten — a renamed declaration's match pairs by file and hash — entering sectors recorded
with their initial, passed windows closed, entries _behind_ a window a regression sent the sector
below held, never closed, a receipted phase change re-baselined), `objectives concede --reason` is
the one way a holdout is added (a concession that sends a sector back below an attested phase
revokes that attestation), and
`check` verifies per sector `holdouts.length === initial + Σ delta − cleared − closed`; a defined
phase changed without a `concessions` entry fails `check`. **The nudge**, `campaigns status
--changed [--base <ref>] [--json] [--hotfix]`, is the
family's deliverable: per touched sector, the phase and what would move it on, `ask`/`verdict`
enumerated, non-zero under `ratchet`/`paydown`, and under `onAhead: ratchet` for work paid ahead
of the plan (an objective whose phase lies past where the sector stands after the diff, read
against the base tree or HEAD's evaluated tree). A diff is judged by the phase the sector stood at
before it — the base tree's with `--base`, else the one the ledgers place it at, never below
HEAD's ledgers' (an objective with no ledger entry for the sector is met
only up to its `reached`) — so entering a later window is "now counted", never growth, and a
concession in the head's ledger is a receipt in both modes. At an open judged phase, what went
back is held by the `onTouch` of the phase that named it. A campaign's progress is its sectors'
positions on the ladder, not cleared-over-ledgered, which fell at every phase
entry. `ARCHITECTURE_NOW` pins the clock the stall check reads.

## Commands

```bash
pnpm lint                 # oxlint over browser/ and e2e/, type-aware. Warnings are tolerated; errors are not.
pnpm run lint:fix
pnpm run test             # the page's tests
pnpm run check            # typecheck browser/ and e2e/, build the page and the docs site
pnpm run check:rust       # everything about crates/: see "Rust workspace"
pnpm run check:rust:page  # clippy and the tests with the page inside the bin; build:page first

# Everything, as the pre-commit hook runs it
pnpm run precommit

# The end-to-end suite: generated repositories through the bin's release build, which it makes
# first, with the page (not in precommit)
pnpm run e2e
FC_NUM_RUNS=3 FC_END_ON_FAILURE=1 pnpm run e2e   # the property tier, quickly
FC_SEED=<n> FC_NUM_RUNS=1 pnpm run e2e           # replay one property failure

GOODBONES_BIN=target/debug/goodbones pnpm --dir e2e run e2e   # another bin, built already

# Rewrite a corpus's recorded answers where the engine now differs; each test's header says how.
# A run that rewrote something fails, naming the files: run it again without the variable
UPDATE_CORPUS=1 cargo test -p goodbones-core --test differential

# The browser over crates/ and its policy, and Astro's dev server for the page itself
pnpm run browse
pnpm run dev:page

# Docs site
pnpm run dev:website
pnpm run build:website
```

## Things that will bite you

**The page and the bin meet in two places.** `crates/goodbones-browse/build.rs` says where the built
page is, and only the cargo feature `page` reads it. The page fetches `__goodbones/*` relative to
itself, so the served page and a static export are one build; the types of what it fetches are
written by hand in `browser/src/components/lib/model.ts`, and `model.test.ts` beside it reads what
the engine's corpora record against them. `pnpm run dev:page` runs `astro dev` on port 4322 with those routes proxied to a running
`goodbones browse` (`GOODBONES_BROWSE` names one that is not at `http://127.0.0.1:4321`).

**`e2e/` generates its repositories.** Every fixture is written to a realpath'd temp directory
(macOS's `/var` is a symlink, and the resolver realpaths its answers) with its externals stubbed
under the fixture's own `node_modules/`. `e2e/src/cli.ts` spawns `target/release/goodbones`, or
what `GOODBONES_BIN` names (relative to the repository root), without `NODE_PATH`: pnpm's bin shims
set it to this workspace's store, and the resolver reads it, so a package a fixture never stubbed
would resolve. Assertions are on `check --json`, an exit code or a written file, never on the prose
where one of those says it. It runs in CI on every pull request and on `main`, and is not in
`precommit`. `e2e/src/profile.ts` is the seam a language fills — a profile and a `resolve.scopes`
entry; the scenarios do not change. The property tier (`e2e/src/properties/`) is metamorphic only —
never a model of the evaluators — and a failing seed shrinks for a long time, so
`FC_END_ON_FAILURE=1` is how to see the failure first.

**Imports use explicit `.js` extensions.** `moduleResolution` is `NodeNext` —
`import { x } from "./thing.js"` referring to `thing.ts` is correct, not a mistake to "fix".

**The resolver is `unrs_resolver`, not `oxc_resolver`**, of which it is a fork. `oxc_*` and it are
pinned exactly in the root `Cargo.toml`, and a bump of either runs `cargo test -p
goodbones-typescript`, whose corpus holds the answers.

**`oxlint` and `@oxlint/plugins` move together**, at one exact version: the vendored anti-slop rules
import the second.

**Two TypeScripts are installed.** `tsc` is `@typescript/native` 7.x; `typescript` 5.x is there for the
editor (`.vscode/settings.json`).

## Conventions

- **Prettier**: double quotes, `printWidth: 100`, semicolons.
- **oxlint**, not ESLint. Local rules live in `scripts/lint-rules/` and are loaded as an oxlint JS
  plugin under the `local/` prefix; `anti-slop/*` is vendored under `tools/oxlint/anti-slop/`
  (provenance and local deviations in its `UPSTREAM.md`). That one is TypeScript, so every oxlint run
  needs `NODE_OPTIONS='--experimental-strip-types --no-warnings'`, which the `lint` scripts set; a bare
  `pnpm exec oxlint` fails to load it. The rules turned off in `.oxlintrc.json` are adoption debt,
  not a judgement on the rule.
- **Conventional commits** are enforced by commitlint.

## Rust workspace

[ADR 3](docs/adr/0003-a-rust-engine.md) decides the engine: the polyglot fact model, the crate
graph and the conventions. [ADR 4](docs/adr/0004-the-cutover.md) decides the cutover to it, under
epic #273: what it supersedes in ADR 3, and where things live. Read both before touching `crates/`.

- **The corpora under `crates/*/tests` are the engine's own snapshots.** The TypeScript engine gave
  the first answers. `UPDATE_CORPUS=1 cargo test -p <crate> --test <name>` rewrites the ones that
  differ and leaves the rest as they were, so read its diff as a change of behaviour. A run that
  rewrote something fails and names the files, so that no run both updates and passes; `1` is the
  only value it takes, and it is refused where `CI` is set (`UPDATE_SCHEMA` is held to the same). The test's
  header says how to add a case, and which are frozen: a table of what Node or npm's `yaml` answers,
  and the ledgers the npm versions wrote. The TypeScript pack's corpus resolves on the disk it is on, so
  it names no real package, only `@corpus/…`.
- **The crates** are `crates/goodbones-{core,js,campaigns,cargo,typescript,rust,browse,cli,lsp}`. The
  core names no other crate; a family or pack names the core (and `goodbones-js` where it runs
  user code); the two hosts (`goodbones-cli`, bin `goodbones`, and `goodbones-lsp`) never name
  each other. `goodbones-browse` is the browser's two models and its server, as a library that
  `goodbones-cli` alone names: it names the core and the campaigns, evaluates nothing, and is
  handed what the CLI's `evaluation.rs` found (`src/browse.rs` there). Its corpus is replayed and rewritten by
  `UPDATE_CORPUS=1 cargo test -p goodbones-cli browse_corpus`. `crates/` has a policy of its own (below).
- **`goodbones browse` serves the page and redraws it** (`modules/live/` in `goodbones-browse`),
  and `browse build --out <dir>` exports it. `pnpm run browse` builds both and runs it here.
  - _The page is inside the bin_, behind the cargo feature `page`, which is off so that a plain
    `cargo build` needs no Node. `pnpm run build:page` builds the page, and `cargo build -p goodbones-cli --features page` embeds it;
    `crates/goodbones-browse/build.rs` is the one place that says where the page is. Without the
    feature `browse` fails with one line. `pnpm run check:rust:page` is clippy and the tests with
    it, and CI's `rust-page` job.
  - _One thread owns the policy_, which is `Rc` all through, and collects again only when a request
    wants what has changed. The server and the watcher are threads that share the documents
    (`latest.rs`). There is no async runtime.
  - _What a collection asked for is what is watched_, there or not. `browse` reads through
    `FileSystemRecorded`, so a new read through the `FileSystem` port is watched by itself. What
    reads past the port is added in `watched_by` (`browse_live.rs` in the CLI): the TypeScript
    resolver's `tsconfig`s, `package.json`s and every name it tries for an import, the walk, the `fn` modules, the `report` files and
    git's state. Not watched: `node_modules/`, what the resolver looks for above the repository, but
    for a `tsconfig`, and what a command reads. A command that writes a watched file redraws again.
  - _The server is ours_, over `std::net`: it bounds its connections, feeds and times, refuses a
    `Host` it was not started for, and looks the page's files up by name in a table.
- **`architecture.yaml` is this repository's policy**, over `crates/` and `browser/`, a Rust scope
  and a TypeScript one: `pnpm run lint:architecture`, in `check:rust`, and so in `precommit` and
  CI's `rust` job. It includes `crates/<crate>/architecture.yaml` for each crate, and
  `browser/architecture.yaml`.
  Every folder is closed, every tier has an allowlist, and there is no baseline: a finding is
  fixed, or allowed at its node beside the reason. Its header lists what it cannot hold, with the
  issues.
  - _Both roots are always named_ (`goodbones check crates browser`): the default is `packages`
    (#301), and over one root the other's nodes are vacant. So `explain` on a file of a campaign's
    scope takes them after the file, and an editor gives `goodbones-lsp`
    `initializationOptions: { "roots": ["crates", "browser"] }`.
  - _The page's imports resolve through its installed packages_, so the policy needs
    `pnpm install` first. A plain `cargo build` does not.
  - _The page's rules_: the two browsers name their own folder and `lib/model.ts`, and
    `Browser.tsx` alone names `lib/data.ts`, which alone may call `fetch`.
  - _One campaign_, `domain-functions-under-the-ceiling` (#272), with its ledger in
    `.architecture-campaigns/`. It counts files, not functions.
  - _A file or a tier_ is a key in its crate's `architecture.yaml`, with an `imports` allowlist of
    what it names today: an allowance nothing uses fails the run. A child's `imports` adds to its
    ancestors'. A `use_cases/` file takes `one-use-case`, a port `port-is-a-trait`, and a
    tier of a crate where something may print (`cli`, `js`, `lsp`) `no-talking`; in the others
    `src/` has it, and a folder's rule holds everything under it.
  - _A crate_ is a `crates/<crate>/architecture.yaml` with its `cargo:` row (what it may depend
    on, by name), its include and an alias in `architecture.yaml`, and its place in the
    `reach` rules, each of which lists crates by alias. Until then it fails as undeclared.
  - _The limits_ are whole or zero on purpose, so that only the change that breaks one meets it:
    every file is under an allowlist and in a closed folder, and residue, vacancy and slack are
    none. Do not move one to make a run green. Where one has to give, state the number beside the
    reason at the limit, in the change that needs it.
  - _What names neither `std::fs` nor `println!`_ (`Path::exists` and its like, `std::io::stdout`)
    is clippy's: `disallowed-methods` in `clippy.toml`, which `check:rust` denies over the
    libraries and the bins only, so tests may use them. An adapter that needs one says
    `#![expect(clippy::disallowed_methods, reason = "…")]`.
  - _A test module in a file of its own_ that reads the disk is named in the exceptions of
    `the-process-is-behind-a-port`: the pack does not see that it is `cfg(test)`.
  - _Before trusting a rule_, plant the violation and watch it fail: the probe check
    proves a rule can fire, not that it fires on what you meant. Then keep it, as an expectation.
- **`architecture.test.yaml` is what that policy is expected to allow and to refuse**, run by
  `pnpm run test:architecture` in `check:rust`: `goodbones test`, over imports and small graphs
  that need not exist. A probe proves that a rule can fire; an expectation, that the policy still
  says what was meant. Write a refusal with `by`, the rule's name as `check --json` prints it, and
  beside it the nearest import that is legal. One that fails after a change to the policy is the
  change's to argue for: do not flip it to make a run green.
  - _The verb_ is `modules/expectations/` in the core, which holds no rule: it hands the policy's
    own evaluators an edge or a graph. A pack's resolver answers `ModuleResolver::stated_target`, how
    it spells a file, a package or a builtin that no import was read for. That has to be what it
    would have answered `resolve`, and a target it never answers is refused with the spelling of the
    one that was meant: judged, it would pass however far the rule is loosened.
  - _An `allowed` has to be the policy's word._ It fails where no rule but those over every file has
    a say (`vacuous` in `--json`), since a misspelled path would pass so. A file under
    an `unrestricted` node is spoken of, and an exception to a rule over every file counts only for
    a target that rule would refuse.
  - _A glob that starts with `**/`_ needs a folder before it (#299), so `**/node_modules/x/**` is
    asked about pnpm's store. `{ external: x }` is spelled as that store; a hoisted path is written
    out in `to`.
- **The `cargo` family** (ADR 3, "The cargo family") is a top-level `cargo` and a `cargo` on a
  tree node, over the workspace's `Cargo.toml` files; `e2e/src/scenarios/cargo.test.ts` runs it. A
  family states its top-level keys through
  `ManifestExtension::manifest_fields` and adds a field to a tree node through `node_fields`, and the CLI's verbs share `evaluation.rs`, which is where a
  family's findings join the tree's.
- **The published JSON Schemas are written from the Rust codecs**, to `schema/`:
  `architecture.schema.json` (the core's keys and every family's), `architecture-node.schema.json`
  (a file the manifest includes), `architecture-test.schema.json` (a file of expectations, from
  `expectations/domain/expectations.rs`) and `conformance.schema.json`. The manifest's `Schema` is the one
  the decoder checks with; what an editor shows for a field is `described("…", schema)` in it. The
  snapshot's is `policy/domain/snapshot_schema.rs`, which a test holds to the struct that is
  printed. A change to any of them is followed by
  `UPDATE_SCHEMA=1 cargo test -p goodbones-cli schema_tests`; `goodbones-cli/src/schema_tests.rs`
  fails while a committed file is behind. A family joins them by joining `families` in the CLI's `composition.rs`.
- **A `fn` module and a `.mjs` manifest run in `goodbones-js`**, an embedded QuickJS with no
  file, network or clock, bounded by `crates/goodbones-js/src/bounds.rs`. What it refuses that
  Node accepts is listed in ADR 3, "The JavaScript sandbox". `rquickjs` is compiled from C, so a
  build needs a C compiler. A host that lives long keeps one `Quarantine` and gives it to every
  `JsEngine`, or a module stuck in a built-in costs it a thread per load.
- **Commands.** `pnpm run check:rust` runs rustfmt's check, a refusal of any inner `#![allow]`, clippy over every target with
  warnings denied, the tests, the crates' own policy and its expectations, all with `--locked`, then cargo-deny; `precommit` runs it
  last, and CI's `rust` job runs it on every pull request and on `main`. `cargo fmt` fixes formatting.
- **`deny.toml` is the supply chain's policy.** `pnpm run lint:deny:rust`, the last step of
  `check:rust`, is `cargo deny --offline --locked --log-level error check bans licenses sources`
  (the level keeps the duplicate-version warnings quiet): a licence allowlist of exactly what the
  tree uses (a new licence is added, with the crate that needs it, by the change that first does,
  and an unused one fails), no wildcard version, no `openssl`, `openssl-sys` or `native-tls`, and
  crates.io only. Those need no network once the crates
  are there, so they answer the same for the same tree; the script fetches first, since a build
  downloads only its own platform's and cargo-deny reads every one. The
  advisories (none ignored, a yanked crate denied) are `pnpm run lint:advisories:rust`, CI's
  `rust-advisories` job, which nothing needs: the RustSec database moves without the repository
  changing, so a new advisory shows there and blocks no merge. Who may depend on whom is the
  `cargo` family's job in `architecture.yaml`, not `deny.toml`'s. Install it with
  `cargo install --locked cargo-deny@0.22.2`, the version CI pins and `deny.toml` is written for.
- **Rust is keg-only on the maintainer's machine**: put `/opt/homebrew/opt/rustup/bin` first on
  `PATH` before anything that runs cargo, including the pre-commit hook.
- **Conventions.** The toolchain is pinned in `rust-toolchain.toml`, edition 2024.
  `unsafe_code` is forbidden workspace-wide, and `[workspace.lints.rust]` warns (so `check:rust`
  denies) `rust_2018_idioms`, `unreachable_pub` (a `pub` item the crate does not export is
  `pub(crate)`; one meant to be public is exported from the crate root), `unused_extern_crates`,
  `unused_import_braces`, `unused_lifetimes`, `unused_macro_rules` and `unused_qualifications`;
  and `#![forbid(unsafe_code)]` heads every target root. The engine never panics: clippy denies `unwrap`, `expect`, `panic!`, `todo!`,
  `unimplemented!`, `unreachable!`, indexing and string slicing. `clippy.toml` exempts tests
  from `unwrap_used`, `expect_used`, `panic` and `indexing_slicing`; clippy has no test
  exemption for `string_slice`, so a `#[cfg(test)]` module that slices strings expects it on
  itself. Nor does the engine panic in a function that answers a `Result`
  (`panic_in_result_fn`): a test asserts in a function that returns nothing, and a helper or
  a fake whose signature is fixed expects the lint at its site. An exception is
  `#[expect(lint, reason = "…")]`, never `#[allow]`: `allow_attributes` and
  `allow_attributes_without_reason` are denied, `check:rust` refuses an inner `#![allow]`
  (which `allow_attributes` does not see), and an expectation the code stops needing fails the build. `dbg!`, `print!` and `eprint!` are denied too (`clippy.toml` lets tests
  use them); a host that writes does it at one place, which carries the `expect` and its
  reason, and `no-talking` in `architecture.yaml` says which tiers may. A match over one
  of our own enums lists its variants, so that a new variant fails to compile where it matters
  (`wildcard_enum_match_arm`, which sees a wildcard arm at the top of a `match` only, not a `_`
  nested in `Some(..)`, nor `matches!` or `if let`); a match over a foreign `#[non_exhaustive]` or sprawling one (a
  syn or oxc tree, `io::ErrorKind`) expects the lint on its fn, beside the reason, never on a
  module that also matches over one of ours. A shared pointer is cloned as `Arc::clone(&x)`
  (`clone_on_ref_ptr`), a `&str` is owned with `to_owned()` (`str_to_string`), a `PartialEq`
  that can be `Eq` derives it (`derive_partial_eq_without_eq`), and no clone is left that
  nothing needs (`redundant_clone`, a nursery lint: a false positive takes a site `expect`). Errors are `thiserror` types. Every third-party crate is pinned exactly (`=x.y.z`)
  in `[workspace.dependencies]` by the change that first uses it, and `Cargo.lock` is
  committed. `[workspace.lints.cargo] unused_dependencies = "deny"` fails the build on a
  dependency a crate does not use (`-- -D warnings` does not reach Cargo's own lint), so a
  skeleton names the crates it may use with `use x as _;` until it uses them. The workspace
  runs `clippy::pedantic`; a pedantic lint whose fixes read worse everywhere is allowed in
  `[workspace.lints.clippy]` beside its reason (`cast_precision_loss`, since the engine's
  numbers are JavaScript numbers; `case_sensitive_file_extension_comparisons`, since the engine
  compares extensions as written; and the rest listed there), and one site that must differ
  expects the lint on its fn, beside the reason. A function is at most 120 lines
  (`too-many-lines-threshold` in `clippy.toml`): one longer is split, unless the split reads
  worse (a state machine, a dispatcher, a table), and then it expects `too_many_lines`. `trivial-copy-size-limit` is 8 bytes on
  every target, and proper names a doc comment uses are in `doc-valid-idents`.

## Releasing

A pushed tag `v<version>` releases the binaries, and `RELEASE.md` says how. The maintainer pushes it:
never push a tag or create a release, not even to test. `.github/workflows/release-dry-run.yml` runs
the same build on a pull request that touches the workflows, `install.sh`, `scripts/release/` or
`Cargo.toml`. Consumers commit copies of `install.sh`, so its header is a contract with releases to
come. The scripts' tests are `scripts/release/*.test.sh`.
