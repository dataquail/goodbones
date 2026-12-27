//! Every member's `Cargo.toml`, held to the policy. The whole workspace is judged whatever
//! folders a host was asked about: the rules are about the crates, not the walked files.

use std::collections::BTreeSet;

use goodbones_core::ports::FileSystem;

use crate::modules::manifests::domain::allowlist::{allowlist_findings, cfg_findings};
use crate::modules::manifests::domain::checks::check_findings;
use crate::modules::manifests::domain::finding::{ManifestFindings, violations_of};
use crate::modules::manifests::domain::policy::{CargoPolicy, CheckKind, is_skipped};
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

/// Every `Cargo.toml` under a folder. Skipped are hidden folders, `node_modules`, symbolic links
/// (what one names is walked where it is, or is not the repository's), and a build's output: the
/// workspace's own by its name, and any other by the `CACHEDIR.TAG` cargo writes.
fn manifests_under(fs: &dyn FileSystem, dir: &str, output: &str, out: &mut BTreeSet<String>) {
    let names = fs.list(dir);
    if dir == output || names.iter().any(|one| one == "CACHEDIR.TAG") {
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
        } else if !is_skipped(&name) && !fs.is_link(&path) {
            manifests_under(fs, &path, output, out);
        }
    }
}

pub fn evaluate_manifests_use_case(
    policy: &CargoPolicy,
    client: &dyn CargoWorkspaceClient,
    fs: &dyn FileSystem,
) -> Result<ManifestFindings, CargoError> {
    if policy.is_empty() {
        return Ok(ManifestFindings::default());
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
                manifests_under(fs, &folder, &policy.output(), &mut manifests);
            }
        }
    }
    // A member may be reached through a link (`crates -> real`), and the walk finds it where it is.
    let members: BTreeSet<String> = workspace
        .crates
        .iter()
        .filter(|one| one.member && !manifests.is_empty())
        .map(|one| fs.real_path(&one.manifest()))
        .collect();
    let manifests: Vec<String> = manifests
        .into_iter()
        .filter(|one| !members.contains(&fs.real_path(one)))
        .collect();
    let mut findings = check_findings(policy, &workspace, &manifests);
    findings.extend(allowlist_findings(
        &policy.allowlists,
        &policy.features,
        &workspace,
    ));
    findings.extend(cfg_findings(&policy.cfgs, &workspace));
    findings.extend(slack_findings(policy, &workspace));
    Ok(violations_of(findings))
}
