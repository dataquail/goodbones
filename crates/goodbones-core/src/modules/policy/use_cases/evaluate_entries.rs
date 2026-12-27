//! What the strict folders say of the files that the walk for source does not judge.

use std::collections::HashSet;

use crate::kernel::violation::Violation;
use crate::kernel::walked::Entry;
use crate::modules::policy::domain::evaluate::structure::evaluate_entries;
use crate::modules::policy::load::LoadedPolicy;

/// `entries` is all of a walk for the strict folders, and `walked` the walk for source: a file both
/// have was judged there, and is not judged again.
pub fn evaluate_entries_use_case(
    policy: &LoadedPolicy<'_>,
    entries: &[Entry],
    walked: &[String],
) -> Vec<Violation> {
    if entries.is_empty() {
        return Vec::new();
    }
    let judged = policy.evaluated(walked);
    let judged: HashSet<&String> = judged.iter().collect();
    evaluate_entries(&policy.structure, entries, |file| {
        judged.contains(&file.to_owned())
    })
}
