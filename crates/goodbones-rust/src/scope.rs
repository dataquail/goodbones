//! Rust's scopes, which the index and the extractor both read, as ADR 3 reads them: a module (a
//! file's top level or an inline `mod`) or a block. A `use` and an item are in scope throughout the scope holding them and every block
//! nested inside, never in a nested `mod`, and an inner scope's name shadows an outer one's.

use std::collections::{HashMap, HashSet};

use syn::{Item, UseTree, Visibility};

use crate::kernel::{LineTable, Position};
use crate::syntax::{is_cfg_test, is_gated, item_attrs, name_of};

/// Where a name is visible from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// `pub`.
    Everywhere,
    /// The module so many levels above the declaring one, and all under it: none for a private
    /// name, one for `pub(super)`.
    Above(usize),
    /// `pub(crate)` and `pub(in crate::a)`: the module at this path, and all under it.
    Within(Vec<String>),
}

impl Reach {
    pub(crate) fn of(vis: &Visibility) -> Self {
        let restricted = match vis {
            Visibility::Public(_) => return Self::Everywhere,
            Visibility::Inherited => return Self::Above(0),
            Visibility::Restricted(restricted) => restricted,
        };
        let path: Vec<String> = restricted
            .path
            .segments
            .iter()
            .map(|one| name_of(&one.ident))
            .collect();
        match path.split_first() {
            Some((first, rest)) if first == "crate" => Self::Within(rest.to_vec()),
            Some((first, _)) if first == "self" || first == "super" => {
                Self::Above(path.iter().filter(|one| *one == "super").count())
            }
            _ => Self::Within(path),
        }
    }

    /// Whether a name declared in the module `at` is visible in the module `from`.
    pub fn covers(&self, at: &[String], same_crate: bool, from: &[String]) -> bool {
        match self {
            Self::Everywhere => true,
            _ if !same_crate => false,
            Self::Above(levels) => {
                from.starts_with(at.get(..at.len().saturating_sub(*levels)).unwrap_or(&[]))
            }
            Self::Within(path) => from.starts_with(path),
        }
    }
}

/// What a name a `use` (or `extern crate`) binds stands for, or what a glob takes whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseBinding {
    pub path: Vec<String>,
    pub reach: Reach,
    /// Written under a `cfg`: another binding of the name may be its variant.
    pub gated: bool,
    /// Written from `::`, or an `extern crate`: the first segment is a crate.
    pub absolute: bool,
}

