//! The rules of the family that have a say in what was planted, for `test`.

use std::collections::BTreeSet;

use crate::modules::manifests::domain::policy::{
    Captures, CargoPolicy, CheckKind, FeatureRule, SLACK,
};
use crate::modules::manifests::domain::workspace::{CargoCrate, CargoWorkspace};

/// The folder of a `Cargo.toml`, `""` at the root.
fn crate_folder(file: &str) -> Option<&str> {
    match file.strip_suffix("Cargo.toml")? {
        "" => Some(""),
        folder => folder.strip_suffix('/'),
    }
}

impl FeatureRule {
    /// Whether the rule selects the crate, or is about it or about one that it takes. Such a crate
    /// is one the rule leaves free to turn the feature on. What the rule is about is read with what
    /// it captures from each crate it selects, as where it is judged.
    fn has_a_say_in(&self, krate: &CargoCrate, workspace: &CargoWorkspace) -> bool {
        let members = workspace.crates.iter().filter(|one| one.member);
        let mut captured: Vec<Captures> = members
            .filter_map(|one| self.selector.select(&one.dir))
            .collect();
        captured.push(Captures::new());
        let is_about = |package: &str| {
            let mut all = captured.iter();
            all.any(|one| self.dependency.matches(one, package))
        };
        self.selector.select(&krate.dir).is_some()
            || is_about(&krate.package)
            || krate.dependencies.iter().any(|one| is_about(&one.package))
    }
}

/// The names of the rules that looked at what was planted: `planted` holds the files that are there
/// now, repo-relative, and `before` is the workspace without them. A rule judges a member and
/// nothing else, so one has a say through a member whose own manifest was planted, or that reads
/// otherwise than it did, as each does that inherits from a root manifest that was.
pub fn ask_rules_use_case(
    policy: &CargoPolicy,
    before: &CargoWorkspace,
    after: &CargoWorkspace,
    planted: &BTreeSet<String>,
) -> BTreeSet<String> {
    let was = |dir: &str| before.crates.iter().find(|one| one.dir == dir);
    let members = after.crates.iter().filter(|one| one.member);
    let touched: Vec<&CargoCrate> = members
        .filter(|one| planted.contains(&one.manifest()) || was(&one.dir) != Some(*one))
        .collect();
    let is_there = |dir: &str| after.crates.iter().any(|one| one.member && one.dir == dir);
    let lost = before
        .crates
        .iter()
        .any(|one| one.member && !is_there(&one.dir));
    let is_any = !touched.is_empty();
    let mut out = BTreeSet::new();
    let allowlists = policy.allowlists.iter().filter(|rule| {
        let mut dirs = touched.iter().map(|one| &one.dir);
        dirs.any(|dir| rule.selector.select(dir).is_some())
    });
    out.extend(allowlists.map(|rule| rule.name.clone()));
    let features = policy.features.iter();
    let features = features.filter(|rule| touched.iter().any(|one| rule.has_a_say_in(one, after)));
    out.extend(features.map(|rule| rule.name.clone()));
    // A crate that `except` names has its say, as an excepted file has.
    let cfgs = policy.cfgs.iter().filter(|rule| {
        let mut dirs = touched.iter().map(|one| &one.dir);
        dirs.any(|dir| rule.selector.select(dir).is_some())
    });
    out.extend(cfgs.map(|rule| rule.name.clone()));
    // A grant may be used no longer where a crate is gone.
    if is_any || lost {
        out.extend(policy.slack.iter().map(|_| SLACK.to_owned()));
    }
    let checks = policy.checks.iter().filter(|check| match &check.kind {
        CheckKind::Declared(within) => touched.iter().any(|one| within.holds(&one.dir)),
        // It is about the manifests that no member has, too.
        CheckKind::Members(within) => {
            let mut dirs = planted.iter().filter_map(|one| crate_folder(one));
            lost || dirs.any(|dir| within.holds(dir) && within.walks_to(dir, &policy.output()))
        }
        CheckKind::NoRenames | CheckKind::Lints => is_any,
        CheckKind::ForbidUnsafe => {
            let mut roots = after.crates.iter().filter(|one| one.member);
            is_any || roots.any(|one| one.roots.iter().any(|root| planted.contains(&root.file)))
        }
        CheckKind::WorkspaceForbidsUnsafe => {
            planted.contains(&policy.manifest) || before.unsafe_code != after.unsafe_code
        }
    });
    out.extend(checks.map(|check| check.name.clone()));
    out
}
