//! What a campaign names and the host did not bring: refused as the policy loads, since the term
//! would report nothing and the campaign look complete.
#![forbid(unsafe_code)]

use goodbones_campaigns::load::extension::CampaignsExtension;
use goodbones_core::infrastructure::file_system_live::FileSystemLive;
use goodbones_core::modules::policy::load::{LoadPolicyFileInput, PolicyExtension};
use goodbones_core::modules::policy::use_cases::load_policy_file::load_policy_file_use_case;
use goodbones_core::ports::language::Language;
use goodbones_typescript::typescript_language;

/// The refusal of a campaign of one term, by a host that brings neither functions nor reports.
fn refusal(term: &str, probe: &str) -> std::io::Result<String> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().to_string_lossy().into_owned();
    let manifest = format!(
        r#"{{
  "resolve": {{ "scopes": [{{ "files": "", "language": "typescript", "options": {{ "tsconfig": "tsconfig.json" }} }}] }},
  "campaigns": {{ "js-to-ts": {{ "why": "w", "how": "h", "scope": ["src/**"], "objectives": {{ "port-it": {{
    "holdout": "file", "match": {term}, "probes": {{ "fires": [{{ "path": "src/a.ts", {probe} }}] }}
  }} }} }} }},
  "tree": {{ "src/": {{ "layout": "open", "children": {{}} }} }}
}}"#
    );
    std::fs::write(dir.path().join("architecture.json"), manifest)?;
    std::fs::write(dir.path().join("tsconfig.json"), "{}")?;
    let typescript = typescript_language();
    let languages: [&dyn Language; 1] = [&typescript];
    let file_system = FileSystemLive::new(&root);
    let extension = CampaignsExtension::new();
    let extensions: [&dyn PolicyExtension; 1] = [&extension];
    let loaded = load_policy_file_use_case(&LoadPolicyFileInput {
        repo_root: &root,
        config: None,
        languages: &languages,
        file_system: &file_system,
        modules: None,
        extensions: &extensions,
        uninstalled: &[],
        screen: None,
        pinned_now: None,
        clock: 0.0,
    });
    Ok(loaded
        .err()
        .map_or_else(String::new, |refused| refused.error.to_string()))
}

#[test]
fn a_function_the_host_did_not_load_is_named() {
    let said = refusal(
        r#"{ "fn": "./campaigns/x.mjs#isLegacy" }"#,
        r#""source": "x""#,
    )
    .unwrap();
    let named = "predicate function the host did not load: ./campaigns/x.mjs#isLegacy";
    assert!(said.contains(named), "{said}");
}

#[test]
fn a_report_term_wants_a_source_of_reports() {
    let said = refusal(
        r#"{ "report": { "command": "tsc --noEmit", "format": "tsc", "codes": ["TS2551"] } }"#,
        r#""report": [{ "line": 1, "code": "TS2551", "message": "m" }]"#,
    )
    .unwrap();
    let named = "hold a `report` term and the host provided no report source: campaign/js-to-ts";
    assert!(said.contains(named), "{said}");
}
