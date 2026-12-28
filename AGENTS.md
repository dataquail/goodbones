# CLAUDE.md

Guidance for coding agents working in this repository.

## What this is

Architecture-policy tooling for many languages: a policy written as one manifest, `architecture.yaml`,
enforced by one Rust binary, `goodbones`. Its families are the per-file ones (`imports`, `exports`,
`members`, `surface`, `structure`), `graph`, the `limits` ratchets, `cargo` and `campaigns`.

- **`crates/`**: the engine and its two hosts, the bin and the language server.
- **`browser/`** (`goodbones-page`): the page `goodbones browse` serves.
- **`e2e/`** (`goodbones-e2e`): the bin as a user runs it, over generated repositories.
- **`website/`** (`goodbones-website`): the docs site. How a feature behaves is written there.
- **`schema/`**: the published JSON Schemas, written from the Rust codecs.

[ADR 3](docs/adr/0003-a-rust-engine.md) decides the engine, and
[ADR 4](docs/adr/0004-the-cutover.md) where things live and what it supersedes. Read both before
touching `crates/`; a change to what they decide is a new ADR.
[ADR 7](docs/adr/0007-what-a-file-says-and-the-rules-over-it.md) decides the facts and the keys over them:
read it before adding either.

## Commands

```bash
pnpm run precommit        # lint, test, check and check:rust: the pre-commit hook, and most of CI
pnpm lint                 # oxlint over browser/ and e2e/. Warnings are tolerated; errors are not
pnpm run test             # the page's tests
pnpm run check            # typecheck browser/ and e2e/, build the page and the docs site
pnpm run check:rust       # fmt, clippy, tests, the policy and its expectations, cargo-deny
pnpm run check:rust:page  # clippy and the tests with the page in the bin; build:page first
pnpm run lint:architecture && pnpm run test:architecture   # the policy alone
pnpm run browse           # the browser over this repository
pnpm run dev:page         # Astro's dev server on 4322, proxied to a running `browse`

pnpm run e2e              # in CI, not in precommit. It makes a release build first
GOODBONES_BIN=target/debug/goodbones pnpm --dir e2e run e2e     # a bin built already
FC_NUM_RUNS=3 FC_END_ON_FAILURE=1 pnpm run e2e   # the property tier, before it shrinks for long
FC_SEED=<n> FC_NUM_RUNS=1 pnpm run e2e           # replay one property failure
UPDATE_CORPUS=1 cargo test -p goodbones-core --test differential   # rewrite recorded answers, and fail
UPDATE_SCHEMA=1 cargo test -p goodbones-cli schema_tests           # rewrite schema/, and fail
```

Rust is keg-only on the maintainer's machine: put `/opt/homebrew/opt/rustup/bin` first on `PATH`
before anything that runs cargo, `git commit` included.

## Things that will bite you

- **A test that runs git strips `GIT_*` from its environment.** Under a hook, `GIT_DIR` wins over the
  working directory, and the test works on this repository instead of its fixture.
