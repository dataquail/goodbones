//! What a name in a module stands for, as far as the index can tell: followed through `use`s,
//! re-exports, globs and crates of the repository, with Rust's visibility, so that a path is read
//! from the namespace rustc reads it from (ADR 3, "Which paths are edges").

use std::collections::HashSet;

use crate::modules::workspace::domain::std_modules::{is_std_function, is_std_module};
use crate::modules::workspace::domain::workspace_index::{
    CrateId, CrateRef, ModKind, ModNode, ModTree, TargetKind, WorkspaceIndex,
};
use crate::scope::{Reach, UseBinding, renamed};

/// Which of Rust's namespaces a name is in. Only a name in the type namespace can start a path of
/// two segments or more. Ordered by what several readings of one name come to: a type by any of
/// them is a type, and it is a value only when nothing else may supply a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NameKind {
    /// No such name.
    Absent,
    /// A function, a const, a static or a macro, and nothing else by that name.
    Value,
    /// A foreign crate's name, or one the index cannot follow.
    Unknown,
    /// Another crate itself, by whatever name.
    Crate,
    /// A type, a trait or a module.
    Type,
}

/// How many `use`s a name is followed through.
const MAX_STEPS: usize = 16;

/// How many times a module is asked for a name, to tell whether that is one module in all that a glob leads to. One
/// that is asked from two modules counts twice, since each may see another part of it.
const MAX_ASKED: usize = 64;

/// A module of one target's tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Module {
    krate: CrateId,
    target: usize,
    node: usize,
}

/// The module a name is looked for from, which decides what is visible.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Viewer {
    pub krate: CrateId,
    pub target: usize,
    pub module: Vec<String>,
}

/// Where a path leads.
enum Spot {
    Module(Module),
    /// A name that is not a module of the tree, in the module holding it.
    Name(Module, String),
    /// A foreign crate itself.
    Crate,
    /// A module of a crate the compiler ships.
    Shipped,
    /// A function of one.
    Function,
    Unknown,
}

/// A `use` binding already being followed, by the module and the name it binds.
type Followed = (Module, String);

fn chained(head: &[String], tail: &[String]) -> Vec<String> {
    head.iter().chain(tail).cloned().collect()
}

/// Where a path leads in a crate that the index does not read: one the compiler ships, by its name,
/// or a foreign one.
fn outside(shipped: Option<&str>, path: &[String]) -> Spot {
    match shipped {
        _ if path.is_empty() => Spot::Crate,
        Some(name) if is_std_module(name, path) => Spot::Shipped,
        Some(name) if is_std_function(name, path) => Spot::Function,
        Some(_) | None => Spot::Unknown,
    }
}

struct Search<'i> {
    index: &'i WorkspaceIndex,
    seen: HashSet<(Module, String, Viewer)>,
    /// A name led back to a module already counted.
    looped: bool,
}

impl<'i> Search<'i> {
    fn new(index: &'i WorkspaceIndex) -> Self {
        Self {
            index,
            seen: HashSet::new(),
            looped: false,
        }
    }

