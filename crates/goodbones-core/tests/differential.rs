//! The differential corpus: every manifest under `tests/fixtures/manifests`, read, decoded,
//! lowered and loaded, against its `expected.json`. The TypeScript engine wrote the first answers;
//! `UPDATE_CORPUS=1 cargo test -p goodbones-core --test differential` rewrites the ones that differ.
//!
//! A new case is a folder with a manifest and an `expected.json` of `{}`. `probeFacts` is an input:
//! what the TypeScript pack reads in each snippet a probe is authored with, which the core cannot
//! ask it, so it is written by hand and kept. `evaluations.rs` and `tree.rs` read these cases:
//! rewrite this corpus first.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use std::any::Any;
use std::path::{Path, PathBuf};

use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::value::Object;
use goodbones_core::modules::manifest::domain::manifest::{
    Describe, ManifestExtension, UninstalledExtension,
};
use goodbones_core::modules::manifest::domain::schema::{Field, Schema, optional};
use goodbones_core::modules::manifest::infrastructure::manifest_file::{
    find_manifest_file, read_manifest_file,
};
use goodbones_core::modules::policy::load::{
    ExtensionContext, LoadPolicyInput, LoadedExtension, PolicyExtension, load_policy,
};
use goodbones_core::ports::Language;
use goodbones_core::testing::{FactExtractorFake, rewrote};
use serde_json::{Value, json};
use support::{
    DirectoryFileSystem, TableLanguage, facts_from_json, first_difference, normalize, rewrite,
    updating,
};

/// It stands for the campaigns family: it claims the family's keys
/// and decodes them to themselves.
struct CampaignsStandIn;

impl ManifestExtension for CampaignsStandIn {
    fn id(&self) -> &'static str {
        "campaigns"
    }
    fn manifest_fields(&self) -> Vec<Field> {
        vec![
            optional("campaigns", Schema::Unknown),
            optional("ledger", Schema::Unknown),
        ]
    }
    fn decode(
        &self,
        slice: &Object,
        _describe: &Describe<'_>,
    ) -> Result<Box<dyn Any>, Vec<String>> {
        Ok(Box::new(slice.clone()))
    }
}

impl PolicyExtension for CampaignsStandIn {
    fn load(&self, _context: &ExtensionContext<'_, '_, '_>) -> Result<LoadedExtension, LoadError> {
        Ok(LoadedExtension {
            reads_literals: false,
            ids: Vec::new(),
            value: Box::new(()),
            vacuous: Vec::new(),
            refusals: Vec::new(),
        })
    }
}

fn cases(dir: &Path, out: &mut Vec<PathBuf>) {
    if dir.join("expected.json").exists() {
        out.push(dir.to_path_buf());
        return;
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    entries.sort();
    for entry in entries {
        cases(&entry, out);
    }
}

/// Runs one case, and prints it in the shape `expected.json` holds.
fn run(dir: &Path) -> Value {
    let expected: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap()).unwrap();
    let options: Value = std::fs::read_to_string(dir.join("case.json"))
        .map_or_else(|_| json!({}), |text| serde_json::from_str(&text).unwrap());

    let mut extractor = FactExtractorFake::new();
    for probe in expected["probeFacts"].as_array().into_iter().flatten() {
        extractor = extractor.with(
            probe["source"].as_str().unwrap(),
            facts_from_json(&probe["facts"]),
        );
    }
    let language = TableLanguage::typescript(extractor);
    let languages: Vec<&dyn Language> = vec![&language];
    let fs = DirectoryFileSystem {
        root: dir.to_path_buf(),
    };

    let config_path = match options["manifest"].as_str() {
        Some(manifest) => manifest.to_owned(),
        None => match find_manifest_file(&fs, ".") {
            Ok(found) => goodbones_core::kernel::paths::basename(&found),
            Err(error) => return json!({ "error": error.to_string(), "thrown": "ConfigInvalid" }),
        },
    };
    let read = match read_manifest_file(&fs, None, &config_path) {
        Ok(read) => read,
        Err(error) => {
            let thrown = if matches!(error, LoadError::Thrown(_)) {
                "Error"
            } else {
                "ConfigInvalid"
            };
            return json!({ "error": error.to_string(), "thrown": thrown });
        }
    };
    let files: Vec<String> = read.files.clone();

    let stand_in = CampaignsStandIn;
    let extensions: Vec<&dyn PolicyExtension> = if options["campaigns"] == json!(false) {
        Vec::new()
    } else {
        vec![&stand_in]
    };
    let uninstalled: Vec<UninstalledExtension> = options["uninstalled"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|one| UninstalledExtension {
            manifest_keys: one["manifestKeys"]
                .as_array()
                .unwrap()
                .iter()
                .map(|key| key.as_str().unwrap().to_owned())
                .collect(),
            install: one["install"].as_str().unwrap().to_owned(),
        })
        .collect();

    let loaded = load_policy(&LoadPolicyInput {
        repo_root: ".",
        config_path: &config_path,
        manifest: &read.manifest,
        locate: read.locate.as_ref(),
        languages: &languages,
        file_system: &fs,
        extensions: &extensions,
        uninstalled: &uninstalled,
        now: 0.0,
    });
    match loaded {
        Err(LoadError::Thrown(message)) => json!({ "error": message, "thrown": "Error" }),
        Err(error) => json!({ "files": files, "error": error.to_string() }),
        Ok(policy) => json!({
            "files": files,
            "config": serde_json::to_value(&policy.config).unwrap(),
            "notices": policy.notices,
            "lowered": serde_json::to_value(&policy.lowered).unwrap(),
        }),
    }
}

#[test]
fn every_case_answers_as_recorded() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/manifests");
    let mut all = Vec::new();
    cases(&root, &mut all);
    assert!(!all.is_empty());
    let updating = updating();
    let (mut failures, mut rewritten) = (Vec::new(), Vec::new());
    for dir in &all {
        let mut expected: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap())
                .unwrap();
        if let Value::Object(map) = &mut expected {
            map.remove("probeFacts");
        }
        let actual = run(dir);
        let (actual, expected) = (normalize(actual), normalize(expected));
        if let Some(difference) = first_difference("", &actual, &expected) {
            if updating {
                rewritten.push(rewrite(dir, &actual, &["probeFacts"]));
                continue;
            }
            failures.push(format!(
                "{}: {difference}",
                dir.strip_prefix(&root).unwrap().display()
            ));
        }
    }
    assert!(
        rewritten.is_empty(),
        "{}",
        rewrote("UPDATE_CORPUS", &rewritten)
    );
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        all.len(),
        failures.join("\n")
    );
}
