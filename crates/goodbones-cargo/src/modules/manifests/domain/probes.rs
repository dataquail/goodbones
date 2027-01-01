//! Each rule, run over a workspace that breaks it. One that stays silent enforces nothing, and
//! the load is refused, as it is for any other family's.

use goodbones_core::kernel::paths;
use goodbones_core::modules::manifest::domain::lower::probe_path_of;

use crate::modules::manifests::domain::allowlist::{allowlist_findings, cfg_findings};
use crate::modules::manifests::domain::checks::check_findings;
use crate::modules::manifests::domain::policy::{
    Allowlist, CargoPolicy, CfgRule, Check, CheckKind, FeatureRule, NamePattern, Selector, Within,
};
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

/// A member where a real workspace has one: its folder is normalized, and `""` at the root. A
/// rule that matches a folder spelled some other way finds nothing here, as it would there.
fn member(dir: &str, dependencies: Vec<CargoDependency>) -> CargoCrate {
    let dir = paths::normalize(dir);
    CargoCrate {
        dir: if dir == "." { String::new() } else { dir },
        package: "zz-probe-crate".to_owned(),
        member: true,
        dependencies,
        ..CargoCrate::default()
    }
}

/// A glob with its wildcards filled in, for names and folders alike.
fn filled(glob: &str) -> String {
    let mut out = String::new();
    let mut rest = glob;
    while let Some(at) = rest.find(['?', '[']) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let class = from
            .strip_prefix('[')
            .and_then(|inner| inner.split_once(']'));
        // A class by its first character. A negated one holds most others.
        rest = if let Some((inner, after)) = class {
            out.push(
                inner
                    .chars()
                    .next()
                    .filter(|one| !['^', '!'].contains(one))
                    .unwrap_or('z'),
            );
            after
        } else {
            out.push(if from.starts_with('?') { 'z' } else { '[' });
            from.get(1..).unwrap_or_default()
        };
    }
    out.push_str(rest);
    probe_path_of(&out, "")
}

/// A package a pattern matches, for a crate in the node's own folder.
fn name_for(name: &NamePattern, selector: &Selector) -> String {
    let captures = selector.select(&selector.probe).unwrap_or_default();
    filled(&selector.render(&name.written, &captures))
}

/// Whether Cargo would take it for the name of a package or a feature.
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|one| one.is_alphanumeric() || ['-', '_', '+', '.'].contains(&one))
}

/// Folders a glob names: `**` as no folder, as one, and as several.
fn folders_for(glob: &str) -> Vec<String> {
    let deeper = ["**", "*/**", "*/*/**"].map(|stars| filled(&glob.replace("**", stars)));
    let own = glob.strip_suffix("/**").map(filled);
    let none = filled(&glob.replace("**/", ""));
    own.into_iter().chain([none]).chain(deeper).collect()
}

/// A crate in the node's own folder, misnamed, taking strangers of both kinds and every
/// narrowed dependency without its conditions.
fn offender(rule: &Allowlist) -> CargoCrate {
    let strangers = STRANGERS
        .iter()
        .flat_map(|name| [dependency(name, true), dependency(name, false)]);
    let narrowed = rule
        .only
        .iter()
        .map(|one| &one.dependency)
        .chain(rule.optional.iter().map(|one| &one.dependency))
        .map(|name| dependency(&name_for(name, &rule.selector), false));
    member(&rule.selector.probe, strangers.chain(narrowed).collect())
}

/// Whether a features rule refuses a crate turning on what one entry names. Each must: an entry
/// that names no feature (`dep:x`, `x/y`) is not hidden by another.
fn forbids(rule: &FeatureRule, entry: &NamePattern) -> bool {
    let (package, feature) = (
        name_for(&rule.dependency, &rule.selector),
        name_for(entry, &rule.selector),
    );
    let alone = FeatureRule {
        forbid: vec![entry.clone()],
        ..rule.clone()
    };
    let taken = CargoDependency {
        features: vec![feature.clone()],
        default_features: false,
        ..dependency(&package, true)
    };
    let workspace = CargoWorkspace {
        crates: vec![member(&rule.selector.probe, vec![taken])],
        ..CargoWorkspace::default()
    };
    is_name(&package)
        && is_name(&feature)
        && !allowlist_findings(&[], &[alone], &workspace).is_empty()
}

