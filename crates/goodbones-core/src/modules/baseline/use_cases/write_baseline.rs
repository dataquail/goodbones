//! `architecture baseline`: record every violation the tree produces as debt the policy carries.

use crate::kernel::violation::Violation;
use crate::modules::baseline::domain::baseline::Baseline;
use crate::modules::baseline::domain::ports::{BaselineRepository, BaselineWriteFailed};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WriteBaselineError {
    #[error("this policy declares no `baseline` path, so there is nowhere to write one")]
    NoBaselinePath,
    #[error(transparent)]
    WriteFailed(#[from] BaselineWriteFailed),
}

/// Writes the baseline of `violations` (every finding, the baselined ones included) to the
/// manifest's `baseline` path, and answers what it wrote.
pub fn write_baseline_use_case(
    repository: &dyn BaselineRepository,
    path: Option<&str>,
    violations: &[Violation],
) -> Result<Baseline, WriteBaselineError> {
    let path = path.ok_or(WriteBaselineError::NoBaselinePath)?;
    let baseline = Baseline::of(violations);
    repository.save(path, &baseline)?;
    Ok(baseline)
}

#[cfg(test)]
mod tests {
    use super::{WriteBaselineError, write_baseline_use_case};
    use crate::kernel::violation::{Violation, ViolationKind};
    use crate::testing::BaselineRepositoryFake;

    #[test]
    fn it_writes_the_fingerprints_to_the_manifests_path() {
        let repository = BaselineRepositoryFake::default();
        let violations = [Violation {
            kind: ViolationKind::Structure,
            rule_name: "r".to_owned(),
            message: "m".to_owned(),
            file: "a.ts".to_owned(),
            subject: None,
        }];
        let written = write_baseline_use_case(&repository, Some("b.json"), &violations).unwrap();
        assert_eq!(written.entries, ["structure|r|a.ts|"]);
        assert_eq!(
            repository.text_at("b.json").unwrap(),
            "{\n  \"version\": 1,\n  \"entries\": [\n    \"structure|r|a.ts|\"\n  ]\n}\n"
        );
        assert_eq!(
            write_baseline_use_case(&repository, None, &violations),
            Err(WriteBaselineError::NoBaselinePath)
        );
    }
}
