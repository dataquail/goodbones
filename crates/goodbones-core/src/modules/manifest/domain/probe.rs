//! The paths a rule is proved with: a glob with its captures, wildcards and classes filled in.

use crate::kernel::js_regex::{JsRegex, JsRegexError};
use crate::modules::manifest::domain::glob::{Token, literal_glob, tokens};

const PROBE_WORDS: [&str; 4] = ["alpha", "beta", "gamma", "delta"];

/// A probe is the node's own path with its wildcards and its classes filled in. A class that takes
/// nothing, or does not compile, stays as it is written, and its rule is refused for it.
pub fn probe_path_of(path_glob: &str, leaf: &str) -> String {
    let mut filled = String::new();
    let mut word = 0usize;
    for token in tokens(path_glob) {
        match token {
            Token::Literal(one) => filled.push(one),
            Token::Question => filled.push('?'),
            Token::DoubleStar => filled.push_str("deep"),
            Token::Star => filled.push_str("zz"),
            Token::Capture(..) => {
                let words = PROBE_WORDS.get(word % PROBE_WORDS.len());
                filled.push_str(words.unwrap_or(&"alpha"));
                word += 1;
            }
            Token::Class(class) => match member_of_class(&class, 0) {
                Ok(Some((one, _))) => filled.push(one),
                Ok(None) | Err(_) => filled.push_str(&class),
            },
        }
    }
    if leaf.is_empty() {
        return filled;
    }
    if filled.is_empty() {
        leaf.to_owned()
    } else {
        format!("{filled}/{leaf}")
    }
}

/// The characters a class of a glob is filled with, the likeliest first, and then every one a name
/// can be written in.
fn class_members() -> impl Iterator<Item = char> {
    ['a', 'A', '0', '_', '-']
        .into_iter()
        .chain((' '..='~').filter(|one| *one != '/'))
}

/// Whether a class of a glob takes a character of ASCII that `may_be` allows.
pub(crate) fn class_takes(
    class: &str,
    may_be: &dyn Fn(char) -> bool,
) -> Result<bool, JsRegexError> {
    let class = JsRegex::new(&format!("^{class}$"))?;
    Ok(class_members().any(|one| may_be(one) && class.test(&one.to_string())))
}

/// The `nth` character that a class of a glob takes, the last where it takes fewer, and whether it
/// takes as many.
fn member_of_class(class: &str, nth: usize) -> Result<Option<(char, bool)>, JsRegexError> {
    let class = JsRegex::new(&format!("^{class}$"))?;
    let taken: Vec<char> = class_members()
        .filter(|one| class.test(&one.to_string()))
        .collect();
    let picked = taken.get(nth).or(taken.last());
    Ok(picked.map(|one| (*one, nth < taken.len())))
}

/// A name after a glob, each class of it filled with a character that `may_be` allows, and whether
/// there was one for every class. One that takes none of those is filled with what it does take.
pub fn name_filled(
    glob: &str,
    may_be: &dyn Fn(char) -> bool,
) -> Result<(String, bool), JsRegexError> {
    let mut out = String::new();
    let mut is_allowed = true;
    for token in tokens(glob) {
        match token {
            Token::Literal(one) => out.push(one),
            Token::Question => out.push('z'),
            Token::Star | Token::DoubleStar => out.push_str("zz"),
            Token::Capture(..) => is_allowed = false,
            Token::Class(class) => {
                let class = JsRegex::new(&format!("^{class}$"))?;
                let taken = || class_members().filter(|one| class.test(&one.to_string()));
                let allowed = taken().find(|one| may_be(*one));
                is_allowed &= allowed.is_some();
                out.extend(allowed.or_else(|| taken().next()));
            }
        }
    }
    Ok((out, is_allowed))
}

/// An identifier after a glob, where one is found: a class stands for a letter, a digit or `_`.
pub(crate) fn word_selected(glob: &str) -> Option<String> {
    let may_be_at =
        |at: usize, one: char| one == '_' || one.is_alphabetic() || at > 0 && one.is_ascii_digit();
    let mut out = String::new();
    for token in tokens(glob) {
        match token {
            Token::Literal(one) => out.push(one),
            Token::Question => out.push('z'),
            Token::Star | Token::DoubleStar => out.push_str("zz"),
            Token::Capture(..) => return None,
            Token::Class(class) => {
                let class = JsRegex::new(&format!("^{class}$")).ok()?;
                let at = out.len();
                let found = class_members()
                    .chain(['é'])
                    .find(|one| may_be_at(at, *one) && class.test(&one.to_string()));
                out.push(found?);
            }
        }
    }
    let is_one = !out.is_empty() && out.chars().enumerate().all(|(at, one)| may_be_at(at, one));
    is_one.then_some(out)
}

