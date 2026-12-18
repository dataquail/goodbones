//! The checks on the workspace as a whole.

use goodbones_core::kernel::paths;

use crate::modules::manifests::domain::finding::Finding;
use crate::modules::manifests::domain::policy::{CargoPolicy, Check, CheckKind};
use crate::modules::manifests::domain::workspace::CargoWorkspace;

impl Check {
    fn finding(&self, file: String, subject: Option<&str>, detail: String) -> Finding {
        Finding {
            rule: self.name.clone(),
            message: self.message.clone(),
            detail,
            file,
            subject: subject.map(ToOwned::to_owned),
        }
    }
}

/// The folder a `Cargo.toml` is in.
fn folder_of(manifest: &str) -> &str {
    manifest
        .strip_suffix("Cargo.toml")
        .unwrap_or(manifest)
        .trim_end_matches('/')
}

/// `manifests` is every `Cargo.toml` the tree holds where the `members` check looks.
pub fn check_findings(
    policy: &CargoPolicy,
    workspace: &CargoWorkspace,
    manifests: &[String],
) -> Vec<Finding> {
    let mut out = Vec::new();
    let members = || workspace.crates.iter().filter(|one| one.member);
    for check in &policy.checks {
        match &check.kind {
            CheckKind::Declared(within) => {
                for krate in members().filter(|one| within.holds(&one.dir)) {
                    let declared = policy
                        .allowlists
                        .iter()
                        .any(|one| one.selector.select(&krate.dir).is_some());
                    if !declared {
                        out.push(check.finding(
                            krate.manifest(),
                            None,
                            format!("no node stating `cargo` holds `{}`", krate.package),
                        ));
                    }
                }
            }
            CheckKind::Members(within) => {
                for manifest in manifests {
                    let known = *manifest == policy.manifest
                        || members().any(|one| one.manifest() == *manifest);
                    if !known && within.holds(folder_of(manifest)) {
                        out.push(check.finding(
                            manifest.clone(),
                            None,
                            "this crate is not a member of the workspace".to_owned(),
                        ));
                    }
                }
            }
            CheckKind::NoRenames => {
                for krate in members() {
                    for one in krate.dependencies.iter().filter(|one| one.workspace) {
                        if one.key != one.package {
                            out.push(check.finding(
                                krate.manifest(),
                                Some(&one.package),
                                format!(
                                    "`{}` takes `{}` under the name `{}`",
                                    krate.package, one.package, one.key
                                ),
                            ));
                        }
                    }
                }
            }
            CheckKind::Lints => {
                for krate in members().filter(|one| !one.lints_workspace) {
                    out.push(check.finding(
                        krate.manifest(),
                        None,
                        format!("`{}` does not inherit the workspace's lints", krate.package),
                    ));
                }
            }
            CheckKind::WorkspaceForbidsUnsafe => {
                if workspace.unsafe_code.as_deref() != Some("forbid") {
                    out.push(check.finding(
                        policy.manifest.clone(),
                        None,
                        match &workspace.unsafe_code {
                            None => "[workspace.lints.rust] does not set `unsafe_code`".to_owned(),
                            Some(level) => {
                                format!("[workspace.lints.rust] sets `unsafe_code` to `{level}`")
                            }
                        },
                    ));
                }
            }
            CheckKind::ForbidUnsafe => {
                for krate in members() {
                    for root in &krate.roots {
                        let detail = match root.forbids_unsafe {
                            Some(true) => continue,
                            Some(false) => format!(
                                "a root of `{}` without `#![forbid(unsafe_code)]`",
                                krate.package
                            ),
                            None => format!(
                                "`{}`, a root of `{}`, cannot be read, so nothing shows it has `#![forbid(unsafe_code)]`",
                                root.file, krate.package
                            ),
                        };
                        // A root outside the repository is no file of it: its manifest names it.
                        out.push(if paths::normalize(&root.file).starts_with("../") {
                            check.finding(krate.manifest(), Some(&root.file), detail)
                        } else {
                            check.finding(root.file.clone(), None, detail)
                        });
                    }
                }
            }
        }
    }
    out
}