    fn tree(&self, krate: CrateId, target: usize) -> Option<&'i ModTree> {
        self.index
            .krate(krate)
            .and_then(|entry| entry.targets.get(target))
            .map(|one| &one.tree)
    }

    fn node(&self, at: Module) -> Option<&'i ModNode> {
        self.tree(at.krate, at.target)
            .and_then(|tree| tree.node(at.node))
    }

    fn path_of(&self, at: Module) -> Vec<String> {
        self.tree(at.krate, at.target)
            .map_or_default(|tree| tree.path_of(at.node))
    }

    /// Where a crate-absolute path leads, `of` seen from a target.
    fn reach(
        &self,
        krate: CrateId,
        target: usize,
        of: &CrateRef,
        path: &[String],
        steps: usize,
        followed: &[Followed],
    ) -> Vec<Spot> {
        match of {
            CrateRef::Own => self.walk(krate, target, path, steps, followed),
            CrateRef::InRepository(id) => {
                let lib = self.index.krate(*id).and_then(|entry| {
                    entry
                        .targets
                        .iter()
                        .position(|one| one.kind == TargetKind::Lib)
                });
                match lib {
                    Some(lib) => self.walk(*id, lib, path, steps, followed),
                    None => vec![Spot::Unknown],
                }
            }
            CrateRef::Foreign(_) => vec![outside(None, path)],
            CrateRef::Builtin(name) => vec![outside(Some(name), path)],
        }
    }

    /// Where a path from a target's root leads: down its modules, then through a re-export.
    fn walk(
        &self,
        krate: CrateId,
        target: usize,
        path: &[String],
        steps: usize,
        followed: &[Followed],
    ) -> Vec<Spot> {
        let Some(tree) = self.tree(krate, target) else {
            return vec![Spot::Unknown];
        };
        let (variants, taken) = tree.variants(path);
        let rest = path.get(taken..).unwrap_or_default();
        let mut spots = Vec::new();
        for node in variants {
            let at = Module {
                krate,
                target,
                node,
            };
            match rest {
                [] => spots.push(Spot::Module(at)),
                [name] => spots.push(Spot::Name(at, name.clone())),
                _ => spots.extend(self.through_uses(at, rest, steps, followed, true)),
            }
        }
        if spots.is_empty() {
            spots.push(Spot::Unknown);
        }
        spots
    }

    /// Where a path leads when a `use` or a glob of the module binds its first segment.
    fn through_uses(
        &self,
        at: Module,
        path: &[String],
        steps: usize,
        followed: &[Followed],
        globs: bool,
    ) -> Vec<Spot> {
        let (Some(node), Some((first, rest))) = (self.node(at), path.split_first()) else {
            return Vec::new();
        };
        if steps >= MAX_STEPS {
            return vec![Spot::Unknown];
        }
        let key = (at, first.clone());
        let mut spots = Vec::new();
        if let Some(bindings) = node.names.uses.get(first)
            && !followed.contains(&key)
        {
            let mut followed = followed.to_vec();
            followed.push(key);
            for binding in bindings {
                // A function or a macro cannot start a longer path.
                if !rest.is_empty()
                    && Search::new(self.index).bound(at, binding, steps + 1, &followed)
                        == NameKind::Value
                {
                    continue;
                }
                spots.extend(self.locate(
                    at,
                    &chained(&binding.path, rest),
                    binding.absolute,
                    steps + 1,
                    &followed,
                    globs,
                ));
            }
        }
        if spots.is_empty() && globs {
            for glob in &node.names.globs {
                let supplied =
                    Search::new(self.index).through_glob(at, glob, first, steps + 1, followed);
                if supplied >= NameKind::Crate {
                    spots.extend(self.locate(
                        at,
                        &chained(&glob.path, path),
                        glob.absolute,
                        steps + 1,
                        followed,
                        false,
                    ));
                }
            }
        }
        spots
    }

    /// Where the path of a `use` in the module `at` leads. `globs` is off for a glob's own path,
    /// which is not looked for behind the module's other globs.
    fn locate(
        &self,
        at: Module,
        path: &[String],
        absolute: bool,
        steps: usize,
        followed: &[Followed],
        globs: bool,
    ) -> Vec<Spot> {
        let (Some(node), Some((first, rest))) = (self.node(at), path.split_first()) else {
            return vec![Spot::Unknown];
        };
        if steps >= MAX_STEPS {
            return vec![Spot::Unknown];
        }
        let own = |path: &[String]| self.walk(at.krate, at.target, path, steps, followed);
        if !absolute {
            match first.as_str() {
                "crate" => return own(rest),
                "self" | "super" => {
                    let mut module = self.path_of(at);
                    let mut rest = path;
                    while let Some((step, after)) = rest.split_first() {
                        match step.as_str() {
                            "self" => {}
                            "super" if module.pop().is_some() => {}
                            "super" => return vec![Spot::Unknown],
                            _ => break,
                        }
                        rest = after;
                    }
                    return own(&chained(&module, rest));
                }
                _ => {}
            }
            // Of a module that a macro declares and a crate by one name, the crate is surely there.
            let is_a_crate = node.names.by_macro.contains(first)
                && !self
                    .index
                    .extern_prelude(Some(at.krate), Some(at.target), node.test, first)
                    .is_empty();
            let is_bound = node.names.by_macro.contains(first)
                && node.names.uses.get(first).is_some_and(|held| {
                    let above = self.path_of(at);
                    !held.iter().all(|one| one.goes_through(first, &above))
                });
            if node.children.contains_key(first) && !is_a_crate && !is_bound {
                return own(&chained(&self.path_of(at), path));
            }
            let spots = self.through_uses(at, path, steps, followed, false);
            if !spots.is_empty() {
                return spots;
            }
            if node.children.contains_key(first) && !is_a_crate {
                return own(&chained(&self.path_of(at), path));
            }
            if !is_a_crate
                && rest.is_empty()
                && (node.names.types.contains_key(first) || node.names.values.contains(first))
            {
                return vec![Spot::Name(at, first.clone())];
            }
            if !is_a_crate && node.names.types.contains_key(first) {
                return vec![Spot::Unknown];
            }
        }
        let mut spots: Vec<Spot> = self
            .index
            .extern_prelude(Some(at.krate), Some(at.target), node.test, first)
            .iter()
            .flat_map(|of| self.reach(at.krate, at.target, of, rest, steps, followed))
            .collect();
        if spots.is_empty() && !absolute && globs {
            spots = self.through_uses(at, path, steps, followed, true);
        }
        if spots.is_empty() {
            spots.push(Spot::Unknown);
        }
        spots
    }

    /// The namespace of what one `use` binds.
    fn bound(
        &mut self,
        at: Module,
        binding: &UseBinding,
        steps: usize,
        followed: &[Followed],
    ) -> NameKind {
        let viewer = self.viewer(at);
        let found = self
            .locate(at, &binding.path, binding.absolute, steps, followed, true)
            .into_iter()
            .map(|spot| self.kind_of(spot, &viewer, steps, followed))
            .max();
        match found {
            // It binds something, which a macro may have written.
            None | Some(NameKind::Absent) if !self.looped => NameKind::Unknown,
            Some(NameKind::Value) if self.may_be_shipped(at, binding) => NameKind::Unknown,
            found => found.unwrap_or(NameKind::Absent),
        }
    }

    /// Whether a `use` of a function by one segment names one of the compiler's crates beside it.
    fn may_be_shipped(&self, at: Module, binding: &UseBinding) -> bool {
        self.node(at).is_some_and(|node| {
            renamed(binding, &[&node.names]).iter().any(|name| {
                let (krate, target) = (Some(at.krate), Some(at.target));
                let crates = self.index.extern_prelude(krate, target, node.test, name);
                crates.iter().any(|one| matches!(one, CrateRef::Builtin(_)))
            })
        })
    }

    fn viewer(&self, at: Module) -> Viewer {
        Viewer {
            krate: at.krate,
            target: at.target,
            module: self.path_of(at),
        }
    }

    fn kind_of(
        &mut self,
        spot: Spot,
        viewer: &Viewer,
        steps: usize,
        followed: &[Followed],
    ) -> NameKind {
        match spot {
            Spot::Crate => NameKind::Crate,
            Spot::Module(at) if at.node == 0 && at.krate != viewer.krate => NameKind::Crate,
            Spot::Module(_) | Spot::Shipped => NameKind::Type,
            Spot::Function => NameKind::Value,
            Spot::Unknown => NameKind::Unknown,
            Spot::Name(at, name) => self.in_module(at, &name, viewer, steps, followed),
        }
    }

    /// What a module supplies under a name to the module looking.
    fn in_module(
        &mut self,
        at: Module,
        name: &str,
        viewer: &Viewer,
        steps: usize,
        followed: &[Followed],
    ) -> NameKind {
        let Some(node) = self.node(at) else {
            return NameKind::Unknown;
        };
        if matches!(node.kind, ModKind::PathAttribute | ModKind::Missing) || steps >= MAX_STEPS {
            return NameKind::Unknown;
        }
        // Globs may lead back here; what this module supplies is already counted.
        if !self.seen.insert((at, name.to_owned(), viewer.clone())) {
            self.looped = true;
            return NameKind::Absent;
        }
        let path = self.path_of(at);
        let same = at.krate == viewer.krate && at.target == viewer.target;
        let visible = |reach: &Reach| reach.covers(&path, same, &viewer.module);
        let declared = [&node.names.types, &node.names.modules];
        let is_declared = declared
            .iter()
            .filter_map(|names| names.get(name))
            .flatten()
            .any(visible);
        let by_macro = is_declared && node.names.by_macro.contains(name);
        if is_declared && !by_macro {
            return NameKind::Type;
        }
        let macro_at_root = at.node == 0
            && self
                .tree(at.krate, at.target)
                .is_some_and(|tree| tree.exported_macros.contains(name));
        // As a crate, it gives way to one that the target names by itself.
        let mut found = if by_macro {
            NameKind::Crate
        } else if node.names.values.contains(name) || macro_at_root {
            NameKind::Value
        } else {
            NameKind::Absent
        };
        let key = (at, name.to_owned());
        if let Some(bindings) = node.names.uses.get(name)
            && !followed.contains(&key)
        {
            let mut followed = followed.to_vec();
            followed.push(key);
            for binding in bindings.iter().filter(|one| visible(&one.reach)) {
                found = found.max(self.bound(at, binding, steps + 1, &followed));
            }
        }
        for glob in node.names.globs.iter().filter(|one| visible(&one.reach)) {
            if found == NameKind::Type {
                break;
            }
            found = found.max(self.through_glob(at, glob, name, steps + 1, followed));
        }
        found
    }

    /// What a glob of the module `at` supplies under a name.
    fn through_glob(
        &mut self,
        at: Module,
        glob: &UseBinding,
        name: &str,
        steps: usize,
        followed: &[Followed],
    ) -> NameKind {
        let viewer = self.viewer(at);
        self.locate(at, &glob.path, glob.absolute, steps, followed, false)
            .into_iter()
            .map(|spot| self.supplied(spot, name, &viewer, steps, followed))
            .max()
            .unwrap_or(NameKind::Unknown)
    }

    /// What a glob over a place supplies under a name.
    fn supplied(
        &mut self,
        spot: Spot,
        name: &str,
        viewer: &Viewer,
        steps: usize,
        followed: &[Followed],
    ) -> NameKind {
        match spot {
            Spot::Module(module) => self.in_module(module, name, viewer, steps, followed),
            Spot::Crate | Spot::Shipped | Spot::Function | Spot::Unknown => NameKind::Unknown,
            Spot::Name(at, of) => {
                let Some(node) = self.node(at) else {
                    return NameKind::Unknown;
                };
                // An enum: its variants start no longer path.
                if node.names.types.contains_key(&of) {
                    return NameKind::Absent;
                }
                let key = (at, of.clone());
                let bindings = node.names.uses.get(&of);
                if steps >= MAX_STEPS || followed.contains(&key) {
                    return NameKind::Unknown;
                }
                let mut followed = followed.to_vec();
                followed.push(key);
                bindings
                    .into_iter()
                    .flatten()
                    .flat_map(|one| {
                        self.locate(at, &one.path, one.absolute, steps + 1, &followed, true)
                    })
                    .collect::<Vec<_>>()
                    .into_iter()
                    .map(|spot| self.supplied(spot, name, viewer, steps + 1, &followed))
                    .max()
                    .unwrap_or(NameKind::Unknown)
            }
        }
    }
}

