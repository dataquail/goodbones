//! The predicates that a `cfg` names (ADR 7): each by its name, through `not`, `all` and `any`, read as
//! tokens, so that one in the body of a macro counts and one in a string or a comment does not.

use goodbones_core::kernel::facts::SiteKind;
use proc_macro2::{Delimiter, Ident, LineColumn, TokenStream, TokenTree};
use syn::parse::{ParseStream, Parser};
use syn::{Expr, Macro, Meta};

use crate::syntax::{Again, arguments, name_of, needs_test, never_holds};

/// The names rustc itself gives what is compiled for. A macro that is handed one can put it in a `cfg`.
pub(crate) const TARGETS: &[&str] = &[
    "target_abi",
    "target_arch",
    "target_endian",
    "target_env",
    "target_family",
    "target_feature",
    "target_has_atomic",
    "target_has_atomic_equal_alignment",
    "target_has_atomic_load_store",
    "target_has_atomic_primitive_alignment",
    "target_has_reliable_f128",
    "target_has_reliable_f128_math",
    "target_has_reliable_f16",
    "target_has_reliable_f16_math",
    "target_object_format",
    "target_os",
    "target_pointer_width",
    "target_thread_local",
    "target_vendor",
];

/// A predicate, where it is named.
pub(crate) struct Predicate {
    pub name: String,
    pub start: LineColumn,
    /// `Predicate` in a `cfg`, and `Macro` for one of [`TARGETS`] that a macro is handed outside of one.
    pub kind: SiteKind,
    /// It is there under test alone: `cfg_attr(test, …)` applies it.
    pub test: bool,
}

/// What an attribute, a macro or tokens name.
#[derive(Default)]
pub(crate) struct Named {
    pub predicates: Vec<Predicate>,
    /// An arm of `cfg_select!` that is no expression, so that where it ends is a guess.
    pub unread: Option<LineColumn>,
}

impl Named {
    /// Moves each to where `place` has it.
    fn starting(&mut self, place: impl Fn(LineColumn) -> LineColumn) {
        for one in &mut self.predicates {
            one.start = place(one.start);
        }
        self.unread = self.unread.map(place);
    }
}

/// What an attribute names.
pub(crate) fn in_attribute(meta: &Meta) -> Named {
    let mut reader = Reader::default();
    let name = meta.path().get_ident().map(name_of);
    match meta {
        Meta::Path(_) => {}
        Meta::List(list) => match name.as_deref() {
            Some("cfg") => reader.predicates(&list.tokens),
            Some("cfg_attr") => reader.applying(&list.tokens),
            // An attribute that is a macro is handed its arguments as one that is called is.
            _ => reader.among(&list.tokens, Around::Attribute),
        },
        Meta::NameValue(named) => {
            if let Expr::Macro(value) = &named.value {
                reader.call(&value.mac);
            } else if let Expr::Lit(_) = &named.value {
                // Each line of a doc comment is one.
            } else if let Some(value) = Again::of(syn::spanned::Spanned::span(&named.value)) {
                reader.among(&value.tokens, Around::Macro);
                reader.out.starting(|start| value.in_the_file(start));
            }
        }
    }
    reader.out
}

/// What a call of a macro names.
pub(crate) fn in_call(mac: &Macro) -> Named {
    let mut reader = Reader::default();
    reader.call(mac);
    reader.out
}

/// What the arms of a `macro_rules!` name.
pub(crate) fn in_rules(arms: &TokenStream) -> Named {
    let mut reader = Reader::default();
    reader.rules(arms);
    reader.out
}

/// What syntax names that syn keeps as it is written, where a name of [`TARGETS`] outside a `cfg` is
/// only a name.
pub(crate) fn in_code(tokens: &TokenStream) -> Named {
    let mut reader = Reader::default();
    reader.among(tokens, Around::Code);
    reader.out
}

