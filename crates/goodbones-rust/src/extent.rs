//! How far what begins at a token goes: a `<…>`, and the item, the statement or the element of a list that an
//! attribute is on. The parser says it where it can read them, and their shapes where it cannot.
//!
//! Nothing here calls itself on what is nested, and the parser is given no more than [`MAX_PARSED`] tokens, of
//! which each group is empty: what is in a group says nothing about where the code around it ends.

use std::collections::HashMap;

use proc_macro2::{Delimiter, Group, Ident, Punct, Spacing, Span, TokenStream, TokenTree};
use syn::parse::{Parse, ParseStream, Parser};
use syn::{Arm, Expr, Field, FieldValue, FnArg, ImplItem, Item, Pat, Stmt, Token};

/// How many tokens are looked at for the end of a `<…>`.
const MAX_GENERICS: usize = 256;

/// The same where a `#[cfg(test)]` is on a type, or on what may be one. No type comes near.
const MAX_TYPE: usize = 1024;

/// How many tokens the parser is given to find an end in.
const MAX_PARSED: usize = 256;

/// How many it is given first, since most of what an attribute is on is shorter.
const FIRST_PARSED: usize = 32;

/// What a `$x` of a `macro_rules!` stands for, as far as it changes where something ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fragment {
    Item,
    /// Or a statement, which ends by itself too.
    Block,
    Visibility,
    Lifetime,
    Other,
}

pub(crate) type Fragments = HashMap<String, Fragment>;

/// Each `$x:kind` in the pattern of an arm.
pub(crate) fn fragments(pattern: &TokenStream) -> Fragments {
    let mut out = Fragments::new();
    let mut open = vec![pattern.clone()];
    while let Some(tokens) = open.pop() {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        for token in &tokens {
            if let TokenTree::Group(group) = token {
                open.push(group.stream());
            }
        }
        for four in tokens.windows(4) {
            if let [
                dollar,
                TokenTree::Ident(name),
                colon,
                TokenTree::Ident(kind),
            ] = four
                && is_punct(Some(dollar), '$')
                && is_punct(Some(colon), ':')
            {
                let kind = match kind.to_string().as_str() {
                    "item" => Fragment::Item,
                    "block" | "stmt" => Fragment::Block,
                    "vis" => Fragment::Visibility,
                    "lifetime" => Fragment::Lifetime,
                    _ => Fragment::Other,
                };
                out.insert(name.to_string(), kind);
            }
        }
    }
    out
}

/// Tokens for the parser, with every group empty and something of its kind for each `$x`.
struct Skeleton<'t> {
    from: &'t [TokenTree],
    tokens: Vec<TokenTree>,
    /// Where each token ends among those it was made from.
    ends: Vec<usize>,
    /// More follow that are not in it.
    is_cut: bool,
}

impl<'t> Skeleton<'t> {
    fn of(tokens: &'t [TokenTree], fragments: &Fragments, most: usize) -> Self {
        let mut out = Self {
            from: tokens,
            tokens: Vec::new(),
            ends: Vec::new(),
            is_cut: false,
        };
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            if out.tokens.len() >= most {
                out.is_cut = true;
                break;
            }
            let after = tokens.get(at + 1..).unwrap_or_default();
            at = match (token, after.first()) {
                (TokenTree::Punct(one), Some(TokenTree::Ident(name))) if one.as_char() == '$' => {
                    let kind = fragments.get(&name.to_string());
                    out.stand_in(name, kind.copied().unwrap_or(Fragment::Other), at + 2);
                    at + 2
                }
                // It may repeat not at all.
                (TokenTree::Punct(one), Some(TokenTree::Group(_))) if one.as_char() == '$' => {
                    tokens.len() - after_repetition(after.get(1..).unwrap_or_default()).len()
                }
                (TokenTree::Group(group), _) => {
                    let is_restricted = is_word(out.tokens.last(), "pub") && restricts(group);
                    out.push(TokenTree::Group(emptied(group, is_restricted)), at + 1);
                    at + 1
                }
                (TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_), _) => {
                    out.push(token.clone(), at + 1);
                    at + 1
                }
            };
        }
        out
    }

    fn push(&mut self, token: TokenTree, end: usize) {
        self.tokens.push(token);
        self.ends.push(end);
    }

    fn stand_in(&mut self, name: &Ident, kind: Fragment, end: usize) {
        let span = Span::call_site();
        let word = |text: &str| TokenTree::Ident(Ident::new(text, span));
        match kind {
            Fragment::Item => {
                self.push(word("mod"), end);
                self.push(word("x"), end);
                self.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)), end);
            }
            Fragment::Block => {
                let empty = Group::new(Delimiter::Brace, TokenStream::new());
                self.push(TokenTree::Group(empty), end);
            }
            Fragment::Visibility => self.push(word("pub"), end),
            Fragment::Lifetime => {
                self.push(TokenTree::Punct(Punct::new('\'', Spacing::Joint)), end);
                self.push(word("x"), end);
            }
            Fragment::Other if name == "crate" => self.push(word("crate"), end),
            Fragment::Other => self.push(word("x"), end),
        }
    }

    /// How many tokens it was made from a parser takes. None where that is not sure, since more follow.
    fn taken(&self, parse: impl FnOnce(ParseStream<'_>) -> syn::Result<()>) -> Option<usize> {
        let tokens: TokenStream = self.tokens.iter().cloned().collect();
        let counted = |input: ParseStream<'_>| {
            parse(input)?;
            let rest: TokenStream = input.parse()?;
            Ok(rest.into_iter().count())
        };
        let rest = counted.parse2(tokens).ok()?;
        if rest == 0 && self.is_cut {
            return None;
        }
        let last = self.tokens.len().checked_sub(rest)?.checked_sub(1)?;
        let end = self.ends.get(last).copied()?;
        (!ends_in_a_type(self.from, end)).then_some(end)
    }
}

