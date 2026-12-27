//! What a file says in words and not in names (ADR 7): each `unsafe` among tokens, each attribute by its
//! path, and the arguments of `matches!`.

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, Meta, Pat, Token};

use crate::syntax::{name_of, test_only};

/// Where each `unsafe` stands among tokens. `r#unsafe` is a name.
pub(crate) fn unsafe_among(tokens: &TokenStream, out: &mut Vec<Span>) {
    for token in tokens.clone() {
        match token {
            TokenTree::Ident(ident) if ident == "unsafe" => out.push(ident.span()),
            TokenTree::Group(group) => unsafe_among(&group.stream(), out),
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// Where each `unsafe` stands in an attribute, as in `#[unsafe(no_mangle)]`.
pub(crate) fn unsafe_in_attribute(attr: &Attribute) -> Vec<Span> {
    let mut out = Vec::new();
    let segments = attr.path().segments.iter();
    out.extend(
        segments
            .filter(|one| one.ident == "unsafe")
            .map(|one| one.ident.span()),
    );
    match &attr.meta {
        Meta::Path(_) => {}
        Meta::List(list) => unsafe_among(&list.tokens, &mut out),
        // rustc takes a literal or a macro there, and nothing else.
        Meta::NameValue(named) => {
            if let Expr::Macro(value) = &named.value {
                unsafe_among(&value.mac.tokens, &mut out);
            }
        }
    }
    out
}

/// An attribute, or one that another applies.
pub(crate) struct Applying {
    /// Its path as written, without a `::` before it.
    pub name: String,
    pub span: Span,
    /// It is there under test alone: `cfg_attr(test, …)` applies it.
    pub test: bool,
}

/// An attribute, and each that it applies: a `cfg_attr` some, and `unsafe(…)` the one in it.
pub(crate) fn applying(meta: &Meta, test: bool, out: &mut Vec<Applying>) {
    let path = meta.path();
    let names: Vec<String> = path
        .segments
        .iter()
        .map(|one| name_of(&one.ident))
        .collect();
    out.push(Applying {
        name: names.join("::"),
        span: path
            .segments
            .first()
            .map_or_else(Span::call_site, |one| one.ident.span()),
        test,
    });
    let Meta::List(list) = meta else {
        return;
    };
    let conditional = path.is_ident("cfg_attr");
    if !conditional && !path.is_ident("unsafe") {
        return;
    }
    let Ok(inner) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated) else {
        return;
    };
    let mut inner = inner.iter();
    let test = test || (conditional && inner.next().is_some_and(test_only));
    for one in inner {
        applying(one, test, out);
    }
}

/// The arguments of `matches!`: a value, a pattern and what else has to hold.
pub(crate) struct MatchesBody {
    pub value: Expr,
    pub pattern: Pat,
    pub guard: Option<Expr>,
}

impl Parse for MatchesBody {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let value = input.parse()?;
        input.parse::<Token![,]>()?;
        let pattern = Pat::parse_multi_with_leading_vert(input)?;
        let guard = match input.parse::<Option<Token![if]>>()? {
            Some(_) => Some(input.parse()?),
            None => None,
        };
        input.parse::<Option<Token![,]>>()?;
        Ok(Self {
            value,
            pattern,
            guard,
        })
    }
}
