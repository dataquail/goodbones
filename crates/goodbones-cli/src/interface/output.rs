//! What every renderer writes: a document, or lines.

/// `JSON.stringify(value, null, 2)`, and the newline `report` writes after it.
pub(crate) fn json_document<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string_pretty(value).map_or_else(|_| "null".to_owned(), |text| text + "\n")
}

/// The lines, each followed by a newline, as `report` writes them.
pub(crate) fn lines(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}
