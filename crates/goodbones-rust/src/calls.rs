//! The calls among the tokens of a macro (ADR 7, "Why #407 changes what an existing manifest finds"): a `.name(`, an
//! `a::name(` and a `name!`. A bare `name(` need be none in a syntax of the macro's own, and is left to the limit of
//! the body. An `a::Name(` may be a pattern or a type too, and is a call unless it surely is one of these.

use goodbones_core::kernel::facts::SiteKind;
use proc_macro2::{Delimiter, Ident, TokenTree};
use syn::parse::ParseStream;
use syn::{BinOp, Block, Expr, Pat, Token, Type};

use crate::extent::{
    generics, is_one_of, is_operand, is_punct, is_word, pattern, starts_with, up_to, value,
};
use crate::words::attribute;

/// A call among tokens.
#[derive(Debug, Clone)]
pub(crate) struct Called {
    pub name: Ident,
    pub kind: SiteKind,
    pub test: bool,
}

/// What a token stands in, and of a group what its tokens do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Role {
    /// Code, or a syntax of the macro's own.
    #[default]
    Code,
    /// The arms of a `match`.
    Arms,
    /// The parameters of a function.
    Parameters,
    /// The arguments of a `matches!`.
    Matches,
    Pattern,
}

/// How many tokens are looked at for what ends a pattern.
const MAX_PATTERN: usize = 256;

/// The traits that Rust takes a `(…)` after.
const FUNCTIONS: [&str; 6] = [
    "Fn",
    "FnMut",
    "FnOnce",
    "AsyncFn",
    "AsyncFnMut",
    "AsyncFnOnce",
];

/// The macros whose second argument is a pattern.
pub(crate) const MATCHES: [&str; 3] = ["matches", "assert_matches", "debug_assert_matches"];

/// The kind of the call whose name is the token at this place, where it is one.
pub(crate) fn kind_of_call(tokens: &[TokenTree], roles: &[Role], at: usize) -> Option<SiteKind> {
    let Some(TokenTree::Ident(name)) = tokens.get(at) else {
        return None;
    };
    let before = |by: usize| at.checked_sub(by).and_then(|at| tokens.get(at));
    let mut after = tokens.get(at + 1..).unwrap_or_default();
    if let [bang, TokenTree::Group(_), ..] = after
        && is_punct(Some(bang), '!')
    {
        // `$name!`, and the label of a `break 'a !(b)`.
        let is_no_name = ['$', '#', '\''].iter().any(|one| is_punct(before(1), *one));
        return (!is_no_name && (is_name(name) || name == "try")).then_some(SiteKind::Macro);
    }
    let is_path = at >= 2 && starts_with(tokens.get(at - 2..).unwrap_or_default(), ':', ':');
    let is_method = is_punct(before(1), '.') && !is_punct(before(2), '.');
    if !is_path && !is_method {
        return None;
    }
    if starts_with(after, ':', ':') {
        let arguments = after.get(2..).unwrap_or_default();
        let length = is_punct(arguments.first(), '<').then(|| generics(arguments));
        after = arguments.get(length.flatten()?..).unwrap_or_default();
    }
    let [TokenTree::Group(held), beyond @ ..] = after else {
        return None;
    };
    if held.delimiter() != Delimiter::Parenthesis || !is_name(name) {
        return None;
    }
    if is_method {
        return Some(SiteKind::Method);
    }
    let is_type = FUNCTIONS.iter().any(|one| name == one)
        && (is_word(before(3), "ops") || starts_with(beyond, '-', '>'));
    let is_pattern = roles.get(at) == Some(&Role::Pattern);
    (!is_type && !is_pattern).then_some(SiteKind::Path)
}

/// Whether a word is none of Rust's.
fn is_name(word: &Ident) -> bool {
    syn::parse2::<Ident>(TokenTree::Ident(word.clone()).into()).is_ok()
}

