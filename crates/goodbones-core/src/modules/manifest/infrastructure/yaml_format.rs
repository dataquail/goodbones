//! A manifest value as a YAML document (`formatManifestYaml`): what `yaml@2.9.0`'s
//! `stringify(value, { lineWidth: 100, blockQuote: "literal", schema: "core" })` writes, byte for
//! byte, for the values a manifest holds. `architecture infer` and `migrate` write with it.
//!
//! The port follows `yaml/dist/stringify/*` line by line, narrowed to what a plain JavaScript value
//! produces: no comments, anchors, tags or flow collections (a created collection is block, and an
//! empty one prints as `[]` or `{}`). Lengths and folding positions count UTF-16 code units, as
//! JavaScript's do.

use std::collections::HashSet;
use std::sync::OnceLock;

use crate::kernel::js_regex::JsRegex;
use crate::kernel::value::{Value, js_number, json_quote};

const LINE_WIDTH: i64 = 100;
const MIN_CONTENT_WIDTH: i64 = 20;
const DOUBLE_QUOTED_MIN_MULTI_LINE_LENGTH: usize = 40;
const INDENT_STEP: &str = "  ";

/// The value as a YAML document, ending in a newline.
pub fn format_manifest_yaml(value: &Value) -> String {
    let context = Context::default();
    format!("{}\n", node(value, &context))
}

#[derive(Debug, Clone, Default)]
struct Context {
    indent: String,
    implicit_key: bool,
    indent_at_start: Option<i64>,
    force_block_indent: bool,
}

struct Patterns {
    plain_refused: Option<JsRegex>,
    document_marker: Option<JsRegex>,
    space_around_newline: Option<JsRegex>,
    block_trailing_space: Option<JsRegex>,
    /// The core schema's tags other than `str`, each of which would read a plain scalar as
    /// something else.
    core_tags: Vec<JsRegex>,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| Patterns {
        plain_refused: JsRegex::new(
            r#"^[\n\t ,[\]{}#&*!|>'"%@`]|^[?-]$|^[?-][ \t]|[\n:][ \t]|[ \t]\n|[\n\t ]#|[\n\t :]$"#,
        )
        .ok(),
        document_marker: JsRegex::with_flags(r"^(%|---|\.\.\.)", "m").ok(),
        space_around_newline: JsRegex::new(r"[ \t]\n|\n[ \t]").ok(),
        block_trailing_space: JsRegex::new(r"\n[\t ]+$").ok(),
        core_tags: [
            r"^(?:~|[Nn]ull|NULL)?$",
            r"^(?:[Tt]rue|TRUE|[Ff]alse|FALSE)$",
            r"^0o[0-7]+$",
            r"^[-+]?[0-9]+$",
            r"^0x[0-9a-fA-F]+$",
            r"^(?:[-+]?\.(?:inf|Inf|INF)|\.nan|\.NaN|\.NAN)$",
            r"^[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)[eE][-+]?[0-9]+$",
            r"^[-+]?(?:\.[0-9]+|[0-9]+\.[0-9]*)$",
        ]
        .iter()
        .filter_map(|source| JsRegex::new(source).ok())
        .collect(),
    })
}

fn tests(pattern: Option<&JsRegex>, text: &str) -> bool {
    pattern.is_some_and(|pattern| pattern.test(text))
}

fn contains_document_marker(text: &str) -> bool {
    tests(patterns().document_marker.as_ref(), text)
}

fn length(text: &str) -> i64 {
    i64::try_from(text.encode_utf16().count()).unwrap_or(i64::MAX)
}

fn node(value: &Value, context: &Context) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(true) => "true".to_owned(),
        Value::Bool(false) => "false".to_owned(),
        Value::Number(number) => number_of(*number),
        Value::String(text) => string(text, context),
        Value::Array(items) => {
            let item_context = Context {
                indent: format!("{}{INDENT_STEP}", context.indent),
                ..context.clone()
            };
            let lines: Vec<String> = items
                .iter()
                .map(|item| format!("- {}", node(item, &item_context)))
                .collect();
            block_collection(&lines, context, "[]")
        }
        Value::Object(object) => {
            let item_context = context.clone();
            let lines: Vec<String> = object
                .iter()
                .map(|(key, value)| pair(key, value, &item_context))
                .collect();
            block_collection(&lines, context, "{}")
        }
    }
}

