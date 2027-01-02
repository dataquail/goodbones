//! The modules that a macro call among the items of a module declares (ADR 7, "Why #418 changes what an existing
//! manifest finds"). The index and the reader of a file's facts both ask here, so that they agree on each.
//!
//! Nothing here calls itself on what is nested: a body may nest deeper than a stack goes.

use goodbones_core::kernel::facts::SiteKind;
use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::{ItemMacro, LitStr, Visibility};

use crate::paths::is_quote;
use crate::scope::Reach;
use crate::syntax::{
    arguments, holds_without_test, is_cfg_test, may_be_parsed, name_of, needs_test, never_holds,
};
use crate::words::{asks_test, attribute, definition, opens_under_test, selected_arms};

/// How many `mod`s of a body are followed, each in the other.
const MAX_DEPTH: usize = 64;

/// A `mod x;` or a `mod x { … }` in the arguments of a macro.
#[derive(Debug)]
pub(crate) struct Declared {
    pub name: String,
    pub span: Span,
    pub reach: Reach,
    /// It is there under test alone.
    pub test: bool,
    pub path_attribute: bool,
    /// What `#[path = "…"]` names, when it is a plain string.
    pub folder: Option<String>,
    /// A `cfg_attr` may apply a `path`.
    pub conditional_path: bool,
    /// What a `mod x { … }` holds; `None` for a `mod x;`.
    pub inline: Option<Vec<Declared>>,
}

/// Tokens of one level that are still to be read.
struct Level {
    trees: Vec<TokenTree>,
    test: bool,
    /// The module of the body that they are in, by its place among those found.
    within: Option<usize>,
    depth: usize,
}

/// What the attributes say that stand since the last item ended.
#[derive(Default)]
struct Attributes {
    test: bool,
    path: bool,
    folder: Option<String>,
    conditional_path: bool,
}

impl Attributes {
    fn read(&mut self, written: &TokenStream) {
        self.test |= asks_test(written);
        let tokens: Vec<TokenTree> = written.clone().into_iter().collect();
        if is_path(&tokens) {
            self.path = true;
            if let [_, _, TokenTree::Literal(text)] = tokens.as_slice() {
                let text = syn::parse2::<LitStr>(TokenTree::Literal(text.clone()).into());
                self.folder = self.folder.take().or(text.ok().map(|one| one.value()));
            }
        } else {
            self.conditional_path |= may_apply_a_path(tokens);
        }
    }
}

fn is_path(tokens: &[TokenTree]) -> bool {
    matches!(tokens, [TokenTree::Ident(name), TokenTree::Punct(one), ..] if name == "path" && one.as_char() == '=')
}

/// Whether an attribute is a `cfg_attr` that applies a `path`, and not under test alone.
fn may_apply_a_path(written: Vec<TokenTree>) -> bool {
    let mut open = vec![written];
    while let Some(tokens) = open.pop() {
        let [TokenTree::Ident(name), TokenTree::Group(held)] = tokens.as_slice() else {
            continue;
        };
        if name != "cfg_attr" {
            continue;
        }
        let held = arguments(&held.stream());
        let Some((asked, applied)) = held.split_first() else {
            continue;
        };
        if never_holds(asked) || needs_test(asked) {
            continue;
        }
        for one in applied {
            let one: Vec<TokenTree> = one.clone().into_iter().collect();
            if is_path(&one) {
                return true;
            }
            open.push(one);
        }
    }
    false
}

/// What is said before a `mod`, by the tokens up to it.
fn reach_of(before: &[TokenTree]) -> Reach {
    let before = match before {
        [rest @ .., TokenTree::Ident(word)] if word == "unsafe" => rest,
        _ => before,
    };
    let written: TokenStream = match before {
        [.., TokenTree::Ident(word)] if word == "pub" => {
            return Reach::Everywhere;
        }
        [
            ..,
            word @ TokenTree::Ident(one),
            of @ TokenTree::Group(held),
        ] if one == "pub" && held.delimiter() == Delimiter::Parenthesis => {
            [word.clone(), of.clone()].into_iter().collect()
        }
        _ => return Reach::Above(0),
    };
    let vis = may_be_parsed(&written)
        .then(|| syn::parse2::<Visibility>(written).ok())
        .flatten();
    vis.map_or(Reach::Above(0), |vis| Reach::of(&vis))
}

/// What stands before a word that makes it no keyword: `$mod`, `#mod`, `.mod`, `'mod`.
fn is_a_name(before: Option<&TokenTree>) -> bool {
    matches!(before, Some(TokenTree::Punct(one)) if matches!(one.as_char(), '$' | '#' | '.' | '\''))
}

fn is_brace(token: &TokenTree) -> bool {
    matches!(token, TokenTree::Group(group) if group.delimiter() == Delimiter::Brace)
}