impl Search<'_> {
    /// Whether the module `to` of the viewer's crate is all that a name of these modules is seen to be, by whatever
    /// `use`s and globs. Past the bound it may be more.
    fn is_only(&self, over: Vec<Spot>, name: &str, viewer: &Viewer, to: &[String]) -> bool {
        let is_own = |at: Module| at.krate == viewer.krate && at.target == viewer.target;
        let is_it = |at: Module| is_own(at) && self.path_of(at) == to;
        let asked = |spots: Vec<Spot>, name: &str, from: &Viewer| {
            let modules = spots.into_iter().filter_map(|spot| match spot {
                Spot::Module(at) => Some((at, name.to_owned(), from.clone())),
                Spot::Name(..) | Spot::Crate | Spot::Shipped | Spot::Function | Spot::Unknown => {
                    None
                }
            });
            modules.collect::<Vec<_>>()
        };
        let mut open = asked(over, name, viewer);
        let mut seen = HashSet::new();
        let mut is_found = false;
        while let Some(step) = open.pop() {
            let (at, name, from) = &step;
            let Some(node) = self.node(*at).filter(|_| !seen.contains(&step)) else {
                continue;
            };
            if seen.len() >= MAX_ASKED {
                return false;
            }
            let here = self.viewer(*at);
            let same = at.krate == from.krate && at.target == from.target;
            let visible = |reach: &Reach| reach.covers(&here.module, same, &from.module);
            let mut declared = [&node.names.types, &node.names.modules]
                .into_iter()
                .filter_map(|names| names.get(name))
                .flatten();
            if declared.any(visible) {
                if chained(&here.module, std::slice::from_ref(name)) != to || !is_own(*at) {
                    return false;
                }
                is_found = true;
            }
            let uses = node.names.uses.get(name).into_iter().flatten();
            for one in uses.filter(|one| visible(&one.reach)) {
                for spot in self.locate(*at, &one.path, one.absolute, 0, &[], true) {
                    match spot {
                        Spot::Module(at) if is_it(at) => is_found = true,
                        Spot::Name(at, name) => open.push((at, name, here.clone())),
                        Spot::Function => {}
                        Spot::Module(_) | Spot::Crate | Spot::Shipped | Spot::Unknown => {
                            return false;
                        }
                    }
                }
            }
            for glob in node.names.globs.iter().filter(|one| visible(&one.reach)) {
                let over = self.locate(*at, &glob.path, glob.absolute, 0, &[], false);
                open.extend(asked(over, name, &here));
            }
            seen.insert(step);
        }
        is_found
    }

    /// Whether a `use` written in `file` binds the name in the module `at`, or in one of the file
    /// that the module's globs are over, where `viewer` sees it.
    fn binds(
        &self,
        at: Module,
        name: &str,
        viewer: &Viewer,
        file: &str,
        seen: &mut Vec<Module>,
    ) -> bool {
        let Some(node) = self.node(at).filter(|one| one.file == file) else {
            return false;
        };
        if seen.contains(&at) {
            return false;
        }
        seen.push(at);
        let path = self.path_of(at);
        let same = at.krate == viewer.krate && at.target == viewer.target;
        let visible = |one: &&UseBinding| one.reach.covers(&path, same, &viewer.module);
        let mut bindings = node.names.uses.get(name).into_iter().flatten();
        if bindings.any(|one| visible(&one)) {
            return true;
        }
        let here = self.viewer(at);
        node.names.globs.iter().filter(visible).any(|glob| {
            let over = self.locate(at, &glob.path, glob.absolute, 0, &[], false);
            over.into_iter().any(|spot| match spot {
                Spot::Module(module) => self.binds(module, name, &here, file, seen),
                Spot::Name(..) | Spot::Crate | Spot::Shipped | Spot::Function | Spot::Unknown => {
                    false
                }
            })
        })
    }
}

