//! Positions and addresses as the protocol speaks them: a line and a UTF-16 column, and a
//! `file:` URI. The engine speaks byte offsets and paths.

use std::fmt::Write as _;

use lsp_types::{Position, Range, Uri};

/// Where each line of one text starts, to turn byte offsets into protocol positions and back.
pub(crate) struct LineIndex<'t> {
    text: &'t str,
    starts: Vec<usize>,
    wide: Vec<Wide>,
}

/// Where a character of more than one byte ends: every other is one byte and one UTF-16 unit, so a
/// place in a line is found from the last of these before it, and no line is walked again.
struct Wide {
    byte: usize,
    /// From the start of its line.
    unit: usize,
}

impl<'t> LineIndex<'t> {
    pub(crate) fn new(text: &'t str) -> Self {
        let mut starts = vec![0];
        let mut wide = Vec::new();
        let mut unit = 0;
        for (at, one) in text.char_indices() {
            unit += one.len_utf16();
            let byte = at + one.len_utf8();
            if one == '\n' {
                starts.push(byte);
                unit = 0;
            } else if one.len_utf8() > 1 {
                wide.push(Wide { byte, unit });
            }
        }
        Self { text, starts, wide }
    }

    /// The last wide character of a line, from its start, that `is_before` holds for: where it ends.
    fn wide_before(&self, start: usize, is_before: impl Fn(&Wide) -> bool) -> (usize, usize) {
        let first = self.wide.partition_point(|one| one.byte <= start);
        let of_line = self.wide.get(first..).unwrap_or_default();
        let before = of_line.partition_point(is_before);
        let last = before.checked_sub(1).and_then(|at| of_line.get(at));
        last.map_or((start, 0), |one| (one.byte, one.unit))
    }

    /// The position of a byte offset, its column counted in UTF-16 units. An offset past the
    /// end, or inside a character, is taken back to the nearest boundary before it.
    pub(crate) fn position(&self, offset: usize) -> Position {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = self.starts.partition_point(|start| *start <= offset) - 1;
        let start = self.starts.get(line).copied().unwrap_or(0);
        let (byte, unit) = self.wide_before(start, |one| one.byte <= offset);
        Position::new(to_u32(line), to_u32(unit + offset - byte))
    }

    /// The byte offset of a column of a line, both from 0, the column in UTF-16 units: at most the
    /// end of the line, and never inside a character.
    pub(crate) fn offset(&self, line: usize, column: usize) -> usize {
        let start = self.starts.get(line).copied().unwrap_or(0);
        let next = self.starts.get(line + 1);
        let end = next.map_or(self.text.len(), |next| next - 1);
        let (byte, unit) = self.wide_before(start, |one| one.byte <= end && one.unit <= column);
        let mut at = (byte + column - unit).min(end);
        while !self.text.is_char_boundary(at) {
            at += 1;
        }
        at
    }

    /// The range of a byte span.
    pub(crate) fn range(&self, start: usize, end: usize) -> Range {
        Range::new(self.position(start), self.position(end))
    }

    /// One line's text, without its line break.
    pub(crate) fn line_text(&self, line: usize) -> &'t str {
        let Some(start) = self.starts.get(line).copied() else {
            return "";
        };
        let end = self
            .starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1);
        let text = self.text.get(start..end).unwrap_or("");
        text.strip_suffix('\r').unwrap_or(text)
    }

    /// The first line, whole: where a finding about the file as a whole is shown.
    pub(crate) fn first_line(&self) -> Range {
        self.range(0, self.line_text(0).len())
    }

    /// A 1-based line and a 1-based column counted in characters, as the manifest's reader
    /// names a position.
    pub(crate) fn at_line_column(&self, line: usize, column: usize) -> Position {
        let index = line.saturating_sub(1);
        let text = self.line_text(index);
        let units: usize = text
            .chars()
            .take(column.saturating_sub(1))
            .map(char::len_utf16)
            .sum();
        Position::new(to_u32(index), to_u32(units))
    }
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Whether a position lies in a range, both ends included.
pub(crate) fn contains(range: &Range, position: Position) -> bool {
    range.start <= position && position <= range.end
}

/// Whether two ranges share a position.
pub(crate) fn overlaps(one: &Range, other: &Range) -> bool {
    one.start <= other.end && other.start <= one.end
}

const UNRESERVED: &[u8] = b"-._~/";

/// The `file:` URI of an absolute path.
pub(crate) fn uri_of(path: &str) -> Option<Uri> {
    let mut out = String::from("file://");
    if !path.starts_with('/') {
        out.push('/');
    }
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || UNRESERVED.contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out.parse().ok()
}

