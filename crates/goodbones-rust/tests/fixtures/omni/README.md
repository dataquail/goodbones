# omni-template's workspace, in small

What goodbones is held to by omni-template's architecture policy: `architecture.yaml` states all 138
rules of its `cargo xtask arch`, and `architecture.test.yaml` all its cases. Taken at c422f07a.

- **The `Cargo.toml` files** are omni-template's own, unchanged. So its libraries come from where they
  come from there, every grant of the policy is used, and nothing has to be installed: nothing here is
  ever built, or resolved by Cargo.
- **The sources** are those of its `xtask/fixtures/workspace/`, one of each stereotype in `todos`, made to
  name only what the real crates depend on. Beside them are stubs of the crates and files that omni's cases
  over its own tree edit.
- **`architecture.yaml` and `architecture.test.yaml`** hold over omni-template itself too.
- **`parts.test.yaml`** has a plant for each part of an entry: a name in a list, a pattern, a key that
  narrows, the reach of an exception, and the whole of one that has nothing smaller. It holds over
  omni-template too, and a policy that lost a part fails it.
- **`differences.test.yaml`** has the cases where goodbones answers otherwise than the xtask, and
  `engine.test.yaml` more of the engine's edges.

`goodbones-cli/src/omni_tests.rs` runs them, and `omni_parts_tests.rs` takes each part out of the policy.
A new part without a plant fails there, and it lists the few that change nothing, with the reason.
