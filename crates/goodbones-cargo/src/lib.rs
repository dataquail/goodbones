#![forbid(unsafe_code)]
//! The cargo family, a `PolicyExtension`: what a `Cargo.toml` may say.
//!
//! ADR 3 (`docs/adr/0003-a-rust-engine.md`, "The cargo family") has the vocabulary. This is the
//! one family only the Rust engine carries: the TypeScript bin refuses its keys.
//!
//! A host composes it in three steps:
//! 1. it hands [`cargo_extension`] to `load_policy`, beside its other extensions;
//! 2. it implements [`CargoWorkspaceClient`] over whatever reads its `Cargo.toml` files;
//! 3. it adds what [`evaluate_manifests_use_case`] answers for [`cargo_of`] the policy to the
//!    violations of the tree.

mod extension;
pub mod modules;
pub mod testing;

pub use extension::{CargoExtension, cargo_extension, cargo_of};
pub use modules::manifests::domain::finding::ManifestFindings;
pub use modules::manifests::domain::ports::{CargoWorkspaceClient, WorkspaceUnreadable};
pub use modules::manifests::domain::workspace::{
    CargoCrate, CargoDependency, CargoDependencyKind, CargoWorkspace, CrateRoot,
};
pub use modules::manifests::use_cases::ask_rules::ask_rules_use_case;
pub use modules::manifests::use_cases::evaluate_manifests::{
    CargoError, evaluate_manifests_use_case,
};
pub use modules::manifests::use_cases::explain_manifest::{
    ManifestExplanation, explain_manifest_use_case,
};
