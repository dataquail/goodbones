//! What each member takes, held to its node: the allowlists, deny by default, and the features
//! a node forbids.

use crate::modules::manifests::domain::finding::Finding;
use crate::modules::manifests::domain::policy::{Allowlist, Captures, FeatureRule, List};
use crate::modules::manifests::domain::workspace::{
    CargoCrate, CargoDependency, CargoDependencyKind, CargoWorkspace,
};

fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|one| format!("`{one}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether a list may admit the dependency: a member by the workspace lists and the rest by the
/// external ones, a dev-dependency by the dev lists too.
pub fn may_admit(list: List, dependency: &CargoDependency) -> bool {
    list.is_workspace() == dependency.workspace
        && (!list.is_dev() || dependency.kind == CargoDependencyKind::Dev)
}

impl Allowlist {
    fn finding(&self, krate: &CargoCrate, subject: &str, detail: String) -> Finding {
        Finding {
            rule: self.name.clone(),
            message: self.message.clone(),
            detail,
            file: krate.manifest(),
            subject: Some(subject.to_owned()),
        }
    }

    fn check_package(&self, krate: &CargoCrate, captures: &Captures, out: &mut Vec<Finding>) {
        if let Some(package) = &self.package
            && !package.matches(captures, &krate.package)
        {
            out.push(self.finding(
                krate,
                &krate.package,
                format!(
                    "the crate at `{}` is named `{}`, not `{}`",
                    krate.dir,
                    krate.package,
                    self.selector.render(&package.written, captures)
                ),
            ));
        }
    }

    fn check_only(
        &self,
        krate: &CargoCrate,
        dependency: &CargoDependency,
        captures: &Captures,
        out: &mut Vec<Finding>,
    ) {
        for (capture, allowed) in self.only_for(captures, &dependency.package) {
            let value = self.selector.value(captures, capture).unwrap_or_default();
            if !allowed.contains(&value) {
                out.push(self.finding(
                    krate,
                    &dependency.package,
                    format!(
                        "`{}` takes `{}`, which only {capture} {} may, not `{value}`",
                        krate.package,
                        dependency.package,
                        quoted(&allowed)
                    ),
                ));
            }
        }
    }

    fn check_optional(
        &self,
        krate: &CargoCrate,
        dependency: &CargoDependency,
        captures: &Captures,
        out: &mut Vec<Finding>,
    ) {
        let Some(allowed) = self.features_for(captures, &dependency.package) else {
            return;
        };
        let (own, strongly) = (
            format!("dep:{}", dependency.key),
            format!("{}/", dependency.key),
        );
        let mut through: Vec<String> = krate
            .features
            .iter()
            .filter(|(feature, implied)| {
                !allowed.contains(&feature.as_str())
                    && implied.iter().any(|entry| {
                        *entry == own || *entry == dependency.key || entry.starts_with(&strongly)
                    })
            })
            .map(|(feature, _)| format!("`{feature}`"))
            .collect();
        // Cargo gives it a feature of its own name unless some feature says `dep:`.
        let implicit = !krate.features.values().flatten().any(|one| *one == own);
        if implicit && !allowed.contains(&dependency.key.as_str()) {
            through.push(format!(
                "`{}`, the feature Cargo gives it while none names `{own}`",
                dependency.key
            ));
        }
        let how = if !dependency.optional {
            "unconditionally".to_owned()
        } else if through.is_empty() {
            return;
        } else {
            format!("through {}", through.join(", "))
        };
        out.push(self.finding(
            krate,
            &dependency.package,
            format!(
                "`{}` takes `{}` {how}; it may only as an optional dependency of feature {}",
                krate.package,
                dependency.package,
                quoted(&allowed)
            ),
        ));
    }

    fn admits(&self, dependency: &CargoDependency, captures: &Captures) -> bool {
        self.grants.iter().any(|grant| {
            may_admit(grant.list, dependency) && grant.name.matches(captures, &dependency.package)
        })
    }

    fn check(&self, krate: &CargoCrate, captures: &Captures, out: &mut Vec<Finding>) {
        self.check_package(krate, captures, out);
        for dependency in &krate.dependencies {
            self.check_only(krate, dependency, captures, out);
            if dependency.kind != CargoDependencyKind::Dev {
                self.check_optional(krate, dependency, captures, out);
            }
            if !self.admits(dependency, captures) {
                out.push(self.finding(
                    krate,
                    &dependency.package,
                    format!(
                        "`{}` takes {} crate `{}` as a {}",
                        krate.package,
                        if dependency.workspace {
                            "workspace"
                        } else {
                            "external"
                        },
                        dependency.package,
                        dependency.kind.label()
                    ),
                ));
            }
        }
    }
}

/// How a crate turns a feature of a dependency on, in words, or `None` when it does not. What a
/// crate outside the repository implies by its own features is not known: only `default` is.
fn turned_on(
    krate: &CargoCrate,
    dependency: &CargoDependency,
    target: Option<&CargoCrate>,
    feature: &str,
) -> Option<String> {
    let implied = |requested: &[String], default_features: bool| {
        target.is_some_and(|one| one.enables(requested, default_features, feature))
    };
    if dependency.features.iter().any(|one| one == feature) {
        return Some(String::new());
    }
    if feature == "default" && dependency.default_features {
        return Some(", which it leaves on".to_owned());
    }
    if implied(&dependency.features, dependency.default_features) {
        return Some(", through another of its features".to_owned());
    }
    // `kernel/application` and `kernel?/application` in the crate's own `[features]`.
    krate.features.iter().find_map(|(own, entries)| {
        let requested: Vec<String> = entries
            .iter()
            .filter_map(|entry| {
                let rest = entry.strip_prefix(dependency.key.as_str())?;
                let rest = rest.strip_prefix('?').unwrap_or(rest);
                rest.strip_prefix('/').map(ToOwned::to_owned)
            })
            .collect();
        (requested.iter().any(|one| one == feature) || implied(&requested, false))
            .then(|| format!(", through its own feature `{own}`"))
    })
}

impl FeatureRule {
    fn check(
        &self,
        workspace: &CargoWorkspace,
        krate: &CargoCrate,
        captures: &Captures,
        out: &mut Vec<Finding>,
    ) {
        let named = krate
            .dependencies
            .iter()
            .filter(|one| self.dependency.matches(captures, &one.package));
        for dependency in named {
            let target = workspace
                .crates
                .iter()
                .find(|one| one.package == dependency.package);
            for feature in &self.forbid {
                if let Some(how) = turned_on(krate, dependency, target, feature) {
                    out.push(Finding {
                        rule: self.name.clone(),
                        message: self.message.clone(),
                        detail: format!(
                            "`{}` takes `{}` with its `{feature}` feature on{how}",
                            krate.package, dependency.package
                        ),
                        file: krate.manifest(),
                        subject: Some(format!("{}/{feature}", dependency.package)),
                    });
                }
            }
        }
    }
}

pub fn allowlist_findings(
    allowlists: &[Allowlist],
    features: &[FeatureRule],
    workspace: &CargoWorkspace,
) -> Vec<Finding> {
    let mut out = Vec::new();
    for krate in workspace.crates.iter().filter(|one| one.member) {
        for rule in allowlists {
            if let Some(captures) = rule.selector.select(&krate.dir) {
                rule.check(krate, &captures, &mut out);
            }
        }
        for rule in features {
            if let Some(captures) = rule.selector.select(&krate.dir) {
                rule.check(workspace, krate, &captures, &mut out);
            }
        }
    }
    out
}
