//! The paths and the calls among the tokens of a macro (ADR 7, "Why #372 changes what an existing manifest finds"). A
//! reader of tokens has no grammar, so it takes only the paths that can start at a crate or at a name that a `use`
//! binds, and leaves the rest to the limit of the body. Which name is a call is told in `calls`.
//!
//! Nothing here calls itself on what is nested: a body may nest deeper than a stack goes.

use std::rc::Rc;

use goodbones_core::kernel::facts::SiteKind;
use proc_macro2::{Delimiter, Group, Ident, TokenStream, TokenTree};

use crate::calls::{Called, Role, kind_of_call, roles};
use crate::extent::{
    Fragments, after_repetition, extent, fragments, generics, is_one_of, is_punct, is_word,
    opened_within, opening, parameter, starts_with,
};
use crate::groups::{GroupId, Groups};
use crate::kernel::{LineTable, Position};
use crate::scope::{Reach, UseBinding};
use crate::syntax::{arguments, holds_without_test, name_of, needs_test, never_holds};
use crate::words::{
    Expansion, asks_test, attribute, definition, is_dollar, opens_under_test, selected_arms,
};

/// Macros whose tokens are code of whoever expands what they make, or text. They go by the last segment of the
/// path they are called by.
const QUOTES: [&str; 5] = [
    "quote",
    "quote_spanned",
    "parse_quote",
    "parse_quote_spanned",
    STRINGIFY,
];

/// The one of [`QUOTES`] whose tokens become text.
pub(crate) const STRINGIFY: &str = "stringify";

pub(crate) fn is_quote(name: &str) -> bool {
    QUOTES.contains(&name)
}

/// The words that a `::` after does not continue: `impl ::a::B`.
const KEYWORDS: [&str; 38] = [
    "as", "async", "await", "become", "box", "break", "const", "continue", "dyn", "else", "enum",
    "extern", "fn", "for", "if", "impl", "in", "let", "loop", "macro", "match", "mod", "move",
    "mut", "pub", "ref", "return", "static", "struct", "trait", "try", "type", "unsafe", "use",
    "where", "while", "yield", "do",
];

/// What declares a type or a module by the name after it.
const DECLARES: [&str; 6] = ["struct", "enum", "union", "trait", "type", "mod"];

/// How deep the modules of a body and the segments of a `use` are followed. No code comes near, and
/// what is written to go further would cost the square of its length.
const MAX_DEPTH: usize = 64;

/// Of how many `$x` around it an arm in another arm knows what they stand for.
const MAX_FRAGMENTS: usize = 64;

/// How many tokens are looked at for what stands after the `::<…>` in a path.
const MAX_GENERICS: usize = 256;

/// A path, or a leaf of a `use`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub path: Vec<String>,
    /// It is written from `::`.
    pub absolute: bool,
    /// More of it follows that is not written out, as in `a::$x`.
    pub open: bool,
    /// It is the name after an `extern crate`.
    pub is_declared: bool,
    pub position: Position,
    /// The group of the body that it stands in, among [`Paths::groups`].
    pub group: GroupId,
    /// What a `use` or an `extern crate` binds; `None` for a path of the code.
    pub leaf: Option<Leaf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Leaf {
    pub bound: Option<String>,
    pub glob: bool,
}

pub(crate) struct Paths {
    /// In the order written.
    pub found: Vec<Found>,
    /// What the body binds, and where.
    pub groups: Groups,
    /// Those in no arm of a `macro_rules!`, in the order written.
    pub calls: Vec<Called>,
    open: Vec<Tokens>,
    /// What is under test: only its calls are read.
    tests: Vec<Tokens>,
    /// All of it is under test, so no attribute is asked for that.
    in_test: bool,
    /// How many tokens were looked at, each as often as it was.
    #[cfg(test)]
    looked_at: usize,
}

/// Tokens of one level that are still to be read.
struct Tokens {
    trees: Vec<TokenTree>,
    place: Place,
    /// What each stands in, where that is known.
    roles: Option<Vec<Role>>,
}

/// Where the tokens of a level stand.
#[derive(Clone, Default)]
struct Place {
    group: GroupId,
    /// They are what a macro expands to, where only `$crate` says which crate a path is of.
    expansion: bool,
    /// What each `$x` in that stands for.
    fragments: Rc<Fragments>,
    role: Role,
}

impl Place {
    /// That of what an arm expands to. An arm in another may write the `$x` of both.
    fn of_arm(&self, pattern: &TokenStream) -> Self {
        let mut own = fragments(pattern);
        let fragments = if own.is_empty() {
            Rc::clone(&self.fragments)
        } else {
            if self.fragments.len() <= MAX_FRAGMENTS {
                for (name, kind) in self.fragments.iter() {
                    own.entry(name.clone()).or_insert(*kind);
                }
            }
            Rc::new(own)
        };
        Self {
            group: self.group,
            expansion: true,
            fragments,
            role: Role::Code,
        }
    }
}

