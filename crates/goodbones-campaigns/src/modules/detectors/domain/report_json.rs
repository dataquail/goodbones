//! A JSON report read as `JSON.parse` reads one, where `serde_json` is stricter: a `\ud83d` with
//! no pair is a legal string, and a document may nest as deep as it likes.
//!
//! The text is validated whole first, by `serde_json`'s own scanner, which keeps its stack on the
//! heap and has no depth limit. It is then rewritten into text `serde_json` reads into values:
//!
//! - half a surrogate pair becomes [`MARK`] and its four hex digits, which [`units_of`] turns back
//!   into the unit. A real `MARK` is written as the mark and `0000`, so nothing is confused.
//! - whatever nests past [`DEEPEST`] becomes `null`. A report's fields are a handful of levels
//!   down, so nothing that is read is lost, and neither reading nor dropping the value recurses
//!   further than that.

use serde::de::IgnoredAny;
use serde_json::Value as Json;

/// A noncharacter, which no report has a reason to hold.
const MARK: char = '\u{10FFFF}';
/// `MARK` as a surrogate pair, the way an escape spells it.
const MARK_PAIR: (u16, u16) = (0xDBFF, 0xDFFF);
const DEEPEST: usize = 64;

pub fn parse(text: &str) -> Result<Json, serde_json::Error> {
    serde_json::from_str::<IgnoredAny>(text)?;
    serde_json::from_str(&rewritten(text))
}

/// The UTF-16 units of a string [`parse`] answered.
pub fn units_of(text: &str) -> Vec<u16> {
    let mut units = Vec::with_capacity(text.len());
    let mut rest = text.chars();
    while let Some(one) = rest.next() {
        if one != MARK {
            units.extend(one.encode_utf16(&mut [0; 2]).iter());
            continue;
        }
        let digits: String = rest.by_ref().take(4).collect();
        match u16::from_str_radix(&digits, 16) {
            Ok(unit) if unit != 0 => units.push(unit),
            _ => units.extend([MARK_PAIR.0, MARK_PAIR.1]),
        }
    }
    units
}

/// The unit a `\uXXXX` at `at` (its backslash) spells.
fn escaped_unit(text: &str, at: usize) -> Option<u16> {
    let digits = text.get(at..at + 6)?.strip_prefix("\\u")?;
    u16::from_str_radix(digits, 16).ok()
}

/// Valid JSON, rewritten as the module says.
fn rewritten(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut chars = text.char_indices();
    while let Some((at, one)) = chars.next() {
        // What is nested too deep is dropped, strings and all, once its `null` is written.
        let kept = depth <= DEEPEST;
        if in_string {
            if one == '\\' {
                let unit = escaped_unit(text, at);
                let low =
                    escaped_unit(text, at + 6).filter(|next| (0xDC00..=0xDFFF).contains(next));
                let (length, written) = match (unit, low) {
                    (Some(high @ 0xD800..=0xDBFF), Some(low)) if (high, low) == MARK_PAIR => {
                        (12, Some(format!("{MARK}0000")))
                    }
                    (Some(0xD800..=0xDBFF), Some(_)) => (12, None),
                    (Some(half @ 0xD800..=0xDFFF), _) => (6, Some(format!("{MARK}{half:04x}"))),
                    (Some(_), _) => (6, None),
                    (None, _) => (2, None),
                };
                if kept {
                    match written {
                        Some(written) => out.push_str(&written),
                        None => out.push_str(text.get(at..at + length).unwrap_or_default()),
                    }
                }
                // Every character of an escape is one byte.
                for _ in 1..length {
                    chars.next();
                }
                continue;
            }
            in_string = one != '"';
            if kept {
                out.push(one);
                if one == MARK {
                    out.push_str("0000");
                }
            }
            continue;
        }
        match one {
            '[' | '{' => {
                depth += 1;
                if depth <= DEEPEST {
                    out.push(one);
                } else if depth == DEEPEST + 1 {
                    out.push_str("null");
                }
            }
            ']' | '}' => {
                depth = depth.saturating_sub(1);
                if kept {
                    out.push(one);
                }
            }
            _ => {
                in_string = one == '"';
                if kept {
                    out.push(one);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{parse, units_of};

    fn read(text: &str) -> Vec<u16> {
        parse(text)
            .expect("valid JSON")
            .as_str()
            .map(units_of)
            .expect("a string")
    }

    #[test]
    fn keeps_every_unit_a_string_spells() {
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(read(r#""a\ud83d""#), [0x61, 0xd83d]);
        assert_eq!(read(r#""\ude00b""#), [0xde00, 0x62]);
        assert_eq!(read(r#""\ud83d\ud83d\ude00""#), [0xd83d, 0xd83d, 0xde00]);
        assert_eq!(read(r#""\ud83d\n""#), [0xd83d, 0x0a]);
        assert_eq!(read(r#""\\ud83d \"é😀""#), units("\\ud83d \"é😀"));
        assert_eq!(read(r#""\udbff\udfff""#), [0xdbff, 0xdfff]);
        assert_eq!(read("\"\u{10FFFF}d83d\""), units("\u{10FFFF}d83d"));
    }

    #[test]
    fn a_document_may_nest_as_deep_as_it_likes() {
        let deep = 200_000;
        let text = format!(
            r#"{{"deep":{}"]}}"{},"after":[1,{{"b":"]"}}]}}"#,
            "[".repeat(deep),
            "]".repeat(deep)
        );
        let read = parse(&text).expect("valid JSON");
        assert_eq!(
            read.get("after"),
            Some(&serde_json::json!([1, { "b": "]" }]))
        );
        assert!(parse(&format!("{}1{}", "[".repeat(deep), "]".repeat(deep - 1))).is_err());
    }

    #[test]
    fn refuses_what_is_not_json() {
        for text in ["", "{", r#""\u12""#, "[1,]", "\"\n\"", "{} x"] {
            assert!(parse(text).is_err(), "{text:?}");
        }
    }
}
