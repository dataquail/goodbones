//! What `{name|filter}` makes of a captured value: a case, or a table of the manifest. A filter
//! never makes nothing of something, since a pattern with an empty value would match too much.

use std::fmt::Write as _;

use indexmap::IndexMap;

/// The manifest's `filters`: a table for each name.
pub type FilterTables = IndexMap<String, IndexMap<String, String>>;

/// Every case, by the word a pattern writes.
pub const CASES: &[&str] = &["pascal", "camel", "snake", "kebab", "lower", "upper"];

/// The name's words: what `_` and `-` part, and a capital that begins one, after a letter or a digit. The last of a run of
/// capitals begins the next word where a small letter follows, and a digit begins none.
fn words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in name.split(['_', '-']) {
        let chars: Vec<char> = part.chars().collect();
        let mut word = String::new();
        for (at, one) in chars.iter().enumerate() {
            let before = at.checked_sub(1).and_then(|at| chars.get(at));
            let begins = one.is_uppercase()
                && before.is_some_and(|before| {
                    before.is_alphanumeric()
                        && (!before.is_uppercase()
                            || chars.get(at + 1).is_some_and(|one| one.is_lowercase()))
                });
            if begins {
                out.push(std::mem::take(&mut word));
            }
            word.push(*one);
        }
        out.push(word);
    }
    out.retain(|one| !one.is_empty());
    out
}

fn capitalised(part: &str) -> String {
    let mut chars = part.chars();
    chars
        .next()
        .map_or_default(|first| first.to_uppercase().chain(chars).collect())
}

/// Each part between `_` and `-` capitalised, and the rest of it kept.
fn pascal(name: &str) -> String {
    name.split(['_', '-']).map(capitalised).collect()
}

/// As `pascal`, with the first word in small letters.
fn camel(name: &str) -> String {
    let name = name.trim_start_matches(['_', '-']);
    let first = words(name).into_iter().next().unwrap_or_default();
    let word = first.find(|one: char| !one.is_alphanumeric());
    let first = first.get(..word.unwrap_or(first.len())).unwrap_or_default();
    let rest = name.get(first.len()..).unwrap_or_default();
    // What follows inside the first part is a word already, and keeps its capital.
    format!("{}{}", first.to_lowercase(), pascal(rest))
}

fn joined(name: &str, by: &str) -> String {
    words(name).join(by).to_lowercase()
}

/// A name in one of [`CASES`]; `None` for another word. One of `_` and `-` alone has no words, and
/// stays what it is.
fn in_case(case: &str, name: &str) -> Option<String> {
    let made = match case {
        "pascal" => pascal(name),
        "camel" => camel(name),
        "snake" => joined(name, "_"),
        "kebab" => joined(name, "-"),
        "lower" => name.to_lowercase(),
        "upper" => name.to_uppercase(),
        _ => return None,
    };
    Some(if made.is_empty() {
        name.to_owned()
    } else {
        made
    })
}

fn is_name(text: &str) -> bool {
    text.starts_with(|one: char| one.is_ascii_alphabetic())
        && text.chars().all(|one| one.is_ascii_alphanumeric())
}

/// The characters that a pattern, or a lowered table, gives a meaning.
const MARKS: &str = "%,=|{}$\\";

fn escaped(text: &str) -> String {
    let mut out = String::new();
    for one in text.chars() {
        if MARKS.contains(one) {
            out.push('%');
            // Writing to a `String` cannot fail.
            let _ = write!(out, "{:02x}", u32::from(one));
        } else {
            out.push(one);
        }
    }
    out
}

fn unescaped(text: &str) -> String {
    let mut parts = text.split('%');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let mark = part
            .get(..2)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(mark) = mark {
            out.push(char::from(mark));
        }
        out.push_str(part.get(2..).unwrap_or_default());
    }
    out
}

/// A lowered rule holds its table whole, as `role=platform`, so that nothing else is handed on.
fn lowered_table(table: &IndexMap<String, String>) -> String {
    if table.is_empty() {
        return "=".to_owned();
    }
    let entries = table.iter();
    entries
        .map(|(from, to)| format!("{}={}", escaped(from), escaped(to)))
        .collect::<Vec<_>>()
        .join(",")
}