/// The place in one level of tokens.
struct Level<'t> {
    tokens: &'t [TokenTree],
    at: usize,
    /// Up to where the calls are read, or what is there has none.
    called: usize,
    /// What each token stands in.
    roles: Vec<Role>,
    place: Place,
    /// The next braces are of an `else` after an `if #[cfg(not(test))]`.
    otherwise_test: bool,
    /// Where what a `#[cfg(…)]` is on begins.
    gated_at: Option<usize>,
}

impl<'t> Level<'t> {
    fn before(&self, by: usize) -> Option<&'t TokenTree> {
        self.at.checked_sub(by).and_then(|at| self.tokens.get(at))
    }

    fn from(&self, by: usize) -> &'t [TokenTree] {
        self.tokens.get(self.at + by..).unwrap_or_default()
    }

    fn role(&self, at: usize) -> Role {
        self.roles.get(at).copied().unwrap_or_default()
    }

    /// Whether the item whose keyword is the present token, after its `pub`, is under a `cfg`.
    fn is_gated(&self) -> bool {
        self.gated_at.is_some_and(|start| {
            let visibility = self.tokens.get(start..self.at).unwrap_or_default();
            match visibility {
                [] => true,
                [word] | [word, TokenTree::Group(_)] => is_word(Some(word), "pub"),
                _ => false,
            }
        })
    }
}

/// What stands after the last name of a path.
enum End<'t> {
    Whole,
    /// `a::{…}`
    Tree(&'t Group),
    /// `a::*`
    Glob(&'t TokenTree),
    /// `a::$x`, and what else is no name.
    Open,
}

/// The segments that follow a first one, or the `::` before it.
struct Run<'t> {
    segments: Vec<String>,
    /// How many tokens they are, up to the first `<…>`: what is in that is read by itself.
    length: usize,
    end: End<'t>,
    has_generics: bool,
}

fn run(tokens: &[TokenTree]) -> Run<'_> {
    let mut out = Run {
        segments: Vec::new(),
        length: 0,
        end: End::Whole,
        has_generics: false,
    };
    let mut at = 0;
    let mut generics_at = None;
    while let rest = tokens.get(at..).unwrap_or_default()
        && starts_with(rest, ':', ':')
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
            other => {
                out.end = match other {
                    Some(TokenTree::Group(tree))
                        if tree.delimiter() == Delimiter::Brace && generics_at.is_none() =>
                    {
                        End::Tree(tree)
                    }
                    Some(star) if is_punct(other, '*') && generics_at.is_none() => End::Glob(star),
                    _ => End::Open,
                };
                at += 2;
                break;
            }
        }
    }
    out.has_generics = generics_at.is_some();
    out.length = generics_at.unwrap_or(at);
    out
}

/// How many tokens after a `use` may be its tree: up to a `;`, or all where a macro is to add that.
fn use_length(after: &[TokenTree]) -> Option<usize> {
    let mut before = None;
    for (at, token) in after.iter().enumerate() {
        let is_of_a_tree = match token {
            TokenTree::Ident(ident) => ident != "use",
            TokenTree::Punct(one) if one.as_char() == ';' => return Some(at),
            TokenTree::Punct(one) => matches!(one.as_char(), ':' | '*' | '$' | '+' | '?'),
            TokenTree::Group(group) => {
                group.delimiter() == Delimiter::Brace || is_punct(before, '$')
            }
            TokenTree::Literal(_) => false,
        };
        if !is_of_a_tree {
            return None;
        }
        before = Some(token);
    }
    Some(after.len())
}

/// Tokens of a `use` tree with what stands before them.
struct Branch {
    trees: Vec<TokenTree>,
    prefix: Vec<String>,
    absolute: bool,
    /// The crate it starts at is that of this file, or one that this file names.
    known: bool,
}

fn from_comma(tokens: &[TokenTree]) -> &[TokenTree] {
    let comma = tokens.iter().position(|one| is_punct(Some(one), ','));
    comma.and_then(|at| tokens.get(at..)).unwrap_or_default()
}

/// How many tokens an item is whose braces open with a `#![cfg(test)]`. That is on all of it.
fn under_test_within(tokens: &[TokenTree]) -> Option<usize> {
    let (length, body) = opened_within(tokens)?;
    opens_under_test(&body).then_some(length)
}

impl Paths {
    fn new() -> Self {
        Self {
            found: Vec::new(),
            groups: Groups::new(),
            calls: Vec::new(),
            open: Vec::new(),
            tests: Vec::new(),
            in_test: false,
            #[cfg(test)]
            looked_at: 0,
        }
    }

    /// Those in the arguments of a macro.
    pub(crate) fn of_call(tokens: &TokenStream, lines: &LineTable) -> Self {
        let mut out = Self::new();
        out.push(tokens, &Place::default());
        out.read(lines)
    }