/// Whether some name of the letters `is_letter` can meet a glob, where none begins with a digit. A
/// class that does not compile is refused as that.
fn may_be_a_name(glob: &str, is_letter: fn(char) -> bool) -> bool {
    let tokens = tokens(glob);
    tokens.iter().enumerate().all(|(at, token)| {
        let may_stand = |one: char| is_letter(one) && !(at == 0 && one.is_ascii_digit());
        match token {
            Token::Literal(one) => may_stand(*one),
            // Of what is beyond ASCII a class is not tried with any.
            Token::Class(class) => {
                let may_be_beyond = class.starts_with("[^") || !class.is_ascii();
                may_be_beyond && is_letter('é') || class_takes(class, &may_stand).unwrap_or(true)
            }
            Token::Capture(..) | Token::DoubleStar | Token::Star | Token::Question => true,
        }
    })
}

/// Whether a glob takes a name that `may_be` allows: one such string of each kind is kept as the glob
/// is read from its start. Whatever it cannot tell counts as one that does.
pub(crate) fn may_take(
    glob: &str,
    may_be: &dyn Fn(&str) -> bool,
    is_wanted: &dyn Fn(&str) -> bool,
) -> bool {
    // `a/**` takes `a`.
    let glob = glob.strip_suffix("/**").unwrap_or(glob);
    let mut begun = vec![String::new()];
    for token in tokens(glob) {
        let may_stand: Vec<String> = match token {
            Token::Literal(one) => vec![one.to_string()],
            // A letter goes wherever a digit does, and a `!` only at the end.
            Token::Star | Token::DoubleStar | Token::Capture(..) => {
                ["", "a", "!", "a!"].map(str::to_owned).to_vec()
            }
            Token::Question => vec!["a".to_owned(), "!".to_owned()],
            Token::Class(class) => match characters_of(&class) {
                Some(all) => all.iter().map(char::to_string).collect(),
                // It is refused where its rule is compiled.
                None => return true,
            },
        };
        // Two beginnings that may end here alike, and go on alike, are one.
        let mut next: Vec<(bool, bool, bool, String)> = Vec::new();
        for (before, one) in begun
            .iter()
            .flat_map(|before| may_stand.iter().map(move |one| (before, one)))
        {
            let name = format!("{before}{one}");
            let goes_on = may_be(&format!("{name}a"));
            let kind = (name.is_empty(), may_be(&name), goes_on);
            let is_new = || {
                next.iter()
                    .all(|(empty, whole, on, _)| (*empty, *whole, *on) != kind)
            };
            if (kind.1 || kind.2) && is_new() {
                next.push((kind.0, kind.1, kind.2, name));
            }
        }
        begun = next.into_iter().map(|(.., name)| name).collect();
    }
    begun.iter().any(|name| may_be(name) && is_wanted(name))
}

/// The characters that a class is tried with: those of ASCII, and a letter beyond it where it may take
/// one. `None` for a class that does not compile.
fn characters_of(class: &str) -> Option<Vec<char>> {
    let regex = JsRegex::new(&format!("^{class}$")).ok()?;
    let mut all: Vec<char> = class_members()
        .filter(|one| regex.test(&one.to_string()))
        .collect();
    // An escape may stand for any.
    if !class.is_ascii() || class.contains('\\') || regex.test("é") {
        all.push('é');
    }
    Some(all)
}

/// What a glob says of a name, where it is written as one over paths is: `unix` of `**/unix` and of
/// `unix/**`. `None` for one without a `/`, a class aside.
pub(crate) fn without_folders(glob: &str) -> Option<String> {
    let has_a_folder = |glob: &str| tokens(glob).contains(&Token::Literal('/'));
    if !has_a_folder(glob) {
        return None;
    }
    let mut name = glob;
    while let Some(shorter) = name.strip_suffix("/**").or_else(|| name.strip_suffix('/')) {
        name = shorter;
    }
    // A `/` in a class parts nothing.
    let starts = std::iter::once(0).chain(name.match_indices('/').map(|(at, _)| at + 1));
    let mut names = starts.filter_map(|at| name.get(at..));
    names.find(|one| !has_a_folder(one)).map(str::to_owned)
}

