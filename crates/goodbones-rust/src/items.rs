//! Every top-level item of a file, whoever may name it (ADR 7). What a file exports is some of them.

use std::collections::HashSet;

use goodbones_core::kernel::facts::{ItemKind, ItemSite, ItemVisibility, MemberSubject, Site};
use proc_macro2::{Span, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::{Item, ItemImpl, Type, Visibility};

use crate::kernel::{LineTable, Position};
use crate::scope::use_leaves;
use crate::syntax::{is_cfg_test, is_macro_exported, item_attrs, name_of};

const ANY: &[ItemVisibility] = &[
    ItemVisibility::Public,
    ItemVisibility::Restricted,
    ItemVisibility::Private,
];
/// `#[macro_export]`, or not.
const EXPORTED_OR_NOT: &[ItemVisibility] = &[ItemVisibility::Public, ItemVisibility::Private];
const NONE: &[ItemVisibility] = &[];

/// Every kind of item a Rust file has, and the visibilities one may have.
pub(crate) const ITEMS: &[(ItemKind, &[ItemVisibility])] = &[
    (ItemKind::Function, ANY),
    (ItemKind::Struct, ANY),
    (ItemKind::Union, ANY),
    (ItemKind::Enum, ANY),
    (ItemKind::Trait, ANY),
    (ItemKind::Type, ANY),
    (ItemKind::Constant, ANY),
    (ItemKind::Static, ANY),
    (ItemKind::Module, ANY),
    (ItemKind::Use, ANY),
    (ItemKind::Impl, NONE),
    (ItemKind::Macro, NONE),
    (ItemKind::MacroDefinition, EXPORTED_OR_NOT),
    (ItemKind::ExternCrate, ANY),
    (ItemKind::ExternBlock, NONE),
    (ItemKind::Other, NONE),
];

/// The name of an item that has none.
const NAMELESS: &str = "_";

fn visibility_of(vis: &Visibility) -> ItemVisibility {
    match vis {
        Visibility::Public(_) => ItemVisibility::Public,
        Visibility::Restricted(_) => ItemVisibility::Restricted,
        Visibility::Inherited => ItemVisibility::Private,
    }
}

/// The type an `impl` is of, by its last segment.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that have a name are named"
)]
fn type_name(of: &Type) -> Option<String> {
    match of {
        Type::Path(path) => path.path.segments.last().map(|one| name_of(&one.ident)),
        Type::Reference(one) => type_name(&one.elem),
        Type::Paren(one) => type_name(&one.elem),
        Type::Group(one) => type_name(&one.elem),
        _ => None,
    }
}

/// What an `impl` of a trait says: the type, held by the name of the trait. A type that has no name,
/// a tuple for one, goes by `_`, or an `impl` for it would pass unseen. `impl !Trait for X` is one too.
pub(crate) fn implementation_of(item: &ItemImpl, test: bool) -> Option<(Site, Span)> {
    let (_, path, _) = item.trait_.as_ref()?;
    let site = Site {
        subject: MemberSubject::Implementations,
        name: type_name(&item.self_ty).unwrap_or_else(|| NAMELESS.to_owned()),
        in_: path.segments.last().map(|one| name_of(&one.ident)),
        declares: None,
        kind: None,
        test,
    };
    Some((site, item.impl_token.span))
}

