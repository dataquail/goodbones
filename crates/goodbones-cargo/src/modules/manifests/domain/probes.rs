//! Each rule, run over a workspace that breaks it. One that stays silent enforces nothing, and
//! the load is refused, as it is for any other family's.

use goodbones_core::modules::manifest::domain::lower::probe_path_of;

use crate::modules::manifests::domain::allowlist::allowlist_findings;
use crate::modules::manifests::domain::checks::check_findings;
use crate::modules::manifests::domain::policy::{Allowlist, CargoPolicy, CheckKind, FeatureRule};
use crate::modules::manifests::domain::slack::slack_findings;
use crate::modules::manifests::domain::workspace::{
    CargoCrate, CargoDependency, CargoDependencyKind, CargoWorkspace, CrateRoot,
};

/// Names no list is expected to grant; a list that does grant one misses the others.
const STRANGERS: [&str; 3] = ["zz-probe", "probe-zz", "q"];

fn dependency(package: &str, workspace: bool) -> CargoDependency {
    CargoDependency {
        key: package.to_owned(),
        package: package.to_owned(),
        kind: CargoDependencyKind::Normal,
        workspace,
        features: Vec::new(),
        default_features: true,
        optional: false,
    }
}

fn member(dir: &str, dependencies: Vec<CargoDependency>) -> CargoCrate {
    CargoCrate {
        dir: dir.to_owned(),
        package: "zz-probe-crate".to_owned(),
        member: true,
        dependencies,
        ..CargoCrate::default()
    }
}

/// A crate in the node's own folder, misnamed, taking strangers of both kinds and every
/// narrowed dependency without its conditions.
fn offender(rule: &Allowlist) -> CargoCrate {
    let strangers = STRANGERS
        .iter()
        .flat_map(|name| [dependency(name, true), dependency(name, false)]);
    let narrowed = rule
        .only
        .keys()
        .chain(rule.optional.keys())
        .map(|name| dependency(name, false));
    member(&rule.selector.probe, strangers.chain(narrowed).collect())
}

fn feature_offender(rule: &FeatureRule) -> CargoCrate {
    let mut taken = dependency(&rule.dependency, true);
    taken.features.clone_from(&rule.forbid);
    member(&rule.selector.probe, vec![taken])
}

fn check_fires(policy: &CargoPolicy, name: &str, kind: &CheckKind) -> bool {
    let workspace_of = |dir: &str| CargoWorkspace {
        crates: vec![CargoCrate {
            roots: vec![CrateRoot {
                file: "src/lib.rs".to_owned(),
                forbids_unsafe: Some(false),
            }],
            ..member(
                dir,
                vec![CargoDependency {
                    key: "renamed".to_owned(),
                    ..dependency("zz-probe", true)
                }],
            )
        }],
        ..CargoWorkspace::default()
    };
    let strays: Vec<String> = match kind {
        CheckKind::Members(within) if within.globs.is_empty() => {
            vec!["zzprobe/Cargo.toml".to_owned()]
        }
        CheckKind::Members(within) => within
            .globs
            .iter()
            .flat_map(|glob| [probe_path_of(glob, ""), probe_path_of(glob, "Cargo.toml")])
            .collect(),
        _ => Vec::new(),
    };
    // A node may hold every folder at one depth (`{package}/`), so the probe tries three.
    ["zzprobe", "zzprobe/zzprobe", "zzprobe/zzprobe/zzprobe"]
        .iter()
        .any(|dir| {
            check_findings(policy, &workspace_of(&format!("{dir}/zz-crate")), &strays)
                .iter()
                .any(|one| one.rule == name)
        })
}

/// The rules that do not report their own probe.
pub fn vacuous_rules(policy: &CargoPolicy) -> Vec<String> {
    let mut out = Vec::new();
    let fires = |name: &str, krate: CargoCrate| {
        let workspace = CargoWorkspace {
            crates: vec![krate],
            ..CargoWorkspace::default()
        };
        allowlist_findings(&policy.allowlists, &policy.features, &workspace)
            .iter()
            .any(|one| one.rule == name)
    };
    for rule in &policy.allowlists {
        if !fires(&rule.name, offender(rule)) {
            out.push(rule.name.clone());
        }
    }
    for rule in &policy.features {
        if !fires(&rule.name, feature_offender(rule)) {
            out.push(rule.name.clone());
        }
    }
    for check in &policy.checks {
        if !check_fires(policy, &check.name, &check.kind) {
            out.push(check.name.clone());
        }
    }
    // Crates taking only strangers leave every grant unused, so the slack rule is silent here
    // when nothing is granted or the ceiling is above all that is.
    if policy.slack.is_some() {
        let workspace = CargoWorkspace {
            crates: policy
                .allowlists
                .iter()
                .map(|rule| member(&rule.selector.probe, vec![dependency("zz-probe", false)]))
                .collect(),
            ..CargoWorkspace::default()
        };
        if slack_findings(policy, &workspace).is_empty() {
            out.push("cargo/slack".to_owned());
        }
    }
    out
}