    /// Those in the arguments of a `matches!`.
    pub(crate) fn of_matches(tokens: &TokenStream, lines: &LineTable) -> Self {
        let mut out = Self::new();
        let place = Place {
            role: Role::Matches,
            ..Place::default()
        };
        out.push(tokens, &place);
        out.read(lines)
    }

    /// Those in the arms of a `cfg_select!`.
    pub(crate) fn of_select(arms: &TokenStream, lines: &LineTable) -> Self {
        let mut out = Self::new();
        out.select(arms, &Place::default());
        out.read(lines)
    }

    /// Those that say `$crate`, in what the arms of a macro expand to.
    pub(crate) fn of_expansions(arms: &[Expansion], lines: &LineTable) -> Self {
        let mut out = Self::new();
        for arm in arms {
            out.push(&arm.body, &Place::default().of_arm(&arm.pattern));
        }
        out.read(lines)
    }

    fn push(&mut self, tokens: &TokenStream, place: &Place) {
        self.open.push(Tokens {
            trees: tokens.clone().into_iter().collect(),
            place: place.clone(),
            roles: None,
        });
    }

    /// That of what is in a group at this place.
    fn within(&mut self, place: &Place, role: Role) -> Place {
        Place {
            group: self.groups.open(place.group),
            role,
            ..place.clone()
        }
    }

    fn select(&mut self, arms: &TokenStream, place: &Place) {
        let arms: Vec<TokenTree> = arms.clone().into_iter().collect();
        for (tokens, test) in selected_arms(&arms, false) {
            if test && !self.in_test {
                self.under_test(tokens, place, Role::Code, None);
            } else {
                let place = self.within(place, Role::Code);
                self.open.push(Tokens {
                    trees: tokens,
                    place,
                    roles: None,
                });
            }
        }
    }

    /// What is under test, for another reader: what it binds is bound for no path. In the arm of a macro no call is
    /// read.
    fn under_test(
        &mut self,
        trees: Vec<TokenTree>,
        place: &Place,
        role: Role,
        roles: Option<Vec<Role>>,
    ) {
        if !place.expansion {
            self.tests.push(Tokens {
                trees,
                place: Place {
                    role,
                    ..Place::default()
                },
                roles,
            });
        }
    }

    fn read(mut self, lines: &LineTable) -> Self {
        self.walk(lines);
        if !self.tests.is_empty() {
            let mut tests = Self::new();
            tests.in_test = true;
            tests.open = std::mem::take(&mut self.tests);
            tests.walk(lines);
            self.calls.append(&mut tests.calls);
            #[cfg(test)]
            {
                self.looked_at += tests.looked_at;
            }
        }
        self.calls
            .sort_by_cached_key(|one| lines.position(one.name.span().start()));
        self.found.sort_by_key(|one| one.position);
        for one in &self.found {
            if one.leaf.as_ref().is_some_and(|leaf| leaf.glob) {
                self.groups.add_glob(one.group);
            }
        }
        self.groups.settle();
        self
    }

    fn walk(&mut self, lines: &LineTable) {
        while let Some(one) = self.open.pop() {
            #[cfg(test)]
            {
                self.looked_at += one.trees.len();
            }
            let mut level = Level {
                tokens: &one.trees,
                at: 0,
                called: 0,
                roles: if one.place.expansion {
                    Vec::new()
                } else {
                    one.roles
                        .unwrap_or_else(|| roles(&one.trees, one.place.role))
                },
                place: one.place,
                otherwise_test: false,
                gated_at: None,
            };
            while level.at < level.tokens.len() {
                self.step(&mut level, lines);
                self.called(&mut level);
            }
        }
    }

    /// The calls among the tokens that a step went past.
    fn called(&mut self, level: &mut Level<'_>) {
        let passed = level.called..level.at;
        level.called = level.at;
        if level.place.expansion {
            return;
        }
        for at in passed {
            if let Some(kind) = kind_of_call(level.tokens, &level.roles, at)
                && let Some(TokenTree::Ident(name)) = level.tokens.get(at)
            {
                self.calls.push(Called {
                    name: name.clone(),
                    kind,
                    test: self.in_test,
                });
            }
        }
    }

