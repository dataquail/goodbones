//! The paths among the tokens of a macro (ADR 7, "Why #372 changes what an existing manifest finds"). A reader of
//! tokens has no grammar, so it takes only what can start at a crate, and leaves the rest to the limit of the body.
//!
//! Nothing here calls itself on what is nested: a body may nest deeper than a stack goes.

use std::collections::HashSet;

use proc_macro2::{Delimiter, Ident, Spacing, TokenStream, TokenTree};
use syn::ItemUse;

use crate::kernel::{LineTable, Position};
use crate::scope::{UseLeaf, use_leaves};
use crate::syntax::{arguments, holds_without_test, name_of, needs_test, never_holds};
use crate::words::{asks_test, attribute, definition, is_dollar, opens_under_test, selected_arms};

/// Macros whose tokens are code of whoever expands what they make.
const QUOTES: [&str; 4] = [
    "quote",
    "quote_spanned",
    "parse_quote",
    "parse_quote_spanned",
];

pub(crate) fn is_quote(name: &str) -> bool {
    QUOTES.contains(&name)
}

/// The words that a `::` after does not continue: `impl ::a::B`.
const KEYWORDS: [&str; 34] = [
    "as", "async", "await", "box", "break", "const", "continue", "dyn", "else", "enum", "extern",
    "fn", "for", "if", "impl", "in", "let", "loop", "macro", "match", "mod", "move", "mut", "pub",
    "ref", "return", "static", "struct", "trait", "type", "unsafe", "use", "where", "while",
];

/// What declares a type or a module by the name after it.
const DECLARES: [&str; 6] = ["struct", "enum", "union", "trait", "type", "mod"];

/// How deep the modules of a body and the segments of a `use` are followed. No code comes near, and
/// what is written to go further would cost the square of its length.
const MAX_DEPTH: usize = 64;

/// How many tokens are looked at for what stands after the `::<…>` in a path.
const MAX_GENERICS: usize = 256;

/// A path, or a leaf of a `use`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub path: Vec<String>,
    /// It is written from `::`.
    pub absolute: bool,
    pub position: Position,
    /// The module of the body that it stands in, among [`Paths::modules`].
    pub module: usize,
    /// What a `use` or an `extern crate` binds; `None` for a path of the code.
    pub leaf: Option<Leaf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Leaf {
    pub bound: Option<String>,
    pub glob: bool,
}

/// The names of the modules that a body opens around a token, the outermost first.
type Within = Vec<String>;

pub(crate) struct Paths {
    /// In the order written.
    pub found: Vec<Found>,
    /// The first is the body itself.
    pub modules: Vec<Within>,
    /// The names that the body binds to something other than the crate of that name.
    pub bound: HashSet<String>,
    open: Vec<Tokens>,
    /// How many tokens were looked at, each as often as it was.
    #[cfg(test)]
    looked_at: usize,
}

/// Tokens of one level that are still to be read.
struct Tokens {
    trees: Vec<TokenTree>,
    module: usize,
    /// They are what a macro expands to, where only `$crate` says which crate a path is of.
    expansion: bool,
}

/// The place in one level of tokens.
struct Level<'t> {
    tokens: &'t [TokenTree],
    at: usize,
    module: usize,
    expansion: bool,
    /// An attribute since the last item ended asks for test.
    gated: bool,
    /// The next braces are of an `else` after an `if #[cfg(not(test))]`.
    otherwise_test: bool,
}

impl<'t> Level<'t> {
    fn before(&self, by: usize) -> Option<&'t TokenTree> {
        self.at.checked_sub(by).and_then(|at| self.tokens.get(at))
    }

    fn from(&self, by: usize) -> &'t [TokenTree] {
        self.tokens.get(self.at + by..).unwrap_or_default()
    }
}

fn is_punct(token: Option<&TokenTree>, of: char) -> bool {
    matches!(token, Some(TokenTree::Punct(one)) if one.as_char() == of)
}

fn is_word(token: Option<&TokenTree>, of: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(one)) if one == of)
}

fn is_one_of(ident: &Ident, words: &[&str]) -> bool {
    words.iter().any(|one| ident == one)
}

fn starts_with_colons(tokens: &[TokenTree]) -> bool {
    matches!(tokens, [TokenTree::Punct(one), TokenTree::Punct(two), ..]
        if one.as_char() == ':' && one.spacing() == Spacing::Joint && two.as_char() == ':')
}

