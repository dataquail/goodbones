//! What the index and the extractor both read off syn's tree: which items only exist under
//! `cfg(test)`, and which `mod` names its file with `#[path]`.

use std::borrow::Cow;

use proc_macro2::{LineColumn, Span, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{AttrStyle, Attribute, Expr, Ident, Item, Lit, LitBool, Meta, Token};

/// The name an identifier stands for: `r#type` is the name `type`.
pub(crate) fn name_of(ident: &Ident) -> String {
    ident.unraw().to_string()
}

/// What a `cfg` asks: `true` and `false` are predicates beside the paths and the lists.
pub(crate) enum Predicate {
    Literal(bool),
    Meta(Box<Meta>),
}

impl Parse for Predicate {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(LitBool) {
            Ok(Self::Literal(input.parse::<LitBool>()?.value))
        } else {
            Ok(Self::Meta(Box::new(input.parse()?)))
        }
    }
}

/// What syn has parsed, as tokens again. Their spans are of a text that holds nothing else, so where
/// one stands in the file is asked here.
pub(crate) struct Again {
    pub tokens: TokenStream,
    start: LineColumn,
}

impl Again {
    /// Reads the text of `span` alone, so that all of a file's values cost no more than the file does.
    pub(crate) fn of(span: Span) -> Option<Self> {
        Some(Self {
            tokens: span.source_text()?.parse().ok()?,
            start: span.start(),
        })
    }

    /// Where a token of it, by its place in the text of its own, stands in the file.
    pub(crate) fn in_the_file(&self, within: LineColumn) -> LineColumn {
        let column = if within.line <= 1 {
            self.start.column + within.column
        } else {
            within.column
        };
        LineColumn {
            line: self.start.line + within.line.saturating_sub(1),
            column,
        }
    }
}

/// The arguments of a list, by the commas between them: one that cannot be read hides no other.
pub(crate) fn arguments(tokens: &TokenStream) -> Vec<TokenStream> {
    let mut out: Vec<Vec<TokenTree>> = vec![Vec::new()];
    for token in tokens.clone() {
        let is_comma = matches!(&token, TokenTree::Punct(one) if one.as_char() == ',');
        if is_comma {
            out.push(Vec::new());
        } else if let Some(last) = out.last_mut() {
            last.push(token);
        }
    }
    out.into_iter()
        .filter(|one| !one.is_empty())
        .map(|one| one.into_iter().collect())
        .collect()
}

/// How deep a predicate may nest: the parser calls itself for each level, and no one writes so many.
const MAX_NESTING: usize = 64;

/// Whether tokens nest no deeper than the parser can be trusted with.
pub(crate) fn may_be_parsed(tokens: &TokenStream) -> bool {
    let mut open = vec![(tokens.clone(), 0)];
    while let Some((tokens, depth)) = open.pop() {
        if depth > MAX_NESTING {
            return false;
        }
        for token in tokens {
            if let TokenTree::Group(group) = token {
                open.push((group.stream(), depth + 1));
            }
        }
    }
    true
}

/// What a `cfg` asks, where the tokens say it.
fn predicate_of(tokens: &TokenStream) -> Option<Predicate> {
    if may_be_parsed(tokens) {
        syn::parse2(tokens.clone()).ok()
    } else {
        None
    }
}

/// Whether what a `cfg_attr` asks holds nowhere, by a `false` written in it: such a one applies nothing.
pub(crate) fn never_holds(predicate: &TokenStream) -> bool {
    predicate_of(predicate).is_some_and(|one| is_always(&one, false))
}

/// Whether a predicate is `value` whatever the configuration, by the literals in it. An `any()` and an
/// `all()` of nothing are left alone.
fn is_always(predicate: &Predicate, value: bool) -> bool {
    let list = match predicate {
        Predicate::Literal(literal) => return *literal == value,
        Predicate::Meta(meta) => match meta.as_ref() {
            Meta::List(list) => list,
            Meta::Path(_) | Meta::NameValue(_) => return false,
        },
    };
    let Ok(inner) = list.parse_args_with(Punctuated::<Predicate, Token![,]>::parse_terminated)
    else {
        return false;
    };
    let one_is = |value: bool| inner.iter().any(|one| is_always(one, value));
    let all_are = |value: bool| !inner.is_empty() && inner.iter().all(|one| is_always(one, value));
    if list.path.is_ident("not") {
        all_are(!value)
    } else if list.path.is_ident("all") {
        if value { all_are(true) } else { one_is(false) }
    } else if list.path.is_ident("any") {
        if value { one_is(true) } else { all_are(false) }
    } else {
        false
    }
}

/// Whether what a `cfg_attr` asks holds only when `test` does.
pub(crate) fn needs_test(predicate: &TokenStream) -> bool {
    match predicate_of(predicate) {
        Some(Predicate::Meta(meta)) => test_only(&meta),
        Some(Predicate::Literal(_)) | None => false,
    }
}

