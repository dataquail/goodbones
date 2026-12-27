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
    /// The attribute's path as written, without a `::` before it.
    pub attribute: String,
    pub kind: SiteKind,
    pub strings: Vec<LitStr>,
    /// Those that are there under test alone: `cfg_attr(test, …)` applies them.
    pub of_test: Vec<LitStr>,
}

pub(crate) fn strings_of(meta: &Meta) -> Held {
    let path = meta.path();
    let names: Vec<String> = path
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
            let is_of_test = path.is_ident("cfg_attr")
                && arguments(&list.tokens).first().is_some_and(needs_test);
            let out = if is_of_test {
                &mut held.of_test
            } else {
                &mut held.strings
            };
            strings_among(&list.tokens, out);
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
