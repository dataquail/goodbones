//! `architecture test`: the policy held to what its author expects of it.

use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::paths;
use goodbones_core::modules::expectations::domain::expectations::{
    EXPECTATIONS_FILENAME, Expectations,
};
use goodbones_core::modules::expectations::domain::judge_plant::JudgedPlant;
use goodbones_core::modules::expectations::use_cases::judge_expectations::{
    JudgedExpectation, judge_expectations_use_case,
};
use goodbones_core::modules::expectations::use_cases::read_expectations::read_expectations_use_case;
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::ports::FileSystem;

use crate::domain::CliFailure;
use crate::ports::Workspace;

pub(crate) const TEST_USAGE: &str = "test [<file>...] [--json]";

/// What the policy said of every expectation, in the order they were written.
pub(crate) struct Tested {
    /// The files read, as the report names them.
    pub files: Vec<String>,
    pub expectations: Vec<JudgedExpectation>,
    pub plants: Vec<JudgedPlant>,
}

/// The passes over the trees the `plants` of the files are planted in.
pub(crate) type JudgePlants<'t> =
    &'t dyn Fn(&[Expectations]) -> Result<Vec<JudgedPlant>, CliFailure>;

/// Reads every file before it judges any. With none named, the file is the one beside the
/// manifest at `config_path`.
pub(crate) fn test_policy_use_case(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    workspace: &dyn Workspace,
    config_path: &str,
    named: &[String],
    judge_plants: JudgePlants<'_>,
) -> Result<Tested, CliFailure> {
    let failed = |error: LoadError| CliFailure::of_load(&error);
    // As the reader sees it from here: inside the repository, relative to it.
    let shown = |path: &str| {
        let relative = paths::relative(&policy.repo_root, path);
        if relative.starts_with("../") {
            path.to_owned()
        } else {
            relative
        }
    };
    let at: Vec<String> = if named.is_empty() {
        let beside = paths::resolve(&paths::dirname(config_path), EXPECTATIONS_FILENAME);
        if !file_system.exists(&beside) {
            return Err(CliFailure::new(format!(
                "there is no {}. Write what the policy should allow and refuse there, beside the manifest, or name a file.",
                shown(&beside)
            )));
        }
        vec![beside]
    } else {
        named
            .iter()
            .map(|one| paths::resolve(&policy.repo_root, one))
            .collect()
    };
    let stated = at
        .iter()
        .map(|path| read_expectations_use_case(file_system, path))
        .collect::<Result<Vec<_>, _>>()
        .map_err(failed)?;
    let whole = [".".to_owned()];
    let walks = |file: &str| workspace.walks(&policy.languages, &whole, file);
    let mut expectations = judge_expectations_use_case(policy, &stated, &walks).map_err(failed)?;
    for one in &mut expectations {
        one.file = shown(&one.file);
    }
    let mut plants = judge_plants(&stated)?;
    for one in &mut plants {
        one.file = shown(&one.file);
    }
    Ok(Tested {
        files: at.iter().map(|path| shown(path)).collect(),
        expectations,
        plants,
    })
}