- **Imports use explicit `.js` extensions**: `./thing.js` is `thing.ts` under `NodeNext`, not a mistake.
- **`NODE_PATH` changes what the TypeScript pack resolves** (#294), and pnpm sets it. `e2e/src/cli.ts`
  runs the bin without it.
- **e2e generates its repositories** in a realpath'd temp directory, externals stubbed. Assert on
  `--json`, an exit code or a written file, not on prose. `profile.ts` is the seam a language fills.
  The property tier is metamorphic only, never a model of the evaluators.
- **The page's types are written by hand** (`browser/src/components/lib/model.ts`). `model.test.ts`
  beside it holds them to what the engine's corpora record.
- **What is read past the `FileSystem` port joins `watched_by`** (`goodbones-cli/src/browse_live.rs`),
  or its edit does not redraw. A read through the port is watched by itself. One thread owns the policy, which is `Rc` all through; there is no async
  runtime.
- **`unrs_resolver` is not `oxc_resolver`**, of which it is a fork. A bump of it or of an `oxc_*` crate
  runs `cargo test -p goodbones-typescript`, whose corpus holds the answers.
- **`oxlint` and `@oxlint/plugins` move together**, at one exact version. A bare `pnpm exec oxlint` fails
  to load the vendored rules: the scripts set the `NODE_OPTIONS` they need.
- **Two TypeScripts are installed**: `tsc` is `@typescript/native` 7.x, and 5.x is the editor's.

## The policy over this repository

`architecture.yaml` includes one file for each crate and `browser/architecture.yaml`. Every folder is
closed, every tier has an allowlist, and there is no baseline: a finding is fixed, or allowed at its
node beside the reason. The header lists what it cannot hold.

- **Always name both roots**, `goodbones check crates browser`: over one, the other's nodes are vacant.
  `explain` takes them after the file, and `goodbones-lsp` as `initializationOptions.roots`. It needs
  `pnpm install`, since the page's imports resolve through its packages.
- **A new file or tier needs its node**: a key in its crate's `architecture.yaml`, whose `imports` name
  what it uses today, since an unused allowance fails too. A child's add to its ancestors'. A
  `use_cases/` file takes `one-use-case`, a port `port-is-a-trait`. In `cli`, `js` and `lsp` each tier
  that must not print takes `no-talking`; in the other crates `src/` has it already.
- **A new crate** needs its own `architecture.yaml` with a `cargo:` row, an include and an alias in the
  root one, and its place in the `reach` rules, which list crates by alias.
- **Never move a limit to make a run green.** They are whole or zero so that only the change that breaks
  one meets it. Where one has to give, write the reason beside the number.
- **A test module in a file of its own** that reads the disk is named in the exceptions of
  `the-process-is-behind-a-port`: the pack does not see that it is `cfg(test)`.
- **Plant the violation before trusting a rule.** A probe proves that it can fire, not that it fires on
  what you meant. Then keep it in `architecture.test.yaml`: the refusal with `by`, and the nearest legal
  import beside it. When one fails after a change to the policy, argue for the change; don't flip it. An
  `allowed` that no rule has a say in fails too (`vacuous`): look for a misspelled path.

## Working in the crates

- **Who names whom.** The core names no other crate. A family or a pack names the core, and
  `goodbones-js` where it runs user code. The two hosts never name each other, and only the CLI names
  `goodbones-browse`, which evaluates nothing: it draws what the CLI's `evaluation.rs` found.
- **The corpora under `crates/*/tests` are the engine's own snapshots.** Read the diff `UPDATE_CORPUS`
  makes as a change of behaviour. A run that rewrote something fails and names the files, so run it again
  without the variable; only `1` updates, and never where `CI` is set. `UPDATE_SCHEMA` is the same.
  The browser's corpus is `-p goodbones-cli browse_corpus`. Each test's header says how to add a case, and which are frozen.
- **A family** states its manifest keys through `ManifestExtension`, joins `families` in the CLI's
  `composition.rs`, and its findings join the tree's in `evaluation.rs`. What an editor shows for a key is
  `described("…", schema)` in its codec.
- **A pack's resolver** answers `ModuleResolver::stated_target` for `goodbones test` as it would have
  answered `resolve`, and refuses a target it never answers: judged, that one passes whatever the rule.
- **`plants` are judged by `check`'s own pass** over files held in memory (`goodbones-cli/src/planted.rs`),
  so whatever a pack or a family reads goes through the `FileSystem` port, or `test` does not see it
  planted. A family says which of its rules have a say in a planted file, or an `allowed` proves nothing.
- **A pack says when it could not parse a file** (`Extraction::unparsed`), and only then. `check` fails on
  it, and holds every campaign that reads a parse ([ADR 6](docs/adr/0006-a-file-that-does-not-parse.md)).
  A resolver says it of what it reads by itself, and `unsure` is for what may be valid. A new detector
  term answers `reads_a_parse`, and joins the table in `e2e/src/scenarios/holdouts-kept.test.ts`.
- **`.mjs` manifests and `fn` modules run in QuickJS** (`goodbones-js`): no file, network or clock, bounded
  by `bounds.rs`. A build needs a C compiler. A host that lives long gives every `JsEngine` one
  `Quarantine`, or a stuck module costs it a thread at each load.
- **The page is in the bin only with the cargo feature `page`**, so a plain `cargo build` needs no Node.
- **Campaign ledgers only shrink on their own.** `objectives clear` reconciles, and `objectives concede
--reason` is the one way a holdout is added. A phase is hashed by what it asks, never by its index. A
  diff is judged by the phase its sector stood at before it. `ARCHITECTURE_NOW` pins the clock.

Conventions the lints do not explain by themselves (`Cargo.toml` and `clippy.toml` give the reasons):

- **The engine never panics**: no `unwrap`, `expect`, `panic!`, or indexing outside tests. String slicing
  is denied in tests too: a test module that slices expects the lint on itself. Errors are `thiserror`
  types.
- **An exception is `#[expect(lint, reason = "…")]`**, never `#[allow]`, at the narrowest site.
- **A match over our own enum lists its variants**, also where the lint cannot see: a `_` inside
  `Some(..)`, `matches!`, `if let`. One over a foreign `#[non_exhaustive]` enum expects the lint on its fn.
- **A `pub` item the crate does not export is `pub(crate)`.** A function has at most 120 lines.
- **A dependency** is pinned exactly in `[workspace.dependencies]` by the change that first uses it. A new
  licence goes in `deny.toml` in that change, and an unused one fails.

## Docs, commits and releases

- **A pull request into `main` skips the CI jobs its files cannot affect,** by `scripts/ci/affected.sh`. A job that
  begins to read `docs/`, `website/` or `e2e/` is added there.
- **Conventional commits**, enforced by commitlint: no sentence-case subject. Prettier: double quotes,
  `printWidth` 100.
- **Run a command before the docs show it**, and link a known limit to its issue. The site's build
  checks its links, and the docs URLs written in `crates/` and `schema/`: `goodbones init` puts some in
  users' manifests, so a page that moves leaves a redirect in `website/astro.config.mjs`.
- **Never push a tag or create a release**, not even to test. The maintainer does, as
  [RELEASE.md](RELEASE.md) says; the site is deployed by hand after it.
- **`install.sh`'s header is a contract**: consumers commit copies of it, which install releases to come.