/// What each token of a level stands in. The parser takes each pattern whole, and what stands around one says that
/// it is none of the calls that look the same.
pub(crate) fn roles(tokens: &[TokenTree], within: Role) -> Vec<Role> {
    let mut out = Roles {
        tokens,
        within,
        all: vec![
            if within == Role::Pattern {
                Role::Pattern
            } else {
                Role::Code
            };
            tokens.len()
        ],
        known: 0,
        due: None,
    };
    if within == Role::Pattern {
        out.code_in_a_pattern();
        return out.all;
    }
    let second = (within == Role::Matches).then(|| value(tokens));
    let mut at = 0;
    let mut starts = true;
    while let Some(token) = tokens.get(at) {
        let rest = tokens.get(at + 1..).unwrap_or_default();
        if let Some((_, _, beyond)) = attribute(token, rest) {
            at = tokens.len() - beyond.len();
            out.due = Some((at, false));
            continue;
        }
        if second == Some(at) {
            out.mark(at, pattern_of_matches(out.from(at)));
        }
        if at >= out.known {
            if starts {
                out.element(at);
            }
            out.opens(at, token, starts);
        }
        starts = match token {
            TokenTree::Punct(one) => matches!(one.as_char(), ',' | ';'),
            TokenTree::Group(group) => group.delimiter() == Delimiter::Brace,
            TokenTree::Ident(_) | TokenTree::Literal(_) => false,
        };
        at += 1;
    }
    out.code_in_a_pattern();
    out.all
}

struct Roles<'t> {
    tokens: &'t [TokenTree],
    within: Role,
    all: Vec<Role>,
    /// Up to where the tokens are of a pattern that was read.
    known: usize,
    /// Where an operand is due though the token before does not say so, and whether that is after the parameters of
    /// what may be no closure.
    due: Option<(usize, bool)>,
}

