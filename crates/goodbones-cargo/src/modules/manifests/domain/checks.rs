//! The checks on the workspace as a whole.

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
            CheckKind::Declared => {
                for krate in members() {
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
                    if !known && within.holds(manifest) {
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
                        if root.forbids_unsafe == Some(false) {
                            out.push(check.finding(
                                root.file.clone(),
                                None,
                                format!(
                                    "a root of `{}` without `#![forbid(unsafe_code)]`",
                                    krate.package
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }
    out
}