/// The absolute path a `file:` URI names.
pub(crate) fn path_of(uri: &Uri) -> Option<String> {
    let text = uri.as_str();
    let rest = text.strip_prefix("file://")?;
    // `file:///a` has an empty authority; `file://localhost/a` names this host.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let decoded = percent_decode(rest)?;
    // A Windows drive (`/c:/x`) loses its leading slash.
    let bytes = decoded.as_bytes();
    if bytes.len() > 2 && bytes.get(2) == Some(&b':') {
        return decoded.get(1..).map(ToOwned::to_owned);
    }
    Some(decoded)
}

/// Rewrites every URI in a message's parameters that does not read as one, escaping what a URI
/// may not hold: some clients send a path's `[` and `]` (a route folder's) as they stand.
pub(crate) fn repair_uris(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                match field {
                    serde_json::Value::String(text)
                        if (key == "uri" || key.ends_with("Uri"))
                            && text.parse::<Uri>().is_err() =>
                    {
                        *text = escaped(text);
                    }
                    serde_json::Value::Object(_) | serde_json::Value::Array(_) => {
                        repair_uris(field);
                    }
                    serde_json::Value::Null
                    | serde_json::Value::Bool(_)
                    | serde_json::Value::Number(_)
                    | serde_json::Value::String(_) => {}
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(repair_uris),
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => {}
    }
}

fn escaped(uri: &str) -> String {
    let bytes = uri.as_bytes();
    let mut out = String::with_capacity(uri.len());
    for (at, byte) in bytes.iter().copied().enumerate() {
        let escape = byte == b'%'
            && [at + 1, at + 2]
                .iter()
                .all(|one| bytes.get(*one).copied().and_then(hex).is_some());
        if escape || byte.is_ascii_alphanumeric() || b"-._~/:@!$&'()*+,;=?#".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(byte) = bytes.get(at).copied() {
        if byte == b'%' {
            let high = hex(*bytes.get(at + 1)?)?;
            let low = hex(*bytes.get(at + 2)?)?;
            out.push(high * 16 + low);
            at += 3;
        } else {
            out.push(byte);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

/// Whether `path` is `file`, or a folder it is under.
pub(crate) fn is_or_holds(path: &str, file: &str) -> bool {
    file.strip_prefix(path)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use lsp_types::Position;

    use super::{LineIndex, path_of, repair_uris, uri_of};

    #[test]
    fn a_column_and_its_offset_are_what_walking_the_line_gives() {
        let text = "a\u{1f600}bé\r\n\né\nabc\u{2028}d\u{1f600}\u{1f600}";
        let index = LineIndex::new(text);
        let (mut line, mut unit) = (0, 0);
        for (at, one) in text.char_indices() {
            assert_eq!(index.position(at), Position::new(line, unit), "{at}");
            let (row, column) = (line as usize, unit as usize);
            assert_eq!(index.offset(row, column), at, "{at}");
            if one == '\u{1f600}' {
                assert_eq!(index.offset(row, column + 1), at + 4);
            }
            if one == '\n' {
                assert_eq!(index.offset(row, column + 9), at);
                (line, unit) = (line + 1, 0);
            } else {
                unit += u32::try_from(one.len_utf16()).unwrap();
            }
        }
        assert_eq!(index.offset(3, 99), text.len());
    }

    #[test]
    fn columns_count_utf16_units() {
        let text = "a\nxé𝄞b\n";
        let index = LineIndex::new(text);
        assert_eq!(index.position(0), Position::new(0, 0));
        assert_eq!(index.position(2), Position::new(1, 0));
        let b = text.find('b').unwrap();
        // `x` is one unit, `é` one, `𝄞` two.
        assert_eq!(index.position(b), Position::new(1, 4));
        // The fourth character, `b`, is after four units.
        assert_eq!(index.at_line_column(2, 4), Position::new(1, 4));
    }

    #[test]
    fn a_uri_with_raw_brackets_is_read_and_one_that_reads_is_left() {
        let mut params = serde_json::json!({
            "textDocument": { "uri": "file:///r/[slug]/a b%20100%.ts", "text": "uri: [x]" },
            "changes": [{ "uri": "file:///r/%5Bslug%5D/p.ts" }],
            "rootUri": "file:///r/[demo]",
        });
        repair_uris(&mut params);
        assert_eq!(
            params,
            serde_json::json!({
                "textDocument": {
                    "uri": "file:///r/%5Bslug%5D/a%20b%20100%25.ts",
                    "text": "uri: [x]",
                },
                "changes": [{ "uri": "file:///r/%5Bslug%5D/p.ts" }],
                "rootUri": "file:///r/%5Bdemo%5D",
            })
        );
    }

    #[test]
    fn a_path_round_trips_through_its_uri() {
        let uri = uri_of("/tmp/a b/ç#.ts").unwrap();
        assert_eq!(uri.as_str(), "file:///tmp/a%20b/%C3%A7%23.ts");
        assert_eq!(path_of(&uri).unwrap(), "/tmp/a b/ç#.ts");
    }
}
