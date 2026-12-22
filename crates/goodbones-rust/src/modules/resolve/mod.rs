//! Rust module resolution (ADR 3): a specifier is always a module the extractor split a path at,
//! resolved by its first segment over the workspace index.

use std::rc::Rc;

use goodbones_core::kernel::errors::ImportUnresolved;
use goodbones_core::ports::{DependencyKind, ModuleResolver, ResolvedTarget, StatedTarget};

use crate::modules::workspace::domain::workspace_index::{
    BUILTIN_CRATES, CrateId, DependencyTarget, ModKind, ModTree, WorkspaceIndex,
};

/// The crates the compiler ships besides those every target's extern prelude holds.
const SHIPPED: [&str; 2] = ["proc_macro", "test"];

/// A resolver over one index. It owns its share of the index, so a policy built over another
/// tree (a ref's, in base mode) or rebuilt on a change (the language server) has its own.
#[derive(Debug, Clone)]
pub struct RustModuleResolver {
    index: Rc<WorkspaceIndex>,
}

impl RustModuleResolver {
    pub fn new(index: Rc<WorkspaceIndex>) -> Self {
        Self { index }
    }
}

/// The target an import of `stated` resolves to, spelled as [`RustModuleResolver`] spells it: a
/// package is its name alone, since a path into another crate stops at the crate.
pub fn stated_target(stated: StatedTarget<'_>) -> Result<ResolvedTarget, String> {
    match stated {
        StatedTarget::File(path) => Ok(ResolvedTarget {
            path: path.to_owned(),
            kind: DependencyKind::Local,
            package: None,
        }),
        StatedTarget::External { path: Some(_), .. } => Err(
            "a Rust import of a package resolves to the package, and to no file in it. Drop `path`."
                .to_owned(),
        ),
        StatedTarget::External {
            package,
            path: None,
        } => {
            if is_shipped(package) {
                return Err(format!(
                    "`{package}` comes with the compiler. Write {{ builtin: {package} }}."
                ));
            }
            if package.is_empty() || package.contains(['/', ':', '.']) {
                return Err(format!(
                    "`{package}` is not a package's name, as its Cargo.toml has it."
                ));
            }
            Ok(ResolvedTarget {
                path: package.to_owned(),
                kind: DependencyKind::External,
                package: Some(package.to_owned()),
            })
        }
        StatedTarget::Builtin(name) if is_shipped(name) => Ok(ResolvedTarget {
            path: name.to_owned(),
            kind: DependencyKind::Builtin,
            package: None,
        }),
        StatedTarget::Builtin(name) => Err(format!(
            "`{name}` is no crate the compiler ships: {}.",
            BUILTIN_CRATES
                .iter()
                .chain(&SHIPPED)
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn is_shipped(name: &str) -> bool {
    BUILTIN_CRATES.contains(&name) || SHIPPED.contains(&name)
}

fn is_identifier(segment: &str) -> bool {
    let mut chars = segment.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && chars.all(|one| one == '_' || one.is_alphanumeric())
}

impl RustModuleResolver {
    fn unresolved(from_file: &str, specifier: &str, detail: String) -> ImportUnresolved {
        ImportUnresolved {
            from_file: from_file.to_owned(),
            specifier: specifier.to_owned(),
            detail,
        }
    }

    /// The file a module path names in a tree, or why it names none.
    fn in_tree(tree: &ModTree, segments: &[String]) -> Result<String, String> {
        let (node, taken) = tree.walk(segments);
        let found = tree
            .node(node)
            .ok_or_else(|| "the module tree is empty".to_owned())?;
        if found.kind == ModKind::PathAttribute {
            return Err(format!(
                "`mod {}` names its file with `#[path]`, which the Rust pack does not follow",
                found.name
            ));
        }
        if found.kind == ModKind::Missing {
            return Err(format!("`mod {}` has no file", found.name));
        }
        if taken < segments.len() {
            return Err(format!(
                "no module `{}` is declared there",
                segments.get(taken).cloned().unwrap_or_default()
            ));
        }
        Ok(found.file.clone())
    }

    /// The crate a package depends on, or is, by the identity a specifier spells it with: a
    /// library's name, or a foreign package's.
    fn named_by(&self, from: CrateId, name: &str) -> Option<DependencyTarget> {
        let is_lib = |id: &CrateId| {
            self.index
                .krate(*id)
                .is_some_and(|krate| krate.lib_name.as_deref() == Some(name))
        };
        let krate = self.index.krate(from)?;
        krate
            .dependencies
            .iter()
            .filter_map(|dependency| match dependency.target {
                DependencyTarget::InRepository(id) => Some(id),
                DependencyTarget::Foreign(_) => None,
            })
            .chain([from])
            .find(is_lib)
            .map(DependencyTarget::InRepository)
            .or_else(|| {
                krate.dependencies.iter().find_map(|one| match &one.target {
                    DependencyTarget::Foreign(package) if package.replace('-', "_") == name => {
                        Some(one.target.clone())
                    }
                    DependencyTarget::InRepository(_) | DependencyTarget::Foreign(_) => None,
                })
            })
    }

    /// The crate a name stands for, seen from a file: its own package's first, whatever others
    /// are called, else any library the index reads, else any package one depends on.
    fn crate_named(&self, from_file: &str, name: &str) -> Option<DependencyTarget> {
        let from = self
            .index
            .place_of(from_file)
            .map(|place| place.krate)
            .or_else(|| self.index.crate_holding(from_file));
        let is_lib = |id: &CrateId| {
            self.index
                .krate(*id)
                .is_some_and(|krate| krate.lib_name.as_deref() == Some(name))
        };
        from.and_then(|id| self.named_by(id, name))
            .or_else(|| {
                (0..self.index.crates.len())
                    .find(is_lib)
                    .map(DependencyTarget::InRepository)
            })
            .or_else(|| (0..self.index.crates.len()).find_map(|id| self.named_by(id, name)))
    }
}

impl ModuleResolver for RustModuleResolver {
    fn resolve(
        &self,
        from_file: &str,
        specifier: &str,
    ) -> Result<ResolvedTarget, ImportUnresolved> {
        let segments: Vec<String> = specifier.split("::").map(ToOwned::to_owned).collect();
        if !segments.iter().all(|one| is_identifier(one)) {
            return Err(Self::unresolved(
                from_file,
                specifier,
                "`include!` reads a file the compiler splices in, which the Rust pack does not follow".to_owned(),
            ));
        }
        let Some((first, rest)) = segments.split_first() else {
            return Err(Self::unresolved(
                from_file,
                specifier,
                "it is empty".to_owned(),
            ));
        };
        let local = |file: String| ResolvedTarget {
            path: file,
            kind: DependencyKind::Local,
            package: None,
        };
        if first == "crate" {
            let tree = self
                .index
                .place_of(from_file)
                .and_then(|place| self.index.target(&place))
                .map(|target| &target.tree)
                .ok_or_else(|| {
                    Self::unresolved(
                        from_file,
                        specifier,
                        "the file is under no target root".to_owned(),
                    )
                })?;
            return Self::in_tree(tree, rest)
                .map(local)
                .map_err(|detail| Self::unresolved(from_file, specifier, detail));
        }
        let builtin = || {
            Ok(ResolvedTarget {
                path: first.clone(),
                kind: DependencyKind::Builtin,
                package: None,
            })
        };
        if BUILTIN_CRATES.contains(&first.as_str()) {
            return builtin();
        }
        match self.crate_named(from_file, first) {
            Some(DependencyTarget::InRepository(id)) => {
                let tree = self
                    .index
                    .krate(id)
                    .and_then(|krate| krate.lib())
                    .map(|lib| &lib.tree)
                    .ok_or_else(|| {
                        Self::unresolved(
                            from_file,
                            specifier,
                            "the crate has no library".to_owned(),
                        )
                    })?;
                Self::in_tree(tree, rest)
                    .map(local)
                    .map_err(|detail| Self::unresolved(from_file, specifier, detail))
            }
            Some(DependencyTarget::Foreign(package)) => Ok(ResolvedTarget {
                path: package.clone(),
                kind: DependencyKind::External,
                package: Some(package),
            }),
            None if SHIPPED.contains(&first.as_str()) => builtin(),
            None => Err(Self::unresolved(
                from_file,
                specifier,
                format!("no package the workspace index reads depends on a crate named `{first}`"),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use goodbones_core::ports::{DependencyKind, StatedTarget};

    use super::stated_target;

    fn package(package: &str) -> StatedTarget<'_> {
        StatedTarget::External {
            package,
            path: None,
        }
    }

    #[test]
    fn a_package_is_its_name_and_a_builtin_its_crate() {
        let target = stated_target(package("proc-macro2")).unwrap();
        assert_eq!(target.path, "proc-macro2");
        assert_eq!(target.kind, DependencyKind::External);
        assert_eq!(target.package.as_deref(), Some("proc-macro2"));
        for name in ["std", "core", "alloc", "proc_macro", "test"] {
            let target = stated_target(StatedTarget::Builtin(name)).unwrap();
            assert_eq!(
                (target.path.as_str(), target.kind),
                (name, DependencyKind::Builtin)
            );
        }
        let file = stated_target(StatedTarget::File("crates/a/src/lib.rs")).unwrap();
        assert_eq!(file.kind, DependencyKind::Local);
    }

    #[test]
    fn what_no_rust_import_resolves_to_is_refused() {
        let into = StatedTarget::External {
            package: "serde",
            path: Some("src/de.rs"),
        };
        assert!(stated_target(into).unwrap_err().contains("Drop `path`"));
        assert!(
            stated_target(package("std"))
                .unwrap_err()
                .contains("{ builtin: std }")
        );
        assert!(stated_target(package("serde::de")).is_err());
        assert!(stated_target(StatedTarget::Builtin("node:fs")).is_err());
    }
}
