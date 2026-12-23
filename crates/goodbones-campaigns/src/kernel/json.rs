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
    use super::{Value, parse, stored};

    #[test]
    fn it_is_written_as_json_stringify_writes_it() {
        let text = "{\n  \"2\": -0.5,\n  \"b\": [],\n  \"a\": {},\n  \"c\": [\n    \"é\u{2028}\\u0001\\n\\\"\\\\\",\n    {\n      \"n\": 1e+21\n    },\n    0\n  ]\n}\n";
        let value = parse(
            "{\"b\":[],\"a\":{},\"2\":-0.5,\"c\":[\"é\u{2028}\\u0001\\n\\\"\\\\\",{\"n\":1e21},-0]}",
        );
        assert_eq!(value.map(|one| stored(&one)), Ok(text.to_owned()));
    }

    /// Doubles of every magnitude, each with its bits, as `JSON.stringify` writes them.
    /// The table is frozen: Node wrote it, so no run of this engine rewrites it.
    #[test]
    fn a_number_is_read_to_its_last_bit_and_written_as_json_stringify_writes_it() {
        let numbers = include_str!("../../tests/fixtures/numbers.txt");
        let mut read = 0;
        for line in numbers.lines() {
            let (bits, text) = line.split_once(' ').unwrap();
            let Ok(Value::Number(value)) = parse(text) else {
                panic!("{text} is a number");
            };
            assert_eq!(format!("{:016x}", value.to_bits()), bits, "{text}");
            assert_eq!(stored(&Value::Number(value)), format!("{text}\n"));
            read += 1;
        }
        assert!(read > 4000, "{read}");
        // Forms a hand may write, which are read and then written as JavaScript would.
        for (text, written) in [
            ("-0", "0\n"),
            ("100.0", "100\n"),
            ("1e21", "1e+21\n"),
            ("1E-7", "1e-7\n"),
            ("0.000001", "0.000001\n"),
            ("123456789012345678901", "123456789012345680000\n"),
            ("9007199254740993", "9007199254740992\n"),
        ] {
            assert_eq!(
                parse(text).map(|one| stored(&one)),
                Ok(written.to_owned()),
                "{text}"
            );
        }
    }
}
