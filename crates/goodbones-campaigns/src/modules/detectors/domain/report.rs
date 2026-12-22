//! A report another program printed, read into diagnostics (`domain/report.ts`). Pure: text in,
//! diagnostics out. Running the command or reading the file is the report source's business.

use std::collections::HashSet;

use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::js_text::{is_js_whitespace, is_js_whitespace_unit};
use goodbones_core::kernel::value::js_number;
use indexmap::IndexMap;
use serde_json::Value as Json;

use crate::modules::detectors::domain::report_json;

/// One finding of another program, on one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    /// Repo-relative, forward slashes.
    pub file: String,
    /// Zero-based, as a syntax match's range is. A number as the report wrote it, which may be
    /// fractional for a JSON report.
    pub line: f64,
    pub column: f64,
    /// Whatever the tool calls the kind of finding; `""` when the format carries none.
    pub code: String,
    /// The first line of the message, as the UTF-16 units JavaScript holds: a ledger key hashes
    /// them, and a message cut inside a surrogate pair ends in half of one.
    pub message: Vec<u16>,
}

fn relative_to(repo_root: &str, file: &str) -> String {
    let slashed = file.replace('\\', "/");
    let root_slashed = repo_root.replace('\\', "/");
    let root = root_slashed.strip_suffix('/').unwrap_or(&root_slashed);
    let relative = if slashed == root {
        String::new()
    } else if let Some(rest) = slashed.strip_prefix(&format!("{root}/")) {
        rest.to_owned()
    } else {
        slashed
    };
    relative
        .strip_prefix("./")
        .map_or_else(|| relative.clone(), ToOwned::to_owned)
}

