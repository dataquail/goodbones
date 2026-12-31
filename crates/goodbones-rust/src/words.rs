//! What a file says in words and not in names (ADR 7): each `unsafe` among tokens, each attribute by its
//! path, and the arguments of `matches!`.

use goodbones_core::kernel::facts::SiteKind;
use proc_macro2::{Delimiter, LineColumn, Span, TokenStream, TokenTree};
use syn::parse::{Parse, ParseStream};
use syn::{Expr, Meta, Pat, Token};

use crate::extent::value;
use crate::syntax::{
    Again, Predicate, arguments, holds_without_test, name_of, needs_test, never_holds,
};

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

/// What an arm of a macro expands to, and the pattern before it.
pub(crate) struct Expansion {
    pub body: TokenStream,
    pub pattern: TokenStream,
}

/// The tokens after the name of a macro that is defined there, with what its arms expand to: no
/// attribute applies in a pattern. `None` where no macro is defined.
pub(crate) fn definition<'t>(
    token: &TokenTree,
    after: &'t [TokenTree],
) -> Option<(Vec<Expansion>, &'t [TokenTree])> {
    let TokenTree::Ident(word) = token else {
        return None;
    };
    if word == "macro" {
        return match after {
            [
                TokenTree::Ident(_),
                TokenTree::Group(pattern),
                TokenTree::Group(body),
                rest @ ..,
            ] => {
                let one = Expansion {
                    body: body.stream(),
                    pattern: pattern.stream(),
                };
                Some((vec![one], rest))
            }
            [TokenTree::Ident(_), TokenTree::Group(arms), rest @ ..] => {
                Some((expansions(&arms.stream()), rest))
            }
            _ => None,
        };
    }
    match after {
        // The name may be a `$name`, or the `[<a b>]` of a `paste!`.
        [
            bang,
            TokenTree::Punct(one),
            TokenTree::Ident(_),
            TokenTree::Group(arms),
            rest @ ..,
        ] if one.as_char() == '$' && word == "macro_rules" && is_bang(bang) => {
            Some((expansions(&arms.stream()), rest))
        }
        [
            bang,
            TokenTree::Ident(_) | TokenTree::Group(_),
            TokenTree::Group(arms),
            rest @ ..,
        ] if word == "macro_rules" && is_bang(bang) => Some((expansions(&arms.stream()), rest)),
        _ => None,
    }
}

fn is_bang(token: &TokenTree) -> bool {
    matches!(token, TokenTree::Punct(one) if one.as_char() == '!')
}