/// What tokens stand in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Around {
    Code,
    /// The arguments of a macro, or its body.
    Macro,
    /// Between the brackets of an attribute, where `cfg(…)` is no call.
    Attribute,
}

fn is_punct(token: Option<&TokenTree>, wanted: char) -> bool {
    matches!(token, Some(TokenTree::Punct(one)) if one.as_char() == wanted)
}

fn group_of(token: Option<&TokenTree>) -> Option<&proc_macro2::Group> {
    match token {
        Some(TokenTree::Group(group)) => Some(group),
        Some(TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_)) | None => None,
    }
}

/// Whether the tokens before a name are `$c:`, after which it says what `$c` may be.
fn is_specifier(before: &[TokenTree]) -> bool {
    matches!(before, [.., TokenTree::Punct(dollar), TokenTree::Ident(_), TokenTree::Punct(colon)]
        if dollar.as_char() == '$' && colon.as_char() == ':')
}

fn arrow_in(tokens: &[TokenTree]) -> Option<usize> {
    tokens
        .windows(2)
        .position(|two| is_punct(two.first(), '=') && is_punct(two.get(1), '>'))
}

/// Whether an arm that is this expression ends without a `,`, as one of a `match` does.
fn ends_an_arm(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Block(_)
            | Expr::Const(_)
            | Expr::ForLoop(_)
            | Expr::If(_)
            | Expr::Loop(_)
            | Expr::Match(_)
            | Expr::TryBlock(_)
            | Expr::Unsafe(_)
            | Expr::While(_)
    )
}

/// How many tokens the expression is that they begin with, where an arm ends after it.
fn expression_length(tokens: &[TokenTree]) -> Option<usize> {
    let stream: TokenStream = tokens.iter().cloned().collect();
    let after = |input: ParseStream<'_>| {
        let expr = input.parse::<Expr>()?;
        Ok((ends_an_arm(&expr), input.parse::<TokenStream>()?))
    };
    let (is_block_like, after) = after.parse2(stream).ok()?;
    let is_ended = is_block_like
        || after.is_empty()
        || is_punct(after.clone().into_iter().next().as_ref(), ',');
    is_ended.then(|| tokens.len().saturating_sub(after.into_iter().count()))
}

/// Whether tokens have the shape of one predicate, or are the `_` of a last arm.
fn is_like_a_predicate(tokens: &[TokenTree]) -> bool {
    let tokens = match tokens {
        [TokenTree::Punct(one), rest @ ..] if one.as_char() == '$' => rest,
        whole => whole,
    };
    match tokens {
        [TokenTree::Ident(_)] => true,
        [TokenTree::Ident(_), TokenTree::Group(list)] => list.delimiter() == Delimiter::Parenthesis,
        [TokenTree::Ident(_), TokenTree::Punct(one), ..] => one.as_char() == '=',
        _ => false,
    }
}

/// How many tokens stand before the `,` that an arm follows, where what they are cannot be read.
fn length_by_shape(tokens: &[TokenTree]) -> usize {
    let is_before_an_arm = |at: &usize| {
        let after = tokens.get(at + 1..).unwrap_or_default();
        is_punct(tokens.get(*at), ',')
            && arrow_in(after)
                .and_then(|arrow| after.get(..arrow))
                .is_some_and(is_like_a_predicate)
    };
    (0..tokens.len())
        .find(is_before_an_arm)
        .unwrap_or(tokens.len())
}

#[derive(Default)]
struct Reader {
    out: Named,
    test: bool,
}

impl Reader {
    fn push(&mut self, ident: &Ident, kind: SiteKind) {
        self.out.predicates.push(Predicate {
            name: name_of(ident),
            start: ident.span().start(),
            kind,
            test: self.test,
        });
    }

