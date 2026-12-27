//! The differential corpus of the whole-tree half of the core (#168): each case under
//! `tests/fixtures/tree/` is a manifest, the facts of every file of a walked tree, a resolver
//! table, the siblings that exist and a baseline file, and its `expected.json` is what the engine
//! makes of them: the check report, the conformance snapshot, the coverage report, the baseline
//! file's bytes, the cycles and the heights. The TypeScript engine wrote the first answers;
//! `UPDATE_CORPUS=1 cargo test -p goodbones-core --test tree` rewrites the ones that differ.
//!
//! `walked` and `probeFacts` are inputs `expected.json` holds, and are kept: the files the walk
//! found, and what the TypeScript pack reads in each snippet a probe is authored with. A new case
//! starts from an `expected.json` with those two alone, written by hand.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use std::any::Any;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use goodbones_core::kernel::errors::{ImportUnresolved, LoadError, ScopeInvalid};
use goodbones_core::kernel::facts::{BindingKind, DeclarationKind, SourceFacts};
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::value::{Object, Value as ManifestValue};
use goodbones_core::modules::baseline::domain::baseline::Baseline;
use goodbones_core::modules::baseline::infrastructure::baseline_repository_live::BaselineRepositoryLive;
use goodbones_core::modules::baseline::use_cases::write_baseline::write_baseline_use_case;
use goodbones_core::modules::manifest::domain::manifest::{Describe, ManifestExtension};
use goodbones_core::modules::manifest::domain::schema::{Field, Schema, optional};
use goodbones_core::modules::manifest::infrastructure::manifest_file::{
    find_manifest_file, read_manifest_file,
};
use goodbones_core::modules::policy::domain::evaluate::structure::{Read, Texts};
use goodbones_core::modules::policy::domain::graph::{cycles_in, height_of};
use goodbones_core::modules::policy::domain::report::manifest_identity;
use goodbones_core::modules::policy::load::{
    ExtensionContext, LoadPolicyInput, LoadedExtension, PolicyExtension, load_policy,
};
use goodbones_core::modules::policy::use_cases::check_report::{
    CampaignsInput, ReportInput, check_report_use_case,
};
use goodbones_core::modules::policy::use_cases::collect_findings::{
    CollectOptions, collect_findings_use_case,
};
use goodbones_core::modules::policy::use_cases::conformance_snapshot::conformance_snapshot_use_case;
use goodbones_core::modules::policy::use_cases::measure_coverage::measure_coverage_use_case;
use goodbones_core::ports::{
    ExportFix, FactExtractor, FileSystem, Language, ModuleResolver, ReadError, ResolveScope,
    ResolvedTarget,
};
use goodbones_core::testing::{BaselineRepositoryFake, FactExtractorFake, FileSystemFake, rewrote};
use serde_json::{Value, json};
use support::{
    DirectoryFileSystem, TableLanguage, facts_from_json, first_difference, normalize, rewrite,
    updating,
};

const CORPUS: &str = "tests/fixtures/tree";

/// It stands for the campaigns family: it claims the family's keys
/// and loads nothing.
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

/// `{ "<file>" | "*": { "<specifier>": target } }`.
#[derive(Clone)]
struct CaseResolver {
    table: BTreeMap<String, BTreeMap<String, ResolvedTarget>>,
}

impl ModuleResolver for CaseResolver {
    fn resolve(
        &self,
        from_file: &str,
        specifier: &str,
    ) -> Result<ResolvedTarget, ImportUnresolved> {
        self.table
            .get(from_file)
            .and_then(|one| one.get(specifier))
            .or_else(|| self.table.get("*").and_then(|one| one.get(specifier)))
            .cloned()
            .ok_or_else(|| ImportUnresolved {
                from_file: from_file.to_owned(),
                specifier: specifier.to_owned(),
                detail: "not staged in the case".to_owned(),
            })
    }
}

/// The TypeScript pack as it describes itself, its probes read from what the case records and
/// its resolver the case's table.
struct CaseLanguage {
    pack: TableLanguage,
    resolver: CaseResolver,
}

impl Language for CaseLanguage {
    fn id(&self) -> &str {
        self.pack.id()
    }
    fn extensions(&self) -> &[String] {
        self.pack.extensions()
    }
    fn emitted_endings(&self) -> &[String] {
        self.pack.emitted_endings()
    }
    fn package_markers(&self) -> &[String] {
        self.pack.package_markers()
    }
    fn source_roots(&self) -> &[String] {
        self.pack.source_roots()
    }
    fn extractor(&self) -> &dyn FactExtractor {
        self.pack.extractor()
    }
    fn fixes(&self) -> &[ExportFix] {
        self.pack.fixes()
    }
    fn binding_kinds(&self) -> &[BindingKind] {
        self.pack.binding_kinds()
    }
    fn declaration_kinds(&self) -> &[DeclarationKind] {
        self.pack.declaration_kinds()
    }
    fn make_resolver(
        &self,
        _repo_root: &str,
        _scope: &ResolveScope,
    ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid> {
        Ok(Box::new(self.resolver.clone()))
    }
}

/// The manifest's directory, with the case's baseline file laid over it.
struct CaseFileSystem {
    manifest: DirectoryFileSystem,
    baseline: Option<(String, String)>,
}

impl FileSystem for CaseFileSystem {
    fn exists(&self, path: &str) -> bool {
        self.baseline.as_ref().is_some_and(|(at, _)| at == path) || self.manifest.exists(path)
    }
    fn is_file(&self, path: &str) -> bool {
        self.baseline.as_ref().is_some_and(|(at, _)| at == path) || self.manifest.is_file(path)
    }
    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        match &self.baseline {
            Some((at, text)) if at == path => Ok(text.clone()),
            _ => self.manifest.read_text(path),
        }
    }
    fn list(&self, dir: &str) -> Vec<String> {
        self.manifest.list(dir)
    }
}