/// Why a glob with a `/` is about no name, with the form to write where `is_one` says that it is.
pub(crate) fn no_folder(glob: &str, is_one: impl Fn(&str) -> bool) -> Option<String> {
    let meant = without_folders(glob)?;
    let write = if !meant.is_empty() && is_one(&meant) {
        format!(" Write `{meant}`.")
    } else {
        String::new()
    };
    Some(format!(
        "which has a `/`, as a pattern of paths does: what this is about goes by a name, and none has one.{write}"
    ))
}

/// A class that was meant to leave something out, and lists a `!` instead.
fn misread_class(glob: &str, what: &str) -> Option<String> {
    let tokens = tokens(glob);
    let class = tokens.iter().find_map(|one| match one {
        Token::Class(class) => class.starts_with("[!").then_some(class),
        Token::Literal(_)
        | Token::Capture(..)
        | Token::DoubleStar
        | Token::Star
        | Token::Question => None,
    })?;
    let write = glob.replacen("[!", "[^", 1);
    Some(format!(
        "where `{class}` takes a `!`, which no {what} has, and leaves nothing out. A class of all but what it lists begins with a `^`: write `{write}`."
    ))
}

/// Why a glob over the predicates of a `cfg` is about none, with the form to write, where no name of
/// the letters `is_letter` can meet it.
pub fn no_predicate(glob: &str, is_letter: fn(char) -> bool) -> Option<String> {
    let as_a_path = no_folder(glob, |one| no_predicate(one, is_letter).is_none());
    if as_a_path.is_some() {
        return as_a_path;
    }
    let misread = misread_class(glob, "predicate");
    if misread.is_some() || !glob.is_empty() && may_be_a_name(glob, is_letter) {
        return misread;
    }
    let inside = glob.rsplit('(').next().unwrap_or(glob).trim();
    let inside = inside.strip_prefix("r#").unwrap_or(inside);
    let end = inside.find([')', '=', ',', '"', ' ']);
    let name = end.and_then(|end| inside.get(..end)).unwrap_or(inside);
    // A `-` of a class is no part of the name.
    let mut is_in_class = false;
    let name: String = name
        .chars()
        .map(|one| {
            is_in_class = one == '[' || is_in_class && one != ']';
            match one {
                '-' | '.' if !is_in_class => '_',
                _ => one,
            }
        })
        .collect();
    let write = if !name.is_empty() && may_be_a_name(&name, is_letter) {
        format!(" Write `{name}`.")
    } else {
        String::new()
    };
    Some(format!(
        "which no predicate of a `cfg` is: one goes by its name alone, of letters, digits and `_`, without its value or the `cfg(…)` around it.{write}"
    ))
}

/// Why a glob over the names of modules is about none, with the form to write.
pub fn no_module(glob: &str, is_letter: fn(char) -> bool) -> Option<String> {
    // Words that no `r#` makes a name of.
    let is_reserved = |name: &str| ["_", "self", "Self", "super", "crate"].contains(&name);
    let may_be = |one: &str| !one.is_empty() && !is_reserved(one) && may_be_a_name(one, is_letter);
    let misread = misread_class(glob, "module");
    if misread.is_some() || may_be(glob) {
        return misread;
    }
    let end = glob.find([';', '{']);
    let declared = end.and_then(|end| glob.get(..end)).unwrap_or(glob).trim();
    let path = declared.strip_suffix(".rs").unwrap_or(declared);
    let path = path.strip_suffix("/mod").unwrap_or(path);
    let below = ["/**", "/*", "/", "::**", "::*"];
    let path = below
        .iter()
        .find_map(|end| path.strip_suffix(end))
        .unwrap_or(path);
    let name = path.rsplit(['/', ':', ' ']).next().unwrap_or(path);
    let name = name.strip_prefix("r#").unwrap_or(name);
    // `mod.rs` and `**/mod.rs` name no module, and a `**` would name each.
    let says_one = name != "mod" && !name.chars().all(|one| one == '*');
    let write = if says_one && may_be(name) {
        format!(" Write `{name}`.")
    } else {
        String::new()
    };
    Some(format!(
        "which no module is: one goes by its name alone, of letters, digits and `_`, without its path, its file's ending or the `mod` before it.{write}"
    ))
}

