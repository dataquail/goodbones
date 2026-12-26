//! The rules of the family that have a say in what was planted, for `test`.

use std::collections::BTreeSet;

use crate::modules::manifests::domain::policy::{CargoPolicy, CheckKind, SLACK};
use crate::modules::manifests::domain::workspace::CargoWorkspace;

const MANIFEST: &str = "Cargo.toml";

/// The folder of a `Cargo.toml`, `""` at the root.
fn crate_folder(file: &str) -> Option<&str> {
    match file.strip_suffix(MANIFEST)? {
        "" => Some(""),
        folder => folder.strip_suffix('/'),
    }
}

/// The names of the rules that `written` or `removed`, files of the tree, could make report. An
/// allowlist is about the crates of its node, and a rule of the features, a check of the whole
/// workspace and the slack about every `Cargo.toml`.
pub fn ask_rules_use_case(
    policy: &CargoPolicy,
    workspace: &CargoWorkspace,
    written: &[String],
    removed: &[String],
) -> BTreeSet<String> {
    let folders: Vec<&str> = written.iter().filter_map(|one| crate_folder(one)).collect();
    let is_any = !folders.is_empty() || removed.iter().any(|one| crate_folder(one).is_some());
    let roots = || workspace.crates.iter().flat_map(|one| &one.roots);
    let is_root = || roots().any(|root| written.contains(&root.file));
    let mut out = BTreeSet::new();
    let allowlists = policy.allowlists.iter().filter(|rule| {
        folders
            .iter()
            .any(|dir| rule.selector.select(dir).is_some())
    });
    out.extend(allowlists.map(|rule| rule.name.clone()));
    if is_any {
        out.extend(policy.features.iter().map(|rule| rule.name.clone()));
        out.extend(policy.slack.iter().map(|_| SLACK.to_owned()));
    }
    out.extend(
        policy
            .checks
            .iter()
            .filter(|check| match check.kind {
                CheckKind::ForbidUnsafe => is_any || is_root(),
                CheckKind::Declared(_)
                | CheckKind::Members(_)
                | CheckKind::NoRenames
                | CheckKind::Lints
                | CheckKind::WorkspaceForbidsUnsafe => is_any,
            })
            .map(|check| check.name.clone()),
    );
    out
}