impl Roles<'_> {
    fn from(&self, at: usize) -> &[TokenTree] {
        self.tokens.get(at..).unwrap_or_default()
    }

    /// Whether a group stands before the first token that `ends` takes, and with no `;` between. Nothing else can
    /// hold what looks like a call.
    fn has_a_group(&self, at: usize, ends: impl Fn(&[TokenTree]) -> bool) -> bool {
        let mut found = false;
        let end = self.tokens.len().min(at + MAX_PATTERN);
        let mut next = at;
        while next < end {
            let rest = self.from(next);
            if starts_with(rest, ':', ':') {
                next += 2;
                continue;
            }
            // A `..=` assigns nothing.
            if starts_with(rest, '.', '.') && starts_with(self.from(next + 1), '.', '=') {
                next += 3;
                continue;
            }
            if ends(rest) {
                return found;
            }
            if is_punct(rest.first(), ';') {
                return false;
            }
            found |= matches!(rest.first(), Some(TokenTree::Group(_)));
            next += 1;
        }
        false
    }

    /// Takes the pattern that begins at a place, where `follows` takes what stands after it.
    fn pattern(&mut self, at: usize, follows: impl Fn(&[TokenTree]) -> bool) {
        self.parsed(at, Pat::parse_multi_with_leading_vert, follows);
    }

    fn parsed(
        &mut self,
        at: usize,
        parse: impl Fn(ParseStream<'_>) -> syn::Result<Pat>,
        follows: impl Fn(&[TokenTree]) -> bool,
    ) {
        let parse = |input: ParseStream<'_>| parse(input).map(|_| ());
        if self.has_a_group(at, &follows)
            && let Some(length) = pattern(self.from(at), parse, follows)
        {
            self.mark(at, length);
        }
    }

    fn mark(&mut self, at: usize, length: usize) {
        for one in self.all.iter_mut().skip(at).take(length) {
            *one = Role::Pattern;
        }
        self.known = at + length;
    }

    /// The pattern at the start of an element: of an arm, a parameter, an assignment, or an arm of a `select!`.
    fn element(&mut self, at: usize) {
        match self.within {
            Role::Parameters => self.pattern(at, is_colon),
            Role::Arms => self.pattern(at, |rest| {
                starts_with(rest, '=', '>') || is_word(rest.first(), "if")
            }),
            Role::Code | Role::Matches | Role::Pattern => {
                self.pattern(at, |rest| is_equals(rest) || is_word(rest.first(), "if"));
            }
        }
    }

    /// What a keyword or a `|` opens.
    fn opens(&mut self, at: usize, token: &TokenTree, starts: bool) {
        match token {
            TokenTree::Ident(word) if word == "let" => self.pattern(at + 1, |rest| {
                is_equals(rest) || is_colon(rest) || is_punct(rest.first(), ';')
            }),
            TokenTree::Ident(word) if word == "for" && is_punct(self.tokens.get(at + 1), '<') => {
                let bound = generics(self.from(at + 1));
                self.due = bound.map(|length| (at + 1 + length, false));
            }
            TokenTree::Ident(word) if word == "for" => {
                self.pattern(at + 1, |rest| is_word(rest.first(), "in"));
            }
            TokenTree::Ident(word) if word == "fn" => self.function(at),
            TokenTree::Ident(word) if word == "match" => {
                let head = |input: ParseStream<'_>| {
                    input.parse::<Token![match]>()?;
                    Expr::parse_without_eager_brace(input).map(|_| ())
                };
                let is_brace = |one: &TokenTree| matches!(one, TokenTree::Group(held) if held.delimiter() == Delimiter::Brace);
                let mut near = self.from(at).iter().take(MAX_PATTERN);
                if near.any(is_brace)
                    && let Some(length) = up_to(self.from(at), head)
                    && let Some(TokenTree::Group(arms)) = self.tokens.get(at + length)
                    && arms.delimiter() == Delimiter::Brace
                    && let Some(role) = self.all.get_mut(at + length)
                {
                    *role = Role::Arms;
                }
            }
            TokenTree::Punct(one) if one.as_char() == '|' => {
                let before = self.tokens.get(..at).unwrap_or_default();
                let is_after_an_arrow = matches!(before, [.., one, two]
                    if starts_with(&[one.clone(), two.clone()], '=', '>'));
                let due = self.due.filter(|(due, _)| *due == at);
                if is_operand(before.last())
                    || is_word(before.last(), "mut")
                    || is_after_an_arrow
                    || due.is_some()
                {
                    self.closure(at, starts || due.is_some_and(|(_, in_doubt)| in_doubt));
                }
            }
            TokenTree::Ident(word) if is_one_of(word, &MATCHES) => self.matches(at),
            TokenTree::Ident(_)
            | TokenTree::Punct(_)
            | TokenTree::Group(_)
            | TokenTree::Literal(_) => {}
        }
    }

    /// That of `std`, as the same outside a macro is told.
    fn matches(&mut self, at: usize) {
        let before = self.tokens.get(..at).unwrap_or_default();
        let is_of_std = match before {
            [.., of, one, two] if starts_with(&[one.clone(), two.clone()], ':', ':') => {
                is_word(Some(of), "std") || is_word(Some(of), "core")
            }
            _ => true,
        };
        if is_of_std
            && is_punct(self.tokens.get(at + 1), '!')
            && let Some(TokenTree::Group(_)) = self.tokens.get(at + 2)
            && let Some(role) = self.all.get_mut(at + 2)
        {
            *role = Role::Matches;
        }
    }

    fn function(&mut self, at: usize) {
        if !matches!(self.tokens.get(at + 1), Some(TokenTree::Ident(_))) {
            return;
        }
        let own = is_punct(self.tokens.get(at + 2), '<').then(|| generics(self.from(at + 2)));
        let held = at + 2 + own.flatten().unwrap_or(0);
        if let Some(TokenTree::Group(group)) = self.tokens.get(held)
            && group.delimiter() == Delimiter::Parenthesis
            && let Some(role) = self.all.get_mut(held)
        {
            *role = Role::Parameters;
        }
    }

    /// The patterns between the `|`s of a closure. A type there may hold code. In doubt the `|`s may part the cells of
    /// a table, and what follows has to be a body.
    fn closure(&mut self, at: usize, in_doubt: bool) {
        let is_bar = |rest: &[TokenTree]| is_punct(rest.first(), '|');
        if !self.has_a_group(at + 1, is_bar) {
            let mut near = self.from(at + 1).iter().take(MAX_PATTERN);
            let end = near.position(|one| is_punct(Some(one), '|') || is_punct(Some(one), ';'));
            self.due = end.map(|length| (at + length + 2, in_doubt));
            return;
        }
        let Some(length) = pattern(self.from(at), parameters, |_| true) else {
            return;
        };
        let end = at + length;
        if in_doubt && !is_body(self.from(end)) {
            return;
        }
        self.due = Some((end, in_doubt));
        let mut next = at + 1;
        while next < end {
            if let [hash, after @ ..] = self.from(next)
                && let Some((_, _, beyond)) = attribute(hash, after)
            {
                next = self.tokens.len() - beyond.len();
                continue;
            }
            // A `|` after one is the end of them, and not another pattern.
            self.parsed(next, Pat::parse_single, |rest| {
                is_colon(rest) || is_bar(rest) || is_punct(rest.first(), ',')
            });
            next = next.max(self.known);
            while next < end && !is_punct(self.tokens.get(next), ',') {
                next += 1;
            }
            next += 1;
        }
        self.known = end;
    }

    /// What a macro in a pattern is handed is its own affair, and a `const { … }` there is code.
    fn code_in_a_pattern(&mut self) {
        for (at, token) in self.tokens.iter().enumerate().skip(1) {
            let before = self.tokens.get(at - 1);
            if let TokenTree::Group(_) = token
                && (is_punct(before, '!') || is_word(before, "const"))
                && let Some(role) = self.all.get_mut(at)
                && *role == Role::Pattern
            {
                *role = Role::Code;
            }
        }
    }
}

