//! What a file says in words and not in names (ADR 7): each `unsafe` among tokens, each attribute by its
//! path, and the arguments of `matches!`.

use goodbones_core::kernel::facts::SiteKind;
use proc_macro2::{Delimiter, LineColumn, Span, TokenStream, TokenTree};
use syn::parse::{Parse, ParseStream};
use syn::{Expr, Meta, Pat, Token};

use crate::syntax::{Again, Predicate, arguments, gates_to_test, name_of, needs_test, never_holds};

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

/// Where each `async` stands among tokens, with what it is of. One in the arguments of a macro is
/// none, as in the arguments of one that is read.
pub(crate) fn async_among(tokens: &TokenStream, out: &mut Vec<(Span, Option<SiteKind>)>) {
    let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let mut rest = tokens.as_slice();
    let is_punct = |token: Option<&TokenTree>, of: char| matches!(token, Some(TokenTree::Punct(one)) if one.as_char() == of);
    while let Some((token, after)) = rest.split_first() {
        rest = after;
        match token {
            TokenTree::Ident(ident) if ident == "async" => {
                out.push((ident.span(), kind_of_async(after)));
            }
            TokenTree::Ident(_) if is_punct(after.first(), '!') => {
                let arguments = after
                    .iter()
                    .skip(1)
                    .position(|one| !matches!(one, TokenTree::Ident(_)));
                if let Some(at) = arguments
                    && matches!(after.get(at + 1), Some(TokenTree::Group(_)))
                {
                    rest = after.get(at + 2..).unwrap_or_default();
                }
            }
            TokenTree::Group(group) => async_among(&group.stream(), out),
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

fn kind_of_async(after: &[TokenTree]) -> Option<SiteKind> {
    let is_of_a_fn = |one: &&TokenTree| match one {
        TokenTree::Ident(ident) => ["unsafe", "safe", "extern"]
            .iter()
            .any(|word| ident == word),
        TokenTree::Literal(_) => true,
        TokenTree::Group(_) | TokenTree::Punct(_) => false,
    };
    let next = after
        .iter()
        .find(|one| !is_of_a_fn(one) && !matches!(one, TokenTree::Ident(ident) if ident == "move"));
    match next {
        Some(TokenTree::Ident(ident)) if ident == "fn" => Some(SiteKind::Function),
        Some(TokenTree::Group(_)) => Some(SiteKind::Block),
        Some(TokenTree::Punct(one)) if one.as_char() == '|' => Some(SiteKind::Closure),
        Some(TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_)) | None => None,
    }
}

/// An attribute, or one that another applies.
pub(crate) struct Applying {
    /// Its path as written, without a `::` before it.
    pub name: String,
    pub span: Span,
    /// It is there under test alone: `cfg_attr(test, …)` applies it.
    pub test: bool,
}

/// What an attribute says.
#[derive(Default)]
pub(crate) struct Applies {
    /// The attribute, and each that it applies: a `cfg_attr` some, and `unsafe(…)` the one in it.
    pub attributes: Vec<Applying>,
    /// Each `unsafe` in it, and whether it is there under test alone.
    pub unsafes: Vec<(LineColumn, bool)>,
    /// Some of it is no attribute that can be read.
    pub unread: bool,
}

impl Applies {
    pub(crate) fn of(meta: &Meta) -> Self {
        let mut out = Self::default();
        out.meta(meta, false);
        out
    }

    fn meta(&mut self, meta: &Meta, test: bool) {
        let path = meta.path();
        let segments = path.segments.iter();
        let names: Vec<String> = segments.map(|one| name_of(&one.ident)).collect();
        self.attributes.push(Applying {
            name: names.join("::"),
            span: path
                .segments
                .first()
                .map_or_else(Span::call_site, |one| one.ident.span()),
            test,
        });
        let own = path.segments.iter().filter(|one| one.ident == "unsafe");
        self.unsafes
            .extend(own.map(|one| (one.ident.span().start(), test)));
        match meta {
            Meta::Path(_) => {}
            Meta::List(list) if path.is_ident("cfg_attr") => {
                let arguments = arguments(&list.tokens);
                let Some((asked, applied)) = arguments.split_first() else {
                    self.unread = true;
                    return;
                };
                self.unsafes_among(asked, test);
                self.unread |= syn::parse2::<Predicate>(asked.clone()).is_err();
                if never_holds(asked) {
                    // It applies no attribute. An `unsafe` counts as a token, wherever it stands.
                    for one in applied {
                        self.unsafes_among(one, test);
                    }
                    return;
                }
                let test = test || needs_test(asked);
                for one in applied {
                    self.tokens(one, test);
                }
            }
            Meta::List(list) => {
                self.unsafes_among(&list.tokens, test);
                if path.is_ident("unsafe") {
                    let mut inner = Self::default();
                    for one in arguments(&list.tokens) {
                        inner.tokens(&one, test);
                    }
                    self.attributes.append(&mut inner.attributes);
                    self.unread |= inner.unread;
                }
            }
            // rustc takes a literal or a macro there, but of an item that a `cfg` takes out it asks no
            // more than that the value parses.
            Meta::NameValue(named) => {
                if let Expr::Lit(_) = &named.value {
                    return;
                }
                let Some(value) = Again::of(syn::spanned::Spanned::span(&named.value)) else {
                    self.unread = true;
                    return;
                };
                let mut found = Vec::new();
                unsafe_among(&value.tokens, &mut found);
                let found = found
                    .into_iter()
                    .map(|one| (value.in_the_file(one.start()), test));
                self.unsafes.extend(found);
            }
        }
    }

    /// What stands between the brackets of an attribute. One that cannot be read still has a path.
    fn tokens(&mut self, tokens: &TokenStream, test: bool) {
        if let Ok(meta) = syn::parse2::<Meta>(tokens.clone()) {
            self.meta(&meta, test);
            return;
        }
        self.unread = true;
        self.unsafes_among(tokens, test);
        if let Some((name, span)) = path_at_the_start(tokens) {
            self.attributes.push(Applying { name, span, test });
        }
    }

    fn unsafes_among(&mut self, tokens: &TokenStream, test: bool) {
        let mut found = Vec::new();
        unsafe_among(tokens, &mut found);
        self.unsafes
            .extend(found.into_iter().map(|one| (one.start(), test)));
    }
}

/// `a::b` of `a::b = $c`, by its first token.
fn path_at_the_start(tokens: &TokenStream) -> Option<(String, Span)> {
    let mut names: Vec<String> = Vec::new();
    let mut start = None;
    let mut may_name = true;
    for token in tokens.clone() {
        match token {
            TokenTree::Ident(ident) if may_name => {
                start.get_or_insert(ident.span());
                names.push(name_of(&ident));
                may_name = false;
            }
            TokenTree::Punct(one) if one.as_char() == ':' => may_name = true,
            TokenTree::Ident(_)
            | TokenTree::Punct(_)
            | TokenTree::Group(_)
            | TokenTree::Literal(_) => break,
        }
    }
    Some((names.join("::"), start?))
}

/// The tokens after the name of a macro that is defined there, with what its arms expand to: no
/// attribute applies in a pattern. `None` where no macro is defined.
fn definition<'t>(
    token: &TokenTree,
    after: &'t [TokenTree],
) -> Option<(Vec<TokenStream>, &'t [TokenTree])> {
    let TokenTree::Ident(word) = token else {
        return None;
    };
    let named = if word == "macro_rules" {
        match after.split_first() {
            Some((TokenTree::Punct(one), named)) if one.as_char() == '!' => named,
            _ => return None,
        }
    } else if word == "macro" {
        after
    } else {
        return None;
    };
    match named {
        [
            TokenTree::Ident(_),
            TokenTree::Group(_),
            TokenTree::Group(body),
            rest @ ..,
        ] if word == "macro" => Some((vec![body.stream()], rest)),
        [TokenTree::Ident(_), TokenTree::Group(arms), rest @ ..] => {
            Some((expansions(&arms.stream()), rest))
        }
        _ => None,
    }
}

/// What the arms of a `macro_rules!` expand to: each group but the pattern before a `=>`.
pub(crate) fn expansions(arms: &TokenStream) -> Vec<TokenStream> {
    let arms: Vec<TokenTree> = arms.clone().into_iter().collect();
    let mut out = Vec::new();
    let mut rest = arms.as_slice();
    while let Some((token, after)) = rest.split_first() {
        rest = after;
        let is_pattern = matches!(
            after,
            [TokenTree::Punct(one), TokenTree::Punct(two), ..] if one.as_char() == '=' && two.as_char() == '>'
        );
        if let TokenTree::Group(group) = token
            && !is_pattern
        {
            out.push(group.stream());
        }
    }
    out
}

/// Each attribute among tokens, `#[…]` or `#![…]`, with the kind of each.
pub(crate) fn attributes_among(tokens: &TokenStream, out: &mut Vec<(SiteKind, Applies)>) {
    let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let mut rest = tokens.as_slice();
    while let Some((token, after)) = rest.split_first() {
        rest = after;
        if let Some((bodies, beyond)) = definition(token, after) {
            for body in bodies {
                attributes_among(&body, out);
            }
            rest = beyond;
            continue;
        }
        match token {
            TokenTree::Punct(one) if one.as_char() == '#' => {
                let (kind, held) = match after.split_first() {
                    Some((TokenTree::Punct(one), held)) if one.as_char() == '!' => {
                        (SiteKind::Inner, held)
                    }
                    _ => (SiteKind::Outer, after),
                };
                if let Some((TokenTree::Group(group), beyond)) = held.split_first()
                    && group.delimiter() == Delimiter::Bracket
                {
                    let mut applies = Applies::default();
                    applies.tokens(&group.stream(), false);
                    out.push((kind, applies));
                    rest = beyond;
                }
            }
            TokenTree::Group(group) => attributes_among(&group.stream(), out),
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// A `mod` among tokens.
pub(crate) struct Module {
    pub name: String,
    pub kind: SiteKind,
    pub span: Span,
    /// It is there under test alone.
    pub test: bool,
}

/// Each `mod x;` and `mod x { … }` among tokens, but in the pattern of a macro. One is under test by a
/// `#[cfg(test)]` before it or around it, or in the arm of a `cfg_select!` that asks for test.
pub(crate) fn modules_among(tokens: &TokenStream, test: bool, out: &mut Vec<Module>) {
    let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let mut rest = tokens.as_slice();
    // What stands since the last item or arm ended, and whether an attribute there asks for test.
    let mut before: Vec<TokenTree> = Vec::new();
    let mut gated = false;
    while let Some((token, after)) = rest.split_first() {
        rest = after;
        if let Some((bodies, beyond)) = definition(token, after) {
            for body in bodies {
                modules_among(&body, test || gated, out);
            }
            (rest, gated) = (beyond, false);
            before.clear();
            continue;
        }
        match token {
            TokenTree::Punct(one) if one.as_char() == '#' => {
                if let Some(TokenTree::Group(group)) = after.first()
                    && group.delimiter() == Delimiter::Bracket
                {
                    gated |=
                        syn::parse2::<Meta>(group.stream()).is_ok_and(|one| gates_to_test(&one));
                }
            }
            TokenTree::Punct(one) if one.as_char() == ';' => {
                gated = false;
                before.clear();
                continue;
            }
            TokenTree::Ident(word) if word == "mod" => {
                if let [TokenTree::Ident(name), held, ..] = after
                    && let Some(kind) = module_kind(held)
                {
                    out.push(Module {
                        name: name_of(name),
                        kind,
                        span: name.span(),
                        test: test || gated,
                    });
                }
            }
            TokenTree::Group(group) => {
                let in_test = test || gated || arm_asks_test(&before);
                modules_among(&group.stream(), in_test, out);
                if group.delimiter() == Delimiter::Brace {
                    gated = false;
                    before.clear();
                    continue;
                }
            }
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
        before.push(token.clone());
    }
}

fn module_kind(held: &TokenTree) -> Option<SiteKind> {
    match held {
        TokenTree::Punct(one) if one.as_char() == ';' => Some(SiteKind::File),
        TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => Some(SiteKind::Inline),
        TokenTree::Punct(_) | TokenTree::Group(_) | TokenTree::Ident(_) | TokenTree::Literal(_) => {
            None
        }
    }
}

/// Whether the tokens are `test =>`, or another predicate that holds only when `test` does.
fn arm_asks_test(before: &[TokenTree]) -> bool {
    let [asked @ .., TokenTree::Punct(one), TokenTree::Punct(two)] = before else {
        return false;
    };
    let is_arrow = one.as_char() == '=' && two.as_char() == '>';
    let asked = match asked {
        [TokenTree::Punct(one), asked @ ..] if one.as_char() == ',' => asked,
        asked => asked,
    };
    is_arrow && needs_test(&asked.iter().cloned().collect())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unsafe_in_the_value_of_an_attribute_stands_where_it_is_written() {
        let text = "fn a() {}\n/* é */ #[foo = {\n    unsafe { 1 } }] fn b() {}\n/* é */ #[c = unsafe {}] fn d() {}";
        let file = syn::parse_file(text).unwrap();
        let mut found = Vec::new();
        for item in &file.items {
            for attr in crate::syntax::item_attrs(item).iter() {
                for (start, _) in Applies::of(&attr.meta).unsafes {
                    found.push((start.line, start.column));
                }
            }
        }
        assert_eq!(found, [(3, 4), (4, 14)]);
    }
}