impl UseBinding {
    /// Whether the path goes through the module `name`, where that and the `use` are in the module `above`. A crate
    /// of the name is not asked for.
    pub(crate) fn goes_through(&self, name: &str, above: &[String]) -> bool {
        let Some((first, rest)) = self.path.split_first().filter(|_| !self.absolute) else {
            return false;
        };
        let is_it = |one: Option<&String>| one.is_some_and(|one| one == name);
        match first.as_str() {
            "crate" => rest.starts_with(above) && is_it(rest.get(above.len())),
            "self" => is_it(rest.first()),
            _ => first == name && !rest.is_empty(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    /// What each name a `use` binds here may stand for, in the order written: one name can be
    /// bound once in each namespace, and again per `cfg`.
    pub uses: HashMap<String, Vec<UseBinding>>,
    /// Names an item declares here in the type namespace: types, traits and inline modules.
    /// Only these, of the items of a file, can start a path of two segments or more.
    pub types: HashMap<String, Vec<Reach>>,
    /// Those of [`Self::types`] and [`Self::modules`] that are declared under no `cfg`.
    pub ungated: HashSet<String>,
    /// Names an item declares here in the value or macro namespace alone: functions, consts,
    /// statics and macros.
    pub values: HashSet<String>,
    /// The macros `#[macro_export]` puts at the crate root, wherever they are written.
    pub exported_macros: HashSet<String>,
    /// Out-of-line `mod x;` declarations, `#[path]` ones included.
    pub modules: HashMap<String, Vec<Reach>>,
    /// The names of [`Self::types`] and [`Self::modules`] that only the arguments of a macro declare. Which arm of it
    /// holds is not known, so a `use` or a crate of the name keeps it.
    pub by_macro: HashSet<String>,
    /// The globs `use m::*` of this scope.
    pub globs: Vec<UseBinding>,
    /// The crates each `extern crate` here names, `self` for its own, by the name it binds. At a
    /// crate root, these are in the extern prelude of every module.
    pub extern_crates: HashMap<String, Vec<String>>,
}

impl Scope {
    /// What the `use`s of a name may start a longer path by. A module or a type of the name leaves
    /// a `use` beside it the other namespace, unless a `cfg` picks between the two.
    pub fn starting(&self, name: &str) -> impl Iterator<Item = &UseBinding> {
        let is_declared = (self.types.contains_key(name) || self.modules.contains_key(name))
            && !self.by_macro.contains(name);
        let is_taken = self.ungated.contains(name);
        let bindings = self.uses.get(name).into_iter().flatten();
        bindings.filter(move |one| !is_taken && (one.gated || !is_declared))
    }

    /// Adds a module that the arguments of a macro declare, with a file of its own or within the braces.
    pub(crate) fn declare_by_macro(&mut self, name: &str, reach: Reach, is_inline: bool) {
        if !self.types.contains_key(name) && !self.modules.contains_key(name) {
            self.by_macro.insert(name.to_owned());
        }
        let names = if is_inline {
            &mut self.types
        } else {
            &mut self.modules
        };
        names.entry(name.to_owned()).or_default().push(reach);
    }
}

/// The names of one segment that a `use` leads to, its own and those of the `use`s in `scopes` that it goes
/// through: `b` and `a` for `use b as c;` beside `use a as b;`. Each may name more than what the `use`
/// was followed to, as `use alloc as a;` names the crate beside a function `alloc`.
pub fn renamed<'s>(binding: &'s UseBinding, scopes: &[&'s Scope]) -> Vec<&'s str> {
    let mut names: Vec<&str> = Vec::new();
    let mut open = vec![binding];
    while let Some(one) = open.pop() {
        if let [name] = one.path.as_slice()
            && !one.absolute
            && !names.contains(&name.as_str())
        {
            names.push(name);
            let held = scopes.iter().filter_map(|scope| scope.uses.get(name));
            open.extend(held.flatten());
        }
    }
    names
}

/// One leaf of a `use` tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseLeaf {
    pub path: Vec<String>,
    /// The name it binds; `None` for a glob and for `as _`.
    pub bound: Option<String>,
    pub glob: bool,
    pub position: Position,
}

/// The leaves of a `use` tree: groups and renames expanded, `a::{self}` read as `a`.
pub fn use_leaves(tree: &UseTree, prefix: &[String], lines: &LineTable, out: &mut Vec<UseLeaf>) {
    match tree {
        UseTree::Path(path) => {
            let mut next = prefix.to_vec();
            next.push(name_of(&path.ident));
            use_leaves(&path.tree, &next, lines, out);
        }
        UseTree::Name(name) => {
            let ident = name_of(&name.ident);
            let position = lines.position(name.ident.span().start());
            if ident == "self" {
                out.push(UseLeaf {
                    path: prefix.to_vec(),
                    bound: prefix.last().cloned(),
                    glob: false,
                    position,
                });
            } else {
                let mut path = prefix.to_vec();
                path.push(ident.clone());
                out.push(UseLeaf {
                    path,
                    bound: Some(ident),
                    glob: false,
                    position,
                });
            }
        }
        UseTree::Rename(rename) => {
            let ident = name_of(&rename.ident);
            let mut path = prefix.to_vec();
            if ident != "self" {
                path.push(ident);
            }
            let alias = name_of(&rename.rename);
            out.push(UseLeaf {
                path,
                bound: (alias != "_").then_some(alias),
                glob: false,
                position: lines.position(rename.ident.span().start()),
            });
        }
        UseTree::Glob(glob) => out.push(UseLeaf {
            path: prefix.to_vec(),
            bound: None,
            glob: true,
            position: glob
                .star_token
                .spans
                .first()
                .map_or(Position::START, |span| lines.position(span.start())),
        }),
        UseTree::Group(group) => {
            for item in &group.items {
                use_leaves(item, prefix, lines, out);
            }
        }
    }
}

/// The scope a run of items opens, items under `#[cfg(test)]` left out (they are not read).
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
)]
pub fn scope_of<'i>(items: impl Iterator<Item = &'i Item>, lines: &LineTable) -> Scope {
    let mut scope = Scope::default();
    for item in items {
        let attrs = item_attrs(item);
        let out_of_line_test = matches!(item, Item::Mod(module) if module.content.is_none());
        if is_cfg_test(&attrs) && !out_of_line_test {
            continue;
        }
        let value = match item {
            Item::Const(one) => Some(&one.ident),
            Item::Fn(one) => Some(&one.sig.ident),
            Item::Macro(one) => one.ident.as_ref(),
            Item::Static(one) => Some(&one.ident),
            _ => None,
        };
        if let Some(name) = value {
            scope.values.insert(name_of(name));
            if attrs
                .iter()
                .any(|attr| attr.path().is_ident("macro_export"))
            {
                scope.exported_macros.insert(name_of(name));
            }
        }
        let gated = is_gated(&attrs);
        let name = match item {
            Item::Enum(one) => Some((&one.ident, &one.vis)),
            Item::Struct(one) => Some((&one.ident, &one.vis)),
            Item::Trait(one) => Some((&one.ident, &one.vis)),
            Item::TraitAlias(one) => Some((&one.ident, &one.vis)),
            Item::Type(one) => Some((&one.ident, &one.vis)),
            Item::Union(one) => Some((&one.ident, &one.vis)),
            Item::Mod(one) if one.content.is_some() => Some((&one.ident, &one.vis)),
            Item::Mod(one) => {
                if !gated {
                    scope.ungated.insert(name_of(&one.ident));
                }
                scope
                    .modules
                    .entry(name_of(&one.ident))
                    .or_default()
                    .push(Reach::of(&one.vis));
                None
            }
            Item::Use(one) => {
                let mut leaves = Vec::new();
                use_leaves(&one.tree, &[], lines, &mut leaves);
                for leaf in leaves {
                    let binding = UseBinding {
                        path: leaf.path,
                        absolute: one.leading_colon.is_some(),
                        reach: Reach::of(&one.vis),
                        gated,
                    };
                    if leaf.glob {
                        scope.globs.push(binding);
                    } else if let Some(bound) = leaf.bound {
                        scope.uses.entry(bound).or_default().push(binding);
                    }
                }
                None
            }
            Item::ExternCrate(one) => {
                let crate_name = name_of(&one.ident);
                let bound = one
                    .rename
                    .as_ref()
                    .map_or_else(|| crate_name.clone(), |(_, rename)| name_of(rename));
                if bound != "_" && bound != "self" {
                    let own = crate_name == "self";
                    scope
                        .uses
                        .entry(bound.clone())
                        .or_default()
                        .push(UseBinding {
                            path: vec![if own {
                                "crate".to_owned()
                            } else {
                                crate_name.clone()
                            }],
                            absolute: !own,
                            reach: Reach::of(&one.vis),
                            gated,
                        });
                    scope
                        .extern_crates
                        .entry(bound)
                        .or_default()
                        .push(crate_name);
                }
                None
            }
            _ => None,
        };
        if let Some((name, vis)) = name {
            if !gated {
                scope.ungated.insert(name_of(name));
            }
            scope
                .types
                .entry(name_of(name))
                .or_default()
                .push(Reach::of(vis));
        }
    }
    scope
}
