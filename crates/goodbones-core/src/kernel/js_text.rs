//! JavaScript's idea of text: its white space, and how Node decodes a file.
//!
//! `trim` and `\s`: `char::is_whitespace` is Unicode's `White_Space`, which
//! holds U+0085 (next line) and not U+FEFF; ECMAScript's `WhiteSpace` and `LineTerminator`, which
//! `\s` and `String.prototype.trim` read, are the other way round.

/// What `\s` matches and `trim` removes, over one UTF-16 unit. Every such character is in the
/// basic plane, so a unit decides it.
pub fn is_js_whitespace_unit(unit: u16) -> bool {
    matches!(
        unit,
        0x09..=0x0D
            | 0x20
            | 0xA0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
            | 0xFEFF
    )
}

/// What `\s` matches and `trim` removes.
pub fn is_js_whitespace(one: char) -> bool {
    u16::try_from(u32::from(one)).is_ok_and(is_js_whitespace_unit)
}

/// A file's bytes as Node's `"utf8"` decoding reads them: what is not UTF-8 becomes U+FFFD, a
/// replacement per maximal invalid subpart, as WHATWG decoding and `from_utf8_lossy` both do.
pub fn decode_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::is_js_whitespace;

    #[test]
    fn differs_from_unicode_white_space_by_next_line_and_the_byte_order_mark() {
        let differs: Vec<char> = (0..=0x0010_FFFF)
            .filter_map(char::from_u32)
            .filter(|one| is_js_whitespace(*one) != one.is_whitespace())
            .collect();
        assert_eq!(differs, vec!['\u{85}', '\u{feff}']);
        assert!(is_js_whitespace('\u{feff}'));
    }
}