    /// Reads what begins at one token, and goes past it.
    fn step(&mut self, level: &mut Level<'_>, lines: &LineTable) {
        let Some(token) = level.before(0) else {
            return;
        };
        let after = level.from(1);
        if let Some((arms, beyond)) = definition(token, after) {
            for arm in arms {
                self.push(&arm.body, &level.place.of_arm(&arm.pattern));
            }
            level.at = level.tokens.len() - beyond.len();
            level.called = level.at;
            return;
        }
        if attribute(token, after).is_some() {
            self.attributes(level);
            return;
        }
        if starts_with(level.from(0), ':', ':') {
            self.colons(level, lines);
            return;
        }
        match token {
            TokenTree::Ident(ident) => self.ident(ident, level, lines),
            TokenTree::Group(group) => {
                let is_brace = group.delimiter() == Delimiter::Brace;
                let role = level.role(level.at);
                if is_brace && level.otherwise_test && !self.in_test {
                    let held = group.stream().into_iter().collect();
                    self.under_test(held, &level.place, role, None);
                } else {
                    let place = self.within(&level.place, role);
                    self.push(&group.stream(), &place);
                }
                if is_brace {
                    level.otherwise_test |= is_unless_test(level);
                    level.otherwise_test &= is_word(after.first(), "else");
                }
                level.at += 1;
            }
            TokenTree::Punct(one) => match (one.as_char(), after.first()) {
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

    /// All the attributes that begin here. Under a `#[cfg(test)]` none is read, and neither is what they are on.
    fn attributes(&mut self, level: &mut Level<'_>) {
        // `if #[cfg(test)] { … } else { … }`, as a `cfg_if!` takes it.
        let is_condition = is_word(level.before(1), "if");
        let before = level.tokens.get(..level.at).unwrap_or_default();
        let mut all = Vec::new();
        let mut is_test = false;
        while let Some(token) = level.before(0)
            && let Some((kind, written, beyond)) = attribute(token, level.from(1))
        {
            let asks = asks_test(&written);
            if asks && kind == SiteKind::Inner && !self.in_test {
                self.rest_under_test(level, level.tokens.len());
                return;
            }
            is_test |= asks;
            all.push(written);
            level.at = level.tokens.len() - beyond.len();
            level.called = level.at;
        }
        if !self.in_test && (is_test || under_test_within(level.from(0)).is_some()) {
            let length = if is_condition {
                level.from(0).len().min(1)
            } else {
                parameter(before, level.from(0))
                    .unwrap_or_else(|| extent(level.from(0), &level.place.fragments))
            };
            self.rest_under_test(level, level.at + length);
            level.otherwise_test &= is_word(level.before(0), "else");
            return;
        }
        let is_cfg = |one: &TokenStream| is_word(one.clone().into_iter().next().as_ref(), "cfg");
        level.gated_at = all.iter().any(is_cfg).then_some(level.at);
        for written in all {
            self.attribute(written, level);
        }
    }

    /// Goes on at `end`, past what is under test.
    fn rest_under_test(&mut self, level: &mut Level<'_>, end: usize) {
        let held = level.tokens.get(level.at..end).unwrap_or_default();
        // They are known by what is around it, as the `|` before a parameter.
        let roles = level.roles.get(level.at..end).unwrap_or_default();
        let (held, roles) = (held.to_vec(), roles.to_vec());
        self.under_test(held, &level.place, level.place.role, Some(roles));
        level.at = end;
        level.called = end;
    }

    /// The path of an attribute, what a `derive` lists and what a `cfg_attr` applies.
    fn attribute(&mut self, written: TokenStream, level: &Level<'_>) {
        let mut open = vec![written];
        while let Some(written) = open.pop() {
            let mut tokens: Vec<TokenTree> = written.into_iter().collect();
            if let [TokenTree::Ident(name), TokenTree::Group(held)] = tokens.as_slice() {
                if name == "derive" {
                    self.push(&held.stream(), &level.place);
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
                place: level.place.clone(),
                roles: None,
            });
        }
    }

    /// A `::`, which starts a path unless it continues what stands before it.
    fn colons(&mut self, level: &mut Level<'_>, lines: &LineTable) {
        let mut run = run(level.from(0));
        if continues(level) || level.place.expansion {
            level.at += run.length.max(2);
            return;
        }
        let first = level.from(2).first().map(TokenTree::span);
        if let Some(first) = first {
            let position = lines.position(first.start());
            self.qualified(None, &mut run, position, level);
        }
        let start = Branch {
            trees: Vec::new(),
            prefix: Vec::new(),
            absolute: true,
            known: true,
        };
        if let Some(first) = first {
            self.follow(start, run, lines.position(first.start()), level, lines);
        } else {
            level.at += 2;
        }
    }

    /// The path that starts at a name, the present token.
    fn path(&mut self, first: &Ident, level: &mut Level<'_>, lines: &LineTable) {
        let position = lines.position(first.span().start());
        let mut run = run(level.from(1));
        self.qualified(Some(first), &mut run, position, level);
        level.at += 1;
        let start = Branch {
            trees: Vec::new(),
            prefix: vec![name_of(first)],
            absolute: false,
            known: true,
        };
        self.follow(start, run, position, level, lines);
    }

    /// Adds what stands after the `>` to the path in a `<T as a::B>::c` or an `<a::T>::c`. The latter names the
    /// type as well.
    fn qualified(
        &mut self,
        first: Option<&Ident>,
        run: &mut Run<'_>,
        position: Position,
        level: &Level<'_>,
    ) {
        if !matches!(run.end, End::Whole) || !is_qualified(level) {
            return;
        }
        let length = run.length + usize::from(first.is_some());
        let beyond = of_the_trait(level, length);
        let mut path: Vec<String> = first.map(name_of).into_iter().collect();
        path.extend(run.segments.iter().cloned());
        if !beyond.is_empty() && path.len() > 1 && is_punct(level.before(1), '<') {
            self.found.push(Found {
                path,
                absolute: first.is_none(),
                open: false,
                is_declared: false,
                position,
                group: level.place.group,
                leaf: None,
            });
        }
        run.segments.extend(beyond);
    }

    /// A path from its start, over the tokens that go on with it.
    fn follow(
        &mut self,
        start: Branch,
        run: Run<'_>,
        position: Position,
        level: &mut Level<'_>,
        lines: &LineTable,
    ) {
        let is_one_name = run.segments.is_empty() && !start.absolute;
        let mut path = start.prefix;
        path.extend(run.segments);
        level.at += run.length;
        let group = level.place.group;
        let absolute = start.absolute;
        let mut push = |path: Vec<String>, open, position, leaf| {
            if !path.is_empty() {
                self.found.push(Found {
                    path,
                    absolute,
                    open,
                    is_declared: false,
                    position,
                    group,
                    leaf,
                });
            }
        };
        match run.end {
            End::Whole => {
                if !run.has_generics {
                    let path = path.clone();
                    if !is_one_name {
                        push(path.clone(), false, position, None);
                    }
                    self.handed(&path, level);
                } else if !is_one_name {
                    push(path, false, position, None);
                }
            }
            End::Open => push(path, true, position, None),
            End::Glob(star) => {
                level.at += 1;
                let leaf = Leaf {
                    bound: None,
                    glob: true,
                };
                push(path, false, lines.position(star.span().start()), Some(leaf));
            }
            End::Tree(tree) => {
                let branch = Branch {
                    trees: tree.stream().into_iter().collect(),
                    prefix: path.clone(),
                    absolute,
                    known: true,
                };
                // One that is no tree is code, which is read on.
                if let Some(found) = self.leaves(branch, level, lines) {
                    level.at += 1;
                    self.found.extend(found.into_iter().map(|mut one| {
                        if let Some(leaf) = &mut one.leaf {
                            leaf.bound = None;
                        }
                        one
                    }));
                } else if !path.is_empty() {
                    self.found.push(Found {
                        path,
                        absolute,
                        open: true,
                        is_declared: false,
                        position,
                        group,
                        leaf: None,
                    });
                }
            }
        }
    }

    /// The arguments of a macro of this name, where they stand next and are read otherwise than as code.
    fn handed(&mut self, path: &[String], level: &mut Level<'_>) {
        let [bang, TokenTree::Group(arguments), ..] = level.from(0) else {
            return;
        };
        let (true, Some(name)) = (is_punct(Some(bang), '!'), path.last()) else {
            return;
        };
        let is_of_std =
            path.len() == 1 || matches!(path, [one, ..] if one == "std" || one == "core");
        if is_quote(name) {
            level.at += 2;
        } else if name == "cfg_select" && is_of_std {
            self.select(&arguments.stream(), &level.place);
            level.at += 2;
        }
    }

    fn ident(&mut self, ident: &Ident, level: &mut Level<'_>, lines: &LineTable) {
        let after = level.from(1);
        if ident == "use" {
            self.use_tree(level, lines);
            return;
        }
        if ident == "extern" && is_word(after.first(), "crate") {
            self.extern_crate(level, lines);
            return;
        }
        if !self.in_test
            && starts_an_item(ident, level)
            && let Some(length) = under_test_within(level.from(0))
        {
            self.rest_under_test(level, level.at + length);
            return;
        }
        if !level.place.expansion {
            let named = usize::from(!is_word(level.before(0), "impl"));
            if is_word(level.before(0), "fn") || named == 0 || is_one_of(ident, &DECLARES) {
                self.groups
                    .add_parameters(level.place.group, level.from(1 + named));
            }
        }
        if is_one_of(ident, &DECLARES)
            && let Some(TokenTree::Ident(name)) = after.first()
            && !starts_with(level.from(2), ':', ':')
        {
            if !level.place.expansion {
                self.groups.declare(level.place.group, name_of(name));
            }
            level.at += 2;
            if ident == "mod"
                && let Some(TokenTree::Group(body)) = after.get(1)
                && body.delimiter() == Delimiter::Brace
            {
                self.module(&name_of(name), &body.stream(), level);
                level.at += 1;
            }
            return;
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
        } else if is_field || level.place.expansion {
            let run = run(after);
            level.at += 1 + run.length;
            let mut path = vec![name_of(ident)];
            path.extend(run.segments);
            if !run.has_generics && matches!(run.end, End::Whole) {
                self.handed(&path, level);
            }
        } else {
            self.path(ident, level, lines);
        }
    }

    fn module(&mut self, name: &str, body: &TokenStream, level: &Level<'_>) {
        let tokens: Vec<TokenTree> = body.clone().into_iter().collect();
        let mut within = self.groups.within(level.place.group).to_vec();
        if within.len() >= MAX_DEPTH {
            return;
        }
        if opens_under_test(&tokens) && !self.in_test {
            self.under_test(tokens, &level.place, Role::Code, None);
            return;
        }
        within.push(name.to_owned());
        let group = self.groups.open_module(within);
        self.open.push(Tokens {
            trees: tokens,
            place: Place {
                group,
                role: Role::Code,
                ..level.place.clone()
            },
            roles: None,
        });
    }

    /// The tokens after a `use`, when they are a tree. The rest of the level is read on otherwise.
    fn use_tree(&mut self, level: &mut Level<'_>, lines: &LineTable) {
        let is_gated = level.is_gated();
        level.at += 1;
        let Some(length) = use_length(level.from(0)) else {
            return;
        };
        let branch = Branch {
            trees: level.from(0).get(..length).unwrap_or_default().to_vec(),
            prefix: Vec::new(),
            absolute: false,
            known: !level.place.expansion,
        };
        if let Some(found) = self.leaves(branch, level, lines) {
            level.at += length;
            for one in found {
                self.leaf(one, level, is_gated);
            }
        }
    }

    /// The leaves of a `use` tree; `None` where the tokens are none.
    #[cfg_attr(
        not(test),
        expect(clippy::unused_self, reason = "the tests count what is looked at")
    )]
    fn leaves(
        &mut self,
        whole: Branch,
        level: &Level<'_>,
        lines: &LineTable,
    ) -> Option<Vec<Found>> {
        let mut found = Vec::new();
        let mut open = vec![whole];
        while let Some(branch) = open.pop() {
            #[cfg(test)]
            {
                self.looked_at += branch.trees.len();
            }
            let mut rest = branch.trees.as_slice();
            while !rest.is_empty() {
                rest = if is_punct(rest.first(), ',') {
                    rest.get(1..).unwrap_or_default()
                } else {
                    let mut element = Element {
                        path: branch.prefix.clone(),
                        absolute: branch.absolute,
                        known: branch.known,
                        level,
                        lines,
                    };
                    element.read(rest, &mut found, &mut open)?
                };
            }
        }
        Some(found)
    }

    fn extern_crate(&mut self, level: &mut Level<'_>, lines: &LineTable) {
        let after = level.from(2);
        let is_gated = level.is_gated();
        level.at += 2;
        let (Some(TokenTree::Ident(name)), false) = (after.first(), level.place.expansion) else {
            return;
        };
        let bound = match after {
            [_, TokenTree::Ident(word), TokenTree::Ident(alias), ..] if word == "as" => alias,
            _ => name,
        };
        level.at += 1;
        let bound = (bound != "_").then(|| name_of(bound));
        if name == "self" {
            if let Some(bound) = bound.filter(|one| one != "self") {
                let own = UseBinding {
                    path: vec!["crate".to_owned()],
                    reach: Reach::Everywhere,
                    gated: is_gated,
                    absolute: false,
                };
                self.groups.bind(level.place.group, &bound, own);
            }
            return;
        }
        let one = Found {
            path: vec![name_of(name)],
            absolute: true,
            open: false,
            is_declared: true,
            position: lines.position(name.span().start()),
            group: level.place.group,
            leaf: Some(Leaf { bound, glob: false }),
        };
        self.leaf(one, level, is_gated);
    }

    fn leaf(&mut self, one: Found, level: &Level<'_>, is_gated: bool) {
        if let Some(bound) = one.leaf.as_ref().and_then(|leaf| leaf.bound.as_ref())
            && !level.place.expansion
        {
            let to = UseBinding {
                path: one.path.clone(),
                reach: Reach::Everywhere,
                gated: is_gated,
                absolute: one.absolute,
            };
            self.groups.bind(one.group, bound, to);
        }
        self.found.push(one);
    }
}

/// One element of a `use` tree, as far as it is read.
struct Element<'l> {
    path: Vec<String>,
    absolute: bool,
    known: bool,
    level: &'l Level<'l>,
    lines: &'l LineTable,
}

