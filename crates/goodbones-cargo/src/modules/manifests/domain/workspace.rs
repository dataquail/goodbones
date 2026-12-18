//! A Cargo workspace, as the family judges it: value objects a host's adapter fills.

use std::collections::BTreeSet;

use indexmap::IndexMap;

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

    /// Whether turning `requested` on (and `default`, with `default_features`) turns `feature`
    /// on, through this crate's own `[features]`. An entry naming a dependency's feature
    /// (`x/y`) is not followed.
    pub fn enables(&self, requested: &[String], default_features: bool, feature: &str) -> bool {
        let mut pending: Vec<&str> = requested.iter().map(String::as_str).collect();
        if default_features {
            pending.push("default");
        }
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        while let Some(next) = pending.pop() {
            if next == feature {
                return true;
            }
            if seen.insert(next)
                && let Some(implied) = self.features.get(next)
            {
                pending.extend(
                    implied
                        .iter()
                        .map(String::as_str)
                        .filter(|entry| !entry.contains('/')),
                );
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::CargoCrate;

    #[test]
    fn a_feature_is_on_when_asked_for_or_implied() {
        let one = CargoCrate {
            features: [
                ("default", vec!["full"]),
                ("full", vec!["application", "dep:cqrs", "x/other"]),
                ("application", vec!["full"]),
            ]
            .into_iter()
            .map(|(name, implied)| {
                (
                    name.to_owned(),
                    implied.into_iter().map(ToOwned::to_owned).collect(),
                )
            })
            .collect(),
            ..CargoCrate::default()
        };
        assert!(one.enables(&[], true, "application"));
        assert!(!one.enables(&[], false, "application"));
        assert!(one.enables(&["application".to_owned()], false, "application"));
        assert!(!one.enables(&["other".to_owned()], false, "application"));
        assert!(!one.enables(&[], true, "x/other"));
    }
}
