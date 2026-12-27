//! The strings of a file (ADR 7), each by its value. A byte string and a C string are none.

use goodbones_core::kernel::facts::SiteKind;
use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};
use syn::{Lit, LitStr, Meta};

use crate::syntax::{arguments, name_of, needs_test};

/// Each string among tokens, in the order written.
pub(crate) fn strings_among(tokens: &TokenStream, out: &mut Vec<LitStr>) {
    for token in tokens.clone() {
        match token {
            TokenTree::Literal(literal) => {
                if let Lit::Str(string) = Lit::new(literal) {
                    out.push(string);
                }
            }
            TokenTree::Group(group) => strings_among(&group.stream(), out),
            TokenTree::Ident(_) | TokenTree::Punct(_) => {}
        }
    }
}

/// The strings of an expression, those handed to a macro among them.
#[derive(Default)]
struct Strings(Vec<LitStr>);

impl<'ast> Visit<'ast> for Strings {
    fn visit_lit_str(&mut self, literal: &'ast LitStr) {
        self.0.push(literal.clone());
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        strings_among(&mac.tokens, &mut self.0);
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        strings_among(tokens, &mut self.0);
    }
}

/// The strings that an attribute holds.
pub(crate) struct Held {
    /// The attribute's path as written, without a `::` before it: that of the one in an `unsafe(…)`.
    pub attribute: String,
    pub kind: SiteKind,
    pub strings: Vec<LitStr>,
    /// Those that are there under test alone: `cfg_attr(test, …)` applies them.
    pub of_test: Vec<LitStr>,
}

impl Held {
    /// The strings in the arguments of a `cfg_attr`, and of each that it applies in turn.
    fn applied(&mut self, tokens: &TokenStream, test: bool) {
        let all = arguments(tokens);
        let test = test || all.first().is_some_and(needs_test);
        for one in &all {
            if let Ok(Meta::List(list)) = syn::parse2::<Meta>(one.clone())
                && list.path.is_ident("cfg_attr")
            {
                self.applied(&list.tokens, test);
                continue;
            }
            let out = if test {
                &mut self.of_test
            } else {
                &mut self.strings
            };
            strings_among(one, out);
        }
    }
}

pub(crate) fn strings_of(meta: &Meta) -> Held {
    let path = meta.path();
    // `unsafe(…)` holds one attribute, which is the one that says something.
    let within = match meta {
        Meta::List(list) if path.is_ident("unsafe") => {
            let first = arguments(&list.tokens).into_iter().next();
            first.and_then(|one| syn::parse2::<Meta>(one).ok())
        }
        Meta::Path(_) | Meta::List(_) | Meta::NameValue(_) => None,
    };
    let names: Vec<String> = within
        .as_ref()
        .map_or(path, Meta::path)
        .segments
        .iter()
        .map(|one| name_of(&one.ident))
        .collect();
    let mut held = Held {
        attribute: names.join("::"),
        kind: SiteKind::List,
        strings: Vec::new(),
        of_test: Vec::new(),
    };
    match meta {
        Meta::Path(_) => {}
        Meta::List(list) => {
            if path.is_ident("cfg_attr") {
                held.applied(&list.tokens, false);
            } else {
                strings_among(&list.tokens, &mut held.strings);
            }
        }
        Meta::NameValue(named) => {
            held.kind = if path.is_ident("doc") {
                SiteKind::Doc
            } else {
                SiteKind::NameValue
            };
            let mut strings = Strings::default();
            visit::visit_expr(&mut strings, &named.value);
            held.strings = strings.0;
        }
    }
    held
}