/// Whether the `,` that something ends with is in the `<…>` of a type, which was read as a comparison since
/// the type is cut, or since what follows it is no Rust. All tokens are looked at, and not those of the parser.
fn ends_in_a_type(tokens: &[TokenTree], end: usize) -> bool {
    let Some(comma) = end.checked_sub(1) else {
        return false;
    };
    if !is_punct(tokens.get(comma), ',') {
        return false;
    }
    let mut at = 0;
    while at < comma {
        let rest = tokens.get(at..).unwrap_or_default();
        let before = at.checked_sub(1).and_then(|at| tokens.get(at));
        let arguments = is_punct(rest.first(), '<')
            .then(|| type_arguments(before, rest))
            .flatten();
        at += arguments.unwrap_or(1);
        if at > comma {
            let next = tokens.get(comma + 1..at).unwrap_or_default();
            let one = tokens.get(..comma).unwrap_or_default();
            let after = tokens.get(comma + 1..).unwrap_or_default();
            return !is_compared(tokens.get(at - 1..).unwrap_or_default())
                || !starts_another(one, next, after);
        }
    }
    false
}

/// Whether what follows a `,` can be one more of what is before it: after a field `a: b` only a field, and
/// after an arm only one with a guard, since `next` has a `>` in it. The `tokens` are `next` and all after it.
fn starts_another(one: &[TokenTree], next: &[TokenTree], tokens: &[TokenTree]) -> bool {
    let is_field = |tokens: &[TokenTree]| {
        matches!(tokens, [TokenTree::Ident(_), rest @ ..]
            if is_punct(rest.first(), ':') && !starts_with(rest, ':', ':'))
    };
    if is_field(one.get(qualifiers(one)..).unwrap_or_default()) {
        return is_field(next.get(qualifiers(next)..).unwrap_or_default())
            || are_fields(next, tokens);
    }
    let is_arm = (0..one.len()).any(|at| starts_with(one.get(at..).unwrap_or_default(), '=', '>'));
    !is_arm || next.iter().any(|token| is_word(Some(token), "if"))
}

/// Whether a list goes on with values for fields, `b, #[c] d: e() > f`, and not with the rest of a type: the parser
/// takes all of it for fields. Of `A<B, C, D: E>(f)` it does too, so a call, an index or a literal has to stand
/// right before the `>`.
fn are_fields(next: &[TokenTree], tokens: &[TokenTree]) -> bool {
    let skeleton = Skeleton::of(tokens, &Fragments::new(), MAX_PARSED);
    let last = next.iter().rev().nth(1);
    if skeleton.is_cut || !matches!(last, Some(TokenTree::Group(_) | TokenTree::Literal(_))) {
        return false;
    }
    let fields = |input: ParseStream<'_>| {
        while !input.is_empty() && !input.peek(Token![..]) {
            listed(input, FieldValue::parse)?;
        }
        input.parse::<TokenStream>().map(|_| ())
    };
    let tokens: TokenStream = skeleton.tokens.into_iter().collect();
    fields.parse2(tokens).is_ok()
}

/// Whether a `>`, the first of the tokens, compares: what is right after it can be a value, and nothing else.
/// A `::`, a `<`, a `|`, a label and braces may follow a type too, so they are in doubt.
fn is_compared(tokens: &[TokenTree]) -> bool {
    match tokens.get(1) {
        Some(TokenTree::Literal(_)) => true,
        Some(TokenTree::Group(group)) => group.delimiter() != Delimiter::Brace,
        Some(TokenTree::Ident(word)) => !is_one_of(word, &["as", "where", "in", "else", "for"]),
        Some(TokenTree::Punct(one)) => match one.as_char() {
            // `>=` and `>>`, which a space parts from a type.
            '=' | '>' => starts_with(tokens, '>', one.as_char()),
            // `A<B, C> -> d` is a type.
            '-' => !starts_with(tokens.get(1..).unwrap_or_default(), '-', '>'),
            of => "!*&$".contains(of),
        },
        None => false,
    }
}

