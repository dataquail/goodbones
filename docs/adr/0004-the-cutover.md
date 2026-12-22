# 4. The cutover to the Rust engine

Status: accepted, 2026-12-22. Records the decisions of epic
[#273](https://github.com/dataquail/goodbones/issues/273) and settles where things live after it
([#274](https://github.com/dataquail/goodbones/issues/274)). Supersedes the parts of
[ADR 3](0003-a-rust-engine.md) named below, each at the point it says. Later sub-issues of the
epic cite this ADR and do not reopen it.

## Context

goodbones enforces architecture, and runs multi-step mechanical refactors (campaigns), for many
languages: TypeScript and Rust today, others later. So it is first a command-line tool, and
everything else shares that tool's core.

Epic [#162](https://github.com/dataquail/goodbones/issues/162) built the Rust engine at parity
with the TypeScript one and left the cutover out. The Rust engine ships nowhere: there is no
published crate and no released binary, and the npm packages still run the TypeScript engine.
Until that engine goes, each change is made twice or waits.

There is nothing to migrate gracefully. Every user is a repository the maintainer controls, and
each pins an exact npm version that stays on the registry. So the cutover breaks everything at
once, with no alias, shim, deprecation notice or compatibility mode.

## Decision

### The epic's decisions (settled in #273, recorded here)

1. **The product is a binary named `goodbones`,** with `goodbones-lsp` beside it in the same
   archive. The `architecture` name goes, with no alias. File names and state on disk stay:
   `architecture.yaml`, `.architecture-campaigns/`, the baseline, and the `ARCHITECTURE_*`
   environment variables.
2. **The channel is GitHub releases:** prebuilt archives with checksums, and an install script
   that takes an exact version. There is no npm wrapper, crates.io release or Homebrew formula.
3. **The TypeScript engine is deleted:** `packages/{core,campaigns,typescript,ast-grep,cli,oxlint}`
   and npm publishing. Nothing new is published to npm. Published versions are neither
   unpublished nor deprecated.
4. **The oxlint plugin is deleted, not ported.** `goodbones check` is the gate, and
   `goodbones-lsp` is the editor's feedback.
5. **The browser becomes `goodbones browse`.** The React page stays. Its server and models move
   to Rust, in a library crate, `goodbones-browse`, that the CLI composes. The built page is
   embedded behind a cargo feature that is off by default, so a plain `cargo build` needs no
   Node. Release builds turn it on, and a build without it says so when `browse` is run.
6. **Policy tests become a verb, `goodbones test`,** because consumer repositories import
   `@goodbones/core` to do this today.
7. **The e2e suite stays and is the arbiter,** against the Rust binary only. It stays in
   TypeScript, under vitest.
8. **One version for the whole workspace,** in `[workspace.package]`. The first release is
   `0.2.0`.
9. **No other behaviour changes in the epic.** Behaviour the Rust engine copied from the
   TypeScript one for parity's sake is fixed afterwards, with one engine to change.

### What this supersedes in ADR 3

- **"The TypeScript engine is the oracle"** (its Decision 1), and matching the oracle where it
  looks wrong (its Decision 8), end when the deletion
  ([#279](https://github.com/dataquail/goodbones/issues/279)) lands, and not before. Decision 9
  above then holds inherited behaviour still until the epic is done.
- **The parity contract** becomes the e2e suite's own assertions and the committed corpora under
  `crates/*/tests`. What it covers does not change: `--json` output, exit codes, fingerprints and
  the bytes of written files. It ends in two steps.
  [#278](https://github.com/dataquail/goodbones/issues/278) retires the parity list and runs the
  whole suite against the Rust binary. CI's `engines-agree` job goes on comparing the two bins
  until #279 removes it with the engine it compares.
- **The crate graph** gains `goodbones-browse` (below). ADR 3 gives both hosts "every crate
  above". `goodbones-cli`'s row gains the new crate, and `goodbones-lsp`'s stays at the crates it
  names today. The other rows stand.
- **The schemas' owner.** The Rust codecs own the published JSON schemas, and the TypeScript
  generator goes with its engine. New vocabulary no longer has to reach two engines' schemas.
- **The policy of its own under `crates/`** becomes part of the repository's one policy (below).

The rest of ADR 3 stands: the fact model, the packs, the `cargo` family, the YAML reader, the
JavaScript sandbox and the Rust conventions. Where one of those sections points to the TypeScript
engine to define an answer, it still does until #279 lands. From #279 on, the answer is what the
Rust engine gives and the corpora pin.
ADR 2's model of modules, use-cases and ports still shapes the crates. Its plan for moving the
TypeScript packages, and ADR 1's for the CLI, end with those packages.

### Where things live

| What                    | Where               | From                                                      |
| ----------------------- | ------------------- | --------------------------------------------------------- |
| The published schemas   | `schema/`           | [#275](https://github.com/dataquail/goodbones/issues/275) |
| The page's source       | `browser/`          | #279                                                      |
| The repository's policy | `architecture.yaml` | [#283](https://github.com/dataquail/goodbones/issues/283) |

- **`schema/`** holds `architecture.schema.json`, `architecture-node.schema.json` and
  `conformance.schema.json`. There is one manifest schema, composed of every family the binary
  carries, `cargo` included. It replaces both the npm one and `crates/goodbones-cargo/schema/`.
  The public URLs under `/goodbones/schema/` do not change. `packages/core/schema/` and its
  generator are left alone until #279 deletes them.
- **`browser/`** is a private pnpm project, listed in `pnpm-workspace.yaml`, with its own Astro
  build. It imports nothing from the engine: one file of plain types describes the JSON it
  fetches.
- **One root `architecture.yaml`** includes `crates/<crate>/architecture.yaml` for each crate and
  has a node for the page under a TypeScript scope. Between #279 and #283,
  `crates/architecture.yaml` is the only policy here. A TypeScript scope makes the walk see the
  `.ts` and `.svelte` corpora under `crates/*/tests/fixtures`, so those folders take a node, and
  no limit is loosened for them.
- **Private projects take names outside the `@goodbones/` scope,** which belongs to the published
  packages alone. #279 picks them.

### `goodbones-browse` in the crate graph

| Crate              | What it holds                                                | May name (workspace crates) |
| ------------------ | ------------------------------------------------------------ | --------------------------- |
| `goodbones-browse` | the browser's two models, and the server that gives them out | core, campaigns             |

- **Only `goodbones-cli` names it.** It is a library and not a third host, and `goodbones-lsp`
  does not name it.
- **It neither loads nor evaluates a policy.** The CLI hands it the loaded policy, the findings,
  the campaign evaluations and the facts cache, and it returns the models. So the pass that joins
  the families stays in the CLI's `evaluation.rs`, a tree is evaluated once, and `check` does not
  depend on the browser.
- **The server reloads through a port the CLI fills,** since composing a policy takes the packs,
  the JavaScript runtime and the extensions, which are the composition root's.
- **It names no pack.** A loaded policy carries its languages as the core's `dyn Language`. A test
  may take a pack as a dev-dependency, as `goodbones-campaigns` does.
- **How `crates/architecture.yaml` holds the row.** [#276](https://github.com/dataquail/goodbones/issues/276)
  makes these edits with the crate:
  - The crate's `cargo:` row grants the two crates, and only `goodbones-cli`'s grants
    `goodbones-browse`.
  - The new alias joins the `to` of `core-reaches-no-other-crate`,
    `packs-js-and-cargo-reach-no-host-or-campaign`, `campaigns-reach-the-core-and-js` and
    `the-server-never-reaches-the-bin`.
  - A new `reach` rule keeps `goodbones-browse`, its tests aside, from `goodbones-cargo`, the two
    packs and the two hosts. It cannot list `goodbones-js`: `reach` is transitive, and the
    campaigns reach the runtime rightly. The `cargo:` row alone holds that one. The rule may need
    `via: ["@camp/**/tests.rs"]`, as `campaigns-reach-the-core-and-js` has: an import of a
    campaigns module, rather than of an item in it, otherwise reaches the TypeScript pack through
    the campaigns' own tests.
  - The `cargo:` message in `crates/goodbones-lsp/architecture.yaml`, "A host takes every crate but
    the other host", stops being true, and says instead that the server does not take the browser.

### Until the deletion lands

- **The TypeScript engine takes no further changes:** no feature and no fix, only what its
  deletion needs. It is still the oracle, and `engines-agree` still holds the two bins to one
  answer. That is why the rename to `goodbones` comes after the deletion.
- **Removing `engines-agree` needs the maintainer.** It is a required status check in the
  `Protect main` ruleset, with `commitlint`, `lint`, `test`, `check` and `rust`. A pull request
  that removes the job never reports the check, so it cannot merge without a bypass. The maintainer takes
  `engines-agree` out of the ruleset just before #279 merges, and not earlier, since until then it
  is what holds parity. The other five keep their names, whatever runs inside them.

## Consequences

- **Lost: findings inside `oxlint`'s output,** and in an editor through oxlint's extension. A
  repository runs `goodbones check` as a step of its own, and its editor runs `goodbones-lsp`.
- **Lost: the npm library API.** Nothing can import `@goodbones/core` to load a policy, or
  `@goodbones/core/testing` for its fakes. `goodbones test` covers the one use known, a policy's
  own expectations. A use it does not cover has no replacement.
- **Lost: Node as the runtime of `.mjs` manifests and `fn` modules.** Both stay supported, in the
  embedded engine. What it refuses that Node accepts is in ADR 3, "The JavaScript sandbox", and
  now applies to every user.
- **Lost: any platform without a prebuilt binary,** Windows among them. It builds from source or
  does without.
- **Gained:** a repository needs neither Node nor Rust to run `goodbones`, and each change is made
  once.
- **Nothing outside this repository checks the engine any more.** A wrong answer that the suite
  and the corpora do not cover has no second engine to show it, so a gap found while deleting a
  TypeScript test is filled, or filed as an issue, by the change that deletes it.
- Repositories that stay on the npm packages keep working at the versions they pin, and get no
  fixes. The manifest schema at the public URL describes the binary, so it accepts keys those
  versions refuse, `cargo` first.
- A change to the crate graph or to these places is a new ADR, not an edit in a sub-issue.
