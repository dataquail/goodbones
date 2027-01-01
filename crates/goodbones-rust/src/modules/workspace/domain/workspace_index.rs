//! The workspace index (ADR 3): the crates a repository's `Cargo.toml` files declare, each
//! in-repository crate's targets and their `mod` trees, and where each file sits in them. It is
//! read once per `FileSystem` (the working tree's, or a ref's) and shared by the extractor and
//! the resolver. Everything is keyed on a crate's identity, never on how a path spells it.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use indexmap::IndexMap;

use crate::kernel::{Position, is_under, parent};
use crate::modules::workspace::domain::cargo_manifest::DependencyKind;
use crate::scope::Scope;

/// An in-repository crate, by its index in [`WorkspaceIndex::crates`].
pub type CrateId = usize;

/// The kinds of target, in the order the index takes a file's first reaching target from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TargetKind {
    Lib,
    Bin,
    Test,
    Example,
    Bench,
    Build,
}

impl TargetKind {
    /// The kind `cargo metadata` names.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lib => "lib",
            Self::Bin => "bin",
            Self::Test => "test",
            Self::Example => "example",
            Self::Bench => "bench",
            Self::Build => "custom-build",
        }
    }
}

/// How a module of the tree is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModKind {
    /// A file of its own: the target root, or the file an out-of-line `mod x;` names.
    File,
    /// `mod x { … }`, inside the file of its parent.
    Inline,
    /// `#[path = "…"] mod x;`: recorded, not walked, and resolved as unsupported.
    PathAttribute,
    /// A `mod x;` whose file is not there, or is there twice: a path into it leads nowhere.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModNode {
    pub name: String,
    /// The file holding the module: its own for [`ModKind::File`], its parent's otherwise.
    pub file: String,
    /// The module directory an out-of-line child is looked up in.
    pub dir: String,
    /// The folder a `#[path = "…"]` on an inline child is relative to: the file's own, where
    /// `dir` is the one named for the file (`src` and `src/b` for `src/b.rs`).
    pub base: String,
    pub kind: ModKind,
    pub parent: Option<usize>,
    /// The child modules by name, in the order declared: several under one name are the variants
    /// a `cfg` picks between.
    pub children: IndexMap<String, Vec<usize>>,
    /// What the module's own items and `use`s name.
    pub names: Rc<Scope>,
    /// Reached through a `#[cfg(test)] mod`, here or above.
    pub test: bool,
}

/// One target's `mod` tree; node 0 is the crate root.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModTree {
    pub nodes: Vec<ModNode>,
    /// The macros `#[macro_export]` puts at the crate root, from every module.
    pub exported_macros: HashSet<String>,
}

impl ModTree {
    pub fn node(&self, id: usize) -> Option<&ModNode> {
        self.nodes.get(id)
    }

    /// Whether the module `at` already has the child `name` in `file`.
    pub fn declares(&self, at: usize, name: &str, file: &str) -> bool {
        self.node(at)
            .and_then(|owner| owner.children.get(name))
            .into_iter()
            .flatten()
            .filter_map(|id| self.node(*id))
            .any(|one| one.kind == ModKind::File && one.file == file)
    }

    /// Whether `file` holds the module `at` or one above it.
    pub fn encloses(&self, at: usize, file: &str) -> bool {
        let mut at = self.node(at);
        while let Some(node) = at {
            if node.file == file {
                return true;
            }
            at = node.parent.and_then(|id| self.node(id));
        }
        false
    }

    /// The names from the root to `id`, the root's excluded (`crate::b::c` is `[b, c]`).
    pub fn path_of(&self, id: usize) -> Vec<String> {
        let mut names = Vec::new();
        let mut at = Some(id);
        while let Some(current) = at.and_then(|one| self.node(one)) {
            if current.parent.is_some() {
                names.push(current.name.clone());
            }
            at = current.parent;
        }
        names.reverse();
        names
    }

    /// How many inline modules a module is in, itself among them, up to the file that holds it.
    pub fn inline_depth(&self, id: usize) -> usize {
        let mut depth = 0;
        let mut at = self.node(id);
        while let Some(node) = at.filter(|one| one.kind == ModKind::Inline) {
            depth += 1;
            at = node.parent.and_then(|id| self.node(id));
        }
        depth
    }