/// `Number(value)` as JavaScript reads a string: whitespace trimmed, `""` is 0, and anything
/// else that is not a decimal or a `0x`/`0o`/`0b` literal is `NaN`.
pub fn js_number_of(text: &str) -> f64 {
    let trimmed = text.trim_matches(is_js_whitespace);
    if trimmed.is_empty() {
        return 0.0;
    }
    let radix = |prefix: [&str; 2], base: u32| -> Option<f64> {
        let digits = prefix.iter().find_map(|one| trimmed.strip_prefix(one))?;
        if digits.is_empty() {
            return Some(f64::NAN);
        }
        let mut value = 0.0_f64;
        for one in digits.chars() {
            let Some(digit) = one.to_digit(base) else {
                return Some(f64::NAN);
            };
            value = value * f64::from(base) + f64::from(digit);
        }
        Some(value)
    };
    if let Some(value) = radix(["0x", "0X"], 16)
        .or_else(|| radix(["0o", "0O"], 8))
        .or_else(|| radix(["0b", "0B"], 2))
    {
        return value;
    }
    let unsigned = trimmed
        .strip_prefix('+')
        .or_else(|| trimmed.strip_prefix('-'))
        .unwrap_or(trimmed);
    if unsigned == "Infinity" {
        return if trimmed.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let valid = !unsigned.is_empty()
        && unsigned.chars().all(|one| {
            one.is_ascii_digit()
                || one == '.'
                || one == 'e'
                || one == 'E'
                || one == '+'
                || one == '-'
        })
        && unsigned.chars().any(|one| one.is_ascii_digit())
        && !unsigned.contains("inf")
        && !unsigned.starts_with(['e', 'E']);
    if !valid {
        return f64::NAN;
    }
    trimmed.parse::<f64>().unwrap_or(f64::NAN)
}

/// `oneBased`: a printed position, made zero-based; the fallback when it does not read as one.
fn one_based(value: Option<&str>) -> f64 {
    let parsed = value.map_or(f64::NAN, js_number_of);
    if parsed.is_finite() && parsed >= 1.0 {
        parsed - 1.0
    } else {
        0.0
    }
}

/// `message.split(/\r?\n/, 1)[0]?.trim()`, over UTF-16 units.
fn first_line(message: &[u16]) -> Vec<u16> {
    let line = message
        .split(|unit| *unit == u16::from(b'\n'))
        .next()
        .unwrap_or_default();
    let Some(start) = line.iter().position(|unit| !is_js_whitespace_unit(*unit)) else {
        return Vec::new();
    };
    let end = line
        .iter()
        .rposition(|unit| !is_js_whitespace_unit(*unit))
        .map_or(start, |last| last + 1);
    line.get(start..end).unwrap_or_default().to_vec()
}

fn first_line_of(message: &str) -> Vec<u16> {
    first_line(&message.encode_utf16().collect::<Vec<u16>>())
}

fn lines_of(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

fn parse_tsc(text: &str, repo_root: &str) -> Vec<Diagnostic> {
    let Ok(line_pattern) = JsRegex::new(r"^(.+?)\((\d+),(\d+)\): error (TS\d+): (.*)$") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for line in lines_of(text) {
        let Some(groups) = line_pattern.exec(line) else {
            continue;
        };
        let group = |index: usize| groups.get(index).cloned().flatten();
        found.push(Diagnostic {
            file: relative_to(repo_root, &group(1).unwrap_or_default()),
            line: one_based(group(2).as_deref()),
            column: one_based(group(3).as_deref()),
            code: group(4).unwrap_or_default(),
            message: first_line_of(&group(5).unwrap_or_default()),
        });
    }
    found
}

/// A JSON string's UTF-16 units, or none for any other value.
fn units_of(value: Option<&Json>) -> Vec<u16> {
    value
        .and_then(Json::as_str)
        .map_or_default(report_json::units_of)
}

/// A JSON string as text: half a surrogate pair is U+FFFD, as Node writes it to a file.
fn as_string(value: Option<&Json>) -> String {
    String::from_utf16_lossy(&units_of(value))
}

fn as_number(value: Option<&Json>) -> Option<f64> {
    value.and_then(Json::as_f64).filter(|one| one.is_finite())
}

fn parse_json(text: &str, format: &str) -> Result<Json, String> {
    report_json::parse(text).map_err(|cause| {
        format!(
            "a {format} report is JSON, and this one does not parse: SyntaxError: {}",
            json_parse_detail(text, &cause)
        )
    })
}

/// V8's sentence for a `JSON.parse` failure, as near as the parser's position allows.
fn json_parse_detail(text: &str, cause: &serde_json::Error) -> String {
    if text.trim().is_empty() {
        return "Unexpected end of JSON input".to_owned();
    }
    format!("{cause}")
}

fn parse_eslint(text: &str, repo_root: &str) -> Result<Vec<Diagnostic>, String> {
    let parsed = parse_json(text, "eslint")?;
    let Some(entries) = parsed.as_array() else {
        return Err("an eslint report is a JSON array of files".to_owned());
    };
    let mut found = Vec::new();
    for entry in entries {
        let Some(messages) = entry
            .as_object()
            .and_then(|one| one.get("messages"))
            .and_then(Json::as_array)
        else {
            continue;
        };
        let file = relative_to(repo_root, &as_string(entry.get("filePath")));
        for message in messages {
            if !message.is_object() {
                continue;
            }
            found.push(Diagnostic {
                file: file.clone(),
                line: as_number(message.get("line")).unwrap_or(1.0) - 1.0,
                column: as_number(message.get("column")).unwrap_or(1.0) - 1.0,
                code: as_string(message.get("ruleId")),
                message: first_line(&units_of(message.get("message"))),
            });
        }
    }
    Ok(found)
}

fn parse_oxlint(text: &str, repo_root: &str) -> Result<Vec<Diagnostic>, String> {
    let parsed = parse_json(text, "oxlint")?;
    let Some(entries) = parsed
        .as_object()
        .and_then(|one| one.get("diagnostics"))
        .and_then(Json::as_array)
    else {
        return Err("an oxlint report is a JSON object with a `diagnostics` array".to_owned());
    };
    let mut found = Vec::new();
    for entry in entries {
        if !entry.is_object() {
            continue;
        }
        let span = entry
            .get("labels")
            .and_then(Json::as_array)
            .and_then(|labels| labels.first())
            .and_then(|label| label.get("span"))
            .filter(|span| span.is_object());
        found.push(Diagnostic {
            file: relative_to(repo_root, &as_string(entry.get("filename"))),
            line: as_number(span.and_then(|one| one.get("line"))).unwrap_or(1.0) - 1.0,
            column: as_number(span.and_then(|one| one.get("column"))).unwrap_or(1.0) - 1.0,
            code: as_string(entry.get("code")),
            message: first_line(&units_of(entry.get("message"))),
        });
    }
    Ok(found)
}

fn parse_regex(
    text: &str,
    repo_root: &str,
    pattern: Option<&str>,
) -> Result<Vec<Diagnostic>, String> {
    let Some(pattern) = pattern else {
        return Err(
            "a `regex` report needs a `pattern` with named groups `file` and `line`".to_owned(),
        );
    };
    let regex = JsRegex::new(pattern).map_err(|error| format!("SyntaxError: {error}"))?;
    let mut found = Vec::new();
    for line in lines_of(text) {
        let Some(groups) = regex.exec_named(line) else {
            continue;
        };
        let group = |name: &str| -> Option<String> {
            groups
                .iter()
                .find(|(one, _)| one == name)
                .and_then(|(_, value)| value.clone())
        };
        let Some(file) = group("file") else {
            continue;
        };
        found.push(Diagnostic {
            file: relative_to(repo_root, &file),
            line: one_based(group("line").as_deref()),
            column: one_based(group("column").as_deref()),
            code: group("code").unwrap_or_default(),
            message: first_line_of(&group("message").unwrap_or_default()),
        });
    }
    Ok(found)
}

/// `parseReport`. `Err` is the sentence the oracle throws.
pub fn parse_report(
    format: &str,
    text: &str,
    repo_root: &str,
    pattern: Option<&str>,
) -> Result<Vec<Diagnostic>, String> {
    match format {
        "tsc" => Ok(parse_tsc(text, repo_root)),
        "eslint" => parse_eslint(text, repo_root),
        "oxlint" => parse_oxlint(text, repo_root),
        _ => parse_regex(text, repo_root, pattern),
    }
}

/// `uniqueDiagnostics`: one diagnostic printed under several runs is kept once, at its first
/// appearance.
pub fn unique_diagnostics(diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let mut seen: HashSet<(String, String, String, String, Vec<u16>)> = HashSet::new();
    let mut kept = Vec::new();
    for one in diagnostics {
        let key = (
            one.file.clone(),
            js_number(one.line),
            js_number(one.column),
            one.code.clone(),
            one.message.clone(),
        );
        if seen.insert(key) {
            kept.push(one);
        }
    }
    kept
}

/// `indexByFile`.
pub fn index_by_file(diagnostics: Vec<Diagnostic>) -> IndexMap<String, Vec<Diagnostic>> {
    let mut by_file: IndexMap<String, Vec<Diagnostic>> = IndexMap::new();
    for one in diagnostics {
        by_file.entry(one.file.clone()).or_default().push(one);
    }
    by_file
}

#[cfg(test)]
mod tests {
    use super::{js_number_of, parse_report};
    use crate::kernel::digest::fnv1a_units;

    #[test]
    fn reads_tsc_lines_one_based() {
        let found = parse_report(
            "tsc",
            "/repo/src/a.ts(12,5): error TS2551: Property 'x'.\n  continued\r\nother",
            "/repo/",
            None,
        )
        .unwrap_or_default();
        assert_eq!(found.len(), 1);
        assert_eq!(found.first().map(|one| one.file.as_str()), Some("src/a.ts"));
        assert_eq!(
            found.first().map(|one| (one.line, one.column)),
            Some((11.0, 4.0))
        );
    }

    /// `contentHash` of each message, from the oracle.
    fn hashes_of(format: &str, text: &str) -> Vec<String> {
        parse_report(format, text, "/repo", None)
            .expect("the report parses")
            .iter()
            .map(|one| fnv1a_units(&one.message))
            .collect()
    }

    #[test]
    fn keeps_half_a_surrogate_pair_for_the_key() {
        let text = |message: &str| {
            format!(
                r#"[{{"filePath":"src/a.ts","messages":[{{"line":0,"column":0,"message":"{message}"}}]}}]"#
            )
        };
        let found =
            parse_report("eslint", &text(r"cut \ud83d"), "/repo", None).expect("the report parses");
        let first = found.first().expect("one diagnostic");
        assert_eq!((first.line, first.column), (-1.0, -1.0));
        assert_eq!(first.message.last(), Some(&0xd83d));
        // Distinct from a message that really ends in U+FFFD.
        assert_ne!(
            hashes_of("eslint", &text(r"cut \ud83d")),
            hashes_of("eslint", &text(r"cut \ufffd"))
        );
    }

    #[test]
    fn trims_what_javascript_trims() {
        let found = parse_report(
            "tsc",
            "src/a.ts(1,1): error TS1: \u{feff}kept\u{85} ",
            "/repo",
            None,
        )
        .expect("the report parses");
        assert_eq!(
            found
                .first()
                .map(|one| String::from_utf16_lossy(&one.message)),
            Some("kept\u{85}".to_owned())
        );
    }

    #[test]
    fn reads_numbers_as_javascript_does() {
        assert_eq!(js_number_of(" 12 "), 12.0);
        assert_eq!(js_number_of(""), 0.0);
        assert!(js_number_of("1x").is_nan());
        assert_eq!(js_number_of("0x10"), 16.0);
        assert_eq!(js_number_of("1e3"), 1000.0);
        assert!(js_number_of("e3").is_nan());
    }

    #[test]
    fn a_report_that_is_not_its_format_says_so() {
        let refused = |format: &str, text: &str, pattern: Option<&str>| {
            parse_report(format, text, "/repo", pattern).expect_err("the report does not read")
        };
        assert_eq!(
            refused("eslint", "{}", None),
            "an eslint report is a JSON array of files"
        );
        for text in ["[]", "{}"] {
            assert_eq!(
                refused("oxlint", text, None),
                "an oxlint report is a JSON object with a `diagnostics` array"
            );
        }
        for format in ["eslint", "oxlint"] {
            assert!(refused(format, "nope", None).starts_with(&format!(
                "a {format} report is JSON, and this one does not parse: "
            )));
        }
        assert_eq!(
            refused("regex", "x", None),
            "a `regex` report needs a `pattern` with named groups `file` and `line`"
        );
        // What is JSON and not shaped as a file's messages holds no diagnostic.
        for text in ["[1]", r#"[{"filePath":"a"}]"#] {
            assert_eq!(parse_report("eslint", text, "/repo", None), Ok(Vec::new()));
        }
    }

    #[test]
    fn a_line_format_is_read_through_its_named_groups() {
        let read = |pattern: &str| {
            let text = "src/a.go:3:2: SA1019 deprecated\nnot a finding\n./src/b.go:9:1: ST1000 no package comment";
            let found = parse_report("regex", text, "/repo", Some(pattern));
            found
                .expect("the report parses")
                .into_iter()
                .map(|one| {
                    let message = String::from_utf16_lossy(&one.message);
                    (one.file, one.line, one.column, one.code, message)
                })
                .collect::<Vec<_>>()
        };
        let known = |file: &str, line, column, code: &str, message: &str| {
            (
                file.to_owned(),
                line,
                column,
                code.to_owned(),
                message.to_owned(),
            )
        };
        assert_eq!(
            read(r"^(?<file>[^:]+):(?<line>\d+):(?<column>\d+): (?<code>\S+) (?<message>.*)$"),
            [
                known("src/a.go", 2.0, 1.0, "SA1019", "deprecated"),
                known("src/b.go", 8.0, 0.0, "ST1000", "no package comment"),
            ]
        );
        // With no `file` group there is nothing to anchor a line on.
        assert_eq!(read(r"^[^:]+:(?<line>\d+)"), []);
    }
}