/// A case writes a file's sites without the file they are in; the facts carry it.
fn with_file(file: &str, facts: &Value) -> Value {
    let mut facts = facts.clone();
    for key in ["memberSites", "exportSites"] {
        if let Some(sites) = facts[key].as_array_mut() {
            for site in sites {
                site["file"] = json!(file);
            }
        } else {
            facts[key] = json!([]);
        }
    }
    if facts.get("specifiers").is_none() {
        facts["specifiers"] = json!([]);
    }
    facts
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The case, with the files of the evaluations case it borrows.
fn spec_of(dir: &Path) -> Value {
    let mut spec = read_json(&dir.join("case.json"));
    if let Some(evaluation) = spec["evaluation"].as_str() {
        let borrowed = read_json(&dir.join(evaluation).join("case.json"));
        for key in ["files", "resolve", "exists"] {
            if spec.get(key).is_none() {
                spec[key] = borrowed[key].clone();
            }
        }
    }
    spec
}

/// The manifest's `baseline`, where it names one.
fn baseline_path_of(manifest: &ManifestValue) -> Option<String> {
    match manifest {
        ManifestValue::Object(object) => match object.get("baseline") {
            Some(ManifestValue::String(at)) => Some(at.clone()),
            _ => None,
        },
        ManifestValue::Null
        | ManifestValue::Bool(_)
        | ManifestValue::Number(_)
        | ManifestValue::String(_)
        | ManifestValue::Array(_) => None,
    }
}

/// Runs one case as the dump script does, and prints it in the dump's shape.
fn run(dir: &Path, expected: &Value) -> (Value, String) {
    let spec = spec_of(dir);
    let manifest_dir = dir.join(spec["manifest"].as_str().unwrap());

    let mut extractor = FactExtractorFake::new();
    for probe in expected["probeFacts"].as_array().into_iter().flatten() {
        extractor = extractor.with(
            probe["source"].as_str().unwrap(),
            facts_from_json(&probe["facts"]),
        );
    }
    let resolver = CaseResolver {
        table: serde_json::from_value(spec["resolve"].clone()).unwrap_or_default(),
    };
    let language = CaseLanguage {
        pack: TableLanguage::typescript(extractor),
        resolver,
    };
    let languages: Vec<&dyn Language> = vec![&language];

    let directory = DirectoryFileSystem {
        root: manifest_dir.clone(),
    };
    let config_path =
        goodbones_core::kernel::paths::basename(&find_manifest_file(&directory, ".").unwrap());
    let read = read_manifest_file(&directory, None, &config_path).unwrap();
    let fs = CaseFileSystem {
        manifest: directory,
        baseline: baseline_path_of(&read.manifest)
            .zip(spec["baseline"].as_str().map(str::to_owned)),
    };

    let stand_in = CampaignsStandIn;
    let extensions: Vec<&dyn PolicyExtension> = vec![&stand_in];
    let policy = load_policy(&LoadPolicyInput {
        repo_root: ".",
        config_path: &config_path,
        manifest: &read.manifest,
        locate: read.locate.as_ref(),
        languages: &languages,
        file_system: &fs,
        extensions: &extensions,
        uninstalled: &[],
        now: 0.0,
    })
    .unwrap_or_else(|error| panic!("{}: {error}", dir.display()));

    // The host's half: the walk, the facts the case stages, the siblings that
    // exist, and the manifest's bytes.
    let walked: Vec<String> = serde_json::from_value(expected["walked"].clone()).unwrap();
    let staged: BTreeMap<String, SourceFacts> = spec["files"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(file, facts)| (file.clone(), facts_from_json(&with_file(file, facts))))
        .collect();
    let facts_of = |file: &str| staged.get(file).cloned().unwrap_or_default();
    let exists: Vec<String> = serde_json::from_value(spec["exists"].clone()).unwrap_or_default();
    let structure = FileSystemFake::new(exists, &[]);
    let bytes = std::fs::read(manifest_dir.join(&config_path)).unwrap();
    let manifest = manifest_identity(&config_path, Some(&bytes));
    let roots: Vec<String> =
        serde_json::from_value(spec.get("roots").cloned().unwrap_or(json!(["."]))).unwrap();
    let campaigns = CampaignsInput::default();
    let input = ReportInput {
        roots: &roots,
        files: &walked,
        manifest: &manifest,
        campaigns: &campaigns,
    };

    let for_check = collect_findings_use_case(
        &policy,
        &structure,
        &walked,
        &Texts::new(&|_| std::rc::Rc::default(), &|_| Read::default()),
        facts_of,
        CollectOptions::default(),
    );
    // The baseline is read when the report is taken, through the repository, over the case's.
    let baselines = BaselineRepositoryLive::new(&fs, &manifest_dir);
    let check = check_report_use_case(&policy, &baselines, &for_check, input).unwrap();
    let with_graph = collect_findings_use_case(
        &policy,
        &structure,
        &walked,
        &Texts::new(&|_| std::rc::Rc::default(), &|_| Read::default()),
        facts_of,
        CollectOptions { graph: true },
    );
    // The corpus is ordered as `en_US.UTF-8` orders: the root collation.
    let snapshot =
        conformance_snapshot_use_case(&policy, &baselines, &with_graph, input, &Collation::root())
            .unwrap();
    let measured = measure_coverage_use_case(&policy, &walked).unwrap();

    let repository = BaselineRepositoryFake::default();
    write_baseline_use_case(&repository, Some("baseline.json"), &for_check.violations).unwrap();
    let baseline_file = repository.text_at("baseline.json").unwrap();

    let graph = with_graph.graph.as_ref().unwrap();
    let heights: serde_json::Map<String, Value> = height_of(graph)
        .into_iter()
        .map(|(file, height)| (file, json!(height)))
        .collect();
    let coverage = measured.coverage;

    let actual = json!({
        "walked": walked,
        "check": check.report,
        "snapshot": snapshot,
        "coverage": {
            "walked": measured.walked,
            "outside": measured.outside,
            "coverage": {
                "files": coverage.files,
                "imports": { "covered": coverage.imports.covered, "total": coverage.imports.total },
                "structure": {
                    "enumerated": coverage.structure.enumerated,
                    "open": coverage.structure.open,
                    "total": coverage.structure.total,
                },
                "members": { "covered": coverage.members.covered, "total": coverage.members.total },
                "surface": { "covered": coverage.surface.covered, "total": coverage.surface.total },
                "graph": { "covered": coverage.graph.covered, "total": coverage.graph.total },
            },
        },
        "baselineFile": baseline_file,
        "cycles": cycles_in(graph),
        "heights": heights,
    });
    (actual, baseline_file)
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

fn schema() -> jsonschema::Validator {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/conformance.schema.json");
    jsonschema::validator_for(&read_json(&path)).unwrap()
}

#[test]
fn every_tree_answers_as_recorded() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(CORPUS);
    let mut all = Vec::new();
    cases(&root, &mut all);
    assert!(all.len() > 20, "the corpus is missing: {}", all.len());
    let validator = schema();
    let updating = updating();
    let (mut failures, mut rewritten) = (Vec::new(), Vec::new());
    for dir in &all {
        let name = dir.strip_prefix(&root).unwrap().display().to_string();
        let mut expected = read_json(&dir.join("expected.json"));
        let (actual, baseline_file) = run(dir, &expected);

        // Written files are byte-identical, not merely equal as values.
        if baseline_file != expected["baselineFile"].as_str().unwrap_or_default() && !updating {
            failures.push(format!("{name}: the baseline file's bytes differ"));
        }
        // The snapshot is the published shape.
        if let Some(error) = validator.iter_errors(&actual["snapshot"]).next() {
            failures.push(format!(
                "{name}: the snapshot does not match its schema: {error}"
            ));
        }
        if let Value::Object(map) = &mut expected {
            map.remove("probeFacts");
        }
        let (actual, expected) = (normalize(actual), normalize(expected));
        if let Some(difference) = first_difference("", &actual, &expected) {
            if updating {
                rewritten.push(rewrite(dir, &actual, &["walked", "probeFacts"]));
                continue;
            }
            failures.push(format!("{name}: {difference}"));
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

/// A recorded baseline's bytes decode and re-serialize to themselves, and it holds every entry the
/// recorded report carries.
#[test]
fn a_recorded_baseline_is_read_and_written_as_it_was() {
    // The other test is rewriting what this one reads.
    if updating() {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(CORPUS);
    let mut all = Vec::new();
    cases(&root, &mut all);
    for dir in &all {
        let expected = read_json(&dir.join("expected.json"));
        let written = expected["baselineFile"].as_str().unwrap();
        assert_eq!(
            Baseline::decode(written).serialize(),
            written,
            "{}",
            dir.display()
        );
        if let Some(text) = spec_of(dir)["baseline"].as_str() {
            let staged = Baseline::decode(text);
            let carried: Vec<&str> = expected["check"]["violations"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|one| one["baselined"] == json!(true))
                .map(|one| one["fingerprint"].as_str().unwrap())
                .collect();
            for fingerprint in carried {
                assert!(staged.entries.iter().any(|entry| entry == fingerprint));
            }
        }
    }
}
