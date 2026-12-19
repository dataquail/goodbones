//! A module that timed out runs again once any file of the manifest changes, one it includes too.
#![forbid(unsafe_code)]
// An integration test is all helpers, which clippy's test exemptions do not reach.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use goodbones_campaigns::infrastructure::campaign_functions_live::CampaignFunctionsLive;
use goodbones_core::infrastructure::file_system_live::FileSystemLive;
use goodbones_core::kernel::value::Value;
use goodbones_core::modules::policy::load::LoadPolicyFileInput;
use goodbones_core::modules::policy::use_cases::load_policy_file::load_policy_file_use_case;
use goodbones_js::testing::ConsoleFake;
use goodbones_js::{JsEngine, JsOptions, Quarantine};

#[test]
fn an_edit_to_an_included_file_lets_a_module_that_timed_out_run_again() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
    write("architecture.yaml", "campaigns: { include: ./c.yaml }\n");
    write("c.yaml", "one: { fn: \"./m.mjs#f\" }\n");
    write("m.mjs", "console.log('run'); for (;;) {}\n");
    let root = root.to_string_lossy().into_owned();
    let console = Arc::new(ConsoleFake::default());
    let quarantine = Quarantine::new();
    let file_system = FileSystemLive::new(&root);
    let attempt = || {
        let mut options = JsOptions::live(&root, None).with_quarantine(&quarantine);
        options.console = console.clone();
        options.bounds.call_timeout = Duration::from_millis(300);
        let functions = CampaignFunctionsLive::new(Rc::new(JsEngine::new(options)));
        let import =
            |path: &str, files: &[String], manifest: &Value| functions.load(path, files, manifest);
        let loaded = load_policy_file_use_case(&LoadPolicyFileInput {
            repo_root: &root,
            config: None,
            languages: &[],
            file_system: &file_system,
            modules: None,
            extensions: &[],
            uninstalled: &[],
            screen: Some(&import),
            pinned_now: Some("0"),
            clock: 0.0,
        });
        let Err(refused) = loaded else {
            panic!("the module ends");
        };
        let error = refused.error;
        assert!(error.to_string().contains("ran past the 0.3 s"), "{error}");
        console.printed().len()
    };
    assert_eq!(attempt(), 1);
    assert_eq!(attempt(), 1);
    write("c.yaml", "one: { fn: \"./m.mjs#f\" } # edited\n");
    assert_eq!(attempt(), 2);
}
