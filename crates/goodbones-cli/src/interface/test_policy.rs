//! `test`'s text and `--json`: the expectations that do not hold, or all of them.

use goodbones_core::kernel::violation::ViolationKind;
use goodbones_core::modules::expectations::domain::expectations::Verdict;
use goodbones_core::modules::expectations::use_cases::judge_expectations::JudgedExpectation;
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
    actual: Verdict,
    holds: bool,
    refused_by: Vec<Refusal<'t>>,
    /// The rules asked because they select the importing file; `null` for a shape.
    selected_by: Option<&'t [String]>,
}

#[derive(Serialize)]
struct Document<'t> {
    files: &'t [String],
    total: usize,
    failed: usize,
    expectations: Vec<Expectation<'t>>,
}

fn document<'t>(tested: &'t Tested, failed: usize) -> Document<'t> {
    let expectation = |one: &'t JudgedExpectation| Expectation {
        file: &one.file,
        line: one.line,
        family: one.family.as_str(),
        name: &one.name,
        expected: one.expected,
        by: one.by.as_deref(),
        actual: one.actual,
        holds: one.holds,
        refused_by: one
            .refused_by
            .iter()
            .map(|violation| Refusal {
                rule_name: &violation.rule_name,
                kind: violation.kind,
                message: &violation.message,
                subject: violation.subject.as_deref(),
            })
            .collect(),
        selected_by: one.selected_by.as_deref(),
    };
    Document {
        files: &tested.files,
        total: tested.expectations.len(),
        failed,
        expectations: tested.expectations.iter().map(expectation).collect(),
    }
}

fn heading(one: &JudgedExpectation) -> String {
    let line = one.line.map_or_default(|line| format!(":{line}"));
    format!("  {}{line}  {}", one.file, one.name)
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

/// What was expected and what was said, then each rule that refused, once.
fn failure(one: &JudgedExpectation) -> Vec<String> {
    let by = one.by.as_deref();
    let expected = by.map_or_else(
        || one.expected.as_str().to_owned(),
        |rule| format!("{} by {rule}", one.expected.as_str()),
    );
    let said = match (one.actual, one.selected_by.as_deref()) {
        (Verdict::Refused, _) => "refused by:".to_owned(),
        (Verdict::Allowed, None) => "no graph rule reports it".to_owned(),
        (Verdict::Allowed, Some([])) => "no rule selects the importing file".to_owned(),
        (Verdict::Allowed, Some(rules)) => {
            format!("allowed by every rule over the file: {}", some_of(rules))
        }
    };
    let mut out = vec![heading(one), format!("      expected {expected}; {said}")];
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
            match one.family.as_str() {
                "graph" => "graph",
                _ => "import",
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
        } else if one.selected_by.as_ref().is_some_and(Vec::is_empty) {
            out.push(heading(one));
            out.push("      note: allowed, but only because no rule selects the file".to_owned());
        }
    }
    if !out.is_empty() {
        out.push(String::new());
    }
    out.push(format!(
        "{}, {failed} failed",
        count_s(tested.expectations.len(), "expectation")
    ));
    lines(&out)
}

/// What `test` prints, and how it fails: in text and in JSON alike, a sentence on stderr and the
/// exit code.
pub(crate) fn render(tested: &Tested, json: bool) -> (String, Option<CliFailure>) {
    let failed = tested.expectations.iter().filter(|one| !one.holds).count();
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
