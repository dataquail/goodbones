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
    /// What a rule found again where one of `violations` says it already.
    pub repeated: Vec<Violation>,
    /// Once for each place that names it. Of the files that were planted, or are to be, also those
    /// that `check` does not report.
    pub unresolved: Vec<UnresolvedEdge>,
    /// Those of the same files that `ignoreUnresolved` names.
    pub ignored: Vec<UnresolvedEdge>,
    pub unparsed: Vec<String>,
    /// Of the same files, each with the one it is in.
    pub limits: Vec<(String, Limit)>,
}

/// What a plant brought: found over the planted tree, and not over the tree as it was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brought {
    pub violations: Vec<Violation>,
    pub unresolved: Vec<UnresolvedEdge>,
    /// Planted imports that `ignoreUnresolved` names: no rule is asked about one, as in `check`.
    pub ignored: Vec<UnresolvedEdge>,
    /// The files that do not parse, a planted one also where it did not before.
    pub unparsed: Vec<String>,
    /// What was not read of the planted files.
    pub limits: Vec<(String, Limit)>,
}

/// The items of `after` beyond as many as `before` has of the same `key`. A plant moves the lines
/// below it, so what was there is known by what it says and not by where it is.
fn beyond<T, K: Ord>(before: Vec<K>, after: Vec<T>, key: impl Fn(&T) -> K) -> Vec<T> {
    let mut held: BTreeMap<K, usize> = BTreeMap::new();
    for one in before {
        *held.entry(one).or_default() += 1;
    }
    let is_new = |one: &T| match held.get_mut(&key(one)) {
        Some(left) if *left > 0 => {
            *left -= 1;
            false
        }
        _ => true,
    };
    after.into_iter().filter(is_new).collect()
}

impl Found {
    /// How often each fingerprint was found, however many of them a report has.
    fn counted(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for one in self.violations.iter().chain(&self.repeated) {
            *out.entry(one.fingerprint()).or_default() += 1;
        }
        out
    }
}

impl Brought {
    pub fn of(before: &Found, after: Found, planted: &[String]) -> Self {
        let held = before.counted();
        let mut more = after.counted();
        for (fingerprint, count) in &mut more {
            *count = count.saturating_sub(held.get(fingerprint).copied().unwrap_or(0));
        }
        // The last of those that say the same, since a plant is most often at the end.
        let mut violations: Vec<Violation> = after
            .violations
            .into_iter()
            .rev()
            .filter(|one| match more.get_mut(&one.fingerprint()) {
                Some(left) if *left > 0 => {
                    *left -= 1;
                    true
                }
                _ => false,
            })
            .collect();
        violations.reverse();
        let edge = |one: &UnresolvedEdge| (one.file.clone(), one.specifier.clone());
        let limit = |one: &(String, Limit)| (one.0.clone(), one.1.reason.clone());
        Self {
            violations,
            unresolved: beyond(
                before.unresolved.iter().map(edge).collect(),
                after.unresolved,
                edge,
            ),
            ignored: beyond(
                before.ignored.iter().map(edge).collect(),
                after.ignored,
                edge,
            ),
            limits: beyond(
                before.limits.iter().map(limit).collect(),
                after.limits,
                limit,
            ),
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

impl JudgedPlant {
    /// The planted sources that `check` does not walk to, but for a package's own: planting that is
    /// how an import of one is resolved.
    pub fn unseen(&self) -> impl Iterator<Item = &String> {
        let is_package = |one: &String| one.split('/').any(|name| name == "node_modules");
        self.unwalked.iter().filter(move |one| !is_package(one))
    }

    /// What an entry that holds has to say all the same: a part of what is planted was not judged.
    pub fn note(&self) -> Option<&'static str> {
        let holds = self.rules.iter().all(|one| one.holds);
        let is_allowed = self
            .rules
            .iter()
            .any(|one| one.expected == Verdict::Allowed);
        if !holds || !is_allowed {
            return None;
        }
        let is_unjudged = self.unseen().next().is_some()
            || !self.brought.limits.is_empty()
            || !self.brought.ignored.is_empty();
        is_unjudged.then_some("it holds, but a part of what is planted was not judged")
    }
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
            limits: limits
                .into_iter()
                .map(|one| ("a.rs".to_owned(), one))
                .collect(),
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
    fn a_finding_that_says_what_one_before_it_did_is_brought_all_the_same() {
        let one = || violation("r", "a.rs");
        let edge = || UnresolvedEdge {
            file: "a.rs".to_owned(),
            specifier: "gone".to_owned(),
            detail: String::new(),
        };
        let of = |violations: usize, repeated: usize, unresolved: usize| Found {
            violations: vec![one(); violations],
            repeated: vec![one(); repeated],
            unresolved: vec![edge(); unresolved],
            ..Found::default()
        };
        // `check` lists it twice, or lists one finding for the two.
        for after in [of(2, 0, 1), of(1, 1, 1)] {
            let brought = Brought::of(&of(1, 0, 1), after, &[]);
            assert_eq!(brought.violations, [one()]);
            assert!(brought.unresolved.is_empty());
        }
        let brought = Brought::of(&of(1, 1, 1), of(1, 1, 2), &[]);
        assert!(brought.violations.is_empty());
        assert_eq!(brought.unresolved, [edge()]);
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
