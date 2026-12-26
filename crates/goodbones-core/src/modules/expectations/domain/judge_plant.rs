//! The verdict on an expectation that plants: what the pass over the planted tree found that the
//! one over the tree as it was did not, held to what the author said of each rule.

use std::collections::{BTreeMap, BTreeSet};

use crate::kernel::facts::Limit;
use crate::kernel::violation::Violation;
use crate::modules::expectations::domain::expectations::Verdict;
use crate::modules::expectations::domain::plants::PlantExpectation;
use crate::modules::policy::domain::edges::UnresolvedEdge;
use crate::modules::policy::domain::unread::UnreadFolder;

/// What a pass over one tree found.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub violations: Vec<Violation>,
    pub unresolved: Vec<UnresolvedEdge>,
    pub unparsed: Vec<String>,
    /// Of the files that were planted, or are to be.
    pub limits: BTreeMap<String, Vec<Limit>>,
}

/// What a plant brought: found over the planted tree, and not over the tree as it was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brought {
    pub violations: Vec<Violation>,
    pub unresolved: Vec<UnresolvedEdge>,
    /// The files that do not parse, a planted one also where it did not before.
    pub unparsed: Vec<String>,
    /// What was not read of the planted files.
    pub limits: Vec<(String, Limit)>,
}

impl Brought {
    pub fn of(before: &Found, after: Found, planted: &[String]) -> Self {
        let held: BTreeSet<String> = before
            .violations
            .iter()
            .map(Violation::fingerprint)
            .collect();
        let is_new = |one: &UnresolvedEdge| {
            let same =
                |old: &UnresolvedEdge| old.file == one.file && old.specifier == one.specifier;
            !before.unresolved.iter().any(same)
        };
        let limits = after.limits.into_iter().flat_map(|(file, limits)| {
            // A plant moves the lines below it, so a limit is known by what it says.
            let mut old: Vec<&String> = before
                .limits
                .get(&file)
                .map_or_default(|all| all.iter().map(|one| &one.reason).collect());
            let new: Vec<(String, Limit)> = limits
                .into_iter()
                .filter(
                    |one| match old.iter().position(|reason| **reason == one.reason) {
                        Some(at) => {
                            old.swap_remove(at);
                            false
                        }
                        None => true,
                    },
                )
                .map(|one| (file.clone(), one))
                .collect();
            new
        });
        Self {
            limits: limits.collect(),
            violations: after
                .violations
                .into_iter()
                .filter(|one| !held.contains(&one.fingerprint()))
                .collect(),
            unresolved: after.unresolved.into_iter().filter(is_new).collect(),
            unparsed: after
                .unparsed
                .into_iter()
                .filter(|one| planted.contains(one) || !before.unparsed.contains(one))
                .collect(),
        }
    }

    /// Whether an import the plant brings reached no rule: one that did not resolve, or a path the
    /// pack could name no file or package for.
    pub fn loses_an_import(&self) -> bool {
        !self.unresolved.is_empty() || self.limits.iter().any(|(_, one)| one.lost_path)
    }
}

/// What the author said of one rule, and what it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgedRule {
    pub rule: String,
    pub expected: Verdict,
    pub refused_by: Vec<Violation>,
    /// Allowed, and the rule has no say in what was planted.
    pub vacuous: bool,
    pub holds: bool,
}

/// An entry, judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgedPlant {
    pub file: String,
    pub line: Option<usize>,
    pub name: String,
    /// Whether it changes the tree, or asks what the tree says as it is.
    pub is_planted: bool,
    pub rules: Vec<JudgedRule>,
    pub brought: Brought,
    /// The planted sources that no rule was asked about, since `check` does not walk to them.
    pub unwalked: Vec<String>,
    /// The planted sources under a rule that no pack reads, so that it judged nothing there.
    pub unread: Vec<UnreadFolder>,
    /// Why no pass could be made over the tree as planted. No rule holds then.
    pub failure: Option<String>,
}

/// The rules of an entry that no pass answered for.
pub fn unanswered(one: &PlantExpectation) -> Vec<JudgedRule> {
    let mut rules = judge_rules(one, &Brought::default(), &BTreeSet::new());
    for rule in &mut rules {
        rule.vacuous = false;
    }
    rules
}