/// `stringifyNumber`, the core schema's `int` and `float` tags alike: `JSON.stringify`'s digits,
/// `-0` kept, and the YAML spellings of the infinities and NaN.
fn number_of(number: f64) -> String {
    if number.is_nan() {
        ".nan".to_owned()
    } else if number.is_infinite() {
        if number < 0.0 { "-.inf" } else { ".inf" }.to_owned()
    } else if number == 0.0 && number.is_sign_negative() {
        "-0".to_owned()
    } else {
        js_number(number)
    }
}

fn block_collection(lines: &[String], context: &Context, empty: &str) -> String {
    let mut lines = lines.iter();
    let Some(first) = lines.next() else {
        return empty.to_owned();
    };
    let mut out = first.clone();
    for line in lines {
        if line.is_empty() {
            out.push('\n');
        } else {
            out.push('\n');
            out.push_str(&context.indent);
            out.push_str(line);
        }
    }
    out
}

fn pair(key: &str, value: &Value, context: &Context) -> String {
    let key_context = Context {
        implicit_key: true,
        indent: format!("{}{INDENT_STEP}", context.indent),
        ..context.clone()
    };
    let key_text = string(key, &key_context);
    let explicit_key = length(&key_text) > 1024;
    let mut out = if explicit_key {
        format!("? {key_text}\n{}:", context.indent)
    } else {
        format!("{key_text}:")
    };
    let is_collection = matches!(value, Value::Array(_) | Value::Object(_));
    let mut value_context = Context {
        implicit_key: false,
        ..key_context
    };
    if !explicit_key && !is_collection {
        value_context.indent_at_start = Some(length(&out) + 1);
    }
    let value_text = node(value, &value_context);
    let mut space = " ".to_owned();
    if !explicit_key && is_collection {
        let empty = match value {
            Value::Array(items) => items.is_empty(),
            Value::Object(object) => object.is_empty(),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => false,
        };
        if value_text.contains('\n') || !empty {
            space = format!("\n{}", value_context.indent);
        }
    } else if value_text.is_empty() || value_text.starts_with('\n') {
        space = String::new();
    }
    out.push_str(&space);
    out.push_str(&value_text);
    out
}

fn has_control_character(text: &str) -> bool {
    text.chars().any(|one| {
        let code = u32::from(one);
        code <= 0x08 || (0x0b..=0x1f).contains(&code) || (0x7f..=0x9f).contains(&code)
    })
}

fn string(text: &str, context: &Context) -> String {
    if has_control_character(text) {
        double_quoted(text, context)
    } else {
        plain(text, context)
    }
}

/// Each run of newlines followed by `suffix` (`.replace(/\n+/g, "$&" + suffix)`).
fn after_newline_runs(text: &str, suffix: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(one) = chars.next() {
        out.push(one);
        if one == '\n' && chars.peek() != Some(&'\n') {
            out.push_str(suffix);
        }
    }
    out
}

fn plain(text: &str, context: &Context) -> String {
    if context.implicit_key && text.contains('\n') {
        return quoted(text, context);
    }
    if tests(patterns().plain_refused.as_ref(), text) {
        return if context.implicit_key || !text.contains('\n') {
            quoted(text, context)
        } else {
            block(text, context)
        };
    }
    if !context.implicit_key && text.contains('\n') {
        return block(text, context);
    }
    if contains_document_marker(text) {
        if context.indent.is_empty() {
            let forced = Context {
                force_block_indent: true,
                ..context.clone()
            };
            return block(text, &forced);
        } else if context.implicit_key && context.indent == INDENT_STEP {
            return quoted(text, context);
        }
    }
    let out = after_newline_runs(text, &format!("\n{}", context.indent));
    if patterns().core_tags.iter().any(|tag| tag.test(&out)) {
        return quoted(text, context);
    }
    if context.implicit_key {
        out
    } else {
        fold(&out, &context.indent, Fold::Flow, context.indent_at_start)
    }
}

fn quoted(text: &str, context: &Context) -> String {
    if text.contains('"') && !text.contains('\'') {
        single_quoted(text, context)
    } else {
        double_quoted(text, context)
    }
}

fn quote_indent(text: &str, context: &Context) -> String {
    if !context.indent.is_empty() {
        context.indent.clone()
    } else if contains_document_marker(text) {
        INDENT_STEP.to_owned()
    } else {
        String::new()
    }
}

