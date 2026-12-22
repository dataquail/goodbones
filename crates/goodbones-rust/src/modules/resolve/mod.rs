//! Rust module resolution (ADR 3): a specifier is always a module the extractor split a path at,
//! resolved by its first segment over the workspace index.

use std::rc::Rc;

use goodbones_core::kernel::errors::ImportUnresolved;
use goodbones_core::ports::{DependencyKind, ModuleResolver, ResolvedTarget};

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
