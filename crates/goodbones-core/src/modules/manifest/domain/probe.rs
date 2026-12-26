//! The paths a rule is proved with: a glob with its captures, wildcards and classes filled in.

use crate::kernel::js_regex::{JsRegex, JsRegexError};
use crate::modules::manifest::domain::glob::{Token, tokens};

const PROBE_WORDS: [&str; 4] = ["alpha", "beta", "gamma", "delta"];

/// A probe is the node's own path with its wildcards filled in.
pub fn probe_path_of(path_glob: &str, leaf: &str) -> String {
    let chars: Vec<char> = path_glob.chars().collect();
    let mut filled = String::new();
    let mut word = 0usize;
    let mut at = 0;
    while let Some(&one) = chars.get(at) {
        if one == '{' && chars.get(at + 1).is_some_and(char::is_ascii_alphabetic) {
            let mut end = at + 2;
            while chars.get(end).is_some_and(char::is_ascii_alphanumeric) {
                end += 1;
            }
            if chars.get(end) == Some(&'}') {
                filled.push_str(
                    PROBE_WORDS
                        .get(word % PROBE_WORDS.len())
                        .unwrap_or(&"alpha"),
                );
                word += 1;
                at = end + 1;
                continue;
            }
        }
        filled.push(one);
        at += 1;
    }
    let filled = filled.replace("**", "deep").replace('*', "zz");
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
