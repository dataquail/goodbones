//! What each member takes, held to its node: the allowlists, deny by default, and the features
//! or the platforms a node forbids.

use indexmap::IndexMap;

use crate::modules::manifests::domain::finding::Finding;
use crate::modules::manifests::domain::policy::{Allowlist, Captures, CfgRule, FeatureRule, List};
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
        let allows = |feature: &str| allowed.iter().any(|one| one.matches(captures, feature));
        let key = dependency.key.as_str();
        let own = format!("dep:{key}");
        let strongly = format!("{key}/");
        let implicit = krate.implicit_feature_of(key);
        // `x` names the feature `x`, and `x/y` turns it on. Where that is what brings the
        // dependency in, it is judged as itself, once, whatever implies it.
        let through_its_name = implicit
            || krate
                .features
                .get(key)
                .is_some_and(|one| one.contains(&own));
        let mut through: Vec<String> = krate
            .features
            .iter()
            .filter(|(feature, implied)| {
                !allows(feature)
                    && implied.iter().any(|entry| {
                        *entry == own || (!through_its_name && entry.starts_with(&strongly))
                    })
            })
            .map(|(feature, _)| format!("`{feature}`"))
            .collect();
        if implicit && !allows(key) {
            through.push(format!(
                "`{key}`, the feature Cargo gives it while none names `{own}`"
            ));
        }
        let how = if !dependency.optional {
            "unconditionally".to_owned()
        } else if through.is_empty() {
            return;
        } else {
            format!("through {}", through.join(", "))
        };
        let names: Vec<&str> = allowed.iter().map(|one| one.written.as_str()).collect();
        out.push(self.finding(
            krate,
            &dependency.package,
            format!(
                "`{}` takes `{}` {how}; it may only as an optional dependency of feature {}",
                krate.package,
                dependency.package,
                quoted(&names)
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

/// The features of a dependency a crate turns on, each with how, in words. What a crate outside
/// the repository implies by its own features is not known: only `default` is.
fn turned_on(
    krate: &CargoCrate,
    dependency: &CargoDependency,
    target: Option<&CargoCrate>,
) -> IndexMap<String, String> {
    let mut on: IndexMap<String, String> = IndexMap::new();
    let mut add = |features: Vec<String>, how: &str| {
        for feature in features {
            on.entry(feature).or_insert_with(|| how.to_owned());
        }
    };
    let implied = |requested: &[String], default_features: bool| -> Vec<String> {
        target
            .map_or_default(|one| one.turns_on(requested, default_features))
            .into_iter()
            .collect()
    };
    add(dependency.features.clone(), "");
    if dependency.default_features {
        add(vec!["default".to_owned()], ", which it leaves on");
    }
    add(
        implied(&dependency.features, dependency.default_features),
        ", through another of its features",
    );
    // `kernel/application` and `kernel?/application` in the crate's own `[features]`.
    for (own, entries) in &krate.features {
        let requested: Vec<String> = entries
            .iter()
            .filter_map(|entry| {
                let rest = entry.strip_prefix(dependency.key.as_str())?;
                let rest = rest.strip_prefix('?').unwrap_or(rest);
                rest.strip_prefix('/').map(ToOwned::to_owned)
            })
            .collect();
        let how = format!(", through its own feature `{own}`");
        let further = implied(&requested, false);
        add(requested, &how);
        add(further, &how);
    }
    on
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
            for (feature, how) in turned_on(krate, dependency, target) {
                if self
                    .forbid
                    .iter()
                    .any(|one| one.matches(captures, &feature))
                {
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

impl CfgRule {
    fn check(&self, krate: &CargoCrate, captures: &Captures, out: &mut Vec<Finding>) {
        let is_forbidden =
            |name: &&String| self.forbid.iter().any(|one| one.matches(captures, name));
        for name in krate.target_predicates.iter().filter(is_forbidden) {
            out.push(Finding {
                rule: self.name.clone(),
                message: self.message.clone(),
                detail: format!(
                    "`{}` has a `[target.'cfg(…)']` table that asks for `{name}`",
                    krate.package
                ),
                file: krate.manifest(),
                // Not the name alone: `windows` is a crate too.
                subject: Some(format!("cfg({name})")),
            });
        }
        for triple in krate.target_triples.iter().filter(|_| self.triples) {
            out.push(Finding {
                rule: self.name.clone(),
                message: self.message.clone(),
                detail: format!(
                    "`{}` has a `target` table for the triple `{triple}`",
                    krate.package
                ),
                file: krate.manifest(),
                // Not the triple alone: a crate may have a custom target's name. None has a dot.
                subject: Some(format!("target.{triple}")),
            });
        }
    }
}

pub fn cfg_findings(cfgs: &[CfgRule], workspace: &CargoWorkspace) -> Vec<Finding> {
    let mut out = Vec::new();
    for krate in workspace.crates.iter().filter(|one| one.member) {
        for rule in cfgs {
            if let Some(captures) = rule.select(&krate.dir) {
                rule.check(krate, &captures, &mut out);
            }
        }
    }
    out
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