/// The namespace of the name that a path into a crate the compiler ships ends at, which takes no index
/// to tell.
pub fn shipped_kind(of: &CrateRef, path: &[String]) -> NameKind {
    let CrateRef::Builtin(name) = of else {
        return NameKind::Unknown;
    };
    match outside(Some(name), path) {
        Spot::Crate => NameKind::Crate,
        Spot::Shipped => NameKind::Type,
        Spot::Function => NameKind::Value,
        Spot::Module(_) | Spot::Name(..) | Spot::Unknown => NameKind::Unknown,
    }
}

impl WorkspaceIndex {
    /// Whether a glob over a module brings in a name that a `use` of `file` binds.
    pub fn binds_in_file(
        &self,
        viewer: &Viewer,
        (of, path): (&CrateRef, &[String]),
        name: &str,
        file: &str,
    ) -> bool {
        let search = Search::new(self);
        let over = search.reach(viewer.krate, viewer.target, of, path, 0, &[]);
        over.into_iter().any(|spot| match spot {
            Spot::Module(at) => search.binds(at, name, viewer, file, &mut Vec::new()),
            Spot::Name(..) | Spot::Crate | Spot::Shipped | Spot::Function | Spot::Unknown => false,
        })
    }

    /// Whether the module `to` of the viewer's own crate is all that a glob over a crate-absolute path is seen to
    /// supply under a name.
    pub fn glob_supplies_only(
        &self,
        viewer: &Viewer,
        (of, path): (&CrateRef, &[String]),
        name: &str,
        to: &[String],
    ) -> bool {
        let search = Search::new(self);
        let over = search.reach(viewer.krate, viewer.target, of, path, 0, &[]);
        search.is_only(over, name, viewer, to)
    }

    /// The namespace of the name a crate-absolute path ends at.
    pub fn name_kind(&self, viewer: &Viewer, of: &CrateRef, path: &[String]) -> NameKind {
        let mut search = Search::new(self);
        search
            .reach(viewer.krate, viewer.target, of, path, 0, &[])
            .into_iter()
            .map(|spot| search.kind_of(spot, viewer, 0, &[]))
            .max()
            .unwrap_or(NameKind::Unknown)
    }

    /// What a glob over a crate-absolute path supplies under a name.
    pub fn glob_supplies(
        &self,
        viewer: &Viewer,
        of: &CrateRef,
        path: &[String],
        name: &str,
    ) -> NameKind {
        let mut search = Search::new(self);
        search
            .reach(viewer.krate, viewer.target, of, path, 0, &[])
            .into_iter()
            .map(|spot| search.supplied(spot, name, viewer, 0, &[]))
            .max()
            .unwrap_or(NameKind::Unknown)
    }
}
