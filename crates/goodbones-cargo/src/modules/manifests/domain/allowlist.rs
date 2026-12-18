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
        let Some(only) = self.only.get(&dependency.package) else {
            return;
        };
        for (capture, values) in &only.under {
            let value = self.selector.value(captures, capture).unwrap_or_default();
            if !values.iter().any(|(one, _)| one == value) {
                let allowed: Vec<&str> = values.iter().map(|(one, _)| one.as_str()).collect();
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
        out: &mut Vec<Finding>,
    ) {
        let Some(features) = self.optional.get(&dependency.package) else {
            return;
        };
        let (own, weakly) = (
            format!("dep:{}", dependency.key),
            format!("{}/", dependency.key),
        );
        let through: Vec<&str> = krate
            .features
            .iter()
            .filter(|(feature, implied)| {
                !features.contains(feature)
                    && implied.iter().any(|entry| {
                        *entry == own || *entry == dependency.key || entry.starts_with(&weakly)
                    })
            })
            .map(|(feature, _)| feature.as_str())
            .collect();
        let how = if !dependency.optional {
            "unconditionally".to_owned()
        } else if through.is_empty() {
            return;
        } else {
            format!("through {}", quoted(&through))
        };
        let allowed: Vec<&str> = features.iter().map(String::as_str).collect();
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
                self.check_optional(krate, dependency, out);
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

impl FeatureRule {
    fn check(&self, workspace: &CargoWorkspace, krate: &CargoCrate, out: &mut Vec<Finding>) {
        let target = workspace
            .crates
            .iter()
            .find(|one| one.package == self.dependency);
        for dependency in krate
            .dependencies
            .iter()
            .filter(|one| one.package == self.dependency)
        {
            for feature in &self.forbid {
                let explicit = dependency.features.contains(feature);
                let implied = || {
                    target.is_some_and(|one| {
                        one.enables(&dependency.features, dependency.default_features, feature)
                    })
                };
                if explicit || implied() {
                    out.push(Finding {
                        rule: self.name.clone(),
                        message: self.message.clone(),
                        detail: format!(
                            "`{}` takes `{}` with its `{feature}` feature on{}",
                            krate.package,
                            dependency.package,
                            if explicit {
                                ""
                            } else {
                                ", through another of its features"
                            }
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
            if rule.selector.select(&krate.dir).is_some() {
                rule.check(workspace, krate, &mut out);
            }
        }
    }
    out
}
