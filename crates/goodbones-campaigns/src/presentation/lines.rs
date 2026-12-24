//! What every presenter writes the same way.

/// `3 files`, `1 file`.
pub fn count(n: usize, noun: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { noun } else { plural })
}

/// [`count`] with a plain `s`.
pub fn count_s(n: usize, noun: &str) -> String {
    count(n, noun, &format!("{noun}s"))
}

fn missing(text: &str, width: usize) -> String {
    " ".repeat(width.saturating_sub(text.encode_utf16().count()))
}

/// `text.padStart(width)`.
pub fn pad_start(text: &str, width: usize) -> String {
    format!("{}{text}", missing(text, width))
}

/// `text.padEnd(width)`.
pub fn pad_end(text: &str, width: usize) -> String {
    format!("{text}{}", missing(text, width))
}

/// `stamp.slice(0, 10)`: the day of an ISO stamp.
pub fn day(stamp: &str) -> String {
    let units: Vec<u16> = stamp.encode_utf16().take(10).collect();
    String::from_utf16_lossy(&units)
}

/// What holds a campaign, as every presenter says it: the count, then each file under it.
pub fn held_lines(unparsed: &[String], indent: &str) -> Vec<String> {
    if unparsed.is_empty() {
        return Vec::new();
    }
    let mut out = vec![format!(
        "{indent}held: goodbones could not parse everything in {}, and what it counts may depend on that, so its numbers are not whole and no ledger of it is written:",
        count_s(unparsed.len(), "file")
    )];
    out.extend(unparsed.iter().map(|file| format!("{indent}  {file}")));
    out
}
