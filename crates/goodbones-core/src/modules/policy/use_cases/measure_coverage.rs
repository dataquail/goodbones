//! `architecture coverage`: how much of the tree the policy reaches, per family, over the files
//! the limits count, with the floors and ceilings the manifest states.

use crate::modules::policy::domain::coverage::{Coverage, counted_files, coverage_of};
use crate::modules::policy::domain::limits::{LimitsInvalid, coverage_report_of, outside_of};
use crate::modules::policy::domain::report::CoverageReport;
use crate::modules::policy::load::LoadedPolicy;

/// The walk, the files `limits.outside` takes out of the count, and per family how many of the
/// rest it reaches.
#[derive(Debug, Clone, PartialEq)]
pub struct CoverageMeasure {
    pub walked: usize,
    pub outside: usize,
    pub coverage: Coverage,
    pub report: CoverageReport,
}

pub fn measure_coverage_use_case(
    policy: &LoadedPolicy<'_>,
    files: &[String],
) -> Result<CoverageMeasure, LimitsInvalid> {
    let counted = counted_files(files, &outside_of(&policy.config)?);
    let coverage = coverage_of(policy.report_policy().rules, &counted);
    Ok(CoverageMeasure {
        walked: files.len(),
        outside: files.len() - counted.len(),
        report: coverage_report_of(policy.config.limits.as_ref(), &coverage),
        coverage,
    })
}

#[cfg(test)]
mod tests {
    use super::measure_coverage_use_case;
    use crate::modules::policy::use_cases::fixture;

    #[test]
    fn the_files_outside_the_limits_are_said_and_left_out_of_the_rows() {
        let policy = fixture::policy();
        let measured = measure_coverage_use_case(&policy, &fixture::files()).unwrap();
        assert_eq!(measured.walked, 3);
        assert_eq!(measured.outside, 1);
        assert_eq!(measured.coverage.files, 2);
        assert_eq!(measured.report.imports.covered, 2);
        assert_eq!(measured.report.imports.floor, Some(1.0));
        assert_eq!(measured.report.graph.covered, 2);
    }
}