/// The tokens after the `*` of a `$(…),*`.
pub(crate) fn after_repetition(tokens: &[TokenTree]) -> &[TokenTree] {
    let is_operator =
        |one: &TokenTree| matches!(one, TokenTree::Punct(one) if "*+?".contains(one.as_char()));
    let end = tokens.iter().take(3).position(is_operator);
    end.and_then(|at| tokens.get(at + 1..)).unwrap_or(tokens)
}

/// Whether the parentheses after a `pub` are of it, and not of a type.
fn restricts(group: &Group) -> bool {
    group.delimiter() == Delimiter::Parenthesis
        && matches!(group.stream().into_iter().next(), Some(TokenTree::Ident(one))
            if is_one_of(&one, &["crate", "self", "super", "in"]))
}

/// A group of the kind that parses wherever one with something in it does.
fn emptied(group: &Group, is_restricted: bool) -> Group {
    let word = match group.delimiter() {
        Delimiter::Bracket => Some("x"),
        Delimiter::Parenthesis if is_restricted => Some("crate"),
        Delimiter::Parenthesis | Delimiter::Brace | Delimiter::None => None,
    };
    let held = word.map(|word| TokenTree::Ident(Ident::new(word, Span::call_site())));
    Group::new(group.delimiter(), held.into_iter().collect())
}

/// Takes a `T` that is an element of a list: a `,` follows it, or nothing.
fn listed<T>(
    input: ParseStream<'_>,
    parse: impl FnOnce(ParseStream<'_>) -> syn::Result<T>,
) -> syn::Result<()> {
    parse(input)?;
    if input.is_empty() {
        return Ok(());
    }
    input.parse::<Token![,]>().map(|_| ())
}

/// A value or a type in a list. As a type first: `A<B, C>` is one, and as a value it would end at the `,`.
/// Where `a < b, c > d` are two values, no `,` follows the `>`.
fn value_of(skeleton: &Skeleton<'_>) -> Option<usize> {
    skeleton
        .taken(|input| listed(input, Field::parse_unnamed))
        .or_else(|| skeleton.taken(|input| listed(input, Expr::parse)))
}

/// A field or a parameter, by the `:` in it.
fn field_of(skeleton: &Skeleton<'_>) -> Option<usize> {
    skeleton
        .taken(|input| listed(input, Field::parse_named))
        .or_else(|| skeleton.taken(|input| listed(input, FnArg::parse)))
        .or_else(|| skeleton.taken(|input| listed(input, FieldValue::parse)))
}

/// A statement, with the `,` after one that is a value in a list, as `if a { b } else { c }` can be.
fn statement_of(skeleton: &Skeleton<'_>) -> Option<usize> {
    let own = skeleton.taken(|input| {
        input.parse::<Stmt>()?;
        input.parse::<Option<Token![,]>>().map(|_| ())
    })?;
    // `if a { b } else { c } + d,` is a value. No statement has a `,` after it.
    let whole = skeleton.taken(|input| {
        input.parse::<Expr>()?;
        input.parse::<Token![,]>().map(|_| ())
    });
    Some(whole.map_or(own, |whole| whole.max(own)))
}

/// What the parser takes for one item, statement, arm or element. What has a `=>` is an arm, and what only a
/// `;` or its braces end is no element of a list, so the order says which of two it is.
fn parsed(skeleton: &Skeleton<'_>) -> Option<usize> {
    // A call of a macro may be the start of an expression, so that is left to the statement.
    let is_item = |input: ParseStream<'_>| {
        let one = input.parse::<Item>()?;
        if matches!(&one, Item::Macro(call) if call.ident.is_none()) {
            return Err(input.error("a statement"));
        }
        Ok(())
    };
    let is_member = |input: ParseStream<'_>| {
        let one = input.parse::<ImplItem>()?;
        if matches!(one, ImplItem::Macro(_)) {
            return Err(input.error("a statement"));
        }
        Ok(())
    };
    skeleton
        .taken(|input| input.parse::<Arm>().map(|_| ()))
        .or_else(|| skeleton.taken(is_item))
        .or_else(|| skeleton.taken(is_member))
        .or_else(|| statement_of(skeleton))
        .or_else(|| field_of(skeleton))
        .or_else(|| value_of(skeleton))
        // After the values: `|_, a| b` is a closure, and `| _` a pattern.
        .or_else(|| skeleton.taken(|input| listed(input, Pat::parse_multi_with_leading_vert)))
}