/// What a lowered filter makes of a value: a case's word, or a table written out.
pub fn apply(lowered: &str, value: &str) -> String {
    if let Some(made) = in_case(lowered, value) {
        return made;
    }
    let key = escaped(value);
    let found = lowered
        .split(',')
        .filter_map(|one| one.split_once('='))
        .find(|(from, _)| !from.is_empty() && *from == key);
    let Some((_, to)) = found else {
        return value.to_owned();
    };
    unescaped(to)
}

/// The filters a pattern may name.
#[derive(Debug, Clone, Copy, Default)]
pub struct Filters<'t> {
    tables: Option<&'t FilterTables>,
}

impl<'t> Filters<'t> {
    pub fn of(tables: Option<&'t FilterTables>) -> Self {
        Self { tables }
    }

    /// The filter as a lowered rule holds it, or why there is none of that name.
    pub fn lowered(&self, name: &str) -> Result<String, String> {
        if CASES.contains(&name) {
            return Ok(name.to_owned());
        }
        let table = self.tables.and_then(|tables| tables.get(name));
        table.map(lowered_table).ok_or_else(|| {
            let hint = self.nearest(name).map_or_else(
                || "For one of several names, write a list of patterns".to_owned(),
                |meant| format!("Did you mean `{meant}`?"),
            );
            format!(
                "`{name}` is no filter: there are {}, and the tables under `filters`. {hint}",
                CASES.join(", ")
            )
        })
    }

    /// The filter that `written` is another spelling of, as `snake_case` is of `snake`.
    pub fn nearest(&self, written: &str) -> Option<&str> {
        fn plain(name: &str) -> String {
            let name: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
            let name = name.to_ascii_lowercase();
            name.strip_suffix("case").unwrap_or(&name).to_owned()
        }
        let tables = self.tables.into_iter().flat_map(IndexMap::keys);
        let mut all = CASES.iter().copied().chain(tables.map(String::as_str));
        all.find(|one| plain(one) == plain(written))
    }
}

