//! `test`'s text and `--json`: the expectations that do not hold, or all of them.

use goodbones_core::kernel::violation::{Violation, ViolationKind};
use goodbones_core::modules::expectations::domain::expectations::Verdict;
use goodbones_core::modules::expectations::domain::judge_plant::{JudgedPlant, JudgedRule};
use goodbones_core::modules::expectations::use_cases::judge_expectations::{
    ExpectationFamily, JudgedExpectation,
};
use goodbones_core::modules::policy::domain::edges::UnresolvedEdge;
use goodbones_core::modules::policy::domain::unread::{UnreadFolder, unread_line};
use serde::Serialize;

use crate::domain::CliFailure;
use crate::domain::text::count_s;
use crate::interface::output::{json_document, lines};
use crate::use_cases::test_policy::Tested;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Refusal<'t> {
    rule_name: &'t str,
    kind: ViolationKind,
    message: &'t str,
    subject: Option<&'t str>,
    /// Where the finding is, for one over a planted tree: an import that is judged is all of its
    /// own, and has its file under `from`.
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<&'t str>,
}

#[derive(Serialize)]
struct Unread<'t> {
    file: &'t str,
    line: u32,
    column: u32,
    reason: &'t str,
}

#[derive(Serialize)]
struct Unresolved<'t> {
    file: &'t str,
    specifier: &'t str,
    detail: &'t str,
}

/// What the plant brought beside what the rule reported.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Beside<'t> {
    /// The other rules that reported something new.
    also_refused_by: Vec<Refusal<'t>>,
    unresolved: Vec<Unresolved<'t>>,
    /// Planted imports that resolve to nothing and that `ignoreUnresolved` names.
    ignored: Vec<Unresolved<'t>>,
    limits: Vec<Unread<'t>>,
    unparsed: &'t [String],
    /// Planted sources that `check` does not walk to.
    unwalked: &'t [String],
    /// Planted sources under a rule that no pack reads, as `check --json` has them.
    unread: &'t [UnreadFolder],
    /// What to know of an entry that holds, when a part of what it plants was not judged.
    note: Option<&'t str>,
    /// Why the planted tree could not be judged at all.
    failure: Option<&'t str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Expectation<'t> {
    file: &'t str,
    line: Option<usize>,
    family: &'static str,
    name: &'t str,
    expected: Verdict,
    by: Option<&'t str>,
    /// The rule an entry of `plants` is asked about: it has a row for each.
    #[serde(skip_serializing_if = "Option::is_none")]
    rule: Option<&'t str>,
    actual: Verdict,
    holds: bool,
    refused_by: Vec<Refusal<'t>>,
    /// The rules asked: those that select the importing file, or that a shape gives something to
    /// judge.
    selected_by: &'t [String],
    /// Allowed, and no rule names the importing file or the shape.
    vacuous: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    planted: Option<Beside<'t>>,
}

#[derive(Serialize)]
struct Document<'t> {
    files: &'t [String],
    total: usize,
    failed: usize,
    expectations: Vec<Expectation<'t>>,
}

fn refusal(violation: &Violation) -> Refusal<'_> {
    Refusal {
        rule_name: &violation.rule_name,
        kind: violation.kind,
        message: &violation.message,
        subject: violation.subject.as_deref(),
        file: None,
    }
}

fn refusal_at(violation: &Violation) -> Refusal<'_> {
    Refusal {
        file: Some(&violation.file),
        ..refusal(violation)
    }
}

fn unresolved(edge: &UnresolvedEdge) -> Unresolved<'_> {
    Unresolved {
        file: &edge.file,
        specifier: &edge.specifier,
        detail: &edge.detail,
    }
}

fn beside<'t>(one: &'t JudgedPlant, rule: &JudgedRule) -> Beside<'t> {
    let brought = &one.brought;
    Beside {
        also_refused_by: brought
            .violations
            .iter()
            .filter(|other| other.rule_name != rule.rule)
            .map(refusal_at)
            .collect(),
        unresolved: brought.unresolved.iter().map(unresolved).collect(),
        ignored: brought.ignored.iter().map(unresolved).collect(),
        limits: brought
            .limits
            .iter()
            .map(|(file, limit)| Unread {
                file,
                line: limit.line,
                column: limit.column,
                reason: &limit.reason,
            })
            .collect(),
        unparsed: &brought.unparsed,
        unwalked: &one.unwalked,
        unread: &one.unread,
        note: one.note(),
        failure: one.failure.as_deref(),
    }
}

fn verdict_of(rule: &JudgedRule) -> Verdict {
    if rule.refused_by.is_empty() {
        Verdict::Allowed
    } else {
        Verdict::Refused
    }
}

