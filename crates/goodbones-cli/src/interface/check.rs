//! `check`'s text and `--json` (`check.command.ts`).

use std::collections::BTreeSet;

use goodbones_campaigns::presentation::campaign_reports::{PresentedHit, render_campaign_reports};
use goodbones_core::kernel::violation::ViolationKind;
use goodbones_core::modules::policy::domain::conformance::{ConformanceMeasure, Excess};
use goodbones_core::modules::policy::domain::coverage_family::CoverageFamily;
use goodbones_core::modules::policy::domain::limits::{Overrun, Shortfall};
use goodbones_core::modules::policy::domain::unread::{unread_line, ways_out};

use crate::domain::CliFailure;
use crate::domain::text::{count, count_s, describe, number, percent};
use crate::interface::output::{json_document, lines};
use crate::use_cases::check::Checked;

pub(crate) fn family_name(family: CoverageFamily) -> &'static str {
    match family {
        CoverageFamily::Imports => "imports",
        CoverageFamily::Structure => "structure",
        CoverageFamily::Members => "members",
        CoverageFamily::Surface => "surface",
        CoverageFamily::Graph => "graph",
    }
}

pub(crate) fn measure_name(measure: ConformanceMeasure) -> &'static str {
    match measure {
        ConformanceMeasure::Residue => "residue",
        ConformanceMeasure::Vacant => "vacant",
        ConformanceMeasure::Slack => "slack",
        ConformanceMeasure::Concentration => "concentration",
    }
}

/// What each measure counts, as the failure names it.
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

fn describe_excess(one: &Excess) -> String {
    let (singular, plural) = measure_nouns(one.measure);
    format!(
        "  {}: {}, ceiling {}",
        measure_name(one.measure),
        count(one.count, singular, plural),
        number(one.ceiling)
    )
}

fn describe_shortfall(one: &Shortfall) -> String {
    format!(
        "  {}: {} covered, floor {}",
        family_name(one.family),
        percent(one.actual),
        percent(one.floor)
    )
}

fn describe_overrun(one: &Overrun) -> String {
    format!(
        "  {}: {} unreached, ceiling {}",
        family_name(one.family),
        count_s(one.unreached, "file"),
        number(one.ceiling)
    )
}

/// Why `check` fails, in the order the text explains it: what was not read first, since the rest is
/// said without it.
pub(crate) fn failure_of(checked: &Checked) -> Option<CliFailure> {
    let outcome = &checked.outcome;
    let report = &outcome.report;
    let sentence = if !report.unparsed.is_empty() {
        "files could not be parsed"
    } else if !report.unread.is_empty() {
        "files under a rule that no pack reads"
    } else if !report.stale.is_empty() {
        "stale baseline entries"
    } else if let Some(failure) = checked.campaign_failures.first() {
        failure
    } else if !outcome.shortfalls.is_empty() {
        "coverage below floor"
    } else if !outcome.overruns.is_empty() {
        "unreached above ceiling"
    } else if !outcome.excesses.is_empty() {
        "conformance above ceiling"
    } else if report.ok {
        return None;
    } else {
        "architecture violations"
    };
    Some(CliFailure::new(sentence))
}

/// The campaigns' failures and notices, with the command that answers each.
fn campaign_lines(checked: &Checked) -> Vec<String> {
    let hits: Vec<PresentedHit<'_>> = checked
        .outcome
        .report
        .violations
        .iter()
        .filter(|one| one.kind == ViolationKind::Campaign)
        .filter_map(|one| {
            Some(PresentedHit {
                objective: one.objective.as_deref()?,
                sector: one.sector.as_deref()?,
                entry: one.entry.as_deref()?,
                file: &one.file,
                message: &one.message,
            })
        })
        .collect();
    render_campaign_reports(&checked.campaigns, &hits, &checked.outcome.report.roots)
}

