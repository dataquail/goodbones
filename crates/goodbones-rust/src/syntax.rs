//! What the index and the extractor both read off syn's tree: which items only exist under
//! `cfg(test)`, and which `mod` names its file with `#[path]`.

use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::{Attribute, Ident, Item, Meta, Token};

/// The name an identifier stands for: `r#type` is the name `type`.
pub fn name_of(ident: &Ident) -> String {
    ident.unraw().to_string()
}

/// Whether a `cfg` predicate holds only when `test` does: `test`, an `all(…)` holding such a
/// predicate, or an `any(…)` of nothing else. `not(test)` is not.
fn test_only(meta: &Meta) -> bool {
    match meta {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) => {
            let Ok(inner) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            else {
                return false;
            };
            if list.path.is_ident("all") {
                inner.iter().any(test_only)
            } else if list.path.is_ident("any") {
                !inner.is_empty() && inner.iter().all(test_only)
            } else {
                false
            }
        }
        Meta::NameValue(_) => false,
    }
}

/// Whether the attributes put an item under `#[cfg(test)]`.
pub fn is_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<Meta>()
                .is_ok_and(|predicate| test_only(&predicate))
    })
}

/// What an attribute stands for once its `cfg_attr` is looked through.
#[derive(Default)]
pub struct Applied {
    /// The attribute itself, or every one a `cfg_attr` may apply, however deep.
    pub metas: Vec<Meta>,
    /// A `cfg_attr(test, …)`: what it applies exists only under test, as a `#[cfg(test)]` item.
    pub test_only: bool,
    /// A `cfg_attr` whose arguments do not parse.
    pub unparsed: bool,
}

fn apply(meta: &Meta, out: &mut Applied) {
    if !meta.path().is_ident("cfg_attr") {
        out.metas.push(meta.clone());
        return;
    }
    let arguments = meta
        .require_list()
        .and_then(|list| list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated));
    let Ok(arguments) = arguments else {
        out.unparsed = true;
        return;
    };
    let mut arguments = arguments.iter();
    if arguments.next().is_some_and(test_only) {
        out.test_only = true;
        return;
    }
    for one in arguments {
        apply(one, out);
    }
}

/// An attribute with every `cfg_attr` looked through: written for some configuration, it is read
/// for all of them, as a `#[cfg(…)]` item is.
pub fn applied(attr: &Attribute) -> Applied {
    let mut out = Applied::default();
    apply(&attr.meta, &mut out);
    out
}

/// Whether a `cfg_attr` among the attributes may apply `path = "…"`.
pub fn has_conditional_path(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg_attr")
            && applied(attr)
                .metas
                .iter()
                .any(|meta| meta.path().is_ident("path"))
    })
}

/// Whether the attributes carry `#[path = "…"]`.
pub fn has_path_attribute(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("path"))
}

/// An item's outer attributes.
pub fn item_attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::is_cfg_test;

    fn cfg_test(source: &str) -> bool {
        let item: syn::ItemFn = syn::parse_str(&format!("{source} fn f() {{}}")).unwrap();
        is_cfg_test(&item.attrs)
    }

    #[test]
    fn only_a_predicate_that_needs_test_is_test_only() {
        assert!(cfg_test("#[cfg(test)]"));
        assert!(cfg_test("#[cfg(all(test, feature = \"x\"))]"));
        assert!(cfg_test("#[cfg(any(test))]"));
        assert!(!cfg_test("#[cfg(not(test))]"));
        assert!(!cfg_test("#[cfg(any(test, unix))]"));
        assert!(!cfg_test("#[cfg(unix)]"));
        assert!(!cfg_test("#[allow(test)]"));
    }
}