/// Whether what follows a `fn` is a name and what a function has next. `handler: fn go,` has none.
fn is_a_function(after: &[TokenTree]) -> bool {
    match after {
        [TokenTree::Ident(_), TokenTree::Punct(one), ..] => one.as_char() == '<',
        [TokenTree::Ident(_), TokenTree::Group(held), ..] => {
            held.delimiter() == Delimiter::Parenthesis
        }
        _ => false,
    }
}

fn is_semicolon(token: &TokenTree) -> bool {
    matches!(token, TokenTree::Punct(one) if one.as_char() == ';')
}

/// Whether an attribute is a `cfg` that holds wherever `test` does not.
fn asks_for_no_test(written: &TokenStream) -> bool {
    let mut tokens = written.clone().into_iter();
    match (tokens.next(), tokens.next()) {
        (Some(TokenTree::Ident(name)), Some(TokenTree::Group(asked))) => {
            name == "cfg" && holds_without_test(&asked.stream())
        }
        _ => false,
    }
}

/// A module found, and the one it is in.
type Entry = (Option<usize>, Declared);

#[derive(Default)]
struct Reader {
    found: Vec<Entry>,
    open: Vec<Level>,
    /// How many tokens were looked at, each as often as it was.
    #[cfg(test)]
    looked_at: usize,
}

impl Reader {
    fn arms(&mut self, arms: &TokenStream, test: bool, within: Option<usize>, depth: usize) {
        let arms: Vec<TokenTree> = arms.clone().into_iter().collect();
        for (trees, test) in selected_arms(&arms, test) {
            self.open.push(Level {
                trees,
                test,
                within,
                depth,
            });
        }
    }

    fn read(&mut self) {
        while let Some(level) = self.open.pop() {
            #[cfg(test)]
            {
                self.looked_at += level.trees.len();
            }
            self.level(&level);
        }
    }

