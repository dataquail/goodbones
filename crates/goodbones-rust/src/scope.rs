//! Rust's scopes, which the index and the extractor both read, as ADR 3 reads them: a module (a file's top level or an inline `mod`) or a
//! block. A `use` and an item are in scope throughout the scope holding them and every block
//! nested inside, never in a nested `mod`, and an inner scope's name shadows an outer one's.

use std::collections::{HashMap, HashSet};

use syn::{Item, UseTree};

use crate::kernel::{LineTable, Position};
use crate::syntax::{is_cfg_test, item_attrs, name_of};

/// What a name a `use` (or `extern crate`) binds stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseBinding {
    pub path: Vec<String>,
    /// Written from `::`, or an `extern crate`: the first segment is a crate.
    pub absolute: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    /// The module path of a module scope (`crate` left out); `None` for a block.
    pub module: Option<Vec<String>>,
    /// What each name a `use` binds here may stand for, in the order written: one name can be
    /// bound once in each namespace, and again per `cfg`.
    pub uses: HashMap<String, Vec<UseBinding>>,
    /// Names an item declares here in the type namespace: types, traits and inline modules.
    /// Only these, of the items of a file, can start a path of two segments or more.
    pub types: HashSet<String>,
    /// Names an item declares here in the value or macro namespace alone: functions, consts,
    /// statics and macros.
    pub values: HashSet<String>,
    /// The macros `#[macro_export]` puts at the crate root, wherever they are written.
    pub exported_macros: HashSet<String>,
    /// Out-of-line `mod x;` declarations, `#[path]` ones included.
    pub modules: HashSet<String>,
    /// A glob `use m::*` is in this scope.
    pub glob: bool,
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
pub fn scope_of<'i>(
    items: impl Iterator<Item = &'i Item>,
    module: Option<Vec<String>>,
    lines: &LineTable,
) -> Scope {
    let mut scope = Scope {
        module,
        ..Scope::default()
    };
    for item in items {
        let attrs = item_attrs(item);
        let out_of_line_test = matches!(item, Item::Mod(module) if module.content.is_none());
        if is_cfg_test(attrs) && !out_of_line_test {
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
        let name = match item {
            Item::Enum(one) => Some(&one.ident),
            Item::Struct(one) => Some(&one.ident),
            Item::Trait(one) => Some(&one.ident),
            Item::TraitAlias(one) => Some(&one.ident),
            Item::Type(one) => Some(&one.ident),
            Item::Union(one) => Some(&one.ident),
            Item::Mod(one) if one.content.is_some() => Some(&one.ident),
            Item::Mod(one) => {
                scope.modules.insert(name_of(&one.ident));
                None
            }
            Item::Use(one) => {
                let mut leaves = Vec::new();
                use_leaves(&one.tree, &[], lines, &mut leaves);
                for leaf in leaves {
                    if leaf.glob {
                        scope.glob = true;
                    } else if let Some(bound) = leaf.bound {
                        scope.uses.entry(bound).or_default().push(UseBinding {
                            path: leaf.path,
                            absolute: one.leading_colon.is_some(),
                        });
                    }
                }
                None
            }
            Item::ExternCrate(one) => {
                let crate_name = name_of(&one.ident);
                if crate_name != "self" {
                    let bound = one
                        .rename
                        .as_ref()
                        .map_or_else(|| crate_name.clone(), |(_, rename)| name_of(rename));
                    if bound != "_" {
                        scope.uses.entry(bound).or_default().push(UseBinding {
                            path: vec![crate_name],
                            absolute: true,
                        });
                    }
                }
                None
            }
            _ => None,
        };
        if let Some(name) = name {
            scope.types.insert(name_of(name));
        }
    }
    scope
}