/// Every rule an entry names, `refused` first. `asked` are those with a say in what was planted.
pub fn judge_rules(
    one: &PlantExpectation,
    brought: &Brought,
    asked: &BTreeSet<String>,
) -> Vec<JudgedRule> {
    let refused = one.refused.iter().map(|rule| (rule, Verdict::Refused));
    let allowed = one.allowed.iter().map(|rule| (rule, Verdict::Allowed));
    refused
        .chain(allowed)
        .map(|(rule, expected)| {
            let found = brought.violations.iter();
            let refused_by: Vec<Violation> = found
                .filter(|one| one.rule_name == *rule)
                .cloned()
                .collect();
            let vacuous = refused_by.is_empty() && !asked.contains(rule);
            let said = match expected {
                Verdict::Refused => !refused_by.is_empty(),
                Verdict::Allowed => refused_by.is_empty() && !vacuous && !brought.loses_an_import(),
            };
            JudgedRule {
                rule: rule.clone(),
                expected,
                holds: said && brought.unparsed.is_empty(),
                refused_by,
                vacuous,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::violation::ViolationKind;

    fn violation(rule: &str, file: &str) -> Violation {
        Violation {
            kind: ViolationKind::Member,
            rule_name: rule.to_owned(),
            message: "m".to_owned(),
            file: file.to_owned(),
            subject: None,
        }
    }

    fn limit(reason: &str, line: u32, lost_path: bool) -> Limit {
        Limit {
            reason: reason.to_owned(),
            line,
            column: 1,
            lost_path,
        }
    }

    fn found(violations: Vec<Violation>, limits: Vec<Limit>) -> Found {
        Found {
            violations,
            limits: BTreeMap::from([("a.rs".to_owned(), limits)]),
            ..Found::default()
        }
    }

    fn expects(refused: &[&str], allowed: &[&str]) -> PlantExpectation {
        let owned = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect();
        PlantExpectation {
            name: "n".to_owned(),
            over: None,
            roots: None,
            plant: Vec::new(),
            refused: owned(refused),
            allowed: owned(allowed),
        }
    }

    fn holds(one: &PlantExpectation, brought: &Brought, asked: &[&str]) -> Vec<bool> {
        let asked = asked.iter().map(|one| (*one).to_owned()).collect();
        let judged = judge_rules(one, brought, &asked);
        judged.iter().map(|one| one.holds).collect()
    }

    #[test]
    fn what_the_tree_had_already_is_not_brought() {
        let before = found(vec![violation("r", "a.rs")], vec![limit("old", 3, false)]);
        let after = found(
            vec![violation("r", "a.rs"), violation("r", "b.rs")],
            vec![
                limit("old", 9, false),
                limit("old", 12, false),
                limit("new", 1, false),
            ],
        );
        let brought = Brought::of(&before, after, &[]);
        assert_eq!(brought.violations, [violation("r", "b.rs")]);
        let lines: Vec<u32> = brought.limits.iter().map(|(_, one)| one.line).collect();
        assert_eq!(lines, [12, 1]);
    }

    #[test]
    fn each_rule_is_held_to_its_own_word() {
        let brought = Brought {
            violations: vec![violation("r", "a.rs")],
            ..Brought::default()
        };
        let one = expects(&["r", "s"], &["s", "r", "t"]);
        // `t` has no say, so that it reports nothing is no news.
        assert_eq!(
            holds(&one, &brought, &["r", "s"]),
            [true, false, true, false, false]
        );
    }

    #[test]
    fn an_import_that_was_lost_holds_no_allowed_and_a_file_that_does_not_parse_holds_nothing() {
        let one = expects(&["r"], &["s"]);
        let with = |change: &dyn Fn(&mut Brought)| {
            let mut brought = Brought {
                violations: vec![violation("r", "a.rs")],
                ..Brought::default()
            };
            change(&mut brought);
            holds(&one, &brought, &["r", "s"])
        };
        assert_eq!(with(&|_| ()), [true, true]);
        let of = |lost| {
            move |one: &mut Brought| one.limits.push(("a.rs".to_owned(), limit("l", 1, lost)))
        };
        assert_eq!(with(&of(false)), [true, true]);
        assert_eq!(with(&of(true)), [true, false]);
        assert_eq!(
            with(&|one| one.unparsed.push("a.rs".to_owned())),
            [false, false]
        );
        assert_eq!(
            with(&|one| one.unresolved.push(UnresolvedEdge {
                file: "a.rs".to_owned(),
                specifier: "x".to_owned(),
                detail: String::new(),
            })),
            [true, false]
        );
    }

    #[test]
    fn a_planted_file_that_never_parsed_is_said_again() {
        let broken = Found {
            unparsed: vec!["a.rs".to_owned(), "b.rs".to_owned()],
            ..Found::default()
        };
        let brought = Brought::of(&broken, broken.clone(), &["a.rs".to_owned()]);
        assert_eq!(brought.unparsed, ["a.rs"]);
    }
}
