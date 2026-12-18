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