/// Each identifier among tokens, however deep, once, in source order.
fn names_among(tokens: TokenStream, seen: &mut HashSet<String>, out: &mut Vec<(String, Span)>) {
    for token in tokens {
        match token {
            TokenTree::Group(group) => names_among(group.stream(), seen, out),
            TokenTree::Ident(ident) => {
                let name = name_of(&ident);
                if seen.insert(name.clone()) {
                    out.push((name, ident.span()));
                }
            }
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// The names that each macro called at the top level of a file is handed, held by the name of the
/// macro. A `macro_rules!` is handed a pattern and calls nothing.
pub(crate) fn macro_names(items: &[Item]) -> Vec<(Site, Span)> {
    let mut out = Vec::new();
    for item in items {
        let Item::Macro(called) = item else { continue };
        if called.ident.is_some() {
            continue;
        }
        let holder = called.mac.path.segments.last();
        let holder = holder.map(|one| name_of(&one.ident));
        let test = is_cfg_test(&called.attrs);
        let mut names = Vec::new();
        names_among(called.mac.tokens.clone(), &mut HashSet::new(), &mut names);
        out.extend(names.into_iter().map(|(name, span)| {
            let site = Site {
                subject: MemberSubject::MacroNames,
                name,
                in_: holder.clone(),
                declares: None,
                kind: None,
                test,
            };
            (site, span)
        }));
    }
    out
}

/// The items one statement makes: one, but a `use` is one for each name it binds.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "syn's syntax tree is `#[non_exhaustive]`: what it cannot name is an item of kind other"
)]
fn items_of(item: &Item, lines: &LineTable, out: &mut Vec<(ItemSite, Position)>) {
    let test = is_cfg_test(&item_attrs(item));
    let mut push = |kind, name: String, visibility, position| {
        out.push((
            ItemSite {
                name,
                item: kind,
                visibility,
                test,
            },
            position,
        ));
    };
    let start = lines.position(item.span().start());
    let named = match item {
        Item::Fn(one) => Some((ItemKind::Function, &one.sig.ident, &one.vis)),
        Item::Struct(one) => Some((ItemKind::Struct, &one.ident, &one.vis)),
        Item::Union(one) => Some((ItemKind::Union, &one.ident, &one.vis)),
        Item::Enum(one) => Some((ItemKind::Enum, &one.ident, &one.vis)),
        Item::Trait(one) => Some((ItemKind::Trait, &one.ident, &one.vis)),
        Item::TraitAlias(one) => Some((ItemKind::Trait, &one.ident, &one.vis)),
        Item::Type(one) => Some((ItemKind::Type, &one.ident, &one.vis)),
        Item::Const(one) => Some((ItemKind::Constant, &one.ident, &one.vis)),
        Item::Static(one) => Some((ItemKind::Static, &one.ident, &one.vis)),
        Item::Mod(one) => Some((ItemKind::Module, &one.ident, &one.vis)),
        Item::ExternCrate(one) => {
            let bound = one.rename.as_ref().map_or(&one.ident, |(_, rename)| rename);
            Some((ItemKind::ExternCrate, bound, &one.vis))
        }
        _ => None,
    };
    if let Some((kind, ident, vis)) = named {
        let at = lines.position(ident.span().start());
        push(kind, name_of(ident), Some(visibility_of(vis)), at);
        return;
    }
    match item {
        Item::Use(one) => {
            let visibility = Some(visibility_of(&one.vis));
            let mut leaves = Vec::new();
            use_leaves(&one.tree, &[], lines, &mut leaves);
            if leaves.is_empty() {
                push(ItemKind::Use, NAMELESS.to_owned(), visibility, start);
            }
            for leaf in leaves {
                let otherwise = if leaf.glob { "*" } else { NAMELESS };
                let name = leaf.bound.unwrap_or_else(|| otherwise.to_owned());
                push(ItemKind::Use, name, visibility, leaf.position);
            }
        }
        Item::Impl(one) => {
            let name = type_name(&one.self_ty).unwrap_or_else(|| NAMELESS.to_owned());
            let at = lines.position(one.impl_token.span.start());
            push(ItemKind::Impl, name, None, at);
        }
        Item::Macro(one) => match (&one.ident, one.mac.path.segments.last()) {
            (Some(ident), _) => {
                let visibility = if is_macro_exported(&one.attrs) {
                    ItemVisibility::Public
                } else {
                    ItemVisibility::Private
                };
                let at = lines.position(ident.span().start());
                push(
                    ItemKind::MacroDefinition,
                    name_of(ident),
                    Some(visibility),
                    at,
                );
            }
            (None, called) => {
                let name = called.map_or_else(String::new, |last| name_of(&last.ident));
                let at = lines.position(one.mac.path.span().start());
                push(ItemKind::Macro, format!("{name}!"), None, at);
            }
        },
        Item::ForeignMod(one) => {
            // `extern { .. }` is `extern "C" { .. }`.
            let abi = one.abi.name.as_ref();
            let name = abi.map_or_else(|| "C".to_owned(), syn::LitStr::value);
            push(ItemKind::ExternBlock, name, None, start);
        }
        _ => push(ItemKind::Other, NAMELESS.to_owned(), None, start),
    }
}

/// Every item of a file, in source order, with where its name is written.
pub(crate) fn item_sites(items: &[Item], lines: &LineTable) -> Vec<(ItemSite, Position)> {
    let mut out = Vec::new();
    for item in items {
        items_of(item, lines, &mut out);
    }
    out
}
