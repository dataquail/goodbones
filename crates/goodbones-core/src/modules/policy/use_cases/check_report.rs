//! `check`'s report (`reportOf` in `packages/cli/src/report.ts`), over the baseline as it stands
//! when the report is taken: read through the repository then, as the oracle reads it, so a host
//! that lives long sees a baseline `goodbones baseline` just wrote.

use crate::modules::baseline::domain::ports::BaselineRepository;
use crate::modules::policy::domain::check::check_outcome_of;
pub use crate::modules::policy::domain::check::{CampaignsInput, CheckOutcome, ReportInput};
use crate::modules::policy::domain::findings::Findings;
pub use crate::modules::policy::domain::limits::LimitsInvalid;
use crate::modules::policy::load::LoadedPolicy;

pub fn check_report_use_case(
    policy: &LoadedPolicy<'_>,
    baselines: &dyn BaselineRepository,
    findings: &Findings,
    input: ReportInput<'_>,
) -> Result<CheckOutcome, LimitsInvalid> {
    let baseline = policy
        .config
        .baseline
        .as_deref()
        // One that cannot be read is taken for empty, the safe direction: every violation
        // reports. The CLI says why first (`baseline_unread_use_case`); the language server
        // does not yet (#253).
        .and_then(|at| baselines.find_one(at).ok())
        .unwrap_or_default();
    check_outcome_of(policy.report_policy(), &baseline, findings, input)
}

#[cfg(test)]
mod tests {
    use super::check_report_use_case;
    use crate::modules::policy::domain::check::{CampaignsInput, ReportInput};
    use crate::modules::policy::domain::evaluate::structure::{Read, Texts};
    use crate::modules::policy::domain::report::manifest_identity;
    use crate::modules::policy::use_cases::collect_findings::{
        CollectOptions, collect_findings_use_case,
    };
    use crate::modules::policy::use_cases::fixture;
    use crate::testing::{BaselineRepositoryFake, FileSystemFake};

    #[test]
    fn the_baseline_is_read_through_the_repository_when_the_report_is_taken() {
        let policy = fixture::policy();
        let files = fixture::files();
        let findings = collect_findings_use_case(
            &policy,
            &FileSystemFake::default(),
            &files,
            &Texts::new(&|_| std::rc::Rc::default(), &|_| Read::default()),
            fixture::facts_of,
            CollectOptions::default(),
        );
        let manifest = manifest_identity("architecture.yaml", Some(b"x"));
        let campaigns = CampaignsInput::default();
        let input = ReportInput {
            roots: &["src".to_owned()],
            files: &files,
            manifest: &manifest,
            campaigns: &campaigns,
        };

        let empty = BaselineRepositoryFake::default();
        let outcome = check_report_use_case(&policy, &empty, &findings, input).unwrap();
        assert!(!outcome.report.violations[0].baselined);
        assert!(outcome.report.stale.is_empty());

        let carrying = BaselineRepositoryFake::new([(
            "baseline.json".to_owned(),
            r#"{"version":1,"entries":["graph|no-cycles|src/a.ts|src/a.ts ↔ src/b.ts","import|gone|x.ts|"]}"#
                .to_owned(),
        )]);
        let outcome = check_report_use_case(&policy, &carrying, &findings, input).unwrap();
        let report = &outcome.report;
        assert!(report.violations[0].baselined);
        assert_eq!(report.stale, ["import|gone|x.ts|"]);
        assert_eq!(report.outside, 1);
        // `lodash` is unused: slack 1 over a ceiling of 0.
        assert_eq!(report.conformance.slack.count, 1);
        assert_eq!(outcome.excesses.len(), 1);
        assert!(!report.ok);
    }
}