fn rows_of(one: &JudgedPlant) -> impl Iterator<Item = Expectation<'_>> {
    one.rules.iter().map(|rule| Expectation {
        file: &one.file,
        line: one.line,
        family: "plants",
        name: &one.name,
        expected: rule.expected,
        by: None,
        rule: Some(&rule.rule),
        actual: verdict_of(rule),
        holds: rule.holds,
        refused_by: rule.refused_by.iter().map(refusal_at).collect(),
        selected_by: &[],
        vacuous: rule.vacuous,
        planted: Some(beside(one, rule)),
    })
}

fn document<'t>(tested: &'t Tested, failed: usize) -> Document<'t> {
    let expectation = |one: &'t JudgedExpectation| Expectation {
        file: &one.file,
        line: one.line,
        family: one.family.as_str(),
        name: &one.name,
        expected: one.expected,
        by: one.by.as_deref(),
        rule: None,
        actual: one.actual,
        holds: one.holds,
        refused_by: one.refused_by.iter().map(refusal).collect(),
        selected_by: &one.selected_by,
        vacuous: one.vacuous,
        planted: None,
    };
    Document {
        files: &tested.files,
        total: total(tested),
        failed,
        expectations: tested
            .expectations
            .iter()
            .map(expectation)
            .chain(tested.plants.iter().flat_map(rows_of))
            .collect(),
    }
}

/// The verdicts asked for: an entry of `plants` asks for one of each rule it names.
fn total(tested: &Tested) -> usize {
    let rules = tested.plants.iter().map(|one| one.rules.len());
    tested.expectations.len() + rules.sum::<usize>()
}

fn failed(tested: &Tested) -> usize {
    let rules = tested.plants.iter().flat_map(|one| &one.rules);
    tested.expectations.iter().filter(|one| !one.holds).count()
        + rules.filter(|one| !one.holds).count()
}

fn heading(file: &str, line: Option<usize>, name: &str) -> String {
    let line = line.map_or_default(|line| format!(":{line}"));
    format!("  {file}{line}  {name}")
}

fn found(violation: &Violation) -> String {
    let subject = violation.subject.iter().map(|one| format!(" ({one})"));
    format!(
        "        {}{}  {}",
        violation.file,
        subject.collect::<String>(),
        violation.formatted_message()
    )
}

/// Why a rule does not hold, where the pass was made and every file parsed.
fn rule_failure(rule: &JudgedRule, one: &JudgedPlant) -> Option<String> {
    let name = &rule.rule;
    let loses_an_import = one.brought.loses_an_import();
    match (rule.expected, verdict_of(rule)) {
        _ if rule.holds => None,
        (Verdict::Refused, Verdict::Allowed) if rule.vacuous => Some(format!(
            "expected {name} to refuse; it has no say in what is planted. Are the paths right?"
        )),
        (Verdict::Refused, Verdict::Allowed) => Some(format!(
            "expected {name} to refuse; it reports nothing{}",
            if one.is_planted {
                " that it does not without the plant"
            } else {
                " of the tree as it is"
            }
        )),
        (Verdict::Allowed, Verdict::Refused) => {
            Some(format!("expected {name} to allow; it refuses:"))
        }
        (Verdict::Allowed, Verdict::Allowed) if rule.vacuous => Some(format!(
            "expected {name} to allow; it does, but only because it has no say in what is planted. Are the paths right?"
        )),
        (Verdict::Allowed, Verdict::Allowed) if loses_an_import => Some(format!(
            "expected {name} to allow; it does, but an import that is planted reached no rule. Plant what it names"
        )),
        (Verdict::Allowed | Verdict::Refused, _) => None,
    }
}

/// The rules that do not hold, then what the plant brought beside them, once.
fn plant_failure(one: &JudgedPlant) -> Vec<String> {
    let brought = &one.brought;
    let mut out = vec![heading(&one.file, one.line, &one.name)];
    if let Some(why) = &one.failure {
        out.push(format!("      the planted tree cannot be judged: {why}"));
        return out;
    }
    for file in &brought.unparsed {
        out.push(format!(
            "      {file} does not parse, so what is planted proves nothing"
        ));
    }
    let judged = one.rules.iter().filter(|_| brought.unparsed.is_empty());
    for rule in judged {
        if let Some(why) = rule_failure(rule, one) {
            out.push(format!("      {why}"));
            if rule.expected == Verdict::Allowed {
                out.extend(rule.refused_by.iter().map(found));
            }
        }
    }
    let is_named = |violation: &&Violation| {
        one.rules
            .iter()
            .any(|rule| rule.rule == violation.rule_name)
    };
    let mut others = brought
        .violations
        .iter()
        .filter(|one| !is_named(one))
        .peekable();
    if others.peek().is_some() {
        out.push("      other rules refuse it:".to_owned());
        out.extend(others.map(found));
    }
    for edge in &brought.unresolved {
        out.push(format!(
            "      unresolved: {} imports {} ({})",
            edge.file, edge.specifier, edge.detail
        ));
    }
    out.extend(unread_lines(one));
    for folder in &one.unread {
        out.push(format!("      no pack reads {}", unread_line(folder)));
    }
    out.extend(one.unwalked.iter().map(|file| unwalked_line(file)));
    out
}