    fn call(&mut self, mac: &Macro) {
        let segments = &mac.path.segments;
        let is_of_std = segments.len() == 1
            || segments
                .first()
                .is_some_and(|one| one.ident == "std" || one.ident == "core");
        let last = segments.last().map(|one| name_of(&one.ident));
        match last.as_deref() {
            Some("cfg") if is_of_std => self.predicates(&mac.tokens),
            Some("cfg_select") if is_of_std => self.arms(&mac.tokens),
            _ => self.among(&mac.tokens, Around::Macro),
        }
    }

    /// A name that is no predicate where it stands.
    fn handed(&mut self, ident: &Ident) {
        if TARGETS.contains(&name_of(ident).as_str()) {
            self.push(ident, SiteKind::Macro);
        }
    }

    /// The names of [`TARGETS`] among tokens that apply no attribute and call no macro.
    fn all_handed(&mut self, tokens: &TokenStream) {
        for token in tokens.clone() {
            match token {
                TokenTree::Ident(ident) => self.handed(&ident),
                TokenTree::Group(group) => self.all_handed(&group.stream()),
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    /// The arms of a `macro_rules!`. A pattern is what the macro may be handed, and applies nothing.
    fn rules(&mut self, arms: &TokenStream) {
        let arms: Vec<TokenTree> = arms.clone().into_iter().collect();
        for (at, token) in arms.iter().enumerate() {
            let Some(group) = group_of(Some(token)) else {
                continue;
            };
            if arrow_in(arms.get(at + 1..).unwrap_or_default()) == Some(0) {
                self.all_handed(&group.stream());
            } else {
                self.among(&group.stream(), Around::Macro);
            }
        }
    }

    /// The predicates of a `cfg`, a `,` between them.
    fn predicates(&mut self, tokens: &TokenStream) {
        let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
        self.predicates_of(&tokens);
    }

    fn predicates_of(&mut self, tokens: &[TokenTree]) {
        let mut after_name = false;
        for (at, token) in tokens.iter().enumerate() {
            let before = tokens.get(..at).unwrap_or_default();
            let is_name = std::mem::take(&mut after_name);
            match token {
                TokenTree::Ident(ident) => {
                    let joins = matches!(name_of(ident).as_str(), "not" | "all" | "any");
                    let has_list = group_of(tokens.get(at + 1)).is_some();
                    if joins && has_list || ident == "_" || is_specifier(before) {
                        continue;
                    }
                    // `$name` is what a macro was given, and a value is no predicate.
                    if is_punct(before.last(), '$') || is_punct(before.last(), '=') {
                        self.handed(ident);
                        continue;
                    }
                    self.push(ident, SiteKind::Predicate);
                    after_name = true;
                }
                // `version("1.90")`, say: what is in it is an argument.
                TokenTree::Group(group) if is_name => self.among(&group.stream(), Around::Macro),
                TokenTree::Group(group) => self.predicates(&group.stream()),
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    /// The arguments of `cfg_attr`: a predicate, and the attributes that it applies.
    fn applying(&mut self, tokens: &TokenStream) {
        let arguments = arguments(tokens);
        let Some((asked, applied)) = arguments.split_first() else {
            return;
        };
        self.predicates(asked);
        let before = self.test;
        self.test |= needs_test(asked);
        let is_never = never_holds(asked);
        for one in applied {
            if is_never {
                self.all_handed(one);
            } else {
                self.among(one, Around::Attribute);
            }
        }
        self.test = before;
    }

    /// The arms of `cfg_select!`: a predicate, `=>`, and what it selects.
    fn arms(&mut self, tokens: &TokenStream) {
        let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
        let mut rest = tokens.as_slice();
        while !rest.is_empty() {
            let Some(arrow) = arrow_in(rest) else {
                self.among_all(rest, Around::Macro);
                return;
            };
            let (predicate, selected) = rest.split_at(arrow);
            self.predicates_of(predicate);
            let selected = selected.get(2..).unwrap_or_default();
            let is_block =
                group_of(selected.first()).is_some_and(|one| one.delimiter() == Delimiter::Brace);
            let length = if is_block {
                1
            } else {
                expression_length(selected).unwrap_or_else(|| {
                    let start = selected.first().map(|one| one.span().start());
                    self.out.unread = self.out.unread.or(start);
                    length_by_shape(selected)
                })
            };
            let (arm, after) = selected.split_at(length);
            self.among_all(arm, Around::Macro);
            let is_parted = is_punct(after.first(), ',');
            rest = after.get(usize::from(is_parted)..).unwrap_or_default();
        }
    }

    fn among(&mut self, tokens: &TokenStream, around: Around) {
        let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
        self.among_all(&tokens, around);
    }

    fn among_all(&mut self, tokens: &[TokenTree], around: Around) {
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            let before = tokens.get(..at).unwrap_or_default();
            at += 1;
            match token {
                TokenTree::Ident(ident) => {
                    let after = tokens.get(at..).unwrap_or_default();
                    at += self.word(ident, before.last(), after, around);
                }
                TokenTree::Group(group) => {
                    let is_an_attribute = group.delimiter() == Delimiter::Bracket
                        && match before {
                            [.., mark, TokenTree::Punct(one)] if one.as_char() == '!' => {
                                is_punct(Some(mark), '#')
                            }
                            _ => is_punct(before.last(), '#'),
                        };
                    let around = if is_an_attribute {
                        Around::Attribute
                    } else if is_punct(before.last(), '!') {
                        Around::Macro
                    } else {
                        around
                    };
                    self.among(&group.stream(), around);
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    /// A word among tokens, and how many that follow it were read with it.
    fn word(
        &mut self,
        ident: &Ident,
        before: Option<&TokenTree>,
        after: &[TokenTree],
        around: Around,
    ) -> usize {
        let name = name_of(ident);
        let is_called = is_punct(after.first(), '!');
        if let ("macro_rules", [_, TokenTree::Ident(_), TokenTree::Group(arms), ..]) =
            (name.as_str(), after)
            && is_called
        {
            self.rules(&arms.stream());
            return 3;
        }
        let given = group_of(after.get(usize::from(is_called)));
        let is_in_parens = given.is_some_and(|one| one.delimiter() == Delimiter::Parenthesis);
        // `cfg(…)` elsewhere, and `x.cfg(…)` and `fn cfg(…)` there too, are a function of that name.
        let is_a_function =
            is_punct(before, '.') || matches!(before, Some(TokenTree::Ident(one)) if one == "fn");
        let is_applied = is_in_parens && !is_a_function;
        if let Some(given) = given {
            match (name.as_str(), is_called) {
                ("cfg", true) => {
                    self.predicates(&given.stream());
                    return 2;
                }
                ("cfg_select", true) => {
                    self.arms(&given.stream());
                    return 2;
                }
                ("cfg", false) if is_applied && around == Around::Attribute => {
                    self.predicates(&given.stream());
                    return 1;
                }
                // No function bears this name, so a macro is handed an attribute.
                ("cfg_attr", false) if is_applied => {
                    self.applying(&given.stream());
                    return 1;
                }
                _ => {}
            }
        }
        // `#[target_feature(enable = "…")]` is an attribute, and no predicate.
        let is_an_attribute = name == "target_feature" && is_in_parens;
        if around != Around::Code && !is_an_attribute {
            self.handed(ident);
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_predicate_in_the_value_of_an_attribute_stands_where_it_is_written() {
        let text = "fn a() {}\n/* é */ #[foo = { cfg!(unix);\n  cfg!(windows) }] fn b() {}\n/* é */ #[c = cfg!(unix)] fn d() {}";
        let file = syn::parse_file(text).unwrap();
        let mut found = Vec::new();
        for item in &file.items {
            for attr in crate::syntax::item_attrs(item).iter() {
                for one in in_attribute(&attr.meta).predicates {
                    found.push((one.start.line, one.start.column));
                }
            }
        }
        assert_eq!(found, [(2, 23), (3, 7), (4, 19)]);
    }
}
