//! The ISO stamps a ledger keeps, compared as JavaScript compares the strings.

use std::cmp::Ordering;

use goodbones_core::kernel::clock::parse_date;
use goodbones_core::kernel::ordering::compare_utf16;

/// `a > b ? a : b` over every stamp: the latest, or `None` when there is none.
pub fn latest<'s>(stamps: impl IntoIterator<Item = &'s str>) -> Option<&'s str> {
    stamps.into_iter().reduce(|held, one| {
        if compare_utf16(held, one) == Ordering::Greater {
            held
        } else {
            one
        }
    })
}

/// `now - Date.parse(stamp) > within`: false for a stamp that is no date.
pub fn older_than(stamp: &str, within: f64, now: f64) -> bool {
    parse_date(stamp).is_some_and(|at| now - at > within)
}

/// `[...new Set(entries)].sort()`.
pub fn sorted_unique(entries: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = entries.into_iter().collect();
    out.sort_by(|left, right| compare_utf16(left, right));
    out.dedup();
    out
}
