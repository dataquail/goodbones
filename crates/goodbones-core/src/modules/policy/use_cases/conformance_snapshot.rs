//! The conformance snapshot (`snapshotOf` in `packages/cli/src/report.ts`): `check`'s report
//! grown with what no family reaches, what the allowlists permit and nothing uses, the cycle count
//! and the size of the debt, with the violations ordered leaves first.

use crate::kernel::ordering::Collation;
use crate::modules::baseline::domain::ports::BaselineRepository;
use crate::modules::policy::domain::check::{ReportInput, check_outcome_of, snapshot_of};
use crate::modules::policy::domain::findings::Findings;
use crate::modules::policy::domain::limits::LimitsInvalid;
use crate::modules::policy::domain::report::Snapshot;
use crate::modules::policy::load::LoadedPolicy;

/// `findings` should have been collected with `CollectOptions { graph: true }`. `collation` is
/// the process locale's, as the oracle's `localeCompare` reads it (`Collation::from_env`): it
/// orders violations of one height.
pub fn conformance_snapshot_use_case(
    policy: &LoadedPolicy<'_>,
    baselines: &dyn BaselineRepository,
    findings: &Findings,
    input: ReportInput<'_>,
    collation: &Collation,
) -> Result<Snapshot, LimitsInvalid> {
    let baseline = policy
        .config
        .baseline
        .as_deref()
        // One that cannot be read is taken for empty, the safe direction: every violation
        // reports. The CLI says why first (`baseline_unread_use_case`); the language server
        // does not yet (#253).
        .and_then(|at| baselines.find_one(at).ok())
        .unwrap_or_default();
    let outcome = check_outcome_of(policy.report_policy(), &baseline, findings, input)?;
    Ok(snapshot_of(
        outcome,
        findings.graph.as_ref(),
        input.files,
        &baseline,
        input.campaigns,
        collation,
    ))
}

#[cfg(test)]
mod tests {
    use super::conformance_snapshot_use_case;
    use crate::kernel::ordering::Collation;
    use crate::modules::policy::domain::check::{CampaignsInput, ReportInput};
    use crate::modules::policy::domain::evaluate::structure::{Read, Texts};
    use crate::modules::policy::domain::report::manifest_identity;
    use crate::modules::policy::use_cases::collect_findings::{
        CollectOptions, collect_findings_use_case,
    };
    use crate::modules::policy::use_cases::fixture;
    use crate::testing::{BaselineRepositoryFake, FileSystemFake};

    #[test]
    fn the_snapshot_counts_cycles_and_the_debt_it_was_read_with() {
        let policy = fixture::policy();
        let files = fixture::files();
        let findings = collect_findings_use_case(
            &policy,
            &FileSystemFake::default(),
            &files,
            &Texts::new(&|_| std::rc::Rc::default(), &|_| Read::default()),
            fixture::facts_of,
            CollectOptions { graph: true },
        );
        let manifest = manifest_identity("architecture.yaml", None);
        let campaigns = CampaignsInput::default();
        let input = ReportInput {
            roots: &["src".to_owned()],
            files: &files,
            manifest: &manifest,
            campaigns: &campaigns,
        };
        let baselines = BaselineRepositoryFake::new([(
            "baseline.json".to_owned(),
            r#"{"entries":["a","b"]}"#.to_owned(),
        )]);
        let snapshot = conformance_snapshot_use_case(
            &policy,
            &baselines,
            &findings,
            input,
            &Collation::root(),
        )
        .unwrap();
        assert_eq!(snapshot.version, 2);
        assert_eq!(snapshot.cycles, 1);
        assert_eq!(snapshot.baseline.size, 2);
        assert_eq!(snapshot.stale, ["a", "b"]);
        assert_eq!(snapshot.violations.len(), 1);
        assert_eq!(snapshot.manifest.sha256, "");
        assert_eq!(snapshot.slack.len(), 1);
    }
}