fn unread_lines(one: &JudgedPlant) -> impl Iterator<Item = String> {
    one.brought.limits.iter().map(|(file, limit)| {
        format!(
            "      not read: {file}:{}:{}  {}",
            limit.line, limit.column, limit.reason
        )
    })
}

fn unwalked_line(file: &str) -> String {
    format!(
        "      {file} is asked about by no rule: it is outside of `roots`, in a folder the walk never enters, or left out by a `.gitignore`"
    )
}

/// An entry that holds, and what of its plant proves nothing.
fn plant_note(one: &JudgedPlant, note: &str) -> Vec<String> {
    let mut out = vec![
        heading(&one.file, one.line, &one.name),
        format!("      {note}:"),
    ];
    out.extend(one.brought.ignored.iter().map(|edge| {
        format!(
            "      {} imports {:?}, which resolves to nothing and which `ignoreUnresolved` names, so no rule was asked about it",
            edge.file, edge.specifier
        )
    }));
    out.extend(unread_lines(one));
    out.extend(one.unseen().map(|file| unwalked_line(file)));
    out
}

/// The first few of the rules: every file is under each `importedBy` of the tree, and `--json`
/// has them all.
fn some_of(rules: &[String]) -> String {
    const SHOWN: usize = 5;
    let shown = rules.iter().take(SHOWN).cloned().collect::<Vec<_>>();
    match rules.len().saturating_sub(SHOWN) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// Why an `allowed` proves nothing.
fn unnamed(family: ExpectationFamily) -> &'static str {
    match family {
        ExpectationFamily::Imports => {
            "only because no rule names the importing file, or makes an exception of it for this target. Is its path right?"
        }
        ExpectationFamily::Graph => {
            "only because no graph rule was asked about it. Are the paths right? An orphans rule is asked only about the files under `files`."
        }
    }
}

/// What was expected and what was said, then each rule that refused, once.
fn failure(one: &JudgedExpectation) -> Vec<String> {
    let by = one.by.as_deref();
    let expected = by.map_or_else(
        || one.expected.as_str().to_owned(),
        |rule| format!("{} by {rule}", one.expected.as_str()),
    );
    let said = match (one.actual, one.selected_by.as_slice()) {
        (Verdict::Refused, _) => "refused by:".to_owned(),
        (Verdict::Allowed, _) if one.vacuous => format!("allowed, but {}", unnamed(one.family)),
        (Verdict::Allowed, []) => "allowed by the exceptions the rules make".to_owned(),
        (Verdict::Allowed, rules) => {
            format!("allowed by every rule asked: {}", some_of(rules))
        }
    };
    let mut out = vec![
        heading(&one.file, one.line, &one.name),
        format!("      expected {expected}; {said}"),
    ];
    let mut named: Vec<&str> = Vec::new();
    for violation in &one.refused_by {
        if !named.contains(&violation.rule_name.as_str()) {
            named.push(&violation.rule_name);
            out.push(format!("        {}", violation.formatted_message()));
        }
    }
    if let Some(rule) = by.filter(|_| !one.by_known) {
        out.push(format!(
            "      the policy has no {} rule named {rule}",
            match one.family {
                ExpectationFamily::Graph => "graph",
                ExpectationFamily::Imports => "import",
            }
        ));
    }
    out
}

fn text(tested: &Tested, failed: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    for one in &tested.expectations {
        if !one.holds {
            out.extend(failure(one));
        }
    }
    for one in &tested.plants {
        if one.rules.iter().any(|rule| !rule.holds) {
            out.extend(plant_failure(one));
        } else if let Some(note) = one.note() {
            out.extend(plant_note(one, note));
        }
    }
    if !out.is_empty() {
        out.push(String::new());
    }
    out.push(format!(
        "{}, {failed} failed",
        count_s(total(tested), "expectation")
    ));
    lines(&out)
}

/// What `test` prints, and how it fails: in text and in JSON alike, a sentence on stderr and the
/// exit code.
pub(crate) fn render(tested: &Tested, json: bool) -> (String, Option<CliFailure>) {
    let failed = failed(tested);
    let printed = if json {
        json_document(&document(tested, failed))
    } else {
        text(tested, failed)
    };
    let failure = (failed > 0).then(|| CliFailure::new("the policy does not say what is expected"));
    (printed, failure)
}

#[cfg(test)]
mod tests {
    use super::some_of;

    #[test]
    fn a_long_list_of_rules_is_cut() {
        let rules: Vec<String> = (0..7).map(|one| format!("r{one}")).collect();
        assert_eq!(some_of(&rules), "r0, r1, r2, r3, r4 and 2 more");
        assert_eq!(some_of(&rules[..2]), "r0, r1");
    }
}
