//! `architecture init`: a starter manifest, for a repository that has none.

use goodbones_core::kernel::paths;
use goodbones_core::modules::manifest::infrastructure::manifest_file::MANIFEST_FILENAMES;

use crate::domain::CliFailure;
use crate::ports::{FileWriter, Workspace};

/// The comment that points an editor at the manifest's JSON Schema.
pub const SCHEMA_HEADER: &str = "# yaml-language-server: $schema=https://dataquail.github.io/goodbones/schema/architecture.schema.json\n";

/// One open root that reaches itself, the ceilings at zero, and a comment per section naming the
/// page that explains it (`init.command.ts`, word for word).
const STARTER_BODY: &str = r#"#
# The architecture policy: one manifest of this repository.
# https://dataquail.github.io/goodbones/architecture-rules/manifest/
#
# A key ending in `/` is a folder; anything else is a file. The default is
# tight: a folder admits only the children it lists, and a file may import only
# what it or an ancestor allows. Laxity is opted into, by name, at the node that
# wants it. Quote every glob — `*` and `@` mean something else to YAML bare.

# How an import specifier becomes a file. Every pattern below is matched
# against a resolved path, so this is what makes the rest mean anything.
# https://dataquail.github.io/goodbones/architecture-rules/enforcement/resolution/
resolve:
  scopes:
    - files: ""
      language: typescript
      options: { tsconfig: tsconfig.json }
  unresolved: error

# Violations this repository is carrying while it adopts the policy, keyed by
# fingerprint. Written by `architecture baseline`; the floor only rises.
# https://dataquail.github.io/goodbones/architecture-rules/enforcement/baseline/
baseline: .architecture-baseline.json

# Ceilings on how many tiers may say "not tightened yet". At zero, raising one
# is a line in this file a reviewer sees. The same block takes coverage floors
# and ceilings on what `architecture conformance` measures, once there are
# numbers to write.
# https://dataquail.github.io/goodbones/architecture-rules/enforcement/adoption/
limits:
  unrestricted: 0
  partial: 0

# Refactors the repository is running, each an object: objectives (a
# detector with a ledger under `.architecture-campaigns/` of every place the
# pattern still occurs), over sectors the code births through a perimeter,
# through phases toward an end. Fill one in, then
# `architecture objectives clear <id>` to write its ledgers.
# https://dataquail.github.io/goodbones/architecture-rules/manifest/campaigns/
# campaigns:
#   js-to-ts:
#     why: The strict tsconfig cannot land while any src file is JavaScript.
#     how: Rename to .ts, add types at the module boundary, leave the body alone.
#     scope: { path: "src/**", extensions: [.js, .jsx] }
#     perimeter: file
#     objectives:
#       is-ts:
#         intent: A JavaScript file is one the strict compiler never checks.
#         holdout: file
#         match: { path: { file: "\\.(js|jsx)$" } }
#         probes: { fires: [{ path: src/legacy/util.js }], ignores: [{ path: src/util.ts }] }
#     staleAfter: 14d
#     onComplete: remove

# The repository. One open root, reaching itself and the runtime; run
# `architecture check` to see what else it reaches, and write that down here.
# https://dataquail.github.io/goodbones/architecture-rules/manifest/imports/
tree:
  "src/":
    message: "src/ is the whole program. Nothing in it is layered yet."
    layout: open
    imports:
      message: "This import is not on the allowlist."
      allow: ["src/**", "node:**"]
      # npm packages this tier may reach, by name.
      external: []
    children: {}
"#;

/// The manifests already present, by name, in discovery order.
pub fn present_manifests(workspace: &dyn Workspace) -> Vec<&'static str> {
    MANIFEST_FILENAMES
        .iter()
        .copied()
        .filter(|name| workspace.exists(name))
        .collect()
}

pub fn init_use_case(
    repo_root: &str,
    workspace: &dyn Workspace,
    writer: &dyn FileWriter,
) -> Result<(), CliFailure> {
    let present = present_manifests(workspace);
    if !present.is_empty() {
        return Err(CliFailure::new(format!(
            "{} already exists. `init` writes a starter manifest for a repository that has none, and does not overwrite one.",
            present.join(", ")
        )));
    }
    writer
        .write(
            &paths::resolve(repo_root, "architecture.yaml"),
            &format!("{SCHEMA_HEADER}{STARTER_BODY}"),
        )
        .map_err(CliFailure::new)
}