impl Element<'_> {
    /// What stands after the element, up to the next; `None` where the tokens are no tree.
    fn read<'t>(
        &mut self,
        tokens: &'t [TokenTree],
        found: &mut Vec<Found>,
        open: &mut Vec<Branch>,
    ) -> Option<&'t [TokenTree]> {
        let mut rest = tokens;
        if self.path.is_empty() && starts_with(rest, ':', ':') {
            self.absolute = true;
            rest = rest.get(2..).unwrap_or_default();
        }
        let ended = |rest: &'t [TokenTree]| {
            (rest.is_empty() || is_punct(rest.first(), ',')).then_some(rest)
        };
        loop {
            match rest {
                [one, TokenTree::Ident(word), beyond @ ..]
                    if is_dollar(one) && word == "crate" && self.path.is_empty() =>
                {
                    self.path.push("crate".to_owned());
                    self.known = true;
                    rest = beyond;
                    if starts_with(rest, ':', ':') {
                        rest = rest.get(2..).unwrap_or_default();
                        continue;
                    }
                    let end = match rest {
                        [TokenTree::Ident(word), alias @ ..] if word == "as" => from_comma(alias),
                        _ => rest,
                    };
                    self.found(word, None, found);
                    return ended(end);
                }
                [one, TokenTree::Group(held), beyond @ ..] if is_dollar(one) => {
                    open.push(self.branch(held));
                    let beyond = after_repetition(beyond);
                    return Some(if starts_with(beyond, ':', ':') {
                        from_comma(beyond)
                    } else {
                        beyond
                    });
                }
                [TokenTree::Punct(one), name, ..] if matches!(one.as_char(), '$' | '#') => {
                    if self.known && !self.path.is_empty() {
                        let mut one = self.one(name, None, false);
                        one.open = true;
                        found.push(one);
                    }
                    return Some(from_comma(rest));
                }
                [TokenTree::Ident(word), beyond @ ..] => {
                    let name = name_of(word);
                    let is_itself = name == "self" && !self.path.is_empty();
                    if !is_itself {
                        self.path.push(name);
                    }
                    if self.path.len() > MAX_DEPTH {
                        return None;
                    }
                    if starts_with(beyond, ':', ':') {
                        rest = beyond.get(2..).unwrap_or_default();
                        continue;
                    }
                    let (bound, rest) = match beyond {
                        [TokenTree::Ident(to), TokenTree::Ident(alias), beyond @ ..]
                            if to == "as" =>
                        {
                            ((alias != "_").then(|| name_of(alias)), beyond)
                        }
                        [TokenTree::Ident(to), one, TokenTree::Ident(_), beyond @ ..]
                            if to == "as" && is_dollar(one) =>
                        {
                            (None, beyond)
                        }
                        _ => (self.path.last().cloned(), beyond),
                    };
                    self.found(word, bound, found);
                    return ended(rest);
                }
                [star, beyond @ ..] if is_punct(Some(star), '*') => {
                    if self.known {
                        found.push(self.one(star, None, true));
                    }
                    return ended(beyond);
                }
                [TokenTree::Group(held), beyond @ ..] if held.delimiter() == Delimiter::Brace => {
                    open.push(self.branch(held));
                    return ended(beyond);
                }
                _ => return None,
            }
        }
    }

    fn branch(&self, held: &Group) -> Branch {
        Branch {
            trees: held.stream().into_iter().collect(),
            prefix: self.path.clone(),
            absolute: self.absolute,
            known: self.known,
        }
    }

    fn found(&self, word: &Ident, bound: Option<String>, found: &mut Vec<Found>) {
        if self.known {
            found.push(self.one(&TokenTree::Ident(word.clone()), bound, false));
        }
    }

    fn one(&self, at: &TokenTree, bound: Option<String>, glob: bool) -> Found {
        Found {
            path: self.path.clone(),
            absolute: self.absolute,
            open: false,
            is_declared: false,
            position: self.lines.position(at.span().start()),
            group: self.level.place.group,
            leaf: Some(Leaf { bound, glob }),
        }
    }
}