/// What the arms of a `macro_rules!` expand to: each group but the pattern before a `=>`.
pub(crate) fn expansions(arms: &TokenStream) -> Vec<Expansion> {
    let arms: Vec<TokenTree> = arms.clone().into_iter().collect();
    let mut out = Vec::new();
    let mut rest = arms.as_slice();
    let mut pattern = TokenStream::new();
    while let Some((token, after)) = rest.split_first() {
        rest = after;
        let is_pattern = matches!(
            after,
            [TokenTree::Punct(one), TokenTree::Punct(two), ..] if one.as_char() == '=' && two.as_char() == '>'
        );
        if let TokenTree::Group(group) = token {
            if is_pattern {
                pattern = group.stream();
            } else {
                out.push(Expansion {
                    body: group.stream(),
                    pattern: std::mem::take(&mut pattern),
                });
            }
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
                attributes_among(&body.body, out);
            }
            rest = beyond;
            continue;
        }
        if let Some((kind, written, beyond)) = attribute(token, after) {
            let mut applies = Applies::default();
            applies.tokens(&written, false);
            out.push((kind, applies));
            rest = beyond;
            continue;
        }
        match token {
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

/// What reads each `mod x;` and `mod x { … }` among tokens, but in the pattern of a macro. One is under
/// test by a `#[cfg(test)]` before it or around it, or by the arm of a `cfg_select!` that it is in.
#[derive(Default)]
pub(crate) struct Modules {
    pub found: Vec<Module>,
    /// How many tokens were looked at, each as often as it was.
    #[cfg(test)]
    looked_at: usize,
}

impl Modules {
    pub(crate) fn among(&mut self, tokens: &TokenStream, test: bool) {
        let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
        self.among_all(&tokens, test);
    }

    fn among_all(&mut self, tokens: &[TokenTree], test: bool) {
        #[cfg(test)]
        {
            self.looked_at += tokens.len();
        }
        let mut rest = tokens;
        // Whether an attribute since the last item ended asks for test.
        let mut gated = false;
        while let Some((token, after)) = rest.split_first() {
            rest = after;
            if let Some((bodies, beyond)) = definition(token, after) {
                for body in bodies {
                    self.among(&body.body, test || gated);
                }
                (rest, gated) = (beyond, false);
                continue;
            }
            if let Some((_, meta, beyond)) = attribute(token, after) {
                gated |= asks_test(&meta);
                rest = beyond;
                continue;
            }
            match token {
                TokenTree::Punct(one) if one.as_char() == ';' => gated = false,
                TokenTree::Ident(word) if word == "mod" => {
                    if let [TokenTree::Ident(name), held, ..] = after
                        && let Some(kind) = module_kind(held)
                    {
                        if let TokenTree::Group(body) = held {
                            let body: Vec<TokenTree> = body.stream().into_iter().collect();
                            #[cfg(test)]
                            {
                                self.looked_at += body.len();
                            }
                            gated |= opens_under_test(&body);
                        }
                        self.found.push(Module {
                            name: name_of(name),
                            kind,
                            span: name.span(),
                            test: test || gated,
                        });
                        // What follows a `$body` is another item.
                        gated &= !is_dollar(held);
                    }
                }
                TokenTree::Ident(word) if word == "cfg_select" => {
                    if let [TokenTree::Punct(one), TokenTree::Group(arms), beyond @ ..] = after
                        && one.as_char() == '!'
                    {
                        self.selected(&arms.stream(), test || gated);
                        gated &= arms.delimiter() != Delimiter::Brace;
                        rest = beyond;
                    }
                }
                TokenTree::Group(group) => {
                    self.among(&group.stream(), test || gated);
                    gated &= group.delimiter() != Delimiter::Brace;
                }
                TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    /// The arms of a `cfg_select!`. Only a `{ … }` holds items: what is in another arm is read as code.
    pub(crate) fn selected(&mut self, arms: &TokenStream, test: bool) {
        let arms: Vec<TokenTree> = arms.clone().into_iter().collect();
        #[cfg(test)]
        {
            self.looked_at += arms.len();
        }
        for (arm, test) in selected_arms(&arms, test) {
            self.among_all(&arm, test);
        }
    }
}

/// What each arm of a `cfg_select!` selects, and whether that is under test.
pub(crate) fn selected_arms(arms: &[TokenTree], test: bool) -> Vec<(Vec<TokenTree>, bool)> {
    let is_comma = |one: &TokenTree| matches!(one, TokenTree::Punct(one) if one.as_char() == ',');
    let mut out = Vec::new();
    // An arm is met where none before it holds, so after `not(test)` each is under test.
    let mut after_not_test = test;
    let mut rest = arms;
    while !rest.is_empty() {
        let arrow = rest.windows(2).position(|two| {
            matches!(two, [TokenTree::Punct(one), TokenTree::Punct(two)]
                if one.as_char() == '=' && two.as_char() == '>')
        });
        let Some(arrow) = arrow else {
            out.push((rest.to_vec(), test));
            break;
        };
        let (asked, selected) = rest.split_at(arrow);
        let selected = selected.get(2..).unwrap_or_default();
        if let Some((TokenTree::Group(items), beyond)) = selected.split_first()
            && items.delimiter() == Delimiter::Brace
        {
            let asked: TokenStream = asked.iter().cloned().collect();
            let items = items.stream().into_iter().collect();
            out.push((items, after_not_test || needs_test(&asked)));
            after_not_test |= holds_without_test(&asked);
            let is_parted = beyond.first().is_some_and(is_comma);
            rest = beyond.get(usize::from(is_parted)..).unwrap_or_default();
        } else {
            let (arm, beyond) = selected.split_at(value(selected));
            let asked: TokenStream = asked.iter().cloned().collect();
            out.push((arm.to_vec(), after_not_test || needs_test(&asked)));
            after_not_test |= holds_without_test(&asked);
            rest = beyond;
        }
    }
    out
}

pub(crate) fn is_dollar(token: &TokenTree) -> bool {
    matches!(token, TokenTree::Punct(one) if one.as_char() == '$')
}

/// The attribute that a token begins: its kind, what is between its brackets, and what follows it.
pub(crate) fn attribute<'t>(
    token: &TokenTree,
    after: &'t [TokenTree],
) -> Option<(SiteKind, TokenStream, &'t [TokenTree])> {
    if !matches!(token, TokenTree::Punct(one) if one.as_char() == '#') {
        return None;
    }
    let (kind, held) = match after.split_first() {
        Some((TokenTree::Punct(one), held)) if one.as_char() == '!' => (SiteKind::Inner, held),
        _ => (SiteKind::Outer, after),
    };
    match held.split_first() {
        Some((TokenTree::Group(group), beyond)) if group.delimiter() == Delimiter::Bracket => {
            Some((kind, group.stream(), beyond))
        }
        _ => None,
    }
}

/// Whether the body of a module begins with a `#![cfg(test)]`, after other such attributes or none.
pub(crate) fn opens_under_test(body: &[TokenTree]) -> bool {
    let mut rest = body;
    while let Some((token, after)) = rest.split_first()
        && let Some((SiteKind::Inner, meta, beyond)) = attribute(token, after)
    {
        if asks_test(&meta) {
            return true;
        }
        rest = beyond;
    }
    false
}

pub(crate) fn asks_test(attribute: &TokenStream) -> bool {
    let mut tokens = attribute.clone().into_iter();
    match (tokens.next(), tokens.next(), tokens.next()) {
        (Some(TokenTree::Ident(name)), Some(TokenTree::Group(asked)), None) => {
            name == "cfg"
                && asked.delimiter() == Delimiter::Parenthesis
                && needs_test(&asked.stream())
        }
        _ => false,
    }
}

/// The kind of a module by what follows its name. A `$body` that a macro is handed is its braces.
fn module_kind(held: &TokenTree) -> Option<SiteKind> {
    match held {
        TokenTree::Punct(one) if one.as_char() == ';' => Some(SiteKind::File),
        TokenTree::Punct(one) if one.as_char() == '$' => Some(SiteKind::Inline),
        TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => Some(SiteKind::Inline),
        TokenTree::Punct(_) | TokenTree::Group(_) | TokenTree::Ident(_) | TokenTree::Literal(_) => {
            None
        }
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

    /// Counted, not timed: each token is looked at as often however many there are.
    #[test]
    fn the_modules_among_tokens_cost_what_the_tokens_do() {
        for (one, is_of_cfg_select) in [
            ("\"k\" => (\"a\", \"b\"), ", false),
            ("\"k\" => [1, 2], ", false),
            ("k: (1, 2), ", false),
            ("a ", false),
            ("mod a { mod b; } ", false),
            ("mod a $b ", false),
            ("#[cfg(test)] #[b] mod a; ", false),
            ("cfg_select! { test => { mod a; } _ => (1), } ", false),
            ("test => { mod a; } ", true),
            ("test => (1, 2), ", true),
            ("not(test) => a b, ", true),
        ] {
            let work = |count: usize| {
                let tokens: TokenStream = one.repeat(count).parse().unwrap();
                let mut modules = Modules::default();
                if is_of_cfg_select {
                    modules.selected(&tokens, false);
                } else {
                    modules.among(&tokens, false);
                }
                modules.looked_at
            };
            assert_eq!(work(1000), 100 * work(10), "{one}");
        }
    }
}
