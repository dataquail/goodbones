//! `coverage`'s text (`coverage.command.ts`): how much of the tree the policy reaches, per
//! family, with the adoption backlog beneath it. It has no `--json`.

use goodbones_core::modules::manifest::domain::rules::Adoption;
use goodbones_core::modules::policy::domain::coverage::fraction_of;
use goodbones_core::modules::policy::domain::coverage_family::CoverageFamily;
use goodbones_core::modules::policy::use_cases::measure_coverage::CoverageMeasure;

use crate::domain::text::{floor_mark, outside_note, pad_end, pad_start, percent, unreached_mark};
use crate::interface::check::family_name;
use crate::interface::output::lines;

pub(crate) fn render(measure: &CoverageMeasure, roots: &[String], adoption: &Adoption) -> String {
    let found = &measure.coverage;
    let row = |family: CoverageFamily, note: String| {
        let one = measure.report.row(family);
        let covered = found.covered(family);
        let fraction = fraction_of(one.covered, one.total);
        format!(
            "  {} {}/{}  {}  {note}{}{}",
            pad_end(family_name(family), 10),
            pad_start(&covered.to_string(), 5),
            found.files,
            pad_start(&percent(fraction), 4),
            floor_mark(fraction, one.floor),
            unreached_mark(covered, found.files, one.ceiling)
        )
    };
    let listed = |tiers: &[String]| {
        if tiers.is_empty() {
            "(none)".to_owned()
        } else {
            tiers.join(", ")
        }
    };
    let structure = &found.structure;
    lines(&[
        format!(
            "{} files under {}{}",
            measure.walked,
            roots.join(", "),
            outside_note(measure.outside)
        ),
        String::new(),
        row(
            CoverageFamily::Imports,
            "under an import allowlist".to_owned(),
        ),
        row(
            CoverageFamily::Structure,
            format!(
                "in an enumerated folder ({} in an open one, {} in none)",
                structure.open,
                structure
                    .total
                    .saturating_sub(structure.enumerated)
                    .saturating_sub(structure.open)
            ),
        ),
        row(
            CoverageFamily::Members,
            "selected by a members rule".to_owned(),
        ),
        row(
            CoverageFamily::Surface,
            "selected by a surface rule".to_owned(),
        ),
        row(
            CoverageFamily::Graph,
            "in a cycles or orphans scope".to_owned(),
        ),
        String::new(),
        format!("  unrestricted tiers: {}", listed(&adoption.unrestricted)),
        format!("  partial tiers:      {}", listed(&adoption.partial)),
    ])
}
