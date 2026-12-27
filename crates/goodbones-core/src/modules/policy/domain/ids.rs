//! What an entry's `id` holds a policy to, and what it does to the findings: entries that share
//! one are one rule, so they agree on its message, and it reports a file and a subject once.

use std::collections::BTreeSet;

use indexmap::IndexMap;

use crate::kernel::manifest_path::Segment;
use crate::kernel::violation::{Violation, ViolationKind};
use crate::modules::manifest::domain::rules::StatedId;
use crate::modules::policy::domain::imports::{CompiledImportRule, reports};
use crate::modules::policy::domain::members::CompiledMemberRule;
use crate::modules::policy::domain::patterns::{
    Captures, any_matches, first_from_match, matches_any,
};
use crate::modules::policy::domain::structure::{
    CompiledStructure, first_naming_match, naming_satisfied, owes, required_siblings_of,
};
use crate::modules::policy::domain::surface::CompiledSurfaceRule;
use crate::ports::{DependencyKind, ResolvedTarget};

/// Why the ids of a policy cannot stand, a line for each. `flat` are the names the author gave the
/// `graph` and `exports` rules, which may hold no `/` either, and `describe` places a detail.
pub fn id_refusals(
    ids: &[StatedId],
    flat: &[&String],
    describe: &dyn Fn(&[Segment], &str) -> String,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut first: IndexMap<&str, (&StatedId, &String)> = IndexMap::new();
    for one in ids {
        let id = &one.id;
        if flat.contains(&id) {
            out.push(describe(
                &one.path,
                &format!("the id \"{id}\" is the name of a rule under `graph` or `exports`"),
            ));
        }
        let Some(message) = &one.message else {
            out.push(describe(
                &one.path,
                &format!("the id \"{id}\" needs a `message` beside it: a file and a folder have each a default one of their own, and one rule has one message"),
            ));
            continue;
        };
        match first.get(id.as_str()) {
            None => {
                first.insert(id, (one, message));
            }
            Some((_, same)) if *same == message => {}
            Some((other, _)) => {
                let detail = format!(
                    "the id \"{id}\" is stated twice, with two messages. Entries that share one are one rule, and have one `message`, to the byte"
                );
                out.push(describe(&other.path, &detail));
                out.push(describe(&one.path, "the other"));
            }
        }
    }
    out
}

/// The findings, but one for each kind, file and subject of a rule that has an `id`, whichever of
/// its entries made it, and however often; and beside them the ones they stand for.
pub fn once_for_each_id(
    ids: &BTreeSet<String>,
    violations: Vec<Violation>,
) -> (Vec<Violation>, Vec<Violation>) {
    let mut seen = BTreeSet::new();
    violations
        .into_iter()
        .partition(|one| !ids.contains(&one.rule_name) || seen.insert(one.fingerprint()))
}

/// The rules of the tree that can have an `id`.
#[derive(Clone, Copy)]
pub struct IdentifiedRules<'p> {
    pub imports: &'p [CompiledImportRule],
    pub members: &'p [CompiledMemberRule],
    pub surface: &'p [CompiledSurfaceRule],
    pub structure: &'p CompiledStructure,
}

