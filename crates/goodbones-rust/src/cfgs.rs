//! The predicates that a `cfg` names (ADR 7): each by its name, through `not`, `all` and `any`, read as
//! tokens, so that one in the body of a macro counts and one in a string or a comment does not.

use goodbones_core::kernel::facts::SiteKind;
use proc_macro2::{Delimiter, Ident, Span, TokenStream, TokenTree};
use syn::{Expr, Macro, Meta};

use crate::syntax::{name_of, test_only};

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
    pub span: Span,
    /// `Predicate` in a `cfg`, and `Macro` for one of [`TARGETS`] that a macro is handed outside of one.
    pub kind: SiteKind,
    /// It is there under test alone: `cfg_attr(test, …)` applies it.
    pub test: bool,
}

/// What an attribute names.
pub(crate) fn in_attribute(meta: &Meta) -> Vec<Predicate> {
    let mut reader = Reader::default();
    match meta {
        Meta::Path(_) => {}
        Meta::List(list) if list.path.is_ident("cfg") => reader.predicates(&list.tokens),
        Meta::List(list) if list.path.is_ident("cfg_attr") => reader.applying(&list.tokens),
        // An attribute that is a macro is handed its arguments as one that is called is.
        Meta::List(list) => reader.among(&list.tokens, true),
        Meta::NameValue(named) => {
            if let Expr::Macro(value) = &named.value {
                reader.among(&value.mac.tokens, true);
            }
        }
    }
    reader.out
}

/// What a call of a macro names.
pub(crate) fn in_call(mac: &Macro) -> Vec<Predicate> {
    let mut reader = Reader::default();
    let is_of_std = mac.path.segments.len() == 1
        || mac
            .path
            .segments
            .first()
            .is_some_and(|one| one.ident == "std" || one.ident == "core");
    let last = mac.path.segments.last().map(|one| name_of(&one.ident));
    match last.as_deref() {
        Some("cfg") if is_of_std => reader.predicates(&mac.tokens),
        Some("cfg_select") if is_of_std => reader.arms(&mac.tokens),
        _ => reader.among(&mac.tokens, true),
    }
    reader.out
}

