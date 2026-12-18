//! JSON as the family's files keep it: `JSON.stringify(value, null, 2)` and a trailing newline,
//! so a ledger either engine saves is the same bytes.

use goodbones_core::kernel::value::{Value, js_number, json_quote};

/// The text of a stored file.
pub fn stored(value: &Value) -> String {
    let mut out = String::new();
    write(value, 0, &mut out);
    out.push('\n');
    out
}

fn indent(depth: usize, out: &mut String) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write(value: &Value, depth: usize, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(one) => out.push_str(if *one { "true" } else { "false" }),
        // `JSON.stringify` writes a number that is none as `null`, and `-0` as `0`.
        Value::Number(one) if !one.is_finite() => out.push_str("null"),
        Value::Number(one) => out.push_str(&js_number(*one)),
        Value::String(text) => out.push_str(&json_quote(text)),
        Value::Array(items) if items.is_empty() => out.push_str("[]"),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                indent(depth + 1, out);
                write(item, depth + 1, out);
            }
            indent(depth, out);
            out.push(']');
        }
        Value::Object(object) if object.is_empty() => out.push_str("{}"),
        Value::Object(object) => {
            out.push('{');
            for (index, (key, item)) in object.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                indent(depth + 1, out);
                out.push_str(&json_quote(key));
                out.push_str(": ");
                write(item, depth + 1, out);
            }
            indent(depth, out);
            out.push('}');
        }
    }
}

/// The text of a stored file as JSON, or why it is not. The position is worded by this parser,
/// not V8's.
pub fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str::<serde_json::Value>(text)
        .map(|value| Value::from_serde(&value))
        .map_err(|error| format!("SyntaxError: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{parse, stored};

    #[test]
    fn it_is_written_as_json_stringify_writes_it() {
        let text = "{\n  \"2\": -0.5,\n  \"b\": [],\n  \"a\": {},\n  \"c\": [\n    \"é\u{2028}\\u0001\\n\\\"\\\\\",\n    {\n      \"n\": 1e+21\n    },\n    0\n  ]\n}\n";
        let value = parse(
            "{\"b\":[],\"a\":{},\"2\":-0.5,\"c\":[\"é\u{2028}\\u0001\\n\\\"\\\\\",{\"n\":1e21},-0]}",
        );
        assert_eq!(value.map(|one| stored(&one)), Ok(text.to_owned()));
    }
}