/// The segments that follow a first one, or the `::` before it.
struct Run {
    segments: Vec<String>,
    /// How many tokens they are, up to the first `<…>`: what is in that is read by itself.
    length: usize,
    /// It ends in what is no name, as `a::$x`, so where it leads is not known.
    is_open: bool,
}

fn run(tokens: &[TokenTree]) -> Run {
    let mut out = Run {
        segments: Vec::new(),
        length: 0,
        is_open: false,
    };
    let mut at = 0;
    let mut generics_at = None;
    while let rest = tokens.get(at..).unwrap_or_default()
        && starts_with_colons(rest)
        && generics_at.is_none_or(|start| at < start + MAX_GENERICS)
    {
        match rest.get(2) {
            Some(TokenTree::Ident(ident)) => {
                out.segments.push(name_of(ident));
                at += 3;
            }
            Some(TokenTree::Punct(one)) if one.as_char() == '<' => {
                generics_at.get_or_insert(at + 2);
                let Some(length) = generics(rest.get(2..).unwrap_or_default()) else {
                    break;
                };
                at += 2 + length;
            }
            _ => {
                out.is_open = true;
                at += 2;
                break;
            }
        }
    }
    out.length = generics_at.unwrap_or(at);
    out
}

/// How many tokens a `<…>` is.
fn generics(tokens: &[TokenTree]) -> Option<usize> {
    let mut depth = 0usize;
    let mut before = None;
    for (at, token) in tokens.iter().enumerate().take(MAX_GENERICS) {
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

/// The length of what may be a `use` tree, up to its `;`.
fn use_length(after: &[TokenTree]) -> Option<usize> {
    let is_of_a_tree = |token: &TokenTree| match token {
        TokenTree::Ident(ident) => ident != "use",
        TokenTree::Punct(one) => matches!(one.as_char(), ':' | '*' | '$'),
        TokenTree::Group(group) => group.delimiter() == Delimiter::Brace,
        TokenTree::Literal(_) => false,
    };
    let end = after.iter().position(|one| !is_of_a_tree(one))?;
    is_punct(after.get(end), ';').then_some(end)
}

/// Whether no path of a `use` tree is longer than what is followed.
fn is_shallow(tree: &[TokenTree]) -> bool {
    let mut open = vec![(tree.to_vec(), 0)];
    while let Some((tokens, above)) = open.pop() {
        let mut depth = above;
        for token in tokens {
            match token {
                TokenTree::Punct(one) if one.as_char() == ',' => depth = above,
                TokenTree::Ident(_) => depth += 1,
                TokenTree::Group(group) => {
                    open.push((group.stream().into_iter().collect(), depth + 1));
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
            if depth > MAX_DEPTH {
                return false;
            }
        }
    }
    true
}

impl Paths {
    fn new() -> Self {
        Self {
            found: Vec::new(),
            modules: vec![Vec::new()],
            bound: HashSet::new(),
            open: Vec::new(),
            #[cfg(test)]
            looked_at: 0,
        }
    }

    /// Those in the arguments of a macro.
    pub(crate) fn of_call(tokens: &TokenStream, lines: &LineTable) -> Self {
        let mut out = Self::new();
        out.push(tokens, 0, false);
        out.read(lines)
    }

    /// Those in the arms of a `cfg_select!`.
    pub(crate) fn of_select(arms: &TokenStream, lines: &LineTable) -> Self {
        let mut out = Self::new();
        out.select(arms, 0, false);
        out.read(lines)
    }

    /// Those that say `$crate`, in what the arms of a macro expand to.
    pub(crate) fn of_expansions(bodies: &[TokenStream], lines: &LineTable) -> Self {
        let mut out = Self::new();
        for body in bodies {
            out.push(body, 0, true);
        }
        out.read(lines)
    }

    fn push(&mut self, tokens: &TokenStream, module: usize, expansion: bool) {
        self.open.push(Tokens {
            trees: tokens.clone().into_iter().collect(),
            module,
            expansion,
        });
    }

    fn select(&mut self, arms: &TokenStream, module: usize, expansion: bool) {
        let arms: Vec<TokenTree> = arms.clone().into_iter().collect();
        for (tokens, test) in selected_arms(&arms, false) {
            if !test {
                self.open.push(Tokens {
                    trees: tokens,
                    module,
                    expansion,
                });
            }
        }
    }

    fn read(mut self, lines: &LineTable) -> Self {
        while let Some(one) = self.open.pop() {
            #[cfg(test)]
            {
                self.looked_at += one.trees.len();
            }
            let mut level = Level {
                tokens: &one.trees,
                at: 0,
                module: one.module,
                expansion: one.expansion,
                gated: false,
                otherwise_test: false,
            };
            while level.at < level.tokens.len() {
                self.step(&mut level, lines);
            }
        }
        self.found.sort_by_key(|one| one.position);
        self
    }

    /// Reads what begins at one token, and goes past it.
    fn step(&mut self, level: &mut Level<'_>, lines: &LineTable) {
        let Some(token) = level.before(0) else {
            return;
        };
        let after = level.from(1);
        if let Some((bodies, beyond)) = definition(token, after) {
            if !level.gated {
                for body in bodies {
                    self.push(&body, level.module, true);
                }
            }
            level.at = level.tokens.len() - beyond.len();
            level.gated = false;
            return;
        }
        if let Some((_, written, beyond)) = attribute(token, after) {
            level.gated |= asks_test(&written);
            if !level.gated {
                self.attribute(written, level);
            }
            level.at = level.tokens.len() - beyond.len();
            return;
        }
        if starts_with_colons(level.from(0)) {
            self.colons(level, lines);
            return;
        }
        match token {
            TokenTree::Ident(ident) => self.ident(ident, level, lines),
            TokenTree::Group(group) => {
                let is_brace = group.delimiter() == Delimiter::Brace;
                let is_under_test = level.gated || is_brace && level.otherwise_test;
                if !is_under_test {
                    self.push(&group.stream(), level.module, level.expansion);
                }
                if is_brace {
                    level.gated = false;
                    level.otherwise_test |= is_unless_test(level);
                    level.otherwise_test &= is_word(after.first(), "else");
                }
                level.at += 1;
            }
            TokenTree::Punct(one) => match (one.as_char(), after.first()) {
                (';', _) => {
                    level.gated = false;
                    level.at += 1;
                }
                // A lifetime.
                ('\'', Some(TokenTree::Ident(_))) => level.at += 2,
                ('$', Some(TokenTree::Ident(ident)))
                    if ident == "crate" && !level.before(1).is_some_and(is_dollar) =>
                {
                    level.at += 1;
                    self.path(ident, level, lines);
                }
                // What stands for something else, and all that is below it.
                ('$' | '#', Some(TokenTree::Ident(_))) => {
                    level.at += 2;
                    level.at += run(level.from(0)).length;
                }
                _ => level.at += 1,
            },
            TokenTree::Literal(_) => level.at += 1,
        }
    }

    /// The path of an attribute, what a `derive` lists and what a `cfg_attr` applies.
    fn attribute(&mut self, written: TokenStream, level: &Level<'_>) {
        let mut open = vec![written];
        while let Some(written) = open.pop() {
            let mut tokens: Vec<TokenTree> = written.into_iter().collect();
            if let [TokenTree::Ident(name), TokenTree::Group(held)] = tokens.as_slice() {
                if name == "derive" {
                    self.push(&held.stream(), level.module, level.expansion);
                    continue;
                }
                if name == "cfg_attr" {
                    let arguments = arguments(&held.stream());
                    if let Some((asked, applied)) = arguments.split_first()
                        && !needs_test(asked)
                        && !never_holds(asked)
                    {
                        open.extend(applied.iter().cloned());
                    }
                    continue;
                }
            }
            // Its arguments are tokens that it reads itself.
            let is_of_the_path = |one: &TokenTree| match one {
                TokenTree::Ident(_) => true,
                TokenTree::Punct(one) => matches!(one.as_char(), ':' | '$'),
                TokenTree::Group(_) | TokenTree::Literal(_) => false,
            };
            let end = tokens.iter().position(|one| !is_of_the_path(one));
            tokens.truncate(end.unwrap_or(tokens.len()));
            self.open.push(Tokens {
                trees: tokens,
                module: level.module,
                expansion: level.expansion,
            });
        }
    }

    /// A `::`, which starts a path unless it continues what stands before it.
    fn colons(&mut self, level: &mut Level<'_>, lines: &LineTable) {
        let continues = match level.before(1) {
            Some(TokenTree::Ident(ident)) => !is_one_of(ident, &KEYWORDS),
            Some(TokenTree::Punct(one)) => {
                let before = level.before(2);
                one.as_char() == '>' && !is_punct(before, '-') && !is_punct(before, '=')
            }
            // `$(…)::*` repeats with a `::` between.
            Some(TokenTree::Group(_)) => level.before(2).is_some_and(is_dollar),
            Some(TokenTree::Literal(_)) | None => false,
        };
        let run = run(level.from(0));
        if !continues
            && !run.is_open
            && !level.gated
            && !level.expansion
            && let Some(TokenTree::Ident(first)) = level.from(2).first()
        {
            self.found.push(Found {
                path: run.segments,
                absolute: true,
                position: lines.position(first.span().start()),
                module: level.module,
                leaf: None,
            });
        }
        level.at += run.length.max(2);
    }

    /// The path that starts at a name, the present token.
    fn path(&mut self, first: &Ident, level: &mut Level<'_>, lines: &LineTable) {
        let run = run(level.from(1));
        if !run.segments.is_empty() && !run.is_open && !level.gated {
            let mut path = vec![name_of(first)];
            path.extend(run.segments);
            self.found.push(Found {
                path,
                absolute: false,
                position: lines.position(first.span().start()),
                module: level.module,
                leaf: None,
            });
        }
        level.at += 1 + run.length;
    }

    fn ident(&mut self, ident: &Ident, level: &mut Level<'_>, lines: &LineTable) {
        let after = level.from(1);
        if ident == "use" {
            level.at += 1;
            if let Some(end) = use_length(after) {
                #[cfg(test)]
                {
                    self.looked_at += end;
                }
                self.use_tree(after.get(..end).unwrap_or_default(), level, lines);
            }
            return;
        }
        if ident == "extern" && is_word(after.first(), "crate") {
            self.extern_crate(level, lines);
            return;
        }
        if is_one_of(ident, &DECLARES)
            && let Some(TokenTree::Ident(name)) = after.first()
        {
            if !level.expansion {
                self.bound.insert(name_of(name));
            }
            level.at += 2;
            if ident == "mod"
                && let Some(TokenTree::Group(body)) = after.get(1)
                && body.delimiter() == Delimiter::Brace
            {
                self.module(&name_of(name), &body.stream(), level);
                level.at += 1;
                level.gated = false;
            }
            return;
        }
        if let [TokenTree::Punct(one), TokenTree::Group(arguments), ..] = after
            && one.as_char() == '!'
        {
            let name = name_of(ident);
            if name == "cfg_select" {
                if !level.gated {
                    self.select(&arguments.stream(), level.module, level.expansion);
                }
                level.gated &= arguments.delimiter() != Delimiter::Brace;
                level.at += 3;
                return;
            }
            if is_quote(&name) || name == "stringify" {
                level.at += 3;
                return;
            }
        }
        if ident == "pub"
            && let Some(TokenTree::Group(of)) = after.first()
            && of.delimiter() == Delimiter::Parenthesis
            && is_word(of.stream().into_iter().next().as_ref(), "in")
        {
            level.at += 2;
            return;
        }
        let is_field = is_punct(level.before(1), '.') && !is_punct(level.before(2), '.');
        if is_one_of(ident, &KEYWORDS) {
            level.at += 1;
        } else if is_field || level.expansion {
            level.at += 1 + run(after).length;
        } else {
            self.path(ident, level, lines);
        }
    }

    fn module(&mut self, name: &str, body: &TokenStream, level: &Level<'_>) {
        let tokens: Vec<TokenTree> = body.clone().into_iter().collect();
        let mut within = self.modules.get(level.module).cloned().unwrap_or_default();
        if level.gated || opens_under_test(&tokens) || within.len() >= MAX_DEPTH {
            return;
        }
        within.push(name.to_owned());
        self.modules.push(within);
        self.open.push(Tokens {
            trees: tokens,
            module: self.modules.len() - 1,
            expansion: level.expansion,
        });
    }

    /// The tokens after a `use`, when they are a tree. The rest of the level is read on otherwise.
    fn use_tree(&mut self, tree: &[TokenTree], level: &mut Level<'_>, lines: &LineTable) {
        let of_this_crate =
            matches!(tree, [one, TokenTree::Ident(two), ..] if is_dollar(one) && two == "crate");
        if level.expansion && !of_this_crate || !is_shallow(tree) {
            return;
        }
        let word = Ident::new("use", proc_macro2::Span::call_site());
        let end = proc_macro2::Punct::new(';', Spacing::Alone);
        let item: TokenStream = std::iter::once(TokenTree::Ident(word))
            .chain(tree.iter().skip(usize::from(of_this_crate)).cloned())
            .chain(std::iter::once(TokenTree::Punct(end)))
            .collect();
        let Ok(item) = syn::parse2::<ItemUse>(item) else {
            return;
        };
        level.at += tree.len();
        if level.gated {
            return;
        }
        let mut leaves = Vec::new();
        use_leaves(&item.tree, &[], lines, &mut leaves);
        for leaf in leaves {
            self.leaf(leaf, item.leading_colon.is_some(), level);
        }
    }

    fn extern_crate(&mut self, level: &mut Level<'_>, lines: &LineTable) {
        let after = level.from(2);
        level.at += 2;
        let (Some(TokenTree::Ident(name)), false) = (after.first(), level.expansion) else {
            return;
        };
        let bound = match after {
            [_, TokenTree::Ident(word), TokenTree::Ident(alias), ..] if word == "as" => alias,
            _ => name,
        };
        level.at += 1;
        if level.gated || name == "self" {
            return;
        }
        let leaf = UseLeaf {
            path: vec![name_of(name)],
            bound: (bound != "_").then(|| name_of(bound)),
            glob: false,
            position: lines.position(name.span().start()),
        };
        self.leaf(leaf, true, level);
    }

    fn leaf(&mut self, leaf: UseLeaf, absolute: bool, level: &Level<'_>) {
        if leaf.path.is_empty() {
            return;
        }
        // `use a;` binds the crate itself, and hides nothing.
        if let Some(bound) = &leaf.bound
            && leaf.path != std::slice::from_ref(bound)
            && !level.expansion
        {
            self.bound.insert(bound.clone());
        }
        self.found.push(Found {
            path: leaf.path,
            absolute,
            position: leaf.position,
            module: level.module,
            leaf: Some(Leaf {
                bound: leaf.bound,
                glob: leaf.glob,
            }),
        });
    }
}

/// Whether the braces at the present token follow a `#[cfg(not(test))]`, as those of a `cfg_if!` do.
fn is_unless_test(level: &Level<'_>) -> bool {
    let Some(TokenTree::Group(attribute)) = level.before(1) else {
        return false;
    };
    if !is_punct(level.before(2), '#') {
        return false;
    }
    let mut written = attribute.stream().into_iter();
    match (written.next(), written.next()) {
        (Some(TokenTree::Ident(name)), Some(TokenTree::Group(asked))) => {
            name == "cfg" && holds_without_test(&asked.stream())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(text: &str) -> Paths {
        Paths::of_call(&text.parse().unwrap(), &LineTable::new(text))
    }

    /// Counted, not timed: each token is looked at as often however many there are.
    #[test]
    fn the_paths_among_tokens_cost_what_the_tokens_do() {
        for one in [
            "a::b ",
            "a::b::<c::D>::e, ",
            "use a::b; ",
            "use a b ",
            "use use a, ",
            "mod a { a::b } ",
            "#[a::b] #[derive(a::C)] ",
            "cfg_select! { unix => { a::b } } ",
            "macro_rules! m { () => { $crate::a } } ",
        ] {
            let work = |count: usize| paths(&one.repeat(count)).looked_at;
            assert_eq!(work(1000), 100 * work(10), "{one}");
        }
    }

    /// In a thread of a small stack: whatever is nested is not recursed into. What the parser does with
    /// such a file is its own affair, so the tokens are given.
    #[test]
    fn no_nesting_is_too_deep_or_too_slow() {
        const DEEP: usize = 20_000;
        let nested =
            |open: &str, close: &str| format!("{}a::b{}", open.repeat(DEEP), close.repeat(DEEP));
        for text in [
            nested("(", ")"),
            nested("mod m { self::a ", "}"),
            nested("macro_rules! m { () => {", "} }"),
            nested("#[derive(", ")]"),
            nested("#[cfg_attr(unix, ", ")]"),
            nested("cfg_select! { unix => {", "} }"),
            nested("a::<", ">"),
            nested("a::<", ""),
            nested("use a::{", "};"),
            format!("use {};", "a::".repeat(DEEP) + "b"),
            format!("{}b", "a::<b>::".repeat(DEEP)),
            format!("{};", "use a ".repeat(DEEP)),
        ] {
            let lines = LineTable::new(&text);
            let read = std::thread::Builder::new()
                .stack_size(256 * 1024)
                .spawn(move || {
                    let tokens: TokenStream = text.parse().unwrap();
                    Paths::of_call(&tokens, &lines).looked_at / text.len()
                });
            assert!(read.unwrap().join().unwrap() < 4);
        }
    }
}