/// Whether a predicate holds wherever `test` does not, as `not(test)` does.
pub(crate) fn holds_without_test(predicate: &TokenStream) -> bool {
    let Some(Predicate::Meta(meta)) = predicate_of(predicate) else {
        return false;
    };
    match meta.as_ref() {
        Meta::List(list) => list.path.is_ident("not") && needs_test(&list.tokens),
        Meta::Path(_) | Meta::NameValue(_) => false,
    }
}

/// Whether a `cfg` predicate holds only when `test` does: `test`, an `all(…)` holding such a
/// predicate, or an `any(…)` of nothing else. `not(test)` is not.
pub(crate) fn test_only(meta: &Meta) -> bool {
    match meta {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) => {
            let Ok(inner) =
                list.parse_args_with(Punctuated::<Predicate, Token![,]>::parse_terminated)
            else {
                return false;
            };
            // A `false` adds nothing to an `any`, and a `true` takes nothing from an `all`.
            let asks_test = |one: &Predicate| match one {
                Predicate::Literal(_) => false,
                Predicate::Meta(meta) => test_only(meta),
            };
            if list.path.is_ident("all") {
                inner.iter().any(asks_test)
            } else if list.path.is_ident("any") {
                let mut may_hold = inner
                    .iter()
                    .filter(|one| !matches!(one, Predicate::Literal(false)))
                    .peekable();
                may_hold.peek().is_some() && may_hold.all(asks_test)
            } else {
                false
            }
        }
        Meta::NameValue(_) => false,
    }
}

/// Whether the attributes put an item under `#[cfg(test)]`.
pub(crate) fn is_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| gates_to_test(&attr.meta))
}

/// Whether an attribute is a `cfg` that holds only when `test` does.
pub(crate) fn gates_to_test(meta: &Meta) -> bool {
    let Meta::List(list) = meta else {
        return false;
    };
    list.path.is_ident("cfg")
        && list
            .parse_args::<Meta>()
            .is_ok_and(|predicate| test_only(&predicate))
}

/// Whether `#[macro_export]` puts a `macro_rules!` at the root of its crate.
pub(crate) fn is_macro_exported(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .any(|attr| attr.path().is_ident("macro_export"))
}

/// What an attribute stands for once its `cfg_attr` is looked through.
#[derive(Default)]
pub(crate) struct Applied {
    /// The attribute itself, or every one a `cfg_attr` may apply, however deep.
    pub metas: Vec<Meta>,
    /// A `cfg_attr(test, …)`: what it applies exists only under test, as a `#[cfg(test)]` item.
    pub test_only: bool,
}

fn apply(meta: &Meta, out: &mut Applied) {
    if !meta.path().is_ident("cfg_attr") {
        out.metas.push(meta.clone());
        return;
    }
    // What does not parse is a limit, which the reader of attributes records.
    let Ok(list) = meta.require_list() else {
        return;
    };
    let arguments = arguments(&list.tokens);
    let mut arguments = arguments.iter();
    let asked = arguments.next();
    if asked.is_some_and(never_holds) {
        return;
    }
    if asked.is_some_and(needs_test) {
        out.test_only = true;
        return;
    }
    for one in arguments {
        if let Ok(one) = syn::parse2::<Meta>(one.clone()) {
            apply(&one, out);
        }
    }
}

/// An attribute with every `cfg_attr` looked through: written for some configuration, it is read
/// for all of them, as a `#[cfg(…)]` item is.
pub(crate) fn applied(attr: &Attribute) -> Applied {
    let mut out = Applied::default();
    apply(&attr.meta, &mut out);
    out
}

/// Whether a `cfg_attr` among the attributes may apply `path = "…"`.
pub(crate) fn has_conditional_path(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg_attr")
            && applied(attr)
                .metas
                .iter()
                .any(|meta| meta.path().is_ident("path"))
    })
}

/// Whether the attributes carry `#[path = "…"]`.
pub(crate) fn has_path_attribute(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("path"))
}

/// What `#[path = "…"]` names, when it is a plain string.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
)]
pub(crate) fn path_attribute(attrs: &[Attribute]) -> Option<String> {
    attrs.iter().find_map(|attr| match &attr.meta {
        Meta::NameValue(named) if named.path.is_ident("path") => match &named.value {
            Expr::Lit(literal) => match &literal.lit {
                Lit::Str(text) => Some(text.value()),
                _ => None,
            },
            _ => None,
        },
        Meta::Path(_) | Meta::List(_) | Meta::NameValue(_) => None,
    })
}

/// Whether the attributes gate what they are written on by any `cfg`.
pub(crate) fn is_gated(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("cfg"))
}

