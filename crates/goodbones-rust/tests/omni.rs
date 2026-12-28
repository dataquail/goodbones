//! omni-template's architecture rules, written in goodbones' vocabulary
//! (`tests/fixtures/omni/architecture.yaml`), over a copy of omni's fixture workspace
//! (`xtask/fixtures/workspace/`, taken at 35da018).
//!
//! What each rule must refuse and allow is in `architecture.test.yaml` beside that manifest, which
//! the bin's `test` runs (`goodbones-cli/src/omni_tests.rs`), and `omni-cases.yaml` there says which
//! of omni's rules goodbones cannot say yet. What is here is what no expectation can say: that the
//! workspace as it stands passes.

#![forbid(unsafe_code)]

use std::path::Path;

use goodbones_core::infrastructure::{FileSystemLive, list_source_files};
use goodbones_core::kernel::violation::Violation;
use goodbones_core::modules::policy::load::LoadPolicyFileInput;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_tree::evaluate_tree_use_case;
use goodbones_core::modules::policy::use_cases::load_policy_file::load_policy_file_use_case;
use goodbones_core::ports::Language;
use goodbones_rust::rust_language;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/omni");
const ROOTS: [&str; 3] = ["crates", "xtask", "vendor"];

/// What the policy makes of the tree at `root`: its violations, and its unresolved edges as
/// `file -> specifier`.
fn evaluate(root: &Path) -> Result<(Vec<Violation>, Vec<String>), String> {
    let repo_root = root.to_str().ok_or("the temporary folder is not UTF-8")?;
    let file_system = FileSystemLive::new(root);
    let rust = rust_language(&file_system);
    let languages: [&dyn Language; 1] = [&rust];
    let input = LoadPolicyFileInput {
        repo_root,
        config: None,
        languages: &languages,
        file_system: &file_system,
        modules: None,
        extensions: &[],
        uninstalled: &[],
        screen: None,
        pinned_now: None,
        clock: 0.0,
    };
    let loaded = load_policy_file_use_case(&input).map_err(|refused| refused.error.to_string())?;
    let policy = loaded.policy;
    let roots: Vec<String> = ROOTS.iter().map(|one| (*one).to_owned()).collect();
    let walked = list_source_files(root, &roots, &languages, &[])
        .map_err(|error| format!("{}: {} {}", error.path, error.code, error.description))?;
    let evaluated = evaluate_tree_use_case(
        &policy,
        &file_system,
        walked,
        &loaded.config_path,
        CollectOptions { graph: false },
    )
    .map_err(|error| error.to_string())?;
    let unresolved = evaluated
        .findings
        .unresolved
        .iter()
        .map(|edge| format!("{edge:?}"))
        .collect();
    Ok((evaluated.findings.violations, unresolved))
}

fn render(violations: &[Violation]) -> String {
    violations
        .iter()
        .map(|violation| {
            format!(
                "    {} {} ({})",
                violation.file,
                violation.message.split(']').next().unwrap_or_default(),
                violation.subject.as_deref().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_fixture_workspace_passes_every_rule() {
    let (violations, unresolved) = evaluate(Path::new(FIXTURE)).unwrap();
    assert!(violations.is_empty(), "{}", render(&violations));
    assert!(unresolved.is_empty(), "{unresolved:#?}");
}
