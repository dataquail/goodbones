//! The two orders the TypeScript engine sorts strings by, so a list either engine writes comes out
//! in the same order.
//!
//! - `Array.prototype.sort()` with no comparator compares UTF-16 code units
//!   ([`compare_utf16`]). That differs from Rust's byte order on UTF-8 only past U+FFFF, but a
//!   baseline is byte-compared, so the difference is not left to chance.
//! - `String.prototype.localeCompare` with no locale is ICU collation in the process's default
//!   locale ([`Collation`]). Node's ICU takes that locale from the environment: `LC_ALL`, then
//!   `LC_MESSAGES`, then `LANG`, the first that is set and not empty (`LC_COLLATE` is not read).
//!   `C` and `POSIX` collate as `en`, which is the CLDR root collation. ICU4X's compiled data
//!   carries every CLDR tailoring, so a Danish `LANG` sorts `aa` after `z` here as it does there.

use std::cmp::Ordering;
use std::fmt;
use std::sync::OnceLock;

use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use icu_locale_core::Locale;

/// `a < b` as JavaScript's default `sort` decides it: by UTF-16 code units.
pub fn compare_utf16(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

/// The process locale as Node's ICU resolves it from the environment: the first of `LC_ALL`,
/// `LC_MESSAGES` and `LANG` that is set and not empty. A host reads the three variables and
/// passes them; the core reads no environment.
pub fn locale_from_env<'a>(
    lc_all: Option<&'a str>,
    lc_messages: Option<&'a str>,
    lang: Option<&'a str>,
) -> Option<&'a str> {
    [lc_all, lc_messages, lang]
        .into_iter()
        .flatten()
        .find(|value| !value.is_empty())
}

/// A POSIX locale name (`da_DK.UTF-8`, `de_DE@euro`) as the BCP 47 tag ICU collates it by
/// (`da-DK`, `de-DE`): the codeset and the modifier dropped, `_` as `-`. `C` and `POSIX` are
/// `None`: they collate as the root.
pub fn bcp47_of_posix(value: &str) -> Option<String> {
    let name = value.split(['.', '@']).next().unwrap_or("");
    if name.is_empty() || name == "C" || name == "POSIX" {
        return None;
    }
    Some(name.replace('_', "-"))
}

/// `localeCompare` in one locale.
pub struct Collation {
    collator: Option<CollatorBorrowed<'static>>,
    locale: Option<String>,
}

impl fmt::Debug for Collation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Collation")
            .field("locale", &self.locale)
            .finish_non_exhaustive()
    }
}

impl Collation {
    /// The root collation: what an `en` locale, `C` and `POSIX` collate by.
    pub fn root() -> Self {
        Self {
            collator: Collator::try_new(CollatorPreferences::default(), CollatorOptions::default())
                .ok(),
            locale: None,
        }
    }

    /// The collation of a locale, given as BCP 47 (`da-DK`) or POSIX (`da_DK.UTF-8`). A locale
    /// that does not parse, or that has no tailoring, collates as the root, as ICU falls back.
    pub fn for_locale(locale: Option<&str>) -> Self {
        let Some(tag) = locale.and_then(bcp47_of_posix) else {
            return Self::root();
        };
        let Ok(parsed) = tag.parse::<Locale>() else {
            return Self::root();
        };
        match Collator::try_new(
            CollatorPreferences::from(&parsed),
            CollatorOptions::default(),
        ) {
            Ok(collator) => Self {
                collator: Some(collator),
                locale: Some(tag),
            },
            Err(_) => Self::root(),
        }
    }

    /// The collation of the process locale, from the three variables Node's ICU reads.
    pub fn from_env(lc_all: Option<&str>, lc_messages: Option<&str>, lang: Option<&str>) -> Self {
        Self::for_locale(locale_from_env(lc_all, lc_messages, lang))
    }

    /// The BCP 47 tag this collation was built for; `None` for the root.
    pub fn locale(&self) -> Option<&str> {
        self.locale.as_deref()
    }

    /// `left.localeCompare(right)` at tertiary strength. Two strings the collation calls equal
    /// compare `Equal`, so a stable sort keeps their input order, as JavaScript's does. Should the
    /// compiled data ever fail to load, the order falls back to code units rather than failing.
    pub fn compare(&self, left: &str, right: &str) -> Ordering {
        match &self.collator {
            Some(collator) => collator.compare(left, right),
            None => compare_utf16(left, right),
        }
    }
}

/// `left.localeCompare(right)` under an `en` locale: the root collation.
pub fn locale_compare(left: &str, right: &str) -> Ordering {
    static ROOT: OnceLock<Collation> = OnceLock::new();
    ROOT.get_or_init(Collation::root).compare(left, right)
}

#[cfg(test)]
mod tests {
    use super::{Collation, bcp47_of_posix, compare_utf16, locale_compare, locale_from_env};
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

    #[test]
    fn the_locale_is_read_as_nodes_icu_reads_it() {
        assert_eq!(
            locale_from_env(Some("da_DK.UTF-8"), None, Some("en_US.UTF-8")),
            Some("da_DK.UTF-8")
        );
        assert_eq!(
            locale_from_env(Some(""), Some("da_DK.UTF-8"), Some("en_US.UTF-8")),
            Some("da_DK.UTF-8")
        );
        assert_eq!(locale_from_env(None, None, Some("")), None);
        assert_eq!(bcp47_of_posix("da_DK.UTF-8").as_deref(), Some("da-DK"));
        assert_eq!(bcp47_of_posix("de_DE@euro").as_deref(), Some("de-DE"));
        assert_eq!(bcp47_of_posix("C"), None);
        assert_eq!(bcp47_of_posix("POSIX.UTF-8"), None);
    }

    #[test]
    fn a_danish_locale_sorts_aa_after_z_as_node_does() {
        // Node 22: `LANG=da_DK.UTF-8` sorts src/z.ts before src/aa.ts; `en_US` the other way.
        let danish = Collation::from_env(None, None, Some("da_DK.UTF-8"));
        assert_eq!(danish.locale(), Some("da-DK"));
        assert_eq!(danish.compare("src/z.ts", "src/aa.ts"), Ordering::Less);
        let english = Collation::from_env(None, None, Some("en_US.UTF-8"));
        assert_eq!(english.compare("src/z.ts", "src/aa.ts"), Ordering::Greater);
        let posix = Collation::from_env(Some("C"), None, Some("da_DK.UTF-8"));
        assert_eq!(posix.compare("src/z.ts", "src/aa.ts"), Ordering::Greater);
        let unknown = Collation::for_locale(Some("not a locale!"));
        assert_eq!(unknown.locale(), None);
    }
}
