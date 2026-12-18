//! What the family asks of a host.

use crate::modules::manifests::domain::workspace::CargoWorkspace;

/// A workspace whose root manifest could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct WorkspaceUnreadable(pub String);

/// The `Cargo.toml` files of one tree. Each host writes its own over the reader it has, since
/// this crate names no language pack (ADR 3): the whole adapter is a conversion to
/// [`CargoWorkspace`]. A host in base mode hands in one over the tree git holds at a ref.
pub trait CargoWorkspaceClient {
    /// The workspace whose root manifest is at `manifest`, repo-relative.
    fn workspace(&self, manifest: &str) -> Result<CargoWorkspace, WorkspaceUnreadable>;
}