fn parameters(input: ParseStream<'_>) -> syn::Result<()> {
    input.parse::<Token![|]>()?;
    while !input.peek(Token![|]) {
        syn::Attribute::parse_outer(input)?;
        Pat::parse_single(input)?;
        if input.parse::<Option<Token![:]>>()?.is_some() {
            input.parse::<Type>()?;
        }
        if !input.peek(Token![|]) {
            input.parse::<Token![,]>()?;
        }
    }
    input.parse::<Token![|]>().map(|_| ())
}

/// Whether the body of a closure begins here and ends the element. One with a `|` between two values is as well the
/// next cells of a table. One that is too long for the parser is taken for a body.
fn is_body(tokens: &[TokenTree]) -> bool {
    let ends = |rest: &[TokenTree]| is_punct(rest.first(), ',') || is_punct(rest.first(), ';');
    let near = tokens.get(..MAX_PATTERN).unwrap_or(tokens);
    if before(near, ends) >= MAX_PATTERN {
        return true;
    }
    let body = |input: ParseStream<'_>| {
        if input.parse::<Option<Token![->]>>()?.is_some() {
            input.parse::<Type>()?;
            return input.parse::<Block>().map(|_| ());
        }
        let whole = input.parse::<Expr>()?;
        let mut open = vec![&whole];
        while let Some(one) = open.pop() {
            if let Expr::Closure(one) = one {
                open.push(&one.body);
            } else if let Expr::Binary(one) = one {
                if matches!(one.op, BinOp::BitOr(_)) {
                    return Err(input.error("cells"));
                }
                open.extend([&*one.left, &*one.right]);
            }
        }
        Ok(())
    };
    up_to(tokens, body).is_some_and(|length| {
        let after = tokens.get(length..).unwrap_or_default();
        after.is_empty() || ends(after)
    })
}

/// How many tokens stand before the first that `ends` takes, and that is in no `<…>`.
fn before(tokens: &[TokenTree], ends: impl Fn(&[TokenTree]) -> bool) -> usize {
    let mut at = 0;
    while let Some(rest) = tokens
        .get(at..)
        .filter(|rest| !rest.is_empty() && !ends(rest))
    {
        let arguments = is_punct(rest.first(), '<').then(|| generics(rest));
        at += arguments.flatten().unwrap_or(1);
    }
    at
}

/// How many tokens the pattern of a `matches!` is: up to its guard, to the arm of an assertion, or to its message.
fn pattern_of_matches(tokens: &[TokenTree]) -> usize {
    before(tokens, |rest| {
        is_punct(rest.first(), ',') || is_word(rest.first(), "if") || starts_with(rest, '=', '>')
    })
}

/// A `:` and no `::`.
fn is_colon(tokens: &[TokenTree]) -> bool {
    is_punct(tokens.first(), ':') && !starts_with(tokens, ':', ':')
}

/// A `=` that assigns.
fn is_equals(tokens: &[TokenTree]) -> bool {
    is_punct(tokens.first(), '=')
        && !starts_with(tokens, '=', '=')
        && !starts_with(tokens, '=', '>')
}