fn by_the_parser(
    tokens: &[TokenTree],
    fragments: &Fragments,
    parse: impl Fn(&Skeleton<'_>) -> Option<usize>,
) -> Option<usize> {
    [FIRST_PARSED, MAX_PARSED].into_iter().find_map(|most| {
        if most > FIRST_PARSED && tokens.len() <= FIRST_PARSED {
            return None;
        }
        parse(&Skeleton::of(tokens, fragments, most))
    })
}

/// How many tokens the value at the start of a list is, with the `,` after it.
pub(crate) fn value(tokens: &[TokenTree]) -> usize {
    by_the_parser(tokens, &Fragments::new(), value_of).unwrap_or_else(|| element(tokens))
}

/// How many tokens `parse` takes from the start, with every group empty.
pub(crate) fn up_to(
    tokens: &[TokenTree],
    parse: impl Fn(ParseStream<'_>) -> syn::Result<()>,
) -> Option<usize> {
    by_the_parser(tokens, &Fragments::new(), |skeleton| skeleton.taken(&parse))
}

/// The same for a pattern, which the parser has to take with all that its groups hold too, and where `follows` takes
/// what stands after it.
pub(crate) fn pattern(
    tokens: &[TokenTree],
    parse: impl Fn(ParseStream<'_>) -> syn::Result<()>,
    follows: impl Fn(&[TokenTree]) -> bool,
) -> Option<usize> {
    let length = by_the_parser(tokens, &Fragments::new(), |skeleton| {
        let length = skeleton.taken(&parse)?;
        follows(tokens.get(length..).unwrap_or_default()).then_some(length)
    })?;
    let whole = tokens.get(..length)?;
    let mut count = 0;
    let mut open = vec![whole.to_vec()];
    while let Some(tokens) = open.pop() {
        count += tokens.len();
        if count > MAX_PARSED {
            return None;
        }
        for token in tokens {
            if let TokenTree::Group(group) = token {
                open.push(group.stream().into_iter().take(MAX_PARSED + 1).collect());
            }
        }
    }
    parse.parse2(whole.iter().cloned().collect()).ok()?;
    Some(length)
}

pub(crate) fn is_punct(token: Option<&TokenTree>, of: char) -> bool {
    matches!(token, Some(TokenTree::Punct(one)) if one.as_char() == of)
}

pub(crate) fn is_word(token: Option<&TokenTree>, of: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(one)) if one == of)
}

pub(crate) fn is_one_of(ident: &Ident, words: &[&str]) -> bool {
    words.iter().any(|one| ident == one)
}

/// Two characters that stand together, as `::` and `=>` do.
pub(crate) fn starts_with(tokens: &[TokenTree], first: char, second: char) -> bool {
    matches!(tokens, [TokenTree::Punct(one), TokenTree::Punct(two), ..]
        if one.as_char() == first && one.spacing() == Spacing::Joint && two.as_char() == second)
}

fn is_brace(token: Option<&TokenTree>) -> bool {
    matches!(token, Some(TokenTree::Group(one)) if one.delimiter() == Delimiter::Brace)
}

/// How many tokens a `<…>` is; `None` where the `<` opens none.
pub(crate) fn generics(tokens: &[TokenTree]) -> Option<usize> {
    closed(tokens, MAX_GENERICS)
}

fn closed(tokens: &[TokenTree], most: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut before = None;
    for (at, token) in tokens.iter().enumerate().take(most) {
        let rest = tokens.get(at..).unwrap_or_default();
        if is_punct(Some(token), ';')
            // After a `<` or a `,` it is the `&&` of a type.
            || starts_with(rest, '&', '&') && !is_punct(before, '<') && !is_punct(before, ',')
            || starts_with(rest, '|', '|')
            || starts_with(rest, '=', '>')
            || is_brace(Some(token)) && !['<', ',', '='].iter().any(|one| is_punct(before, *one))
        {
            return None;
        }
        if is_punct(Some(token), '<') {
            depth += 1;
        } else if is_punct(Some(token), '>') && !is_punct(before, '-') && !is_punct(before, '=') {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(at + 1);
            }
        }
        before = Some(token);
    }
    None
}

/// Where the `<` is that the `>` at the end of the tokens closes; `None` where it closes none.
pub(crate) fn opening(tokens: &[TokenTree]) -> Option<usize> {
    let mut depth = 0usize;
    for at in (0..tokens.len()).rev().take(MAX_GENERICS) {
        let token = tokens.get(at);
        let before = at.checked_sub(1).and_then(|at| tokens.get(at));
        if is_punct(token, '>') && !is_punct(before, '-') && !is_punct(before, '=') {
            depth += 1;
        } else if is_punct(token, '<') {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                // From the front it has to be one too: `a < b && c >` is none.
                let whole = tokens.get(at..).unwrap_or_default();
                return (type_arguments(before, whole) == Some(whole.len())).then_some(at);
            }
        }
    }
    None
}