impl<'p> IdentifiedRules<'p> {
    /// The places of the entries of the violation's rule that select its file, and that name its
    /// subject where the entry tells. None for a rule of another family.
    pub fn places_of(&self, violation: &Violation) -> Vec<&'p str> {
        let file = violation.file.as_str();
        let subject = violation.subject.as_deref();
        let is_it = |name: &str| name == violation.rule_name;
        let named = |matching: &[_], not: &[_], captures: Captures| {
            subject.is_none_or(|one| {
                (matching.is_empty() || matches_any(matching, &captures, one))
                    && !matches_any(not, &captures, one)
            })
        };
        let places: Vec<&String> = match violation.kind {
            ViolationKind::Import => {
                let target = ResolvedTarget {
                    path: subject.unwrap_or_default().to_owned(),
                    kind: DependencyKind::Local,
                    package: None,
                };
                self.imports
                    .iter()
                    .filter(|rule| is_it(&rule.name))
                    .filter(|rule| {
                        first_from_match(&rule.from, &rule.from_not, file)
                            .is_some_and(|captures| reports(rule, &captures, &target))
                    })
                    .map(|rule| &rule.place)
                    .collect()
            }
            ViolationKind::Member => self
                .members
                .iter()
                .filter(|rule| is_it(&rule.name))
                .filter(|rule| {
                    first_from_match(&rule.from, &rule.from_not, file)
                        .is_some_and(|captures| named(&rule.match_, &rule.match_not, captures))
                })
                .map(|rule| &rule.place)
                .collect(),
            ViolationKind::Surface => self
                .surface
                .iter()
                .filter(|rule| is_it(&rule.name))
                .filter(|rule| {
                    first_from_match(&rule.from, &rule.from_not, file)
                        .is_some_and(|captures| named(&rule.match_, &rule.match_not, captures))
                })
                .map(|rule| &rule.place)
                .collect(),
            ViolationKind::Structure => {
                let naming = self
                    .structure
                    .naming
                    .iter()
                    .filter(|rule| is_it(&rule.name))
                    .filter(|rule| {
                        !any_matches(&rule.file_not, file)
                            && first_naming_match(rule, file)
                                .is_some_and(|named| !naming_satisfied(rule, &named))
                    })
                    .map(|rule| &rule.place);
                let parity = self
                    .structure
                    .parity
                    .iter()
                    .filter(|rule| is_it(&rule.name))
                    .filter(|rule| {
                        let asks = |asking: &str, owed: &str| {
                            owes(rule, asking)
                                && required_siblings_of(rule, asking)
                                    .iter()
                                    .any(|one| one == owed)
                        };
                        // What is there and does not hold its `content` is the file, and who asks for
                        // it the subject.
                        subject.is_some_and(|one| {
                            asks(file, one) || (rule.content.is_some() && asks(one, file))
                        })
                    })
                    .map(|rule| &rule.place);
                let lines = self
                    .structure
                    .lines
                    .iter()
                    .filter(|rule| subject.is_none() && is_it(&rule.name) && rule.selects(file))
                    .map(|rule| &rule.place);
                naming.chain(parity).chain(lines).collect()
            }
            ViolationKind::Export
            | ViolationKind::Graph
            | ViolationKind::Cargo
            | ViolationKind::Campaign => Vec::new(),
        };
        places.into_iter().map(String::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{id_refusals, once_for_each_id};
    use crate::kernel::manifest_path::{Segment, render_manifest_path};
    use crate::kernel::violation::{Violation, ViolationKind};
    use crate::modules::manifest::domain::rules::StatedId;

    fn stated(id: &str, message: Option<&str>, at: usize) -> StatedId {
        StatedId {
            id: id.to_owned(),
            message: message.map(ToOwned::to_owned),
            path: vec!["members".into(), at.into()],
        }
    }

    fn said(ids: &[StatedId], flat: &[&String]) -> Vec<String> {
        id_refusals(ids, flat, &|at: &[Segment], detail| {
            format!("{}: {detail}", render_manifest_path(at))
        })
    }

    #[test]
    fn entries_share_an_id_only_with_one_message() {
        let same = [stated("a", Some("m"), 0), stated("a", Some("m"), 1)];
        assert!(said(&same, &[]).is_empty());
        let other = [stated("a", Some("m"), 0), stated("a", Some("m "), 1)];
        let refused = said(&other, &[]);
        assert_eq!(refused.len(), 2);
        assert!(refused[0].starts_with("members[0]: the id \"a\" is stated twice"));
        assert!(refused[1].starts_with("members[1]: "));
    }

    #[test]
    fn an_id_is_no_name_of_a_flat_rule_and_has_a_message() {
        let flat = "a".to_owned();
        assert!(said(&[stated("a", Some("m"), 0)], &[&flat])[0].contains("under `graph`"));
        assert!(said(&[stated("a", None, 0)], &[])[0].contains("needs a `message`"));
    }

    #[test]
    fn a_rule_with_an_id_reports_a_file_and_a_subject_once() {
        let violation = |rule: &str, kind| Violation {
            kind,
            rule_name: rule.to_owned(),
            message: "m".to_owned(),
            file: "a.ts".to_owned(),
            subject: Some("s".to_owned()),
        };
        let all = vec![
            violation("a", ViolationKind::Member),
            violation("n/members-0", ViolationKind::Member),
            violation("a", ViolationKind::Member),
            violation("a", ViolationKind::Surface),
            violation("n/members-0", ViolationKind::Member),
        ];
        let (kept, again) =
            once_for_each_id(&std::iter::once("a".to_owned()).collect(), all.clone());
        assert_eq!((kept.len(), again.len()), (4, 1));
        let (kept, again) = once_for_each_id(&std::collections::BTreeSet::new(), all);
        assert_eq!((kept.len(), again.len()), (5, 0));
    }
}
