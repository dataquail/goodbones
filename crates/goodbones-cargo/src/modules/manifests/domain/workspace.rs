//! A Cargo workspace, as the family judges it: value objects a host's adapter fills.

use indexmap::{IndexMap, IndexSet};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CargoWorkspace {
    /// Every in-repository crate read: the members, and the path dependencies that are not.
    pub crates: Vec<CargoCrate>,
    /// The level `[workspace.lints.rust]` sets `unsafe_code` to.
    pub unsafe_code: Option<String>,
    /// Each `Cargo.toml` that could not be taken in whole, and why. Any fails the run: a crate
    /// left out would be a crate nobody judged.
    pub unread: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CargoCrate {
    /// The folder holding its `Cargo.toml`, repo-relative, `""` at the root.
    pub dir: String,
    pub package: String,
    pub member: bool,
    /// `[lints] workspace = true`.
    pub lints_workspace: bool,
    /// Each predicate that a `[target.'cfg(…)']` key names, once.
    pub target_predicates: Vec<String>,
    /// Each `target` key that is the name of a target and no `cfg(…)`, once.
    pub target_triples: Vec<String>,
    /// `[features]`: each feature and what it turns on.
    pub features: IndexMap<String, Vec<String>>,
    pub roots: Vec<CrateRoot>,
    pub dependencies: Vec<CargoDependency>,
}

/// The root file of one target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateRoot {
    pub file: String,
    /// Whether it opens with `#![forbid(unsafe_code)]`; `None` when the file cannot be read or does not
    /// parse, or lies outside the repository: unknown, which is no pass.
    pub forbids_unsafe: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CargoDependencyKind {
    Normal,
    Dev,
    Build,
}

impl CargoDependencyKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "dependency",
            Self::Dev => "dev-dependency",
            Self::Build => "build-dependency",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoDependency {
    /// The key as the manifest writes it, which `[features]` refers to.
    pub key: String,
    /// The package's real name, through a `package =` rename and `[workspace.dependencies]`.
    pub package: String,
    pub kind: CargoDependencyKind,
    /// Whether it is a member of the workspace.
    pub workspace: bool,
    /// The features it turns on, inherited ones included.
    pub features: Vec<String>,
    pub default_features: bool,
    pub optional: bool,
}

impl CargoCrate {
    /// The crate's manifest, repo-relative.
    pub fn manifest(&self) -> String {
        if self.dir.is_empty() {
            "Cargo.toml".to_owned()
        } else {
            format!("{}/Cargo.toml", self.dir)
        }
    }

    /// Whether the optional dependency under `key` has a feature of its name: one `[features]`
    /// writes, or the one Cargo makes while no entry says `dep:<key>`.
    pub fn has_feature_of(&self, key: &str) -> bool {
        self.features.contains_key(key) || self.implicit_feature_of(key)
    }

    pub fn implicit_feature_of(&self, key: &str) -> bool {
        let own = format!("dep:{key}");
        self.dependencies
            .iter()
            .any(|one| one.optional && one.key == key)
            && !self.features.values().flatten().any(|one| *one == own)
    }

    /// Every feature that turning `requested` on (and `default`, with `default_features`) turns
    /// on, through this crate's own `[features]`. `x/y` turns the optional dependency `x` on, and
    /// with it the feature of that name; `x?/y` and `dep:x` turn no feature of this crate on.
    pub fn turns_on(&self, requested: &[String], default_features: bool) -> IndexSet<String> {
        let mut pending: Vec<&str> = requested.iter().map(String::as_str).collect();
        if default_features {
            pending.push("default");
        }
        let mut on = IndexSet::new();
        while let Some(next) = pending.pop() {
            if next.starts_with("dep:") {
                continue;
            }
            if let Some((key, _)) = next.split_once('/') {
                let optional = self
                    .dependencies
                    .iter()
                    .any(|one| one.optional && one.key == key);
                if optional && self.has_feature_of(key) {
                    pending.push(key);
                }
                continue;
            }
            if on.insert(next.to_owned()) {
                pending.extend(
                    self.features
                        .get(next)
                        .into_iter()
                        .flatten()
                        .map(String::as_str),
                );
            }
        }
        on
    }
}

#[cfg(test)]
mod tests {
    use super::{CargoCrate, CargoDependency, CargoDependencyKind};

    fn crate_with(features: &[(&str, &[&str])]) -> CargoCrate {
        let dependency = |key: &str, optional: bool| CargoDependency {
            key: key.to_owned(),
            package: key.to_owned(),
            kind: CargoDependencyKind::Normal,
            workspace: false,
            features: Vec::new(),
            default_features: true,
            optional,
        };
        CargoCrate {
            features: features
                .iter()
                .map(|(name, implied)| {
                    (
                        (*name).to_owned(),
                        implied.iter().map(|one| (*one).to_owned()).collect(),
                    )
                })
                .collect(),
            dependencies: vec![dependency("cqrs", true), dependency("tokio", false)],
            ..CargoCrate::default()
        }
    }

    fn on(one: &CargoCrate, requested: &[&str], default_features: bool) -> Vec<String> {
        let requested: Vec<String> = requested.iter().map(|one| (*one).to_owned()).collect();
        let mut on: Vec<String> = one
            .turns_on(&requested, default_features)
            .into_iter()
            .collect();
        on.sort();
        on
    }

    #[test]
    fn a_feature_is_on_when_asked_for_or_implied() {
        let one = crate_with(&[
            ("default", &["full"]),
            ("full", &["application", "dep:cqrs", "tokio/rt"]),
            ("application", &["full"]),
        ]);
        assert_eq!(on(&one, &[], true), ["application", "default", "full"]);
        assert_eq!(on(&one, &[], false), Vec::<String>::new());
        assert_eq!(on(&one, &["other"], false), ["other"]);
    }

    /// As `cfg(feature = "cqrs")` answers when cargo builds each.
    #[test]
    fn a_dependencys_feature_turns_on_the_feature_of_its_name() {
        let one = crate_with(&[
            ("strong", &["cqrs/x"]),
            ("weak", &["cqrs?/x"]),
            ("bare", &["cqrs"]),
            ("required", &["tokio/rt"]),
        ]);
        assert_eq!(on(&one, &["strong"], false), ["cqrs", "strong"]);
        assert_eq!(on(&one, &["bare"], false), ["bare", "cqrs"]);
        assert_eq!(on(&one, &["weak"], false), ["weak"]);
        assert_eq!(on(&one, &["required"], false), ["required"]);
        // `dep:` takes the feature away, unless one is written.
        let taken = crate_with(&[("strong", &["cqrs/x"]), ("other", &["dep:cqrs"])]);
        assert_eq!(on(&taken, &["strong"], false), ["strong"]);
        let written = crate_with(&[("strong", &["cqrs/x"]), ("cqrs", &["dep:cqrs", "more"])]);
        assert_eq!(on(&written, &["strong"], false), ["cqrs", "more", "strong"]);
    }
}
