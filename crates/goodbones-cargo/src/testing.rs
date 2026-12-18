//! A fake of the family's port.

use crate::modules::manifests::domain::ports::{CargoWorkspaceClient, WorkspaceUnreadable};
use crate::modules::manifests::domain::workspace::CargoWorkspace;

/// One workspace, whatever manifest is named; `None` is one that cannot be read.
#[derive(Debug, Clone, Default)]
pub struct CargoWorkspaceFake(pub Option<CargoWorkspace>);

impl CargoWorkspaceClient for CargoWorkspaceFake {
    fn workspace(&self, manifest: &str) -> Result<CargoWorkspace, WorkspaceUnreadable> {
        self.0
            .clone()
            .ok_or_else(|| WorkspaceUnreadable(format!("no `{manifest}`")))
    }
}