/// Why a glob over what goes by one identifier, a `what`, is about none, with the form to write.
pub fn no_identifier(glob: &str, what: &str, is_letter: fn(char) -> bool) -> Option<String> {
    let misread = misread_class(glob, what);
    if misread.is_some() || !glob.is_empty() && may_be_a_name(glob, is_letter) {
        return misread;
    }
    let end = glob.find(['<', '(', '!', ' ']);
    let path = end.and_then(|end| glob.get(..end)).unwrap_or(glob);
    let name = path.rsplit("::").next().unwrap_or(path);
    let name = name.strip_prefix("r#").unwrap_or(name);
    let write = if !name.is_empty() && may_be_a_name(name, is_letter) {
        format!(" Write `{name}`.")
    } else {
        String::new()
    };
    Some(format!(
        "which no {what} is: one goes by its last name alone, of letters, digits and `_`, without its path, its arguments or a `!`.{write}"
    ))
}

/// One path a glob selects. Its wildcards are filled as a probe's are, those of the last segment by
/// `stem` where one is given, and its classes by the `nth` character each takes. `None` where a class
/// takes none, or where none takes as many.
pub fn path_selected(
    glob: &str,
    nth: usize,
    stem: Option<&str>,
) -> Result<Option<String>, JsRegexError> {
    let all = tokens(glob);
    let last = all
        .iter()
        .rposition(|one| *one == Token::Literal('/'))
        .map_or(0, |at| at + 1);
    let mut out = String::new();
    let mut word = 0usize;
    let mut reached = nth == 0;
    for (at, token) in all.iter().enumerate() {
        let stem = stem.filter(|_| at >= last);
        match token {
            Token::Literal(one) => out.push(*one),
            Token::Question => out.push('z'),
            Token::DoubleStar => out.push_str(stem.unwrap_or("deep")),
            Token::Star => out.push_str(stem.unwrap_or("zz")),
            Token::Capture(..) => {
                let filled = PROBE_WORDS
                    .get(word % PROBE_WORDS.len())
                    .unwrap_or(&"alpha");
                out.push_str(stem.unwrap_or(filled));
                word += 1;
            }
            Token::Class(class) => {
                let Some((picked, as_many)) = member_of_class(class, nth)? else {
                    return Ok(None);
                };
                out.push(picked);
                reached |= as_many;
            }
        }
    }
    Ok(reached.then_some(out))
}

/// Every path of a glob that [`path_selected`] fills, one for each character its classes take.
pub fn paths_selected(glob: &str, stem: Option<&str>) -> Result<Vec<String>, JsRegexError> {
    let mut out = Vec::new();
    while let Some(path) = path_selected(glob, out.len(), stem)? {
        out.push(path);
    }
    Ok(out)
}

/// Words for the names of a glob, for its `*` and for its `**`: one set for each try, unlike the
/// last in every way that a pattern may turn on.
const TRIES: [([&str; 4], &str, &str); 4] = [
    (PROBE_WORDS, "zz", "deep"),
    (["one", "two", "three", "four"], "yy", "far"),
    (["Qa", "Qb", "Qc", "Qd"], "Qz", "Qf"),
    (["n7", "n8", "n9", "n0"], "5", "n5/n6"),
];

/// What a name may begin with, or be, where the words of [`TRIES`] are left out.
const OTHERS: [char; 13] = [
    'a', 'Z', '7', '_', '-', '.', '@', '$', '(', '[', '+', 'é', '名',
];

