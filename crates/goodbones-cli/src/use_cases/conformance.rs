//! `architecture conformance`: the tree measured against the manifest, which never fails.

use goodbones_core::modules::baseline::domain::ports::BaselineRepository;
use goodbones_core::modules::policy::domain::check::ReportInput;
use goodbones_core::modules::policy::domain::report::Snapshot;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::conformance_snapshot::conformance_snapshot_use_case;

use crate::campaigns::campaigns_said;
use crate::domain::CliFailure;
use crate::evaluation::Tree;

pub(crate) fn conformance_use_case(
    tree: &Tree<'_, '_>,
    baselines: &dyn BaselineRepository,
    config_path: &str,
) -> Result<Snapshot, CliFailure> {
    // The snapshot counts cycles and orders violations by the graph, so it is always built.
    let found = tree.findings(config_path, &tree.facts(), CollectOptions { graph: true })?;
    let said = campaigns_said(tree.policy, &found.campaigns)?;
    let manifest = tree.workspace.manifest_identity(config_path);
    conformance_snapshot_use_case(
        tree.policy,
        baselines,
        &found.tree.findings,
        ReportInput {
            roots: tree.roots,
            files: &found.tree.files,
            manifest: &manifest,
            campaigns: &said.input,
        },
        tree.collation,
    )
    .map_err(|error| CliFailure::new(error.to_string()))
}