/// An expression's outer attributes.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
)]
pub(crate) fn expr_attrs(expr: &Expr) -> &[Attribute] {
    match expr {
        Expr::Array(one) => &one.attrs,
        Expr::Assign(one) => &one.attrs,
        Expr::Async(one) => &one.attrs,
        Expr::Await(one) => &one.attrs,
        Expr::Binary(one) => &one.attrs,
        Expr::Block(one) => &one.attrs,
        Expr::Break(one) => &one.attrs,
        Expr::Call(one) => &one.attrs,
        Expr::Cast(one) => &one.attrs,
        Expr::Closure(one) => &one.attrs,
        Expr::Const(one) => &one.attrs,
        Expr::Continue(one) => &one.attrs,
        Expr::Field(one) => &one.attrs,
        Expr::ForLoop(one) => &one.attrs,
        Expr::Group(one) => &one.attrs,
        Expr::If(one) => &one.attrs,
        Expr::Index(one) => &one.attrs,
        Expr::Infer(one) => &one.attrs,
        Expr::Let(one) => &one.attrs,
        Expr::Lit(one) => &one.attrs,
        Expr::Loop(one) => &one.attrs,
        Expr::Macro(one) => &one.attrs,
        Expr::Match(one) => &one.attrs,
        Expr::MethodCall(one) => &one.attrs,
        Expr::Paren(one) => &one.attrs,
        Expr::Path(one) => &one.attrs,
        Expr::Range(one) => &one.attrs,
        Expr::RawAddr(one) => &one.attrs,
        Expr::Reference(one) => &one.attrs,
        Expr::Repeat(one) => &one.attrs,
        Expr::Return(one) => &one.attrs,
        Expr::Struct(one) => &one.attrs,
        Expr::Try(one) => &one.attrs,
        Expr::TryBlock(one) => &one.attrs,
        Expr::Tuple(one) => &one.attrs,
        Expr::Unary(one) => &one.attrs,
        Expr::Unsafe(one) => &one.attrs,
        Expr::While(one) => &one.attrs,
        Expr::Yield(one) => &one.attrs,
        _ => &[],
    }
}

/// Whether a file opens with `#![forbid(unsafe_code)]`, alone or in a list.
pub(crate) fn forbids_unsafe(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        matches!(attr.style, AttrStyle::Inner(_))
            && attr.path().is_ident("forbid")
            && attr
                .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
                .is_ok_and(|lints| lints.iter().any(|one| one.path().is_ident("unsafe_code")))
    })
}

/// An item that syn keeps as it is written: its outer attributes, and the rest.
pub(crate) struct Verbatim {
    pub attrs: Vec<Attribute>,
}

impl Parse for Verbatim {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        input.parse::<TokenStream>()?;
        Ok(Self { attrs })
    }
}

/// An item's outer attributes.
pub(crate) fn item_attrs(item: &Item) -> Cow<'_, [Attribute]> {
    let read: &[Attribute] = match item {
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
        Item::Verbatim(tokens) => {
            let read = syn::parse2::<Verbatim>(tokens.clone());
            return Cow::Owned(read.map_or_default(|one| one.attrs));
        }
        _ => &[],
    };
    Cow::Borrowed(read)
}

#[cfg(test)]
mod tests {
    use super::{forbids_unsafe, is_cfg_test};

    #[test]
    fn only_an_inner_forbid_naming_the_lint_forbids_unsafe() {
        let forbids = |source: &str| forbids_unsafe(&syn::parse_file(source).unwrap().attrs);
        assert!(forbids("#![forbid(unsafe_code)]"));
        assert!(forbids(
            "//! Doc.\n#![forbid(missing_docs, unsafe_code, reason = \"x\")]"
        ));
        assert!(!forbids("#![deny(unsafe_code)]"));
        assert!(!forbids("#[forbid(unsafe_code)] fn f() {}"));
        assert!(!forbids(""));
    }

    fn cfg_test(source: &str) -> bool {
        let item: syn::ItemFn = syn::parse_str(&format!("{source} fn f() {{}}")).unwrap();
        is_cfg_test(&item.attrs)
    }

    #[test]
    fn only_a_predicate_that_needs_test_is_test_only() {
        assert!(cfg_test("#[cfg(test)]"));
        assert!(cfg_test("#[cfg(all(test, feature = \"x\"))]"));
        assert!(cfg_test("#[cfg(any(test))]"));
        assert!(cfg_test("#[cfg(all(test, true))]"));
        assert!(cfg_test("#[cfg(any(test, false))]"));
        assert!(!cfg_test("#[cfg(any(test, true))]"));
        assert!(!cfg_test("#[cfg(any(false))]"));
        assert!(!cfg_test("#[cfg(true)]"));
        assert!(!cfg_test("#[cfg(false)]"));
        assert!(!cfg_test("#[cfg(not(test))]"));
        assert!(!cfg_test("#[cfg(any(test, unix))]"));
        assert!(!cfg_test("#[cfg(unix)]"));
        assert!(!cfg_test("#[expect(test)]"));
    }
}
