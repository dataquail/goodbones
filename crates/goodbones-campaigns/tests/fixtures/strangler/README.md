# The strangler's seeded faults

`faults.json` is what the bin says about the faults, controls and probes of
[experiment 1](https://github.com/dataquail/hapi-nest-strangler/blob/bc566b0c2f79c0084c0ff09e1f6714bb0c680d81/docs/plan/campaign-experiments/01-seeded-faults.md)
of `dataquail/hapi-nest-strangler`. The TypeScript bin recorded it first, and
`crates/goodbones-cli/tests/campaign_verbs_corpus.rs` replays it and says how to rewrite it. Each fault is
asked about in the ledger mode (the working tree) and the exact one (`--base`), as text and as
`--json`, and then `check` is.

**What it is taken from.** The campaign, the harness and the faults are that repository's at
`bc566b0c2f79c0084c0ff09e1f6714bb0c680d81`; the sector is its `campaign/billing-*` stack.

**What is reduced.** The repository here is one sector, `billing`, climbing the same nine phases a
layer at a time. Its service and routes keep the writes, emits and handlers the objectives read, and
little else; the Nest side is a file per thing an objective looks for. The objective
`no-role-checks-in-routes`, the phases' `concessions` and the other sectors are left out.

**The `fn` terms are that repository's own.** The scenarios' `campaigns/strangle-hapi.mjs` is
its module, unchanged: `crossModuleReach` (F7), `sharedStateSplit` (F5) and
`hapiLines`.

**The outcomes**, which the test states beside the recording, so that rewriting it cannot hide a fault
that is no longer caught:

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