    fn level(&mut self, level: &Level) {
        let mut rest = level.trees.as_slice();
        let mut attributes = Attributes::default();
        let mut test = level.test;
        // The braces before are of an `if #[cfg(not(test))]`, or of a later `else if`.
        let mut otherwise_test = false;
        let mut unless_test = false;
        while let Some((token, after)) = rest.split_first() {
            let at = level.trees.len() - rest.len();
            let before = level.trees.get(..at).unwrap_or_default();
            rest = after;
            if let Some((_, beyond)) = definition(token, after) {
                (rest, attributes) = (beyond, Attributes::default());
                continue;
            }
            if let Some((kind, written, beyond)) = attribute(token, after) {
                if kind == SiteKind::Inner {
                    test |= asks_test(&written);
                } else {
                    attributes.read(&written);
                }
                unless_test = asks_for_no_test(&written);
                rest = beyond;
                continue;
            }
            let follows_unless_test = std::mem::take(&mut unless_test);
            match token {
                // What is before a `mod` and ended by either is not the `mod`'s: a field, an item.
                TokenTree::Punct(one) if matches!(one.as_char(), ';' | ',') => {
                    attributes = Attributes::default();
                }
                TokenTree::Ident(_) if is_a_name(before.last()) => {}
                // No module in a body has a file.
                TokenTree::Ident(word) if word == "fn" && is_a_function(after) => {
                    let end = after
                        .iter()
                        .position(|one| is_brace(one) || is_semicolon(one));
                    let end = end.map_or(after.len(), |at| at + 1);
                    rest = after.get(end..).unwrap_or_default();
                    attributes = Attributes::default();
                }
                TokenTree::Ident(word) if word == "mod" => {
                    if let [TokenTree::Ident(name), held, beyond @ ..] = after
                        && (is_semicolon(held) || is_brace(held))
                    {
                        let said = std::mem::take(&mut attributes);
                        self.module(
                            name,
                            held,
                            before,
                            said,
                            &Level {
                                test,
                                ..level_of(level)
                            },
                        );
                        rest = beyond;
                    }
                }
                TokenTree::Ident(word) => {
                    if let [TokenTree::Punct(one), TokenTree::Group(held), beyond @ ..] = after
                        && one.as_char() == '!'
                    {
                        let name = name_of(word);
                        let is_select = name == "cfg_select";
                        if is_select {
                            let test = test || attributes.test;
                            self.arms(&held.stream(), test, level.within, level.depth);
                        }
                        if is_select || is_quote(&name) {
                            rest = beyond;
                            if held.delimiter() == Delimiter::Brace {
                                attributes = Attributes::default();
                            }
                        }
                    }
                }
                TokenTree::Group(group) => {
                    let is_brace = group.delimiter() == Delimiter::Brace;
                    self.open.push(Level {
                        trees: group.stream().into_iter().collect(),
                        test: test || attributes.test || is_brace && otherwise_test,
                        ..level_of(level)
                    });
                    if is_brace {
                        attributes = Attributes::default();
                        otherwise_test |= follows_unless_test;
                        otherwise_test &=
                            matches!(after.first(), Some(TokenTree::Ident(word)) if word == "else");
                    }
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    fn module(
        &mut self,
        name: &proc_macro2::Ident,
        held: &TokenTree,
        before: &[TokenTree],
        said: Attributes,
        level: &Level,
    ) {
        let body = match held {
            TokenTree::Group(group) => Some(group.stream().into_iter().collect::<Vec<_>>()),
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => None,
        };
        let test = level.test || said.test || body.as_deref().is_some_and(opens_under_test);
        let id = self.found.len();
        self.found.push((
            level.within,
            Declared {
                name: name_of(name),
                span: name.span(),
                reach: reach_of(before),
                test,
                path_attribute: said.path,
                folder: said.folder,
                conditional_path: said.conditional_path,
                inline: body.as_ref().map(|_| Vec::new()),
            },
        ));
        if let Some(trees) = body
            && level.depth < MAX_DEPTH
        {
            self.open.push(Level {
                trees,
                test,
                within: Some(id),
                depth: level.depth + 1,
            });
        }
    }

    /// The modules as they are in each other, in the order written. One is found after what it is in.
    fn nested(self) -> Vec<Declared> {
        let mut top = Vec::new();
        let mut below: Vec<Vec<Declared>> = self.found.iter().map(|_| Vec::new()).collect();
        for (within, mut one) in self.found.into_iter().rev() {
            let mut held = below.pop().unwrap_or_default();
            in_order(&mut held);
            one.inline = one.inline.map(|_| held);
            match within.and_then(|at| below.get_mut(at)) {
                Some(of) => of.push(one),
                None => top.push(one),
            }
        }
        in_order(&mut top);
        top
    }
}

fn in_order(modules: &mut [Declared]) {
    modules.sort_by_key(|one| {
        let start = one.span.start();
        (start.line, start.column)
    });
}

/// An empty level where another is.
fn level_of(level: &Level) -> Level {
    Level {
        trees: Vec::new(),
        ..*level
    }
}

/// The modules that a macro call declares where an item stands, those in each other nested. In what quotes there
/// is none, nor is one in what defines a macro.
pub(crate) fn declared_by(item: &ItemMacro) -> Vec<Declared> {
    let Some(last) = item
        .mac
        .path
        .segments
        .last()
        .filter(|_| item.ident.is_none())
    else {
        return Vec::new();
    };
    let name = name_of(&last.ident);
    if is_quote(&name) {
        return Vec::new();
    }
    let mut reader = Reader::default();
    let (tokens, test) = (&item.mac.tokens, is_cfg_test(&item.attrs));
    if name == "cfg_select" {
        reader.arms(tokens, test, None, 0);
    } else {
        reader.open.push(Level {
            trees: tokens.clone().into_iter().collect(),
            test,
            within: None,
            depth: 0,
        });
    }
    reader.read();
    reader.nested()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Reader {
        let mut reader = Reader::default();
        let tokens: TokenStream = text.parse().unwrap();
        reader.open.push(Level {
            trees: tokens.into_iter().collect(),
            test: false,
            within: None,
            depth: 0,
        });
        reader.read();
        reader
    }

    /// Counted, not timed: each token is looked at once, however many there are.
    #[test]
    fn the_modules_declared_cost_what_the_tokens_do() {
        for one in [
            "mod a; ",
            "mod a { mod b; } ",
            "a ",
            "fn a ",
            "fn a() {} ",
            "#[cfg(test)] #[path = \"b\"] mod a; ",
            "if #[cfg(unix)] { mod a; } else { mod b; } ",
            "cfg_select! { unix => { mod a; } } ",
            "macro_rules! m { () => { mod a; } } ",
        ] {
            let work = |count: usize| read(&one.repeat(count)).looked_at;
            assert!(work(1000) <= 100 * work(10), "{one}");
        }
    }

    #[test]
    fn no_nesting_is_too_deep_or_too_slow() {
        const DEEP: usize = 20_000;
        for (open, close, most) in [
            ("(", ")", 1),
            ("{", "}", 1),
            ("mod m {", "}", MAX_DEPTH),
            ("cfg_select! { unix => {", "} }", 1),
            ("#[cfg_attr(unix, ", ")]", 1),
            ("pub(", ")", 1),
        ] {
            let text = format!("{}mod a;{}", open.repeat(DEEP), close.repeat(DEEP));
            let read = std::thread::Builder::new()
                .stack_size(256 * 1024)
                .spawn(move || {
                    let reader = read(&text);
                    let (looked_at, length) = (reader.looked_at, text.len());
                    (reader.nested().len(), looked_at <= 2 * length)
                });
            let (found, is_cheap) = read.unwrap().join().unwrap();
            assert!(found <= most && is_cheap, "{open}");
        }
    }
}
