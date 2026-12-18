# The strangler's seeded faults

`faults.json` is what the TypeScript bin says about the faults, controls and probes of
[experiment 1](https://github.com/dataquail/hapi-nest-strangler/blob/bc566b0c2f79c0084c0ff09e1f6714bb0c680d81/docs/plan/campaign-experiments/01-seeded-faults.md)
of `dataquail/hapi-nest-strangler`. `scripts/rust-parity/dump-strangler-faults.mjs` records it, and
`crates/goodbones-cli/tests/campaign_verbs_corpus.rs` replays it through the Rust bin. Each fault is
asked about in the ledger mode (the working tree) and the exact one (`--base`), as text and as
`--json`, and then `check` is.

**What it is taken from.** The campaign, the harness and the faults are that repository's at
`bc566b0c2f79c0084c0ff09e1f6714bb0c680d81`; the sector is its `campaign/billing-*` stack.

**What is reduced.** The repository here is one sector, `billing`, climbing the same nine phases a
layer at a time. Its service and routes keep the writes, emits and handlers the objectives read, and
little else; the Nest side is a file per thing an objective looks for. The objective
`no-role-checks-in-routes`, the phases' `concessions` and the other sectors are left out.

**Built-in terms in place of `fn`.** The Rust engine does not run `fn` modules on this branch, so
three objectives ask the same question another way:

| Objective               | There                 | Here                                                                             | Faults that lean on it |
| ----------------------- | --------------------- | -------------------------------------------------------------------------------- | ---------------------- |
| `no-cross-module-reach` | `fn` crossModuleReach | `syntax`: a string naming a sibling module's folder                              | F7                     |
| `shared-state-split`    | `fn` sharedStateSplit | `syntax`: a local write route in a list that also forwards one; a match per route | F5                     |
| `hapi-lines`            | `fn` hapiLines        | `lines`, which counts the Nest files too                                         | none                   |

**The outcomes**, which the script states and refuses to record without:

| Outcome                      | Cases                                |
| ---------------------------- | ------------------------------------ |
| `back`, exit 1               | F1b, F2, F3, F5, F7, F8              |
| `ahead`, exit 1              | F4 (P6 is F4)                        |
| advised, exit 0              | F1, F6                               |
| conceded, in sight, exit 0   | F11, F11b (which revokes `backfilled`) |
| quiet, exit 0                | F9, F10, P1, P5                      |
| the sector is not mentioned  | P2, P3, P4: no file of it is touched |

F9 and F10 are the controls: an import the architecture lint refuses and a mistake only a review
sees. The lint's side of F9 is not reproduced.
