//! The pass `check`, `conformance` and `baseline` share: the walked tree, evaluated by the core,
//! and what each family the core does not own finds beside it.

use goodbones_cargo::{CargoWorkspaceClient, cargo_of, evaluate_manifests_use_case};
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_tree::{
    Evaluated, evaluate_tree_use_case,
};
use goodbones_core::ports::FileSystem;

use crate::domain::CliFailure;
use crate::ports::Workspace;

/// The ports a pass reads the tree through.
#[derive(Clone, Copy)]
pub struct Tree<'t> {
    pub file_system: &'t dyn FileSystem,
    pub workspace: &'t dyn Workspace,
    pub cargo: &'t dyn CargoWorkspaceClient,
}

pub fn evaluate(
    policy: &LoadedPolicy<'_>,
    tree: Tree<'_>,
    roots: &[String],
    config_path: &str,
    options: CollectOptions,
) -> Result<Evaluated, CliFailure> {
    let walked = tree
        .workspace
        .source_files(&policy.languages, roots)
        .map_err(|error| CliFailure::new(error.to_string()))?;
    let mut evaluated =
        evaluate_tree_use_case(policy, tree.file_system, walked, config_path, options)
            .map_err(|error| CliFailure::new(error.to_string()))?;
    if let Some(cargo) = cargo_of(policy) {
        let found = evaluate_manifests_use_case(cargo, tree.cargo, tree.file_system)
            .map_err(|error| CliFailure::new(error.to_string()))?;
        evaluated.findings.violations.extend(found);
    }
    Ok(evaluated)
}
