//! The two orders the TypeScript engine sorts strings by, so a list either engine writes comes out
//! in the same order.
//!
//! - `Array.prototype.sort()` with no comparator compares UTF-16 code units
//!   ([`compare_utf16`]). That differs from Rust's byte order on UTF-8 only past U+FFFF, but a
//!   baseline is byte-compared, so the difference is not left to chance.
//! - `String.prototype.localeCompare` with no locale is ICU collation in the process's locale
//!   ([`locale_compare`]). Under an `en` locale that is the CLDR root collation, which ICU4X's
//!   compiled data carries: punctuation before digits before letters, case a tertiary difference.

use std::cmp::Ordering;
use std::sync::OnceLock;

use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed};

/// `a < b` as JavaScript's default `sort` decides it: by UTF-16 code units.
pub fn compare_utf16(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

fn collator() -> Option<&'static CollatorBorrowed<'static>> {
    static COLLATOR: OnceLock<Option<CollatorBorrowed<'static>>> = OnceLock::new();
    COLLATOR
        .get_or_init(|| Collator::try_new(Default::default(), CollatorOptions::default()).ok())
        .as_ref()
}

/// `left.localeCompare(right)` under an `en` locale: the root collation at tertiary strength.
///
/// Two strings the collation calls equal compare `Equal`, as `localeCompare` answers `0`, so a
/// stable sort keeps their input order, as JavaScript's does. Should the compiled data ever fail
/// to load, the order falls back to code units rather than failing the run.
pub fn locale_compare(left: &str, right: &str) -> Ordering {
    match collator() {
        Some(collator) => collator.compare(left, right),
        None => compare_utf16(left, right),
    }
}

#[cfg(test)]
mod tests {
    use super::{compare_utf16, locale_compare};
    use std::cmp::Ordering;

    #[test]
    fn utf16_order_puts_an_astral_character_before_the_private_use_area() {
        // U+1F600 is the surrogate pair D83D DE00, below U+E000 in code units, above in UTF-8.
        assert_eq!(compare_utf16("\u{1F600}", "\u{E000}"), Ordering::Less);
        assert_eq!("\u{1F600}".cmp("\u{E000}"), Ordering::Greater);
    }

    #[test]
    fn the_root_collation_orders_case_and_punctuation_as_localecompare_does() {
        let mut words = vec!["b", "B", "a", "_a", "-a", "a.b", "a|b", "A", "1", "ab"];
        words.sort_by(|left, right| locale_compare(left, right));
        // Node 22, `LANG=en_US.UTF-8`: [...].sort((a, b) => a.localeCompare(b)).
        assert_eq!(
            words,
            ["_a", "-a", "1", "a", "A", "a.b", "a|b", "ab", "b", "B"]
        );
    }
}
