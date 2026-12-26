//! The paths a rule is proved with: a glob with its captures, wildcards and classes filled in.

use crate::kernel::js_regex::{JsRegex, JsRegexError};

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

/// A glob with each class replaced by the `nth` character that it takes, the last where it takes
/// fewer; `None` where one takes none, or where none takes as many.
pub fn classes_filled(glob: &str, nth: usize) -> Result<Option<String>, JsRegexError> {
    let mut out = String::new();
    let mut rest = glob;
    let mut reached = nth == 0;
    while let Some(one) = rest.chars().next() {
        let class = rest
            .strip_prefix('[')
            .and_then(|inner| inner.split_once(']'))
            .filter(|(class, _)| !class.is_empty() && *class != "^");
        if let Some((class, after)) = class {
            let class = JsRegex::new(&format!("^[{class}]$"))?;
            let taken: Vec<char> = class_members()
                .filter(|one| class.test(&one.to_string()))
                .collect();
            reached |= nth < taken.len();
            let Some(picked) = taken.get(nth).or(taken.last()) else {
                return Ok(None);
            };
            out.push(*picked);
            rest = after;
        } else {
            out.push(one);
            rest = rest.get(one.len_utf8()..).unwrap_or("");
        }
    }
    Ok(reached.then_some(out))
}
