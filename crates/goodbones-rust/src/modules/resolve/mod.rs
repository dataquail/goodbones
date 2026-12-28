//! Rust module resolution (ADR 3): a specifier is always a module the extractor split a path at,
//! resolved by its first segment over the workspace index.

use std::rc::Rc;

use goodbones_core::kernel::errors::ImportUnresolved;
use goodbones_core::ports::{DependencyKind, ModuleResolver, ResolvedTarget, StatedTarget};

use crate::modules::workspace::domain::workspace_index::{
    BUILTIN_CRATES, Crate, CrateId, DependencyTarget, ModKind, ModTree, WorkspaceIndex,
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

/// Where in this repository an import of a crate lands.
fn is_here(package: &str, krate: &Crate) -> String {
    let Some(file) = krate.lib().map(|lib| &lib.root) else {
        return format!(
            "`{package}` is a crate of this repository with no library, so no import can name it. Write the path of the file that was meant as `to`."
        );
    };
    format!(
        "`{package}` is a crate of this repository, so an import of it resolves to a file. Write `to: {file}`, or the module's own file."
    )
}

impl RustModuleResolver {
    /// Whether a crate here depends on a package of this name from elsewhere, whatever another calls
    /// by it.
    fn is_taken_as(&self, package: &str) -> bool {
        let mut taken = self
            .index
            .crates
            .iter()
            .flat_map(|krate| &krate.dependencies);
        taken.any(|one| match &one.target {
            DependencyTarget::Foreign(called) => called == package,
            DependencyTarget::InRepository(_) => false,
        })
    }

    /// A package as the resolver names it, which is as its `Cargo.toml` does, or why it names no
    /// such package.
    fn stated_package(&self, from_file: &str, package: &str) -> Result<(), String> {
        if BUILTIN_CRATES.contains(&package) {
            return Err(format!(
                "`{package}` comes with the compiler. Write `{{ builtin: {package} }}`."
            ));
        }
        if package.is_empty() || package.contains(['/', ':', '.']) {
            return Err(format!(
                "`{package}` is not a package's name, as its Cargo.toml has it."
            ));
        }
        let name = package.replace('-', "_");
        let every = || self.index.crates.iter();
        let found = self.crate_named(from_file, &name).or_else(|| {
            // The package of a library with another name, or a dependency under a name of its
            // own: neither is what the resolver calls it.
            every()
                .position(|krate| krate.package == package)
                .map(DependencyTarget::InRepository)
                .or_else(|| {
                    every()
                        .flat_map(|krate| &krate.dependencies)
                        .find(|one| one.name == name)
                        .map(|one| one.target.clone())
                })
        });
        match found {
            Some(DependencyTarget::InRepository(id)) => Err(self.index.krate(id).map_or_else(
                || format!("`{package}` is a crate of this repository"),
                |krate| is_here(package, krate),
            )),
            Some(DependencyTarget::Foreign(called)) if called != package => Err(format!(
                "the package is `{called}` in its Cargo.toml, and to the rules. Write `{{ external: {called} }}`."
            )),
            None if SHIPPED.contains(&package) => Err(format!(
                "`{package}` comes with the compiler. Write `{{ builtin: {package} }}`."
            )),
            // One it takes, or one nothing depends on yet, which is what a refusal is often about.
            Some(DependencyTarget::Foreign(_)) | None => Ok(()),
        }
    }
}

impl ModuleResolver for RustModuleResolver {
    fn is_build_target(&self, file: &str) -> bool {
        self.index.is_target_root(file)
    }

    fn unparsed(&self) -> Vec<String> {
        self.index.unparsed.clone()
    }

    /// As the `Cargo.toml` files of the repository tell, which are there whatever is built.
    fn misnamed(&self, from_file: &str, named: StatedTarget<'_>) -> Option<String> {
        if let StatedTarget::External { package, .. } = named
            && let Some((name, _)) = package.split_once('@').filter(|(name, _)| !name.is_empty())
        {
            return Some(format!(
                "`{package}` states a version, and an import names none. Write \"{name}\"."
            ));
        }
        if let StatedTarget::External { package, .. } = named
            && !package
                .chars()
                .all(|one| one.is_alphanumeric() || matches!(one, '-' | '_'))
        {
            return Some(format!(
                "`{package}` is not a package's name, as its Cargo.toml has it."
            ));
        }
        if let StatedTarget::External { package, .. } = named
            && self.is_taken_as(package)
        {
            return None;
        }
        // It is worded for `to`, where one target is stated by its file.
        self.stated_target(from_file, named)
            .err()
            .map(|detail| detail.replace("Write `to: ", "Write `match: "))
    }

    /// A path below a target begins there, and a compiler's crate has no module of its own name but
    /// `alloc`.
    fn misnamed_symbol(&self, target: Option<StatedTarget<'_>>, symbol: &str) -> Option<String> {
        let segments: Vec<&str> = symbol.split("::").collect();
        let is_word = |one: &&str| matches!(*one, "crate" | "self" | "super" | "Self");
        let of_itself = match target {
            Some(StatedTarget::Builtin(name)) if name != "alloc" => {
                segments.first().filter(|first| **first == name)
            }
            Some(_) | None => None,
        };
        let word = segments.iter().copied().find(|one| is_word(one));
        let kept: Vec<&str> = segments
            .iter()
            .copied()
            .filter(|one| !is_word(one))
            .skip(usize::from(of_itself.is_some()))
            .map(|one| one.strip_prefix("r#").unwrap_or(one))
            .collect();
        let write = if kept.is_empty() || kept == ["**"] {
            "To refuse every import of it, leave `symbols` out.".to_owned()
        } else {
            format!("Write \"{}\".", kept.join("::"))
        };
        if let Some(name) = of_itself {
            return Some(format!(
                "a path is written from below `{name}`, which is said already. {write}"
            ));
        }
        if let Some(word) = word {
            return Some(format!(
                "a path is written from below the target, and `{word}` is no name in one. {write}"
            ));
        }
        let is_raw = segments.iter().any(|one| one.starts_with("r#"));
        is_raw.then(|| format!("a name is read without its `r#`. {write}"))
    }

    fn modules_within(&self, target: &ResolvedTarget, path: &[&str]) -> usize {
        if target.kind != DependencyKind::Local {
            return 0;
        }
        let trees = self
            .index
            .crates
            .iter()
            .flat_map(|krate| &krate.targets)
            .map(|one| &one.tree);
        trees
            .map(|tree| tree.inline_within(&target.path, path))
            .max()
            .unwrap_or(0)
    }

    /// A package is its name alone, since a path into another crate stops at the crate.
    fn stated_target(
        &self,
        from_file: &str,
        stated: StatedTarget<'_>,
    ) -> Result<ResolvedTarget, String> {
        let target = |path: &str, kind, package| {
            Ok(ResolvedTarget {
                path: path.to_owned(),
                kind,
                package,
            })
        };
        match stated {
            StatedTarget::File(path) => target(path, DependencyKind::Local, None),
            StatedTarget::External { path: Some(_), .. } => Err(
                "a Rust import of a package resolves to the package, and to no file in it. Drop `path`."
                    .to_owned(),
            ),
            StatedTarget::External {
                package,
                path: None,
            } => {
                self.stated_package(from_file, package)?;
                target(package, DependencyKind::External, Some(package.to_owned()))
            }
            StatedTarget::Builtin(name) if is_shipped(name) => {
                target(name, DependencyKind::Builtin, None)
            }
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
    use goodbones_core::ports::{DependencyKind, ModuleResolver, ResolvedTarget, StatedTarget};
    use goodbones_core::testing::FileSystemFake;

    use super::{Rc, RustModuleResolver};
    use crate::modules::workspace::use_cases::read_workspace_index::read_workspace_index_use_case;

    const ROOT: &str = r#"
[workspace]
members = ["a", "b", "c"]
"#;
    const A: &str = r#"
[package]
name = "a"
[dependencies]
my-b = { path = "../b" }
proc-macro2 = "1"
short = { package = "a-long-name", version = "1" }
"#;
    const B: &str = r#"
[package]
name = "my-b"
[lib]
name = "bee"
"#;

    fn stated(stated: StatedTarget<'_>) -> Result<ResolvedTarget, String> {
        let fs = FileSystemFake::new(
            Vec::<String>::new(),
            &[
                ("Cargo.toml", ROOT),
                ("a/Cargo.toml", A),
                ("a/src/lib.rs", ""),
                ("b/Cargo.toml", B),
                ("b/src/lib.rs", ""),
                (
                    "c/Cargo.toml",
                    "[package]\nname = \"tool\"\nversion = \"0.0.0\"\n",
                ),
                ("c/src/main.rs", ""),
            ],
        );
        let index = read_workspace_index_use_case(&fs, "Cargo.toml").unwrap();
        RustModuleResolver::new(Rc::new(index)).stated_target("a/src/new.rs", stated)
    }

    fn package(package: &str) -> Result<ResolvedTarget, String> {
        stated(StatedTarget::External {
            package,
            path: None,
        })
    }

    #[test]
    fn a_package_is_its_name_and_a_builtin_its_crate() {
        // One the crate takes, and one nothing takes yet.
        for name in ["proc-macro2", "serde_json"] {
            let target = package(name).unwrap();
            assert_eq!(target.path, name);
            assert_eq!(target.kind, DependencyKind::External);
            assert_eq!(target.package.as_deref(), Some(name));
        }
        for name in ["std", "core", "alloc", "proc_macro", "test"] {
            let target = stated(StatedTarget::Builtin(name)).unwrap();
            assert_eq!(
                (target.path.as_str(), target.kind),
                (name, DependencyKind::Builtin)
            );
        }
        let file = stated(StatedTarget::File("crates/a/src/lib.rs")).unwrap();
        assert_eq!(file.kind, DependencyKind::Local);
    }

    #[test]
    fn what_no_rust_import_resolves_to_is_refused_with_what_was_meant() {
        for (name, said) in [
            ("std", "`{ builtin: std }`"),
            ("test", "`{ builtin: test }`"),
            // By its package's name, and by its library's.
            ("my-b", "`to: b/src/lib.rs`"),
            ("bee", "`to: b/src/lib.rs`"),
            ("tool", "Write the path of the file that was meant"),
            ("proc_macro2", "`{ external: proc-macro2 }`"),
            ("short", "`{ external: a-long-name }`"),
            ("serde::de", "is not a package's name"),
        ] {
            let refused = package(name).unwrap_err();
            assert!(refused.contains(said), "{name}: {refused}");
        }
        let into = StatedTarget::External {
            package: "serde",
            path: Some("src/de.rs"),
        };
        assert!(stated(into).unwrap_err().contains("Drop `path`"));
        assert!(stated(StatedTarget::Builtin("node:fs")).is_err());
    }
}