/// Whether a word is of an item that may open with a `#![cfg(test)]`, and not the `impl` of a type.
fn starts_an_item(word: &Ident, level: &Level<'_>) -> bool {
    let is_of_a_type = matches!(level.before(1), Some(TokenTree::Punct(one)) if ":>&=,+<|".contains(one.as_char()));
    is_one_of(word, &["fn", "mod", "trait", "extern"]) || word == "impl" && !is_of_a_type
}

/// Whether a path at the present token may be the one in a `<T as a::B>::c` or an `<a::T>::c`.
fn is_qualified(level: &Level<'_>) -> bool {
    // A `$crate` is two tokens.
    let start = if level.before(1).is_some_and(is_dollar) {
        2
    } else {
        1
    };
    if is_punct(level.before(start), '<') {
        let end = level.at.saturating_sub(start);
        return opens_a_qualified(level.tokens.get(..end).unwrap_or_default());
    }
    is_word(level.before(start), "as")
}

/// Whether a `<` after these tokens is of a `<T as a::B>`, and not of the arguments of a name or a value.
fn opens_a_qualified(before: &[TokenTree]) -> bool {
    match before {
        [.., TokenTree::Ident(word)] => is_one_of(word, &KEYWORDS) && word != "impl",
        [.., one, two] => !starts_with(&[one.clone(), two.clone()], ':', ':'),
        _ => true,
    }
}