/// What is wrong with the manifest's `filters`, a sentence for each.
pub fn filter_refusals(tables: &FilterTables) -> Vec<String> {
    let mut out = Vec::new();
    for (name, table) in tables {
        if CASES.contains(&name.as_str()) {
            out.push(format!(
                "`filters.{name}` has the name of a case. Give the table another."
            ));
        } else if !is_name(name) {
            out.push(format!(
                "`filters.{name}` cannot be written in a pattern: a name is letters and digits, and begins with a letter."
            ));
        }
        for (from, _) in table.iter().filter(|(_, to)| to.is_empty()) {
            out.push(format!(
                "`filters.{name}.{from}` is empty, and a pattern filled with nothing matches too much. Write what `{from}` stands for, or leave it out to keep it as it is."
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(case: &str, names: &[(&str, &str)]) {
        for (name, expected) in names {
            assert_eq!(in_case(case, name).unwrap(), *expected, "{case} of {name}");
            assert_eq!(
                in_case(case, expected).unwrap(),
                *expected,
                "{case} of {expected}, which is in it already"
            );
        }
    }

    #[test]
    fn a_capital_begins_a_word_after_a_letter_or_a_digit_alone() {
        for (name, kebab, camel) in [
            ("User.Service", "user.service", "user.Service"),
            ("(Auth)", "(auth)", "(Auth)"),
            ("[Slug]", "[slug]", "[Slug]"),
            ("$Foo", "$foo", "$Foo"),
            ("v2Item", "v2-item", "v2Item"),
        ] {
            assert_eq!(in_case("kebab", name).unwrap(), kebab);
            assert_eq!(in_case("snake", name).unwrap(), kebab.replace('-', "_"));
            assert_eq!(in_case("camel", name).unwrap(), camel);
        }
    }

    /// The table of the docs' page on patterns.
    #[test]
    fn the_cases_as_the_docs_show_them() {
        made(
            "pascal",
            &[
                ("todo_item", "TodoItem"),
                ("todo-item2", "TodoItem2"),
                ("TodoItem", "TodoItem"),
                ("HTTPServer", "HTTPServer"),
            ],
        );
        made(
            "camel",
            &[
                ("todo_item", "todoItem"),
                ("todo-item2", "todoItem2"),
                ("TodoItem", "todoItem"),
                ("HTTPServer", "httpServer"),
            ],
        );
        made(
            "snake",
            &[
                ("todo_item", "todo_item"),
                ("todo-item2", "todo_item2"),
                ("TodoItem", "todo_item"),
                ("HTTPServer", "http_server"),
            ],
        );
        made(
            "kebab",
            &[
                ("todo_item", "todo-item"),
                ("todo-item2", "todo-item2"),
                ("TodoItem", "todo-item"),
                ("HTTPServer", "http-server"),
            ],
        );
        made(
            "lower",
            &[
                ("todo_item", "todo_item"),
                ("todo-item2", "todo-item2"),
                ("TodoItem", "todoitem"),
                ("HTTPServer", "httpserver"),
            ],
        );
        made(
            "upper",
            &[
                ("todo_item", "TODO_ITEM"),
                ("todo-item2", "TODO-ITEM2"),
                ("TodoItem", "TODOITEM"),
                ("HTTPServer", "HTTPSERVER"),
            ],
        );
    }

    #[test]
    fn each_case() {
        made(
            "pascal",
            &[
                ("todo", "Todo"),
                ("todo_item", "TodoItem"),
                ("todo-item", "TodoItem"),
                ("todoItem", "TodoItem"),
                ("sha2_digest", "Sha2Digest"),
                ("s3", "S3"),
                ("v_2x", "V2x"),
                ("HTTPServer", "HTTPServer"),
                ("_a__b_", "AB"),
                ("étude", "Étude"),
            ],
        );
        made(
            "camel",
            &[
                ("todo", "todo"),
                ("todo_item", "todoItem"),
                ("Todo-Item", "todoItem"),
                ("TodoItem", "todoItem"),
                ("sha2_digest", "sha2Digest"),
                ("HTTPServer", "httpServer"),
                ("URL", "url"),
                ("_a_b", "aB"),
            ],
        );
        made(
            "snake",
            &[
                ("todo_item", "todo_item"),
                ("TodoItem", "todo_item"),
                ("todo-item", "todo_item"),
                ("sha2Digest", "sha2_digest"),
                ("todo2item", "todo2item"),
                ("HTTPServer", "http_server"),
                ("_a__b", "a_b"),
            ],
        );
        made("kebab", &[("TodoItem", "todo-item"), ("a_b2", "a-b2")]);
        made("lower", &[("Todo_Item2", "todo_item2")]);
        made("upper", &[("todo_item2", "TODO_ITEM2")]);
    }

    #[test]
    fn a_name_without_words_stays() {
        for case in CASES {
            assert_eq!(in_case(case, "__").as_deref(), Some("__"), "{case}");
        }
    }

    #[test]
    fn a_table_keeps_what_it_does_not_name() {
        let table: IndexMap<String, String> = [
            ("role", "platform"),
            ("a,b", "x=%7c|{$}"),
            ("c", "platform"),
        ]
        .into_iter()
        .map(|(from, to)| (from.to_owned(), to.to_owned()))
        .collect();
        let lowered = lowered_table(&table);
        assert!(lowered.starts_with("role=platform,"));
        assert_eq!(apply(&lowered, "role"), "platform");
        assert_eq!(apply(&lowered, "c"), "platform");
        assert_eq!(apply(&lowered, "a,b"), "x=%7c|{$}");
        assert_eq!(apply(&lowered, "todo"), "todo");
        assert_eq!(apply(&lowered_table(&IndexMap::new()), "todo"), "todo");
    }

    #[test]
    fn tables_that_no_pattern_could_use_are_refused() {
        let table = |to: &str| IndexMap::from([("a".to_owned(), to.to_owned())]);
        let tables = FilterTables::from([
            ("snake".to_owned(), table("b")),
            ("a_b".to_owned(), table("b")),
            ("fine".to_owned(), table("b")),
            ("holes".to_owned(), table("")),
        ]);
        assert_eq!(filter_refusals(&tables).len(), 3);
        assert!(Filters::of(Some(&tables)).lowered("fine").is_ok());
        assert!(Filters::of(Some(&tables)).lowered("nope").is_err());
        assert!(Filters::default().lowered("pascal").is_ok());
    }
}
