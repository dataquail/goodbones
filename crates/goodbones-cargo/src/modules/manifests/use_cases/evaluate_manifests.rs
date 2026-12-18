//! Every member's `Cargo.toml`, held to the policy. The whole workspace is judged whatever
//! folders a host was asked about: the rules are about the crates, not the walked files.

use std::collections::BTreeSet;

use goodbones_core::kernel::violation::Violation;
use goodbones_core::ports::FileSystem;

use crate::modules::manifests::domain::allowlist::allowlist_findings;
use crate::modules::manifests::domain::checks::check_findings;
use crate::modules::manifests::domain::finding::violations_of;
use crate::modules::manifests::domain::policy::{CargoPolicy, CheckKind};
use crate::modules::manifests::domain::ports::{CargoWorkspaceClient, WorkspaceUnreadable};
use crate::modules::manifests::domain::slack::slack_findings;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CargoError {
    #[error("the manifest's `cargo` rules need the workspace, which cannot be read: {0}")]
    Workspace(#[from] WorkspaceUnreadable),
    /// A manifest left out, or taken in part: judging the rest would pass it unseen.
    #[error("the manifest's `cargo` rules cannot judge what they cannot read:\n{0}")]
    Unread(String),
}

/// How deep the walk for manifests goes, which only a cycle of symbolic links reaches.
const DEEPEST: usize = 40;

/// Every `Cargo.toml` under a folder. Skipped are hidden folders, `node_modules`, and a build's
/// output, told by the `CACHEDIR.TAG` cargo writes rather than by its name.
fn manifests_under(fs: &dyn FileSystem, dir: &str, depth: usize, out: &mut BTreeSet<String>) {
    let names = fs.list(dir);
    if depth > DEEPEST || names.iter().any(|one| one == "CACHEDIR.TAG") {
        return;
    }
    for name in names {
        let path = if dir.is_empty() {
            name.clone()
        } else {
            format!("{dir}/{name}")
        };
        if name == "Cargo.toml" {
            out.insert(path);
        } else if !name.starts_with('.') && name != "node_modules" {
            manifests_under(fs, &path, depth + 1, out);
        }
    }
}

pub fn evaluate_manifests_use_case(
    policy: &CargoPolicy,
    client: &dyn CargoWorkspaceClient,
    fs: &dyn FileSystem,
) -> Result<Vec<Violation>, CargoError> {
    if policy.is_empty() {
        return Ok(Vec::new());
    }
    let workspace = client.workspace(&policy.manifest)?;
    if !workspace.unread.is_empty() {
        let lines: Vec<String> = workspace
            .unread
            .iter()
            .map(|(file, why)| format!("  {file}: {why}"))
            .collect();
        return Err(CargoError::Unread(lines.join("\n")));
    }
    let mut manifests = BTreeSet::new();
    for check in &policy.checks {
        if let CheckKind::Members(within) = &check.kind {
            for folder in within.folders() {
                manifests_under(fs, &folder, 0, &mut manifests);
            }
        }
    }
    let manifests: Vec<String> = manifests.into_iter().collect();
    let mut findings = check_findings(policy, &workspace, &manifests);
    findings.extend(allowlist_findings(
        &policy.allowlists,
        &policy.features,
        &workspace,
    ));
    findings.extend(slack_findings(policy, &workspace));
    Ok(violations_of(findings))
}