/// Paths that a glob selects, the likeliest first, until `takes` has one. A name is one word wherever
/// it is written, and `**/` is some folders or none.
pub fn path_taken(
    glob: &str,
    takes: &dyn Fn(&str) -> bool,
) -> Result<Option<String>, JsRegexError> {
    for (words, star, deep) in TRIES {
        for deep in [Some(deep), None] {
            for path in paths_selected(&with_names_filled(glob, words, (star, "?"), deep), None)? {
                if takes(&path) {
                    return Ok(Some(path));
                }
            }
        }
    }
    for one in OTHERS {
        let one = literal_glob(&one.to_string());
        let long = ["a", "b", "c", "d"].map(|end| format!("{one}{end}"));
        let long = long.each_ref().map(String::as_str);
        let star = format!("{one}q");
        let short = [&one, "1", "2", "3"];
        for (words, star) in [(long, star.as_str()), (short, &one), (short, "")] {
            for deep in [Some(star), None] {
                let glob = with_names_filled(glob, words, (star, &one), deep);
                for path in paths_selected(&glob, None)? {
                    if is_path(&path) && takes(&path) {
                        return Ok(Some(path));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Whether each part of a path is a name.
fn is_path(path: &str) -> bool {
    path.split('/').all(|one| !matches!(one, "" | "." | ".."))
}

/// How many paths [`paths_made`] makes of a glob at most.
const MOST_PATHS: usize = 20_000;
/// How many words stand for one `*` where another part of the glob varies too.
const MOST_WORDS: usize = 100;

/// Characters a folder may have in its name, those of `hints` first, then the most telling.
fn name_characters(hints: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    let all = hints.chars().take(12).chain(OTHERS).chain(' '..='~');
    for one in all.filter(|one| !['/', '\\'].contains(one)) {
        if !out.contains(&one) {
            out.push(one);
        }
    }
    out
}

/// Names that begin and end with each of the characters, short and long.
fn words_of(characters: &[char], hints: &str) -> Vec<String> {
    let forms = characters.iter().flat_map(|one| {
        let long = one.to_string().repeat(7);
        [
            one.to_string(),
            long,
            format!("{one}zz"),
            format!("zz{one}"),
        ]
    });
    let hints: Vec<char> = hints.chars().filter(|one| *one != '/').take(20).collect();
    let pairs = hints.iter().flat_map(|one| {
        let both = hints.iter().map(move |other| format!("{one}{other}"));
        both.flat_map(|pair| [format!("{pair}zz"), pair])
    });
    // A `*` beside other text may stand for nothing.
    forms.chain(pairs).chain([String::new()]).collect()
}

/// Paths of a glob with every name that a pattern is likely to turn on, until `takes` has one: more than
/// [`path_taken`] tries, for one who can tell at little cost whether a path is worth more. `hints` are
/// characters of the patterns that leave names out. A class stands for each character it takes.
pub fn paths_made(
    glob: &str,
    hints: &str,
    takes: &mut dyn FnMut(&str) -> bool,
) -> Result<bool, JsRegexError> {
    let characters = name_characters(hints);
    let mut parts: Vec<Vec<String>> = Vec::new();
    for token in tokens(glob) {
        parts.push(match token {
            Token::Literal(one) => vec![one.to_string()],
            Token::Question => characters.iter().map(char::to_string).collect(),
            Token::Class(class) => {
                let class = JsRegex::new(&format!("^{class}$"))?;
                let all = characters.iter().map(char::to_string);
                all.filter(|one| class.test(one)).collect()
            }
            Token::Capture(..) | Token::DoubleStar | Token::Star => words_of(&characters, hints),
        });
    }
    if parts.iter().any(Vec::is_empty) {
        return Ok(false);
    }
    let filled = |pick: &dyn Fn(usize, &[String]) -> usize| -> String {
        let names = parts.iter().enumerate();
        names
            .filter_map(|(at, part)| part.get(pick(at, part) % part.len()))
            .map(String::as_str)
            .collect()
    };
    let mut takes = |path: &str| is_path(path) && takes(path);
    let longest = parts.iter().map(Vec::len).max().unwrap_or(0);
    if (0..longest).any(|nth| takes(&filled(&|_, _| nth))) {
        return Ok(true);
    }
    // Each with each other: the digits of a number, of which every part has one.
    let sizes: Vec<usize> = parts
        .iter()
        .map(|part| part.len().min(MOST_WORDS))
        .collect();
    let total = sizes
        .iter()
        .fold(1_usize, |all, one| all.saturating_mul(*one));
    Ok((0..total.min(MOST_PATHS)).any(|number| {
        takes(&filled(&|at, _| {
            let below = sizes.iter().take(at);
            let below = below.fold(1_usize, |all, one| all.saturating_mul(*one));
            let size = sizes.get(at).copied().unwrap_or(1);
            number / below % size
        }))
    }))
}

fn with_names_filled(
    glob: &str,
    words: [&str; 4],
    (star, question): (&str, &str),
    deep: Option<&str>,
) -> String {
    let mut names: Vec<String> = Vec::new();
    let mut out = String::new();
    let mut all = tokens(glob).into_iter().peekable();
    while let Some(token) = all.next() {
        match token {
            Token::Capture(name, _) => {
                let known = names.iter().position(|one| *one == name);
                let at = known.unwrap_or(names.len());
                if known.is_none() {
                    names.push(name);
                }
                out.push_str(words.get(at % words.len()).unwrap_or(&star));
                if at >= words.len() {
                    out.push_str(&at.to_string());
                }
            }
            Token::Star => out.push_str(star),
            Token::DoubleStar => match deep {
                Some(deep) => out.push_str(deep),
                None if all.next_if_eq(&Token::Literal('/')).is_some() => {}
                None => out.push_str(star),
            },
            Token::Question => out.push_str(question),
            Token::Class(text) => out.push_str(&text),
            Token::Literal(one) => out.push(one),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{may_take, path_taken};
    use crate::kernel::js_regex::JsRegex;
    use crate::modules::manifest::domain::filters::Filters;
    use crate::modules::manifest::domain::glob::{CaptureIndex, anchored, referring_source};

    /// Every glob of three parts, held to every name of four characters.
    #[test]
    fn a_glob_may_take_a_name_where_some_name_matches_it() {
        fn of(parts: &[&str], most: usize) -> Vec<String> {
            let mut all = vec![String::new()];
            let mut last = all.clone();
            for _ in 0..most {
                last = last
                    .iter()
                    .flat_map(|one| parts.iter().map(move |part| format!("{one}{part}")))
                    .collect();
                all.extend(last.clone());
            }
            all
        }
        let may_be = |name: &str| {
            let word = name.strip_suffix('!').unwrap_or(name);
            let is_word = |one: char| one == '_' || one.is_alphanumeric();
            word != "_"
                && word.chars().all(is_word)
                && !word.starts_with(['9', '!'])
                && !word.is_empty()
        };
        let mut names = of(&["a", "_", "9", "!", "é"], 4);
        names.retain(|one| may_be(one));
        let parts = [
            "a", "_", "9", "!", "-", "/", "*", "**", "?", "[-9]", "[^a]", "[_!]",
        ];
        for glob in of(&parts, 3) {
            let source = referring_source(&glob, &CaptureIndex::new(), Filters::default()).unwrap();
            let regex = JsRegex::new(&anchored(&source)).unwrap();
            for is_macro in [None, Some(true), Some(false)] {
                let is_wanted = |name: &str| is_macro.is_none_or(|one| one == name.ends_with('!'));
                let found = names.iter().any(|one| is_wanted(one) && regex.test(one));
                assert_eq!(
                    may_take(&glob, &may_be, &is_wanted),
                    found,
                    "{glob} {is_macro:?}"
                );
            }
        }
        // A capture may hold anything, and what does not compile is refused elsewhere.
        for (glob, expected) in [
            ("{m}", true),
            ("{m|snake}_x", true),
            ("{m}-x", false),
            ("[b-a]", true),
        ] {
            assert_eq!(may_take(glob, &may_be, &|_| true), expected, "{glob}");
        }
    }

    #[test]
    fn tries_other_words_until_one_is_taken() {
        let taken = |glob: &str, takes: &dyn Fn(&str) -> bool| path_taken(glob, takes).unwrap();
        assert_eq!(
            taken("{m}/{x}/{m}_*.rs", &|_| true).as_deref(),
            Some("alpha/beta/alpha_zz.rs")
        );
        assert_eq!(
            taken("**/{x}.rs", &|one| !one.contains('/')).as_deref(),
            Some("alpha.rs")
        );
        assert_eq!(
            taken("{x}/[A-Z]*.rs", &|one| !one.starts_with("alpha/")).as_deref(),
            Some("one/Ayy.rs")
        );
        assert_eq!(
            taken("src/n*.ts", &|one| one.len() < 9).as_deref(),
            Some("src/n.ts")
        );
        // A folder of one character, and one that begins as few do.
        assert_eq!(
            taken("src/**/*.ts", &|one| one
                .split('/')
                .nth(1)
                .is_some_and(|name| name.len() == 1)),
            Some("src/a/a.ts".to_owned())
        );
        assert_eq!(
            taken("{x}/a.ts", &|one| one.starts_with('(')).as_deref(),
            Some("(a/a.ts")
        );
        assert_eq!(taken("a.rs", &|one| one != "a.rs"), None);
    }
}