/// Whether a `cfg` rule is about some crate: one in the node's own folder, or in one beneath it where
/// `except` takes that. That a name can meet each entry of `forbid` is known where it is compiled. One with
/// `triples` has to report a table for a triple there, whatever it forbids beside it.
fn cfg_fires(rule: &CfgRule) -> bool {
    let own = &rule.selector.probe;
    let mut dirs = ["", "/zzprobe", "/zzprobe/zzprobe"].iter();
    dirs.any(|below| {
        let dir = format!("{own}{below}");
        let krate = member(dir.trim_start_matches('/'), Vec::new());
        let is_about = rule.select(&krate.dir).is_some();
        let workspace = CargoWorkspace {
            crates: vec![CargoCrate {
                target_triples: vec!["zz-probe".to_owned()],
                ..krate
            }],
            ..CargoWorkspace::default()
        };
        is_about
            && (!rule.triples || !cfg_findings(std::slice::from_ref(rule), &workspace).is_empty())
    })
}

/// A member in `dir` that breaks every check there is on one.
fn broken(dir: &str) -> CargoWorkspace {
    CargoWorkspace {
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
    }
}

fn check_fires(policy: &CargoPolicy, check: &Check) -> bool {
    let alone = |allowlists: Vec<Allowlist>| CargoPolicy {
        manifest: policy.manifest.clone(),
        allowlists,
        checks: vec![check.clone()],
        ..CargoPolicy::default()
    };
    // A node may hold every folder at one depth (`{package}/`), so the probe tries three.
    let anywhere = ["zzprobe", "zzprobe/zzprobe", "zzprobe/zzprobe/zzprobe"]
        .map(|dir| format!("{dir}/zz-crate"));
    // Each glob must be able to fire, so one that selects no folder is not hidden by another.
    let each_glob = |within: &Within, fires: &dyn Fn(&str) -> bool| {
        if within.globs.is_empty() {
            return anywhere.iter().any(|dir| fires(dir));
        }
        within
            .globs
            .iter()
            .all(|glob| folders_for(glob).iter().any(|dir| fires(dir)))
    };
    match &check.kind {
        CheckKind::Members(within) => {
            let policy = alone(Vec::new());
            each_glob(within, &|dir| {
                let stray = member(dir, Vec::new()).manifest();
                within.walks_to(dir, &policy.output())
                    && !check_findings(&policy, &CargoWorkspace::default(), &[stray]).is_empty()
            })
        }
        CheckKind::Declared(within) => {
            let (undeclared, whole) = (alone(Vec::new()), alone(policy.allowlists.clone()));
            let fires = |policy: &CargoPolicy, dir: &str| {
                !check_findings(policy, &broken(dir), &[]).is_empty()
            };
            // A glob whose folders the nodes all hold is enforced by them. All of them being so,
            // the check says nothing.
            let dirs: Vec<String> = if within.globs.is_empty() {
                anywhere.to_vec()
            } else {
                within
                    .globs
                    .iter()
                    .flat_map(|one| folders_for(one))
                    .collect()
            };
            each_glob(within, &|dir| fires(&undeclared, dir))
                && dirs.iter().any(|dir| fires(&whole, dir))
        }
        CheckKind::NoRenames
        | CheckKind::Lints
        | CheckKind::WorkspaceForbidsUnsafe
        | CheckKind::ForbidUnsafe => {
            let policy = alone(Vec::new());
            anywhere
                .iter()
                .any(|dir| !check_findings(&policy, &broken(dir), &[]).is_empty())
        }
    }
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
        if rule.forbid.is_empty() || !rule.forbid.iter().all(|one| forbids(rule, one)) {
            out.push(rule.place.clone());
        }
    }
    for rule in &policy.cfgs {
        if (rule.forbid.is_empty() && !rule.triples) || !cfg_fires(rule) {
            out.push(rule.place.clone());
        }
    }
    for check in &policy.checks {
        if !check_fires(policy, check) {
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