fn single_quoted(text: &str, context: &Context) -> String {
    if (context.implicit_key && text.contains('\n'))
        || tests(patterns().space_around_newline.as_ref(), text)
    {
        return double_quoted(text, context);
    }
    let indent = quote_indent(text, context);
    let out = format!(
        "'{}'",
        after_newline_runs(&text.replace('\'', "''"), &format!("\n{indent}"))
    );
    if context.implicit_key {
        out
    } else {
        fold(&out, &indent, Fold::Flow, context.indent_at_start)
    }
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn unit(units: &[u16], at: i64) -> Option<u16> {
    usize::try_from(at)
        .ok()
        .and_then(|at| units.get(at).copied())
}

fn range(units: &[u16], from: i64, to: i64) -> &[u16] {
    let length = i64::try_from(units.len()).unwrap_or(i64::MAX);
    let from = usize::try_from(from.clamp(0, length)).unwrap_or(0);
    let to = usize::try_from(to.clamp(0, length)).unwrap_or(0);
    units.get(from..to.max(from)).unwrap_or(&[])
}

const fn ascii(byte: u8) -> u16 {
    byte as u16
}

fn double_quoted(text: &str, context: &Context) -> String {
    let json = units(&json_quote(text));
    let implicit_key = context.implicit_key;
    let indent = quote_indent(text, context);
    let backslash = ascii(b'\\');
    let mut out: Vec<u16> = Vec::new();
    let mut start: i64 = 0;
    let mut i: i64 = 0;
    while let Some(mut ch) = unit(&json, i) {
        if ch == ascii(b' ')
            && unit(&json, i + 1) == Some(backslash)
            && unit(&json, i + 2) == Some(ascii(b'n'))
        {
            // A space before a newline is escaped, or folding would eat it.
            out.extend_from_slice(range(&json, start, i));
            out.extend(units("\\ "));
            i += 1;
            start = i;
            ch = backslash;
        }
        if ch == backslash {
            match unit(&json, i + 1) {
                Some(next) if next == ascii(b'u') => {
                    out.extend_from_slice(range(&json, start, i));
                    let code = String::from_utf16_lossy(range(&json, i + 2, i + 6));
                    match code.as_str() {
                        "0000" => out.extend(units("\\0")),
                        "0007" => out.extend(units("\\a")),
                        "000b" => out.extend(units("\\v")),
                        "001b" => out.extend(units("\\e")),
                        "0085" => out.extend(units("\\N")),
                        "00a0" => out.extend(units("\\_")),
                        "2028" => out.extend(units("\\L")),
                        "2029" => out.extend(units("\\P")),
                        _ => {
                            if let Some(low) = code.strip_prefix("00") {
                                out.extend(units(&format!("\\x{low}")));
                            } else {
                                out.extend_from_slice(range(&json, i, i + 6));
                            }
                        }
                    }
                    i += 5;
                    start = i + 1;
                }
                Some(next) if next == ascii(b'n') => {
                    if implicit_key
                        || unit(&json, i + 2) == Some(ascii(b'"'))
                        || json.len() < DOUBLE_QUOTED_MIN_MULTI_LINE_LENGTH
                    {
                        i += 1;
                    } else {
                        // Folding eats the first newline.
                        out.extend_from_slice(range(&json, start, i));
                        out.extend(units("\n\n"));
                        while unit(&json, i + 2) == Some(backslash)
                            && unit(&json, i + 3) == Some(ascii(b'n'))
                            && unit(&json, i + 4) != Some(ascii(b'"'))
                        {
                            out.push(ascii(b'\n'));
                            i += 2;
                        }
                        out.extend(units(&indent));
                        // A space after a newline is escaped, or folding would eat it.
                        if unit(&json, i + 2) == Some(ascii(b' ')) {
                            out.push(backslash);
                        }
                        i += 1;
                        start = i + 1;
                    }
                }
                _ => i += 1,
            }
        }
        i += 1;
    }
    let out = if start > 0 {
        out.extend_from_slice(range(&json, start, i64::MAX));
        String::from_utf16_lossy(&out)
    } else {
        String::from_utf16_lossy(&json)
    };
    if implicit_key {
        out
    } else {
        fold(&out, &indent, Fold::Quoted, context.indent_at_start)
    }
}

/// A literal block scalar (`blockString` with `blockQuote: "literal"`).
fn block(text: &str, context: &Context) -> String {
    if tests(patterns().block_trailing_space.as_ref(), text) {
        return quoted(text, context);
    }
    let indent = if !context.indent.is_empty() {
        context.indent.clone()
    } else if context.force_block_indent || contains_document_marker(text) {
        INDENT_STEP.to_owned()
    } else {
        String::new()
    };
    if text.is_empty() {
        return "|\n".to_owned();
    }
    let chars: Vec<char> = text.chars().collect();

    // Chomping, from the whitespace the value ends in.
    let mut end_start = chars.len();
    while end_start > 0 {
        match chars.get(end_start - 1) {
            Some('\n' | '\t' | ' ') => end_start -= 1,
            _ => break,
        }
    }
    let mut end: Vec<char> = chars.get(end_start..).unwrap_or(&[]).to_vec();
    let mut value: Vec<char> = chars.get(..end_start).unwrap_or(&[]).to_vec();
    let chomp = match end.iter().position(|one| *one == '\n') {
        None => "-",
        Some(at) if end_start == 0 || at + 1 != end.len() => "+",
        Some(_) => "",
    };
    let mut end_text = String::new();
    if !end.is_empty() {
        if end.last() == Some(&'\n') {
            end.pop();
        }
        // `end.replace(/(^|(?<!\n))\n+(?!\n|$)/g, "$&" + indent)`: a run of newlines that is not
        // the end.
        let mut index = 0;
        while let Some(one) = end.get(index) {
            end_text.push(*one);
            if *one == '\n' && end.get(index + 1).is_some_and(|next| *next != '\n') {
                end_text.push_str(&indent);
            }
            index += 1;
        }
    }
    if end_start == 0 {
        // The whole value was whitespace: the chomp saw it all, and nothing is left before it.
        value.clear();
    }

    // The indentation indicator, from the whitespace the value starts with.
    let mut start_with_space = false;
    let mut start_newline: Option<usize> = None;
    for (at, one) in value.iter().enumerate() {
        match one {
            ' ' => start_with_space = true,
            '\n' => start_newline = Some(at),
            _ => break,
        }
    }
    let start_length = start_newline.map_or(0, |at| at + 1);
    let start: String = value.iter().take(start_length).collect();
    let rest: String = value.iter().skip(start_length).collect();
    let start = after_newline_runs(&start, &indent);
    let indent_size = if indent.is_empty() { "1" } else { "2" };
    let header = format!("{}{chomp}", if start_with_space { indent_size } else { "" });
    let rest = after_newline_runs(&rest, &indent);
    format!("|{header}\n{indent}{start}{rest}{end_text}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fold {
    Flow,
    Quoted,
}

fn is_blank(unit: Option<u16>) -> bool {
    matches!(unit, Some(one) if one == ascii(b' ') || one == ascii(b'\n') || one == ascii(b'\t'))
}

/// `foldFlowLines` in the `flow` and `quoted` modes, at a line width of 100.
fn fold(text: &str, indent: &str, mode: Fold, indent_at_start: Option<i64>) -> String {
    let text_units = units(text);
    let text_length = i64::try_from(text_units.len()).unwrap_or(i64::MAX);
    let indent_length = length(indent);
    let end_step = (1 + MIN_CONTENT_WIDTH).max(1 + LINE_WIDTH - indent_length);
    if text_length <= end_step {
        return text.to_owned();
    }
    let backslash = ascii(b'\\');
    let mut folds: Vec<i64> = Vec::new();
    let mut escaped_folds: HashSet<i64> = HashSet::new();
    let mut end = LINE_WIDTH - indent_length;
    if let Some(at_start) = indent_at_start {
        if at_start > LINE_WIDTH - MIN_CONTENT_WIDTH.max(2) {
            folds.push(0);
        } else {
            end = LINE_WIDTH - at_start;
        }
    }
    let mut split: Option<i64> = None;
    let mut prev: Option<u16> = None;
    let mut i: i64 = -1;
    let mut escape_start: i64 = -1;
    let mut escape_end: i64 = -1;
    loop {
        i += 1;
        let Some(mut ch) = unit(&text_units, i) else {
            break;
        };
        let mut current = Some(ch);
        if mode == Fold::Quoted && ch == backslash {
            escape_start = i;
            match unit(&text_units, i + 1) {
                Some(next) if next == ascii(b'x') => i += 3,
                Some(next) if next == ascii(b'u') => i += 5,
                Some(next) if next == ascii(b'U') => i += 9,
                _ => i += 1,
            }
            escape_end = i;
        }
        if ch == ascii(b'\n') {
            end = i + indent_length + end_step;
            split = None;
        } else {
            if ch == ascii(b' ') && prev.is_some() && !is_blank(prev) {
                // A space between two non-spaces can become a newline and the indent.
                let next = unit(&text_units, i + 1);
                if next.is_some() && !is_blank(next) {
                    split = Some(i);
                }
            }
            if i >= end {
                if let Some(at) = split.filter(|at| *at != 0) {
                    folds.push(at);
                    end = at + end_step;
                    split = None;
                } else if mode == Fold::Quoted {
                    // Whitespace collected at the end may stretch past the line width.
                    while prev == Some(ascii(b' ')) || prev == Some(ascii(b'\t')) {
                        prev = current;
                        i += 1;
                        current = unit(&text_units, i);
                    }
                    // Account for a newline escape, but never break the escape before it.
                    let at = if i > escape_end + 1 {
                        i - 2
                    } else {
                        escape_start - 1
                    };
                    if escaped_folds.contains(&at) {
                        return text.to_owned();
                    }
                    folds.push(at);
                    escaped_folds.insert(at);
                    end = at + end_step;
                    split = None;
                }
            }
        }
        if let Some(one) = current {
            ch = one;
            prev = Some(ch);
        } else {
            prev = None;
        }
    }
    let Some(first) = folds.first() else {
        return text.to_owned();
    };
    let mut out: Vec<u16> = range(&text_units, 0, *first).to_vec();
    let indent_units = units(indent);
    for (index, at) in folds.iter().enumerate() {
        let until = match folds.get(index + 1) {
            Some(next) if *next != 0 => *next,
            _ => text_length,
        };
        if *at == 0 {
            out = vec![ascii(b'\n')];
            out.extend_from_slice(&indent_units);
            out.extend_from_slice(range(&text_units, 0, until));
        } else {
            if mode == Fold::Quoted && escaped_folds.contains(at) {
                if let Some(one) = unit(&text_units, *at) {
                    out.push(one);
                }
                out.push(backslash);
            }
            out.push(ascii(b'\n'));
            out.extend_from_slice(&indent_units);
            out.extend_from_slice(range(&text_units, at + 1, until));
        }
    }
    String::from_utf16_lossy(&out)
}

#[cfg(test)]
mod tests {
    use super::format_manifest_yaml;
    use crate::kernel::value::Value;

    fn object(entries: &[(&str, Value)]) -> Value {
        Value::Object(
            entries
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect(),
        )
    }

    fn text(value: &str) -> Value {
        Value::String(value.to_owned())
    }

    #[test]
    fn it_writes_maps_lists_and_scalars_in_block_style() {
        let value = object(&[
            ("resolve", object(&[("unresolved", text("off"))])),
            ("list", Value::Array(vec![text("a"), Value::Number(1.0)])),
            ("empty", Value::Array(vec![])),
            ("none", object(&[])),
            ("flag", Value::Bool(true)),
            ("nothing", Value::Null),
            ("ratio", Value::Number(0.47)),
            (
                "nested",
                Value::Array(vec![object(&[("a", text("b")), ("c", text("d"))])]),
            ),
        ]);
        assert_eq!(
            format_manifest_yaml(&value),
            "resolve:\n  unresolved: off\nlist:\n  - a\n  - 1\nempty: []\nnone: {}\nflag: true\nnothing: null\nratio: 0.47\nnested:\n  - a: b\n    c: d\n"
        );
    }

    #[test]
    fn it_quotes_what_the_core_schema_would_read_as_something_else() {
        let value = object(&[
            ("a", text("true")),
            ("b", text("12")),
            ("c", text("null")),
            ("d", text("")),
            ("e", text("src/**")),
            ("f", text("*.ts")),
            ("g", text("it's")),
            ("h", text("x: \"y\"")),
            ("i", text("a: b")),
            ("j", text("x #y")),
        ]);
        assert_eq!(
            format_manifest_yaml(&value),
            "a: \"true\"\nb: \"12\"\nc: \"null\"\nd: \"\"\ne: src/**\nf: \"*.ts\"\ng: it's\nh: 'x: \"y\"'\ni: \"a: b\"\nj: \"x #y\"\n"
        );
    }

    #[test]
    fn numbers_json_cannot_carry_print_as_the_yaml_package_prints_them() {
        let value = object(&[
            ("a", Value::Number(-0.0)),
            ("b", Value::Number(f64::INFINITY)),
            ("c", Value::Number(f64::NEG_INFINITY)),
            ("d", Value::Number(f64::NAN)),
        ]);
        assert_eq!(
            format_manifest_yaml(&value),
            "a: -0\nb: .inf\nc: -.inf\nd: .nan\n"
        );
    }

    #[test]
    fn a_multi_line_string_is_a_literal_block() {
        let value = object(&[("source", text("export const a = 1;\nexport const b = 2;\n"))]);
        assert_eq!(
            format_manifest_yaml(&value),
            "source: |\n  export const a = 1;\n  export const b = 2;\n"
        );
    }
}
