//! `architecture conformance`: the tree measured against the manifest, which never fails.

use goodbones_core::kernel::ordering::Collation;
use goodbones_core::modules::baseline::domain::ports::BaselineRepository;
use goodbones_core::modules::policy::domain::check::{CampaignsInput, ReportInput};
use goodbones_core::modules::policy::domain::report::Snapshot;
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::conformance_snapshot::conformance_snapshot_use_case;
use goodbones_core::ports::FileSystem;

use crate::domain::CliFailure;
use crate::ports::Workspace;
use crate::use_cases::evaluation::evaluate;

pub fn conformance_use_case(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    workspace: &dyn Workspace,
    baselines: &dyn BaselineRepository,
    roots: &[String],
    config_path: &str,
    collation: &Collation,
) -> Result<Snapshot, CliFailure> {
    // The snapshot counts cycles and orders violations by the graph, so it is always built.
    let evaluated = evaluate(
        policy,
        file_system,
        workspace,
        roots,
        config_path,
        CollectOptions { graph: true },
    )?;
    let manifest = workspace.manifest_identity(config_path);
    let campaigns = CampaignsInput::default();
    conformance_snapshot_use_case(
        policy,
        baselines,
        &evaluated.findings,
        ReportInput {
            roots,
            files: &evaluated.files,
            manifest: &manifest,
            campaigns: &campaigns,
        },
        collation,
    )
    .map_err(|error| CliFailure::new(error.to_string()))
}
