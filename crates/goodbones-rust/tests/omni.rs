//! omni-template's architecture rules, written in goodbones' vocabulary
//! (`tests/fixtures/omni/architecture.yaml`), over a copy of omni's fixture workspace
//! (`xtask/fixtures/workspace/`, taken at 35da018).
//!
//! What each rule must refuse and allow is in `architecture.test.yaml` beside that manifest, which
//! the bin's `test` runs (`goodbones-cli/src/omni_tests.rs`). What is here is what no expectation
//! can say: that the workspace as it stands passes, and where the vocabulary ends. [`GAPS`] lists
//! the omni rules goodbones cannot say, with the words each would need, and [`DIVERGENCES`] the
//! cases where goodbones' weaker form answers differently.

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

/// The omni rules of the six families this fixture's manifest does not express, and the
/// vocabulary each would need. The other families (`[[crate]]`, `[[crate_check]]`,
/// `[[crate_feature]]`, `[[mod_tree]]`, `[[sql]]`, `[[grouped]]`, `[slack]` and cargo-deny) are
/// outside #170's scope.
pub const GAPS: [(&str, &str); 14] = [
    (
        "no-unsafe-code",
        "a fact for an `unsafe` block, fn or impl (a `members` subject over keywords, or a syntax term)",
    ),
    (
        "target-cfg-only-in-runtime",
        "a fact for a `cfg` predicate (attributes, `cfg!`) and for Cargo's `[target.'cfg(…)']` tables",
    ),
    (
        "domain-is-synchronous",
        "a fact for an `async` fn or block (a declaration modifier on member and export sites)",
    ),
    (
        "handler-size-ceiling",
        "a per-file measure (lines) with a ceiling, which `limits` keeps for the whole tree only",
    ),
    (
        "handler-attributes",
        "a fact for an attribute by name (a `members` subject `attributes`); only an attribute's path is an edge",
    ),
    (
        "domain-no-ambient-io",
        "a target below a builtin crate (`std::fs` against `std::time`): a builtin resolves to its crate",
    ),
    (
        "application-no-ambient-io",
        "a target below a builtin crate (`std::fs` against `std::time`): a builtin resolves to its crate",
    ),
    (
        "repository-port-adapters",
        "a capture inside a file name (`{base}_repository.rs` gives `{base}`): `{base}` is the whole stem",
    ),
    (
        "client-port-adapters",
        "a capture inside a file name (`{base}_client.rs` gives `{base}`): `{base}` is the whole stem",
    ),
    (
        "acl-port-adapters",
        "a capture inside a file name (`{base}_acl.rs` gives `{base}`): `{base}` is the whole stem",
    ),
    (
        "test-has-subject",
        "a capture inside a file name (`{base}_test.rs` requires `{base}.rs`): `{base}` is the whole stem",
    ),
    (
        "integration-test-has-subject",
        "a capture inside a file name (`{base}_integration_test.rs` requires `{base}.rs`)",
    ),
    (
        "infrastructure-platform-infra-helpers",
        "an allowlist of symbols on an `exports` rule (`symbolsNot`): it is held at module grain here, admitting all of `database` and `runtime`",
    ),
    (
        "interface-utils-are-leaves",
        "a symbol-grain deny (`platform_infra::auth::Authenticator`): the rest is expressed, and that one item is not",
    ),
];

/// Where the weaker form in the manifest answers otherwise than omni does: the case, omni's
/// verdict on it, and what would close the gap.
pub const DIVERGENCES: [(&str, &str); 4] = [
    (
        "a login endpoint unit token without the coverage header",
        "login-logout-endpoint-unit-token: `header_mentions` needs a content predicate on a required sibling",
    ),
    (
        "a repository names a platform-infra Live by its re-exported name",
        "lives-only-at-composition-roots: `*Live` needs a glob in an `exports` rule's `symbols`",
    ),
    (
        "root.rs declares a root not named for its subdomain",
        "root-named-for-subdomain: `{subdomain|pascal}Root` needs a capture, case-converted, in a surface `match`",
    ),
    (
        "a handler exports one function not named for its concept",
        "one-handler-per-file: `{concept}_handler` needs a capture back-referenced in a surface `match`",
    ),
];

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

fn read(file: &str) -> Result<String, std::io::Error> {
    std::fs::read_to_string(Path::new(FIXTURE).join(file))
}

#[test]
fn the_manifest_claims_no_rule_it_cannot_say() {
    let (manifest, expected) = (
        read("architecture.yaml").unwrap(),
        read("architecture.test.yaml").unwrap(),
    );
    for (id, _) in GAPS {
        let is_partial = expected.contains(&format!("\"{id}, its own probe"));
        let is_claimed =
            manifest.contains(&format!("[{id}]")) || manifest.contains(&format!("id: {id}\n"));
        assert!(
            is_partial || !is_claimed,
            "`{id}` is a gap and has no probe, but the manifest has a rule claiming it"
        );
    }
}

#[test]
fn each_divergence_is_expected_as_it_stands() {
    let expected = read("architecture.test.yaml").unwrap();
    for (case, why) in DIVERGENCES {
        assert!(
            expected.contains(&format!("  - name: {case}\n")),
            "{case}: {why}"
        );
    }
}