pub(crate) fn render_text(checked: &Checked) -> String {
    let outcome = &checked.outcome;
    let report = &outcome.report;
    let reportable: Vec<_> = report
        .violations
        .iter()
        .filter(|one| one.kind != ViolationKind::Campaign && !one.baselined)
        .collect();
    let carried = report
        .violations
        .iter()
        .filter(|one| one.kind != ViolationKind::Campaign)
        .count()
        - reportable.len();

    let mut out: Vec<String> = reportable.iter().map(|one| describe(one)).collect();
    out.extend(report.unresolved.iter().map(|one| {
        format!(
            "  unresolved: {} → {} ({})",
            one.file, one.specifier, one.detail
        )
    }));
    out.push(String::new());
    out.push(format!(
        "{} files, {} violations{}",
        report.files,
        reportable.len(),
        if carried > 0 {
            format!(", {carried} carried by the baseline")
        } else {
            String::new()
        }
    ));
    if !report.unparsed.is_empty() {
        out.push(String::new());
        out.push(format!(
            "goodbones could not parse {}, so no rule saw what is there, and an import that leads through it may be resolved wrongly. Fix what does not parse. A source, not a manifest, can be left out of `resolve.scopes` instead, and out of the rules of the nodes over it:",
            count_s(report.unparsed.len(), "file")
        ));
        out.extend(report.unparsed.iter().map(|file| {
            checked.handed_wrong.get(file).map_or_else(
                || format!("  {file}"),
                |why| format!("  {file}: {why}. Put a scope of its language before that one"),
            )
        }));
    }
    if !report.unread.is_empty() {
        let files: BTreeSet<&String> = report.unread.iter().flat_map(|one| &one.files).collect();
        out.push(String::new());
        out.push(format!(
            "no pack reads {} that a node states a rule over, so the rule judged nothing there. {}",
            count_s(files.len(), "file"),
            ways_out(&report.unread)
        ));
        out.extend(
            report
                .unread
                .iter()
                .map(|one| format!("  {}", unread_line(one))),
        );
    }
    // The ratchet: a fixed violation must leave the baseline, or the floor never rises.
    if !report.stale.is_empty() {
        out.push(String::new());
        out.push(format!(
            "{} baseline entries no longer fire. The code was fixed; prune them:",
            report.stale.len()
        ));
        out.extend(report.stale.iter().map(|entry| format!("  {entry}")));
        out.push(String::new());
        out.push("  goodbones baseline    # rewrites the file from what still fires".to_owned());
    }
    if !outcome.shortfalls.is_empty() {
        out.push(String::new());
        out.push("coverage is below the floor the policy states for itself:".to_owned());
        out.extend(outcome.shortfalls.iter().map(describe_shortfall));
        out.push(String::new());
        out.push("  goodbones coverage    # which files no rule reaches".to_owned());
    }
    if !outcome.overruns.is_empty() {
        out.push(String::new());
        out.push(
            "more files are unreached than the ceiling the policy states for itself:".to_owned(),
        );
        out.extend(outcome.overruns.iter().map(describe_overrun));
        out.push(String::new());
        out.push("  goodbones coverage    # which files no rule reaches".to_owned());
    }
    if !outcome.excesses.is_empty() {
        out.push(String::new());
        out.push("conformance is above the ceiling the policy states for itself:".to_owned());
        out.extend(outcome.excesses.iter().map(describe_excess));
        out.push(String::new());
        out.push("  goodbones conformance    # which files, nodes and allowances".to_owned());
    }
    out.extend(campaign_lines(checked));
    lines(&out)
}

/// What `check` prints, and how it fails. JSON is one object on stdout and nothing else there;
/// the failure, when there is one, is a sentence on stderr and the exit code, as in text.
pub(crate) fn render(checked: &Checked, json: bool) -> (String, Option<CliFailure>) {
    let printed = if json {
        json_document(&checked.outcome.report)
    } else {
        render_text(checked)
    };
    (printed, failure_of(checked))
}
