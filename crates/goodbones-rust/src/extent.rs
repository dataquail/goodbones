//! How far what begins at a token goes: a `<…>`, and the item, the statement or the element of a list that an
//! attribute is on. Tokens have no grammar, so this is as near as their shapes tell.
//!
//! Nothing here calls itself on what is nested.

use proc_macro2::{Delimiter, Ident, Spacing, TokenTree};

/// How many tokens are looked at for the end of a `<…>`.
const MAX_GENERICS: usize = 256;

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
    let mut depth = 0usize;
    let mut before = None;
    for (at, token) in tokens.iter().enumerate().take(MAX_GENERICS) {
        let rest = tokens.get(at..).unwrap_or_default();
        if is_punct(Some(token), ';')
            || starts_with(rest, '&', '&')
            || starts_with(rest, '|', '|')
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
            .then(|| generics(tokens.get(at..).unwrap_or_default()))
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
pub(crate) fn extent(tokens: &[TokenTree]) -> usize {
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
                let is_restricted = matches!(next, Some(TokenTree::Group(group))
                    if group.delimiter() == Delimiter::Parenthesis
                        && matches!(group.stream().into_iter().next(), Some(TokenTree::Ident(one))
                            if is_one_of(&one, &["crate", "self", "super", "in"])));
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
pub(crate) fn element(tokens: &[TokenTree]) -> usize {
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        let rest = tokens.get(at..).unwrap_or_default();
        let before = at.checked_sub(1).and_then(|at| tokens.get(at));
        at += match token {
            TokenTree::Punct(one) => match one.as_char() {
                ',' | ';' => return at + 1,
                '<' if starts_with(rest, '<', '<') && before.is_some() && !is_operand(before) => 2,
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
    let is_other = starts_with(rest, '<', '=') || starts_with(rest, '<', '-');
    if is_value || is_other {
        return None;
    }
    generics(rest)
}

/// Whether an operand is due after a token, so that a `|` there opens the parameters of a closure.
fn is_operand(before: Option<&TokenTree>) -> bool {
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
                let tokens: proc_macro2::TokenStream = text.parse().unwrap();
                tokens.into_iter().collect()
            };
            assert_eq!(
                extent(&of(&format!("{own}{rest}"))),
                of(own).len(),
                "{text}"
            );
            assert_eq!(extent(&of(own)), of(own).len(), "{text}");
        }
    }
}
