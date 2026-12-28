//! The platform that a `[target.….*]` table of a `Cargo.toml` is for: a triple, or a `cfg` as Cargo's
//! own grammar has it, which is smaller than rustc's.

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    Comma,
    Equals,
    Text,
    /// A name, and whether it was written `r#name`.
    Name(String, bool),
}

fn tokens_of(text: &str) -> Option<Vec<Token>> {
    let is_start = |one: char| one == '_' || one.is_ascii_alphabetic();
    let is_rest = |one: char| is_start(one) || one.is_ascii_digit();
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(one) = chars.next() {
        let token = match one {
            ' ' => continue,
            '(' => Token::Open,
            ')' => Token::Close,
            ',' => Token::Comma,
            '=' => Token::Equals,
            '"' => {
                chars.by_ref().find(|one| *one == '"')?;
                Token::Text
            }
            _ if is_start(one) => {
                let is_raw = one == 'r' && chars.next_if_eq(&'#').is_some();
                let first = if is_raw {
                    chars.next().filter(|one| is_start(*one))?
                } else {
                    one
                };
                let mut name = String::from(first);
                while let Some(more) = chars.next_if(|one| is_rest(*one)) {
                    name.push(more);
                }
                Token::Name(name, is_raw)
            }
            _ => return None,
        };
        out.push(token);
    }
    Some(out)
}

/// The names of the predicates, or `None` where Cargo refuses the expression.
fn names_of(text: &str) -> Option<Vec<String>> {
    let mut tokens = tokens_of(text)?.into_iter().peekable();
    let mut names = Vec::new();
    // What is open: whether each takes one predicate, as `not` does, or a list.
    let mut open: Vec<bool> = Vec::new();
    loop {
        let Token::Name(name, is_raw) = tokens.next()? else {
            return None;
        };
        let is_single = name == "not";
        if !is_raw && (is_single || name == "all" || name == "any") {
            tokens.next_if_eq(&Token::Open)?;
            open.push(is_single);
            if is_single || tokens.peek() != Some(&Token::Close) {
                continue;
            }
        } else {
            if tokens.next_if_eq(&Token::Equals).is_some() {
                tokens.next_if_eq(&Token::Text)?;
            }
            names.push(name);
        }
        // After a predicate: what it closes, up to the `,` before the next.
        loop {
            let Some(is_single) = open.last().copied() else {
                return tokens.next().is_none().then_some(names);
            };
            let is_parted = !is_single && tokens.next_if_eq(&Token::Comma).is_some();
            if tokens.next_if_eq(&Token::Close).is_some() {
                open.pop();
            } else if is_parted {
                break;
            } else {
                return None;
            }
        }
    }
}

/// The names of the predicates in the key of a `target` table: none for a triple, and an error for what
/// Cargo refuses.
pub fn predicates_of(key: &str) -> Result<Vec<String>, String> {
    let Some(inside) = key
        .strip_prefix("cfg(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        let is_of_a_triple = |one: char| one.is_alphanumeric() || matches!(one, '_' | '-' | '.');
        return if key.chars().all(is_of_a_triple) {
            Ok(Vec::new())
        } else {
            Err(format!(
                "`[target.'{key}']` is neither a target nor a `cfg` that Cargo reads"
            ))
        };
    };
    names_of(inside).ok_or_else(|| format!("`[target.'{key}']` is no `cfg` that Cargo reads"))
}

#[cfg(test)]
mod tests {
    use super::predicates_of;

    /// Each as `cargo metadata` 1.100 takes it.
    #[test]
    fn it_names_the_predicates_of_what_cargo_reads() {
        let cases: [(&str, &[&str]); 14] = [
            ("wasm32-unknown-unknown", &[]),
            ("cfg(unix)", &["unix"]),
            ("cfg( unix )", &["unix"]),
            ("cfg(target_os = \"wasi\")", &["target_os"]),
            ("cfg(r#target_os=\"wasi\")", &["target_os"]),
            ("cfg(not(target_arch = \"x\"))", &["target_arch"]),
            (
                "cfg(all(unix, any(not(windows), feature = \"a, (b\"), test,))",
                &["unix", "windows", "feature", "test"],
            ),
            ("cfg(all())", &[]),
            ("cfg(not(any()))", &[]),
            ("cfg(any(all(), unix))", &["unix"]),
            ("cfg(feature = \"target_os\")", &["feature"]),
            (
                "cfg(all(feature = \"a#b\", target_os = \"x\"))",
                &["feature", "target_os"],
            ),
            ("cfg(true)", &["true"]),
            ("cfg(r#all)", &["all"]),
        ];
        for (key, names) in cases {
            assert_eq!(predicates_of(key).unwrap(), names, "{key}");
        }
    }

    #[test]
    fn it_refuses_what_cargo_refuses() {
        for key in [
            "cfg()",
            "cfg(target_os = )",
            "cfg(target_os = wasi)",
            "cfg(= \"a\")",
            "cfg(\"a\")",
            "cfg(all)",
            "cfg(all(,))",
            "cfg(all(unix,,windows))",
            "cfg(all(unix windows))",
            "cfg(not())",
            "cfg(not(unix, windows))",
            "cfg(not(unix,))",
            "cfg(unix, windows)",
            "cfg(unix))",
            "cfg(any(unix)",
            "cfg(feature = \"a)",
            "cfg(version(\"1\"))",
            "cfg(r#)",
            "cfg(unix?)",
            "cfg (unix)",
            " cfg(unix)",
            "cfg(unix",
            "unix or windows",
        ] {
            assert!(predicates_of(key).is_err(), "{key}");
        }
    }
}
