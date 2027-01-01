//! Rust's scopes, which the index and the extractor both read, as ADR 3 reads them: a module (a
//! file's top level or an inline `mod`) or a block. A `use` and an item are in scope throughout the scope holding them and every block
//! nested inside, never in a nested `mod`, and an inner scope's name shadows an outer one's.

use std::collections::hash_map::Entry;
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
    fn of(vis: &Visibility) -> Self {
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    /// What each name a `use` binds here may stand for, in the order written: one name can be
    /// bound once in each namespace, and again per `cfg`.
    pub uses: HashMap<String, Vec<UseBinding>>,
    /// Names an item declares here in the type namespace: types, traits and inline modules.
    /// Only these, of the items of a file, can start a path of two segments or more.
    pub types: HashMap<String, Vec<Reach>>,
    /// How many of [`Self::types`] and [`Self::modules`] have each name and are declared under no `cfg`.
    pub ungated: HashMap<String, usize>,
    /// Names an item declares here in the value or macro namespace alone: functions, consts,
    /// statics and macros.
    pub values: HashSet<String>,
    /// The macros `#[macro_export]` puts at the crate root, wherever they are written.
    pub exported_macros: HashSet<String>,
    /// Out-of-line `mod x;` declarations, `#[path]` ones included.
    pub modules: HashMap<String, Vec<Reach>>,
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
        let is_declared = self.types.contains_key(name) || self.modules.contains_key(name);
        let is_taken = self.ungated.contains_key(name);
        let bindings = self.uses.get(name).into_iter().flatten();
        bindings.filter(move |one| !is_taken && (one.gated || !is_declared))
    }

    /// Takes out what one item of the scope binds, `own` being the scope of that item alone. What another item
    /// declares by the same name stays. The values stay too, since they start no longer path.
    pub fn take_out(&mut self, own: &Self) -> Taken {
        for (name, count) in &own.ungated {
            if let Entry::Occupied(mut held) = self.ungated.entry(name.clone()) {
                *held.get_mut() = held.get().saturating_sub(*count);
                if *held.get() == 0 {
                    held.remove();
                }
            }
        }
        Taken {
            uses: cut_each(&mut self.uses, &own.uses),
            types: cut_each(&mut self.types, &own.types),
            modules: cut_each(&mut self.modules, &own.modules),
            globs: cut(&mut self.globs, &own.globs),
            extern_crates: cut_each(&mut self.extern_crates, &own.extern_crates),
        }
    }

    /// Undoes [`Self::take_out`], with the same `own`: each binding is again where it stood.
    pub fn put_back(&mut self, own: &Self, taken: &Taken) {
        for (name, count) in &own.ungated {
            *self.ungated.entry(name.clone()).or_default() += count;
        }
        mend_each(&mut self.uses, &own.uses, &taken.uses);
        mend_each(&mut self.types, &own.types, &taken.types);
        mend_each(&mut self.modules, &own.modules, &taken.modules);
        mend(&mut self.globs, &own.globs, taken.globs);
        mend_each(
            &mut self.extern_crates,
            &own.extern_crates,
            &taken.extern_crates,
        );
    }
}

/// Where what [`Scope::take_out`] took stood, by its name.
#[derive(Debug)]
pub struct Taken {
    uses: HashMap<String, usize>,
    types: HashMap<String, usize>,
    modules: HashMap<String, usize>,
    globs: Option<usize>,
    extern_crates: HashMap<String, usize>,
}

/// Cuts `own` out of `held`, where it is one run, since a scope is made an item at a time. Of two that are written
/// alike the first is cut, and what is left is the same but for its order.
fn cut<T: PartialEq>(held: &mut Vec<T>, own: &[T]) -> Option<usize> {
    if own.is_empty() {
        return None;
    }
    let at = held.windows(own.len()).position(|run| run == own)?;
    held.drain(at..at + own.len());
    Some(at)
}

fn mend<T: Clone>(held: &mut Vec<T>, own: &[T], at: Option<usize>) {
    if let Some(at) = at {
        held.splice(at..at, own.iter().cloned());
    }
}

/// As [`cut`], for each name. One that is left with nothing is no name of the scope.
fn cut_each<T: PartialEq>(
    held: &mut HashMap<String, Vec<T>>,
    own: &HashMap<String, Vec<T>>,
) -> HashMap<String, usize> {
    let mut taken = HashMap::new();
    for (name, run) in own {
        if let Entry::Occupied(mut of_name) = held.entry(name.clone()) {
            if let Some(at) = cut(of_name.get_mut(), run) {
                taken.insert(name.clone(), at);
            }
            if of_name.get().is_empty() {
                of_name.remove();
            }
        }
    }
    taken
}

fn mend_each<T: Clone>(
    held: &mut HashMap<String, Vec<T>>,
    own: &HashMap<String, Vec<T>>,
    taken: &HashMap<String, usize>,
) {
    for (name, at) in taken {
        if let Some(run) = own.get(name) {
            mend(held.entry(name.clone()).or_default(), run, Some(*at));
        }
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
                    *scope.ungated.entry(name_of(&one.ident)).or_default() += 1;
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
                *scope.ungated.entry(name_of(name)).or_default() += 1;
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

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: &str = "
        mod other {} #[cfg(a)] mod other {} mod other; #[cfg(a)] mod other; struct other; trait other {}
        use a as other; use b::{c as other, other, d::other}; #[cfg(a)] use e as other;
        extern crate a as other; #[cfg(a)] extern crate a as other; extern crate self as other;
        use p::*; use q::{r::*, s::*, other as o}; pub use p::*; use p::*; fn other() {} use z;";

    #[test]
    fn what_is_taken_out_is_put_back_where_it_was() {
        let items = syn::parse_file(ITEMS).unwrap().items;
        let lines = LineTable::new(ITEMS);
        let whole = scope_of(items.iter(), &lines);
        for (at, item) in items.iter().enumerate() {
            let own = scope_of(std::iter::once(item), &lines);
            let others = items.iter().enumerate().filter(|(one, _)| *one != at);
            let mut without = scope_of(others.map(|(_, one)| one), &lines);
            let mut scope = whole.clone();
            let taken = scope.take_out(&own);
            let mut left = scope.clone();
            left.values.clone_from(&without.values);
            // `use p::*;` is there twice.
            for one in [&mut left, &mut without] {
                one.globs.sort_by_key(|glob| format!("{glob:?}"));
            }
            assert_eq!(left, without, "{at}");
            scope.put_back(&own, &taken);
            assert_eq!(scope, whole, "{at}");
        }
    }
}