/// The names after the `>` of a `<T as a::B>::c`, from where the path of the trait ends, `length` tokens on.
fn of_the_trait(level: &Level<'_>, length: usize) -> Vec<String> {
    let tokens = level.from(length);
    let arguments = is_punct(tokens.first(), '<').then(|| generics(tokens));
    let end = arguments.flatten().unwrap_or(0);
    let whole = level.tokens.get(..=level.at + length + end);
    let whole = whole.unwrap_or_default();
    // Its own `<` is before it: `a as b::C > ::d::E` compares.
    let is_one =
        opening(whole).is_some_and(|at| opens_a_qualified(whole.get(..at).unwrap_or_default()));
    if is_one {
        run(tokens.get(end + 1..).unwrap_or_default()).segments
    } else {
        Vec::new()
    }
}

/// Whether a `::` at the present token goes on with what stands before it. After a word that is none of
/// Rust's it is taken to, as in `a::b`.
fn continues(level: &Level<'_>) -> bool {
    match level.before(1) {
        Some(TokenTree::Ident(ident)) => {
            !is_one_of(ident, &KEYWORDS) && !is_punct(level.before(2), '\'')
        }
        Some(TokenTree::Punct(one)) if one.as_char() == '>' => {
            let arrow = level.before(2);
            if is_punct(arrow, '-') || is_punct(arrow, '=') {
                return false;
            }
            // `Vec<T>::new` goes on, and neither an `impl<T> ::a::B` nor an `a > ::b::C` does.
            let tokens = level.tokens.get(..level.at).unwrap_or_default();
            opening(tokens).is_some_and(|at| {
                let word = at.checked_sub(1).and_then(|at| tokens.get(at));
                let is_of_an_item = is_word(word, "impl") || is_word(word, "for");
                // `a < b, c > ::d::E` may be two values. A `::<b, c>` can not.
                let held = tokens.get(at..).unwrap_or_default();
                let may_be_two = !is_punct(word, ':') && has_a_comma(held);
                !is_of_an_item && !may_be_two
            })
        }
        // `$(…)::*` repeats with a `::` between.
        Some(TokenTree::Group(_)) => level.before(2).is_some_and(is_dollar),
        Some(TokenTree::Punct(_) | TokenTree::Literal(_)) | None => false,
    }
}