/// How many tokens the parameter at the start is, where what stands before it opened a list of them, as in
/// `impl<#[cfg(test)] T>`. The `>` that ends the list is not of it.
pub(crate) fn parameter(before: &[TokenTree], tokens: &[TokenTree]) -> Option<usize> {
    if !in_parameters(before) {
        return None;
    }
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        if is_punct(Some(token), ',') {
            return Some(at + 1);
        }
        let last = at.checked_sub(1).and_then(|at| tokens.get(at));
        if is_punct(Some(token), '>') && !is_punct(last, '-') {
            return Some(at);
        }
        let nested = is_punct(Some(token), '<')
            .then(|| closed(tokens.get(at..).unwrap_or_default(), MAX_TYPE))
            .flatten();
        at += nested.unwrap_or(1);
    }
    Some(at)
}

/// Whether the last `<` that nothing closes is of an `impl`, a `for` or the name of what is declared.
fn in_parameters(before: &[TokenTree]) -> bool {
    let mut depth = 0usize;
    for at in (0..before.len()).rev().take(MAX_GENERICS) {
        let token = before.get(at);
        let last = |by: usize| at.checked_sub(by).and_then(|at| before.get(at));
        if is_punct(token, ';') || is_brace(token) {
            return false;
        }
        if is_punct(token, '>') && !is_punct(last(1), '-') && !is_punct(last(1), '=') {
            depth += 1;
        } else if is_punct(token, '<') {
            if depth == 0 {
                return is_word(last(1), "impl")
                    || is_word(last(1), "for")
                    || matches!((last(2), last(1)), (Some(TokenTree::Ident(word)), Some(TokenTree::Ident(_)))
                        if is_one_of(word, &["fn", "struct", "enum", "union", "trait", "type"]));
            }
            depth -= 1;
        }
    }
    false
}

/// Items and statements that only a `;` ends.
const TO_THE_SEMICOLON: [&str; 4] = ["let", "use", "static", "type"];

/// Items that end at their body, or at a `;`.
const WITH_A_BODY: [&str; 8] = [
    "fn", "struct", "enum", "union", "trait", "impl", "mod", "macro",
];

/// What may stand before the word that says which item it is.
const QUALIFIERS: [&str; 7] = ["default", "auto", "safe", "async", "unsafe", "const", "gen"];

/// Expressions that end at their braces where they stand as a statement or as the body of an arm.
const BLOCKS: [&str; 5] = ["if", "match", "while", "for", "loop"];

enum Ends {
    AtASemicolon,
    AtItsBody,
    AtItsBlock,
    /// An expression, a field, a variant, a parameter, an arm or what else a list is of.
    WithTheElement,
}

/// How many tokens the item, the statement or the element at the start is, with the `;` or the `,` after it.
pub(crate) fn extent(tokens: &[TokenTree], fragments: &Fragments) -> usize {
    if let [one, TokenTree::Group(held), beyond @ ..] = tokens
        && is_punct(Some(one), '$')
        && !held
            .stream()
            .into_iter()
            .next()
            .is_some_and(|one| is_punct(Some(&one), '#') || is_word(Some(&one), "pub"))
    {
        return tokens.len() - after_repetition(beyond).len();
    }
    by_the_parser(tokens, fragments, parsed).unwrap_or_else(|| by_shape(tokens))
}

/// The same for tokens that do not parse. Of the ends that their shapes allow it is the last, since what is
/// in doubt is not read.
fn by_shape(tokens: &[TokenTree]) -> usize {
    let start = qualifiers(tokens);
    let rest = tokens.get(start..).unwrap_or_default();
    start
        + match kind(rest) {
            Ends::AtASemicolon => ends_at(rest, |at| is_punct(rest.get(at), ';')),
            Ends::AtItsBody => item(rest),
            Ends::AtItsBlock => block(rest),
            Ends::WithTheElement => element(rest),
        }
}

fn ends_at(tokens: &[TokenTree], is_end: impl Fn(usize) -> bool) -> usize {
    let end = (0..tokens.len()).find(|at| is_end(*at));
    end.map_or(tokens.len(), |at| at + 1)
}