    /// How many segments of a path below a file are inline modules of it.
    pub fn inline_within(&self, file: &str, path: &[&str]) -> usize {
        let roots = (0..self.nodes.len()).filter(|id| {
            self.node(*id)
                .is_some_and(|one| one.kind == ModKind::File && one.file == file)
        });
        let depth = |mut at: Vec<usize>| {
            let mut depth = 0;
            for name in path {
                at = at
                    .iter()
                    .filter_map(|id| self.node(*id)?.children.get(*name))
                    .flatten()
                    .copied()
                    .filter(|id| {
                        self.node(*id)
                            .is_some_and(|one| one.kind == ModKind::Inline)
                    })
                    .collect();
                if at.is_empty() {
                    break;
                }
                depth += 1;
            }
            depth
        };
        depth(roots.collect())
    }

    /// Walks `segments` from the root while each names a child module, through every `cfg`
    /// variant at once: the variants of the deepest module reached, and how many segments that
    /// took.
    pub fn variants(&self, segments: &[String]) -> (Vec<usize>, usize) {
        let mut at = vec![0];
        let mut taken = 0;
        for segment in segments {
            let next: Vec<usize> = at
                .iter()
                .filter_map(|id| self.node(*id))
                .filter_map(|node| node.children.get(segment))
                .flatten()
                .copied()
                .collect();
            if next.is_empty() {
                break;
            }
            at = next;
            taken += 1;
        }
        (at, taken)
    }

    /// The one module [`Self::variants`] reaches: of several, the first with a file of its own,
    /// then the first inline, then one `#[path]` names, and only then one with no file.
    pub fn walk(&self, segments: &[String]) -> (usize, usize) {
        let (variants, taken) = self.variants(segments);
        let preferred = [
            ModKind::File,
            ModKind::Inline,
            ModKind::PathAttribute,
            ModKind::Missing,
        ]
        .iter()
        .find_map(|kind| {
            variants
                .iter()
                .copied()
                .find(|id| self.node(*id).is_some_and(|node| node.kind == *kind))
        });
        (preferred.unwrap_or(0), taken)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub kind: TargetKind,
    pub name: String,
    /// The target's root source file, repo-relative.
    pub root: String,
    pub tree: ModTree,
    /// Whether the root opens with `#![forbid(unsafe_code)]`; `None` when it does not parse.
    pub forbids_unsafe: Option<bool>,
}

/// Which crate a dependency is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DependencyTarget {
    /// A crate the index reads, workspace member or not.
    InRepository(CrateId),
    /// A registry or git crate, or a path outside the repository, by its package name.
    Foreign(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// The name the package writes it by in source: the key when `package = "…"` renames it, else
    /// the library name of the crate it is, which only an in-repository one shows; the key again
    /// for a foreign one. `-` is `_`.
    pub name: String,
    /// The key as the manifest writes it.
    pub key: String,
    pub kind: DependencyKind,
    pub target: DependencyTarget,
    /// The features the entry turns on, those `[workspace.dependencies]` adds included.
    pub features: Vec<String>,
    pub default_features: bool,
    pub optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crate {
    /// The folder holding its `Cargo.toml`, repo-relative: the crate's identity.
    pub dir: String,
    pub package: String,
    /// The library target's name, when it has one.
    pub lib_name: Option<String>,
    pub proc_macro: bool,
    pub workspace_member: bool,
    pub targets: Vec<Target>,
    /// The roots of the targets that lie outside the repository, which are no `targets`.
    pub outside_roots: Vec<String>,
    pub dependencies: Vec<Dependency>,
    /// Each predicate that a `[target.'cfg(…)']` key names, once.
    pub target_predicates: Vec<String>,
    /// Each `target` key that is the name of a target and no `cfg(…)`.
    pub target_triples: Vec<String>,
    /// `[features]`: each feature and what it turns on.
    pub features: IndexMap<String, Vec<String>>,
    /// `[lints] workspace = true`.
    pub lints_workspace: bool,
}

impl Crate {
    pub fn lib(&self) -> Option<&Target> {
        self.targets
            .iter()
            .find(|target| target.kind == TargetKind::Lib)
    }
}

/// What a crate-absolute path starts at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CrateRef {
    /// The importing target's own crate, through `crate`, `self` or `super`.
    Own,
    /// An in-repository crate's library, by its library name.
    InRepository(CrateId),
    /// A foreign crate, by its package name.
    Foreign(String),
    /// `std`, `core`, `alloc`, `proc_macro`.
    Builtin(String),
}

/// Where a file sits: the crate and target that reach it first, and its module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub krate: CrateId,
    pub target: usize,
    /// The node of the tree holding the file, or `None` for an orphan, whose module path its
    /// layout gives.
    pub node: Option<usize>,
    /// The module path, `crate` left out.
    pub module_path: Vec<String>,
    /// Reached through a `#[cfg(test)] mod`: dev-dependencies are in its extern prelude.
    pub test: bool,
}