/// What tokens name: those of a `macro_rules!` with `in_macro`, or else syntax that syn keeps as it is
/// written, where a name of [`TARGETS`] outside a `cfg` is only a name.
pub(crate) fn among(tokens: &TokenStream, in_macro: bool) -> Vec<Predicate> {
    let mut reader = Reader::default();
    reader.among(tokens, in_macro);
    reader.out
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

/// What stands before the first `,`, and what follows it.
fn at_comma(tokens: &[TokenTree]) -> (&[TokenTree], &[TokenTree]) {
    let comma = tokens.iter().position(|one| is_punct(Some(one), ','));
    let (before, rest) = tokens.split_at(comma.unwrap_or(tokens.len()));
    (before, rest.get(1..).unwrap_or_default())
}

#[derive(Default)]
struct Reader {
    out: Vec<Predicate>,
    test: bool,
}

impl Reader {
    fn push(&mut self, ident: &Ident, kind: SiteKind) {
        self.out.push(Predicate {
            name: name_of(ident),
            span: ident.span(),
            kind,
            test: self.test,
        });
    }

    /// A name that is no predicate where it stands.
    fn handed(&mut self, ident: &Ident) {
        if TARGETS.contains(&name_of(ident).as_str()) {
            self.push(ident, SiteKind::Macro);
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
            let before = at.checked_sub(1).and_then(|one| tokens.get(one));
            let is_name = std::mem::take(&mut after_name);
            match token {
                TokenTree::Ident(ident) => {
                    let joins = ["not", "all", "any"].iter().any(|one| ident == one);
                    let has_list = group_of(tokens.get(at + 1)).is_some();
                    if joins && has_list || ident == "_" {
                        continue;
                    }
                    // `$name` is what a macro was given, and a value is no predicate.
                    if is_punct(before, '$') || is_punct(before, '=') {
                        self.handed(ident);
                        continue;
                    }
                    self.push(ident, SiteKind::Predicate);
                    after_name = true;
                }
                // `version("1.90")`, say: what is in it is an argument.
                TokenTree::Group(group) if is_name => self.among(&group.stream(), true),
                TokenTree::Group(group) => self.predicates(&group.stream()),
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    /// The arguments of `cfg_attr`: a predicate, and the attributes that it applies.
    fn applying(&mut self, tokens: &TokenStream) {
        let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
        let (predicate, applied) = at_comma(&tokens);
        self.predicates_of(predicate);
        let stated: TokenStream = predicate.iter().cloned().collect();
        let is_test = syn::parse2::<Meta>(stated).is_ok_and(|one| test_only(&one));
        let before = self.test;
        self.test |= is_test;
        self.among_all(applied, true);
        self.test = before;
    }

    /// The arms of `cfg_select!`: a predicate, `=>`, and what it selects.
    fn arms(&mut self, tokens: &TokenStream) {
        let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
        let mut rest = tokens.as_slice();
        while !rest.is_empty() {
            let arrow = rest
                .windows(2)
                .position(|two| is_punct(two.first(), '=') && is_punct(two.get(1), '>'));
            let Some(arrow) = arrow else {
                self.among_all(rest, true);
                return;
            };
            let (predicate, body) = rest.split_at(arrow);
            self.predicates_of(predicate);
            let body = body.get(2..).unwrap_or_default();
            let is_block =
                group_of(body.first()).is_some_and(|one| one.delimiter() == Delimiter::Brace);
            rest = if is_block {
                let (block, after) = body.split_at(1);
                self.among_all(block, true);
                let is_parted = is_punct(after.first(), ',');
                after.get(usize::from(is_parted)..).unwrap_or_default()
            } else {
                let (selected, after) = at_comma(body);
                self.among_all(selected, true);
                after
            };
        }
    }

    fn among(&mut self, tokens: &TokenStream, in_macro: bool) {
        let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
        self.among_all(&tokens, in_macro);
    }

    fn among_all(&mut self, tokens: &[TokenTree], in_macro: bool) {
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            let before = at.checked_sub(1).and_then(|one| tokens.get(one));
            at += 1;
            match token {
                TokenTree::Ident(ident) => {
                    at += self.word(
                        ident,
                        before,
                        tokens.get(at..).unwrap_or_default(),
                        in_macro,
                    );
                }
                // The arguments of a macro or of an attribute.
                TokenTree::Group(group) => {
                    let is_handed = is_punct(before, '!') || is_punct(before, '#');
                    self.among(&group.stream(), in_macro || is_handed);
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
        in_macro: bool,
    ) -> usize {
        let is_called = is_punct(after.first(), '!');
        let given = group_of(after.get(usize::from(is_called)));
        let is_in_parens = given.is_some_and(|one| one.delimiter() == Delimiter::Parenthesis);
        // `x.cfg(…)` and `fn cfg(…)` are a method and a function of that name.
        let is_a_function =
            is_punct(before, '.') || matches!(before, Some(TokenTree::Ident(one)) if one == "fn");
        if let Some(given) = given {
            if ident == "cfg" && (is_called || is_in_parens && !is_a_function) {
                self.predicates(&given.stream());
                return 1 + usize::from(is_called);
            }
            if ident == "cfg_attr" && !is_called && is_in_parens && !is_a_function {
                self.applying(&given.stream());
                return 1;
            }
            if ident == "cfg_select" && is_called {
                self.arms(&given.stream());
                return 2;
            }
        }
        // `#[target_feature(enable = "…")]` is an attribute, and no predicate.
        let is_an_attribute = ident == "target_feature" && is_in_parens;
        if in_macro && !is_an_attribute {
            self.handed(ident);
        }
        0
    }
}