/// Whether a `,` is between the first `<` and its `>`, and not in a `<…>` within.
fn has_a_comma(tokens: &[TokenTree]) -> bool {
    let mut depth = 0usize;
    let mut before = None;
    tokens.iter().any(|token| {
        if is_punct(Some(token), '<') {
            depth += 1;
        } else if is_punct(Some(token), '>') && !is_punct(before, '-') {
            depth = depth.saturating_sub(1);
        }
        before = Some(token);
        depth == 1 && is_punct(Some(token), ',')
    })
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
            "use a::b as c; c::d ",
            "{ use a::b; b::c } ",
            "fn f<b, c: D<e>>() { b::c } ",
            "use a b ",
            "use use a, ",
            "mod a { a::b } ",
            "#[a::b] #[derive(a::C)] ",
            "cfg_select! { unix => { a::b } } ",
            "macro_rules! m { () => { $crate::a } } ",
            "a.b::<c>(d::e(f!())); ",
            "let a::B(c) = d; ",
            "match a { b::C(d) => e, } ",
            "x(|a::B(c)| d), ",
            "#[cfg(test)] { a.b() } ",
            "#[cfg(test)] a @ ",
        ] {
            let work = |count: usize| paths(&one.repeat(count)).looked_at;
            let (few, many) = (work(10), work(1000));
            // What is read once more for a test is not there for the first.
            assert!(many <= 110 * few, "{one}: {few}, {many}");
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
            nested("{ use a::b; b::c ", "}"),
            nested("fn f<b>() { b::c ", "}"),
            nested("macro_rules! m { () => {", "} }"),
            nested("#[cfg(test)] { a.b(); ", "}"),
            nested("cfg_select! { test => {", "} }"),
            nested("match a { b::C(d) => {", "} }"),
            nested("let a::B(", ") = c;"),
            nested("a.b(|c::D(e)| ", ")"),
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

    /// The parser recurses on some tokens that are not nested. It is given few enough for the stack of a thread.
    #[test]
    fn what_follows_an_attribute_is_not_too_much_for_the_parser() {
        for one in [
            "&",
            "!",
            "- ",
            "*",
            "a::<",
            "|a| ",
            "if a {} else ",
            "return ",
            "a = ",
            "a.. ",
            "() < ",
            "<a as ",
            "fn() -> ",
            "dyn Fn() -> ",
            "for<'a> ",
            "'a: ",
            "break ",
            "a + ",
            "box ",
            "&mut ",
            "if a => ",
            "| ",
            "a @ ",
            "where a: ",
            "impl a<",
            "let a = ",
            "#[a] ",
            "async move || ",
            "match ",
            "a::B(c) | ",
            "|a::B(c)| ",
        ] {
            for start in ["", "a: ", "let a: ", "a => ", "type A = ", "let a = "] {
                let text = format!("#[cfg(test)] {start}{} a", one.repeat(2_000));
                let lines = LineTable::new(&text);
                let read = std::thread::Builder::new()
                    .stack_size(2 * 1024 * 1024)
                    .spawn(move || {
                        let tokens: TokenStream = text.parse().unwrap();
                        Paths::of_call(&tokens, &lines).found.len()
                    });
                assert!(read.unwrap().join().is_ok(), "{start}{one}");
            }
        }
    }
}