/// A limit the index found on one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexLimit {
    pub reason: String,
    pub position: Position,
}

pub const BUILTIN_CRATES: [&str; 3] = ["std", "core", "alloc"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceIndex {
    /// The manifest the index was read from.
    pub manifest: String,
    pub crates: Vec<Crate>,
    /// Each file a tree reaches, at the first target reaching it.
    pub places: HashMap<String, Place>,
    pub limits: HashMap<String, Vec<IndexLimit>>,
    /// What a `Cargo.toml` says that the index could not take in (a member that does not parse,
    /// a dependency of no shape it knows): the manifest, and why.
    pub unread: Vec<(String, String)>,
    /// The sources and the manifests read for the index that could not be read or parsed, sorted.
    /// The modules one declares and the crates one names are missing from it, and a path through
    /// them ends early.
    pub unparsed: Vec<String>,
    /// The level `[workspace.lints.rust]` sets `unsafe_code` to.
    pub unsafe_code: Option<String>,
}

/// The module path a file's layout gives under a target root's folder: `a/b.rs` and
/// `a/b/mod.rs` are both `[a, b]`.
fn layout_path(root_dir: &str, file: &str) -> Vec<String> {
    let relative = if root_dir.is_empty() {
        file
    } else {
        file.strip_prefix(root_dir)
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(file)
    };
    let mut names: Vec<String> = relative.split('/').map(ToOwned::to_owned).collect();
    if let Some(last) = names.pop() {
        let stem = last.strip_suffix(".rs").unwrap_or(&last);
        if stem != "mod" {
            names.push(stem.to_owned());
        }
    }
    names
}

impl WorkspaceIndex {
    pub fn krate(&self, id: CrateId) -> Option<&Crate> {
        self.crates.get(id)
    }

    pub fn target(&self, place: &Place) -> Option<&Target> {
        self.krate(place.krate)
            .and_then(|krate| krate.targets.get(place.target))
    }

    /// Whether the file is the root of a target of some crate, build scripts included.
    pub fn is_target_root(&self, file: &str) -> bool {
        let mut targets = self.crates.iter().flat_map(|krate| &krate.targets);
        targets.any(|target| target.root == file)
    }

    /// Whether some target's tree reaches the file.
    pub fn reaches(&self, file: &str) -> bool {
        self.places.contains_key(file)
    }

    /// Where a file sits: reached by a tree, or an orphan under a target root's folder, or `None`
    /// under no target root. An orphan belongs to the package whose folder holds it most closely,
    /// at the first of its targets above the file; another package's target takes it only from
    /// inside that folder. The build script's folder is the package's own, so it adopts no orphan.
    pub fn place_of(&self, file: &str) -> Option<Place> {
        if let Some(place) = self.places.get(file) {
            return Some(place.clone());
        }
        if !file.ends_with(".rs") {
            return None;
        }
        let holder = self.crate_holding(file);
        let within = holder
            .and_then(|id| self.krate(id))
            .map_or("", |krate| krate.dir.as_str());
        let others = (0..self.crates.len()).filter(|id| Some(*id) != holder);
        for krate in holder.into_iter().chain(others) {
            let targets = self.krate(krate).map_or(&[][..], |entry| &entry.targets);
            for (target, one) in targets.iter().enumerate() {
                let root_dir = parent(&one.root);
                if one.kind != TargetKind::Build
                    && one.root != file
                    && is_under(file, &root_dir)
                    && is_under(&root_dir, within)
                {
                    return Some(Place {
                        krate,
                        target,
                        node: None,
                        module_path: layout_path(&root_dir, file),
                        test: false,
                    });
                }
            }
        }
        None
    }

    /// The in-repository crate whose folder holds the file most closely.
    pub fn crate_holding(&self, file: &str) -> Option<CrateId> {
        self.crates
            .iter()
            .enumerate()
            .filter(|(_, krate)| is_under(file, &krate.dir))
            .max_by_key(|(_, krate)| krate.dir.len())
            .map(|(id, _)| id)
    }

    /// What a name of a target's extern prelude stands for: what the crate root's `extern crate`s
    /// bind it to (several under different `cfg`s), else the crate declared by that name.
    pub fn extern_prelude(
        &self,
        krate: Option<CrateId>,
        target: Option<usize>,
        test: bool,
        name: &str,
    ) -> Vec<CrateRef> {
        let bound = krate
            .and_then(|id| self.krate(id))
            .zip(target)
            .and_then(|(entry, target)| entry.targets.get(target))
            .and_then(|one| one.tree.node(0))
            .and_then(|root| root.names.extern_crates.get(name))
            .map_or(&[][..], Vec::as_slice);
        self.crates_named(krate, target, test, name, bound)
    }

    /// As [`Self::extern_prelude`], where the `extern crate`s of the crate root bind the name to `bound`.
    pub fn crates_named(
        &self,
        krate: Option<CrateId>,
        target: Option<usize>,
        test: bool,
        name: &str,
        bound: &[String],
    ) -> Vec<CrateRef> {
        let kind = krate
            .and_then(|id| self.krate(id))
            .zip(target)
            .and_then(|(entry, target)| entry.targets.get(target))
            .map(|one| one.kind);
        let renamed: Vec<CrateRef> = bound
            .iter()
            .filter_map(|one| {
                if one == "self" {
                    Some(CrateRef::Own)
                } else {
                    self.declared_crate(krate, kind, test, one)
                }
            })
            .collect();
        if renamed.is_empty() {
            self.declared_crate(krate, kind, test, name)
                .into_iter()
                .collect()
        } else {
            renamed
        }
    }

    /// The crate a target may name with no `extern crate`: the package's dependencies by the
    /// names it writes them, `std`, `core` and `alloc`, `proc_macro` in a proc-macro crate, and
    /// the package's own library in a bin, test, example or bench target.
    pub fn declared_crate(
        &self,
        krate: Option<CrateId>,
        kind: Option<TargetKind>,
        test: bool,
        name: &str,
    ) -> Option<CrateRef> {
        if BUILTIN_CRATES.contains(&name) {
            return Some(CrateRef::Builtin(name.to_owned()));
        }
        let entry = krate.and_then(|id| self.krate(id))?;
        if name == "proc_macro" && entry.proc_macro {
            return Some(CrateRef::Builtin(name.to_owned()));
        }
        let kinds: &[DependencyKind] = match kind {
            Some(TargetKind::Build) => &[DependencyKind::Build],
            Some(TargetKind::Test | TargetKind::Example | TargetKind::Bench) => {
                &[DependencyKind::Normal, DependencyKind::Dev]
            }
            _ if test => &[DependencyKind::Normal, DependencyKind::Dev],
            _ => &[DependencyKind::Normal],
        };
        if let Some(dependency) = entry
            .dependencies
            .iter()
            .find(|one| one.name == name && kinds.contains(&one.kind))
        {
            return Some(match &dependency.target {
                DependencyTarget::InRepository(id) => CrateRef::InRepository(*id),
                DependencyTarget::Foreign(package) => CrateRef::Foreign(package.clone()),
            });
        }
        let own_lib = !matches!(kind, None | Some(TargetKind::Lib | TargetKind::Build));
        if own_lib && entry.lib_name.as_deref() == Some(name) {
            return krate.map(CrateRef::InRepository);
        }
        None
    }

    /// The limits the index found on a file.
    pub fn limits_of(&self, file: &str) -> &[IndexLimit] {
        self.limits.get(file).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::layout_path;

    #[test]
    fn a_layout_path_drops_mod_rs() {
        assert_eq!(layout_path("c/src", "c/src/a/b.rs"), ["a", "b"]);
        assert_eq!(layout_path("c/src", "c/src/a/mod.rs"), ["a"]);
        assert_eq!(layout_path("", "a.rs"), ["a"]);
    }
}
