//! The cargo family's `CargoWorkspaceClient`, over the workspace index the Rust pack reads: the
//! one reader of a `Cargo.toml` in this engine. The index is the pack's own, so a run that also
//! resolves Rust imports reads the workspace once, and a pack over another tree answers for it.

use goodbones_cargo::{
    CargoCrate, CargoDependency, CargoDependencyKind, CargoWorkspace, CargoWorkspaceClient,
    CrateRoot, WorkspaceUnreadable,
};
use goodbones_rust::modules::workspace::domain::cargo_manifest::DependencyKind;
use goodbones_rust::modules::workspace::domain::workspace_index::{
    Crate, Dependency, DependencyTarget,
};
use goodbones_rust::{RustFactExtractor, WorkspaceIndex};

pub(crate) struct CargoWorkspaceLive<'r> {
    extractor: &'r RustFactExtractor<'r>,
}

impl<'r> CargoWorkspaceLive<'r> {
    pub(crate) fn new(extractor: &'r RustFactExtractor<'r>) -> Self {
        Self { extractor }
    }
}

fn dependency_of(index: &WorkspaceIndex, one: &Dependency) -> CargoDependency {
    let (package, workspace) = match &one.target {
        DependencyTarget::InRepository(id) => {
            index.krate(*id).map_or((one.key.clone(), false), |krate| {
                (krate.package.clone(), krate.workspace_member)
            })
        }
        DependencyTarget::Foreign(package) => (package.clone(), false),
    };
    CargoDependency {
        key: one.key.clone(),
        package,
        kind: match one.kind {
            DependencyKind::Normal => CargoDependencyKind::Normal,
            DependencyKind::Dev => CargoDependencyKind::Dev,
            DependencyKind::Build => CargoDependencyKind::Build,
        },
        workspace,
        features: one.features.clone(),
        default_features: one.default_features,
        optional: one.optional,
    }
}

fn crate_of(index: &WorkspaceIndex, one: &Crate) -> CargoCrate {
    CargoCrate {
        dir: one.dir.clone(),
        package: one.package.clone(),
        member: one.workspace_member,
        lints_workspace: one.lints_workspace,
        target_predicates: one.target_predicates.clone(),
        target_triples: one.target_triples.clone(),
        features: one.features.clone(),
        roots: one
            .targets
            .iter()
            .map(|target| CrateRoot {
                file: target.root.clone(),
                forbids_unsafe: target.forbids_unsafe,
            })
            .chain(one.outside_roots.iter().map(|root| CrateRoot {
                file: root.clone(),
                forbids_unsafe: None,
            }))
            .collect(),
        dependencies: one
            .dependencies
            .iter()
            .map(|dependency| dependency_of(index, dependency))
            .collect(),
    }
}

impl CargoWorkspaceClient for CargoWorkspaceLive<'_> {
    fn workspace(&self, manifest: &str) -> Result<CargoWorkspace, WorkspaceUnreadable> {
        let index = self
            .extractor
            .index(manifest)
            .map_err(|error| WorkspaceUnreadable(error.to_string()))?;
        Ok(CargoWorkspace {
            crates: index
                .crates
                .iter()
                .map(|one| crate_of(&index, one))
                .collect(),
            unsafe_code: index.unsafe_code.clone(),
            unread: index.unread.clone(),
        })
    }
}