/// How many tokens stand before the word that says what it is: `pub(crate) unsafe extern "C"`.
fn qualifiers(tokens: &[TokenTree]) -> usize {
    let mut at = 0;
    loop {
        let next = tokens.get(at + 1);
        let is_item = |token: Option<&TokenTree>| match token {
            Some(TokenTree::Ident(one)) => {
                is_one_of(one, &WITH_A_BODY)
                    || is_one_of(one, &QUALIFIERS)
                    || one == "extern"
                    || one == "type"
            }
            _ => false,
        };
        match tokens.get(at) {
            Some(TokenTree::Ident(word)) if word == "pub" => {
                let is_restricted =
                    matches!(next, Some(TokenTree::Group(group)) if restricts(group));
                at += if is_restricted { 2 } else { 1 };
            }
            Some(TokenTree::Ident(word)) if is_one_of(word, &QUALIFIERS) && is_item(next) => {
                at += 1;
            }
            Some(TokenTree::Ident(word)) if word == "extern" => match next {
                Some(TokenTree::Literal(_)) if is_item(tokens.get(at + 2)) => at += 2,
                Some(TokenTree::Ident(one)) if one == "fn" => at += 1,
                _ => return at,
            },
            // A `$vis` before an item.
            Some(TokenTree::Punct(one))
                if one.as_char() == '$'
                    && matches!(next, Some(TokenTree::Ident(_)))
                    && is_item(tokens.get(at + 2)) =>
            {
                at += 2;
            }
            _ => return at,
        }
    }
}

fn kind(tokens: &[TokenTree]) -> Ends {
    let next = tokens.get(1);
    let word = match tokens.first() {
        Some(TokenTree::Group(one)) if one.delimiter() == Delimiter::Brace => {
            return Ends::AtItsBlock;
        }
        // The label of a loop or a block.
        Some(TokenTree::Punct(one))
            if one.as_char() == '\''
                && is_punct(tokens.get(2), ':')
                && !starts_with(tokens.get(2..).unwrap_or_default(), ':', ':') =>
        {
            return Ends::AtItsBlock;
        }
        Some(TokenTree::Ident(word)) => word,
        _ => return Ends::WithTheElement,
    };
    let names_something = match next {
        Some(TokenTree::Ident(_) | TokenTree::Literal(_)) => true,
        Some(TokenTree::Punct(one)) => {
            !matches!(one.as_char(), ':' | '=' | ',' | ';' | '.' | '?')
                || starts_with(tokens.get(1..).unwrap_or_default(), ':', ':')
        }
        // `fn(u8) -> u8` is a type.
        Some(TokenTree::Group(_)) => word != "fn",
        None => false,
    };
    if !names_something {
        Ends::WithTheElement
    } else if word == "extern" {
        if is_word(next, "crate") {
            Ends::AtASemicolon
        } else {
            Ends::AtItsBody
        }
    } else if word == "const" && !is_brace(next) || is_one_of(word, &TO_THE_SEMICOLON) {
        Ends::AtASemicolon
    } else if is_one_of(word, &BLOCKS) || is_one_of(word, &["unsafe", "const"]) && is_brace(next) {
        Ends::AtItsBlock
    } else if word == "union" {
        // It is a name anywhere else.
        if matches!(next, Some(TokenTree::Ident(_))) {
            Ends::AtItsBody
        } else {
            Ends::WithTheElement
        }
    } else if is_one_of(word, &WITH_A_BODY) || word == "macro_rules" && is_punct(next, '!') {
        Ends::AtItsBody
    } else {
        Ends::WithTheElement
    }
}

/// How many tokens an item at the start is that opens with a `#![…]` in its braces, and those braces.
pub(crate) fn opened_within(tokens: &[TokenTree]) -> Option<(usize, Vec<TokenTree>)> {
    let start = qualifiers(tokens);
    let rest = tokens.get(start..).unwrap_or_default();
    let rest = rest.get(..rest.len().min(MAX_GENERICS)).unwrap_or_default();
    let is_held = match rest {
        [
            TokenTree::Ident(word),
            TokenTree::Ident(_) | TokenTree::Punct(_),
            ..,
        ] => is_one_of(word, &["fn", "impl", "mod", "trait"]),
        [
            TokenTree::Ident(word),
            TokenTree::Literal(_) | TokenTree::Group(_),
            ..,
        ] => word == "extern",
        _ => false,
    };
    let length = is_held.then(|| item(rest))?;
    let Some(TokenTree::Group(body)) = rest.get(length.checked_sub(1)?) else {
        return None;
    };
    let body: Vec<TokenTree> = body.stream().into_iter().collect();
    let is_opened = is_punct(body.first(), '#') && is_punct(body.get(1), '!');
    is_opened.then_some((start + length, body))
}

fn item(tokens: &[TokenTree]) -> usize {
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        if is_punct(Some(token), ';') || is_brace(Some(token)) {
            return at + 1;
        }
        let generics = is_punct(Some(token), '<')
            .then(|| generics(tokens.get(at..).unwrap_or_default()))
            .flatten();
        at += generics.unwrap_or(1);
    }
    at
}

