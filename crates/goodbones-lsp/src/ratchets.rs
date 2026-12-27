//! What fails `check` besides a violation or an unresolved edge: a baseline entry that no longer
//! fires, the files a rule is stated over and no pack reads, and the floors and ceilings the policy's `limits` state for itself. The sentences are
//! the ones `check` prints for each (`crates/goodbones-cli/src/interface/check.rs`), one
//! diagnostic per line of its list.

use goodbones_core::kernel::value::js_number;
use goodbones_core::modules::policy::domain::check::CheckOutcome;
use goodbones_core::modules::policy::domain::conformance::ConformanceMeasure;
use goodbones_core::modules::policy::domain::coverage_family::CoverageFamily;
use goodbones_core::modules::policy::domain::unread::{unread_line, ways_out};

/// Where a ratchet is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    /// On the baseline file, at the entry.
    Baseline(String),
    /// On the manifest, at the `limits` key that states the floor or ceiling.
    Manifest(Vec<String>),
    /// On the node that states this rule.
    Rule(String),
}

/// One reason `check` fails that is no violation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ratchet {
    /// What the diagnostic is keyed by: `baseline:<entry>`, `limits.<kind>.<name>` or
    /// `unread:<node>:<folder>`.
    pub key: String,
    /// The diagnostic's code: `baseline`, `limits` or `unread`.
    pub code: &'static str,
    pub place: Place,
    pub message: String,
}

fn family_name(family: CoverageFamily) -> &'static str {
    match family {
        CoverageFamily::Imports => "imports",
        CoverageFamily::Structure => "structure",
        CoverageFamily::Members => "members",
        CoverageFamily::Surface => "surface",
        CoverageFamily::Graph => "graph",
    }
}

fn measure_name(measure: ConformanceMeasure) -> &'static str {
    match measure {
        ConformanceMeasure::Residue => "residue",
        ConformanceMeasure::Vacant => "vacant",
        ConformanceMeasure::Slack => "slack",
        ConformanceMeasure::Concentration => "concentration",
    }
}

fn measure_nouns(measure: ConformanceMeasure) -> (&'static str, &'static str) {
    match measure {
        ConformanceMeasure::Residue => ("file no family reaches", "files no family reaches"),
        ConformanceMeasure::Vacant => (
            "node, graph pattern or entry of requires, members or surface that selects no file",
            "nodes, graph patterns or entries of requires, members or surface that select no file",
        ),
        ConformanceMeasure::Slack => (
            "allowance nothing imports through",
            "allowances nothing imports through",
        ),
        ConformanceMeasure::Concentration => (
            "allowance used at fewer than half the nodes granted",
            "allowances used at fewer than half the nodes granted",
        ),
    }
}

fn count(n: usize, noun: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { noun } else { plural })
}

fn percent(fraction: f64) -> String {
    format!("{}%", js_number((fraction * 100.0).floor()))
}

fn limit(kind: &str, name: &str, message: String) -> Ratchet {
    Ratchet {
        key: format!("limits.{kind}.{name}"),
        code: "limits",
        place: Place::Manifest(vec!["limits".to_owned(), kind.to_owned(), name.to_owned()]),
        message,
    }
}

/// Every reason the outcome is not `ok` that is neither a violation nor an unresolved edge.
pub(crate) fn ratchets_of(outcome: &CheckOutcome) -> Vec<Ratchet> {
    let mut out: Vec<Ratchet> = outcome
        .report
        .stale
        .iter()
        .map(|entry| Ratchet {
            key: format!("baseline:{entry}"),
            code: "baseline",
            place: Place::Baseline(entry.clone()),
            message: format!(
                "This baseline entry no longer fires. The code was fixed; prune it (`goodbones baseline` rewrites the file from what still fires): {entry}"
            ),
        })
        .collect();
    out.extend(outcome.report.unread.iter().map(|one| Ratchet {
        key: format!(
            "unread:{}:{}{}",
            one.node,
            one.folder,
            one.language.as_ref().map_or_default(|it| format!(":{it}"))
        ),
        code: "unread",
        place: Place::Rule(one.rules.first().cloned().unwrap_or_default()),
        message: format!(
            "No pack reads what this rule is stated over, so it judged nothing there. {}. {}",
            unread_line(one),
            ways_out([one])
        ),
    }));
    out.extend(outcome.shortfalls.iter().map(|one| {
        let name = family_name(one.family);
        limit(
            "coverage",
            name,
            format!(
                "coverage is below the floor the policy states for itself: {name}: {} covered, floor {}. `goodbones coverage` names the files no rule reaches.",
                percent(one.actual),
                percent(one.floor)
            ),
        )
    }));
    out.extend(outcome.overruns.iter().map(|one| {
        let name = family_name(one.family);
        limit(
            "unreached",
            name,
            format!(
                "more files are unreached than the ceiling the policy states for itself: {name}: {} unreached, ceiling {}. `goodbones coverage` names them.",
                count(one.unreached, "file", "files"),
                js_number(one.ceiling)
            ),
        )
    }));
    out.extend(outcome.excesses.iter().map(|one| {
        let name = measure_name(one.measure);
        let (singular, plural) = measure_nouns(one.measure);
        limit(
            "conformance",
            name,
            format!(
                "conformance is above the ceiling the policy states for itself: {name}: {}, ceiling {}. `goodbones conformance` names the files, nodes and allowances.",
                count(one.count, singular, plural),
                js_number(one.ceiling)
            ),
        )
    }));
    out
}