/// An `if` with each `else`, a `match`, a loop or a block. What goes on after its braces is an expression.
fn block(tokens: &[TokenTree]) -> usize {
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        let before = at.checked_sub(1).and_then(|at| tokens.get(at));
        let arguments = is_punct(Some(token), '<')
            .then(|| type_arguments(before, tokens.get(at..).unwrap_or_default()))
            .flatten();
        if let Some(length) = arguments {
            at += length;
            continue;
        }
        at += 1;
        if matches!(token, TokenTree::Punct(one) if matches!(one.as_char(), ';' | ',')) {
            return at;
        }
        if !is_brace(Some(token)) {
            continue;
        }
        let rest = tokens.get(at..).unwrap_or_default();
        match rest.first() {
            Some(TokenTree::Ident(word)) if word == "else" || word == "in" => {}
            // They were in the head, as in `if m! { a } { b }`.
            Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace => {}
            Some(TokenTree::Punct(one)) => match one.as_char() {
                // The braces were of a pattern.
                '|' => {}
                '=' if !starts_with(rest, '=', '=') => {}
                '.' if !starts_with(rest, '.', '.') => return at + element(rest),
                '?' => return at + element(rest),
                _ => return at,
            },
            Some(TokenTree::Ident(_) | TokenTree::Group(_) | TokenTree::Literal(_)) | None => {
                return at;
            }
        }
    }
    at
}

/// Up to the `,` or the `;` after it, or to braces that nothing goes on after.
fn element(tokens: &[TokenTree]) -> usize {
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        let rest = tokens.get(at..).unwrap_or_default();
        let before = at.checked_sub(1).and_then(|at| tokens.get(at));
        at += match token {
            TokenTree::Punct(one) => match one.as_char() {
                ',' | ';' => return at + 1,
                '<' if starts_with(rest, '<', '<') && before.is_some() && !is_operand(before) => {
                    // `A<<T as B>::C, D>` is a type, and `a << b, c >> d` two values.
                    let inner = rest.get(1..).unwrap_or_default();
                    let is_type = closed(inner, MAX_TYPE).is_some_and(|length| {
                        starts_with(inner.get(length..).unwrap_or_default(), ':', ':')
                    });
                    let length = is_type.then(|| type_arguments(before, rest)).flatten();
                    length.unwrap_or(2)
                }
                '<' => type_arguments(before, rest).unwrap_or(1),
                '|' if starts_with(rest, '|', '|') => 2,
                '|' if is_operand(before) => {
                    let after = rest.get(1..).unwrap_or_default();
                    let end = after.iter().take(MAX_GENERICS);
                    let end = end.take_while(|one| !is_punct(Some(one), ';'));
                    end.into_iter()
                        .position(|one| is_punct(Some(one), '|'))
                        .map_or(1, |end| end + 2)
                }
                '=' if starts_with(rest, '=', '>') => {
                    let body = rest.get(2..).unwrap_or_default();
                    if let Ends::AtItsBlock = kind(body) {
                        return at + 2 + block(body);
                    }
                    2
                }
                _ => 1,
            },
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
                let is_of_a_macro = is_punct(before, '!');
                if ends_after(rest.get(1..).unwrap_or_default(), is_of_a_macro) {
                    return at + 1;
                }
                1
            }
            TokenTree::Ident(_) | TokenTree::Group(_) | TokenTree::Literal(_) => 1,
        };
    }
    at
}

/// The length of the `<…>` at the start, where the `<` is no operator.
fn type_arguments(before: Option<&TokenTree>, rest: &[TokenTree]) -> Option<usize> {
    let is_value = matches!(before, Some(TokenTree::Literal(_) | TokenTree::Group(_)));
    // `A<-1, 1>` has a number and an end after the `-`.
    let is_negative = matches!(rest.get(2..), Some([TokenTree::Literal(_), end, ..])
        if is_punct(Some(end), ',') || is_punct(Some(end), '>'));
    let is_other = starts_with(rest, '<', '=') || starts_with(rest, '<', '-') && !is_negative;
    if is_value || is_other {
        return None;
    }
    closed(rest, MAX_TYPE)
}

/// Whether an operand is due after a token, so that a `|` there opens the parameters of a closure.
pub(crate) fn is_operand(before: Option<&TokenTree>) -> bool {
    match before {
        None => true,
        Some(TokenTree::Punct(one)) => !matches!(one.as_char(), '?' | '>' | '|'),
        Some(TokenTree::Ident(word)) => is_one_of(
            word,
            &["move", "return", "static", "async", "else", "in", "break"],
        ),
        Some(TokenTree::Group(_) | TokenTree::Literal(_)) => false,
    }
}

/// Whether nothing of an element goes on after its braces.
fn ends_after(rest: &[TokenTree], is_of_a_macro: bool) -> bool {
    match rest.first() {
        None | Some(TokenTree::Group(_) | TokenTree::Literal(_)) => true,
        Some(TokenTree::Punct(one)) => match one.as_char() {
            ',' | ';' | '.' | '?' => false,
            '#' | '$' | '\'' => true,
            _ => is_of_a_macro,
        },
        Some(TokenTree::Ident(word)) => is_of_a_macro || !is_one_of(word, &["as", "else", "if"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No Rust, so that the shape is all there is.
    #[test]
    fn of_two_ends_the_last_is_taken() {
        for text in [
            "@ a < b, c > d, § e",
            "if @ { a } { b } § c",
            "if @ a::<b, c>() { d } § e",
            "@ a; § b",
            "@ a, § b",
            "@ 1 if a < b => c, § 2 if d > e => f",
            "fn @ a() { b } § c",
            "A<b, c> -> d, § e",
            "a = A<b, c> -> d, § e = f",
            "a: A<b, c, d::E> f, § g: h f",
            "a: A<b, c, d::E> -1, § g: h",
            "a: a<b, c, d: e>(f) -> g, § h: i(f) -> g",
            "a: a<b, #[c] d: e> f, § g: h f",
            // Each can be a type with something after it, or two values.
            "a < b, c > { d }, § e",
            "a < b, c > ::d::E, § e",
            "a < b, c > <D>::E, § e",
            "a < b, c > |d| e, § e",
        ] {
            let (own, rest) = text.split_once('§').unwrap();
            let of = |text: &str| -> Vec<TokenTree> {
                text.parse::<TokenStream>().unwrap().into_iter().collect()
            };
            let whole = of(&format!("{own}{rest}"));
            assert_eq!(extent(&whole, &Fragments::new()), of(own).len(), "{text}");
        }
    }

    /// Each is written up to a `§`, and what follows is of something else.
    #[test]
    fn an_attribute_is_on_what_it_would_be_on_as_code() {
        for text in [
            // Items.
            "fn f() -> u8 { 1 } § fn g() {}",
            "pub(crate) async unsafe extern \"C\" fn f<T>(a: T) where T: A<{ 1 }>, { } § b",
            "fn f(); § fn g() {}",
            "struct S; § struct T;",
            "struct S(u8, u8); § b",
            "pub struct S<T> where T: A { a: u8 } § b",
            "impl<T> A<{ 1 }> for S<T> { } § b",
            "unsafe impl A for S {} § b",
            "mod m { a } § b",
            "extern \"C\" { fn f(); } § b",
            "extern crate a; § b",
            "union U { a: u8 } § b",
            "macro_rules! m { () => {} } § b",
            "macro_rules! m(() => {}); § b",
            "use a::{b, c}; § b",
            "const A: S = S { a: 1 }; § b",
            "static A: S = S { a: 1 }; § b",
            "type A = B<C, D>; § b",
            "$vis fn f() {} § b",
            // Statements.
            "let x = if a { 1 } else { 2 }; § b",
            "let T { x } = a; § b",
            "let Some(x) = a else { return }; § b",
            "if a < b { 1 } else if c > d { 2 } else { 3 } § b",
            "if let S { a } | T { a } = b { 1 } § if c {}",
            "for S { a } in b { } § b",
            "'a: loop { } § b",
            "match a { b => {} } § { c }",
            "match a { b => {} }.c(d); § b",
            "unsafe { a } § b",
            "{ a } § b",
            "m! { a } § b",
            "a::m! { a } § *b = 1;",
            "m!(a); § b",
            "a.b(S { c }); § b",
            "a = S { b: 1 }; § b",
            "return S { a }; § b",
            // Elements of a list.
            "a: u8, § b: u8",
            "pub a: A<B, C>, § b: u8",
            "pub (u8, u8), § b",
            "a: Box<dyn Fn(A) -> B<C, D>>, § b",
            "fn(u8) -> u8, § b",
            "A { a: u8 }, § B",
            "A = 3, § B",
            "a: 1 << b, § c: d >> e",
            "a: b < c, § d: e",
            "a: b < c, § d, e: f() > g",
            "a: b < c, § #[d] e: f() > g",
            "a: b < c, § #[d] #[e] f, g, #[h] i: j[0] > k",
            "a < b, § c > -d",
            "a: |b, c| b, § d: e",
            "a: move |b, c| S { b }, § d: e",
            "a: b || c, § d: e || f",
            "a: if b { 1 } else { 2 }, § c: d",
            "'a, § T",
            // Arms.
            "A | B => c, § D => e",
            "S { a } if b => c, § D => e",
            "S { a } | T { a } => S { a }, § D => e",
            "A => { b } § D => e",
            "A => if b { 1 } else { 2 } § D => e",
            "A => m! { b }, § D => e",
        ] {
            let (own, rest) = text.split_once('§').unwrap();
            let of = |text: &str| -> Vec<TokenTree> {
                let tokens: TokenStream = text.parse().unwrap();
                tokens.into_iter().collect()
            };
            let none = Fragments::new();
            let whole = of(&format!("{own}{rest}"));
            assert_eq!(extent(&whole, &none), of(own).len(), "{text}");
            assert_eq!(extent(&of(own), &none), of(own).len(), "{text}");
        }
    }
}
