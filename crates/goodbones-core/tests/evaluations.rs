//! The differential corpus of the per-file families (#166): each case under
//! `tests/fixtures/evaluations/` is given facts, a resolver table and the files that exist, and
//! its `expected.json` is what the engine makes of them, violations and fingerprints alike. The
//! TypeScript engine wrote the first answers; `UPDATE_CORPUS=1 cargo test -p goodbones-core --test evaluations`
//! rewrites the ones that differ. A new case is a folder with a `case.json` and an `expected.json`
//! of `{}`.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use goodbones_core::kernel::errors::ImportUnresolved;
use goodbones_core::kernel::facts::{Binding, ExportSite, MemberSite, SourceFacts};
use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::violation::Violation;
use goodbones_core::modules::manifest::domain::rules::{
    ExportRule, ImportRule, MemberRule, StructureConfig, SurfaceRule,
};
use goodbones_core::modules::policy::domain::evaluate::structure::{Read, Texts};
use goodbones_core::modules::policy::domain::exports::{
    CompiledExportRule, compile_export_rules, export_rules_failing_their_probe,
};
use goodbones_core::modules::policy::domain::imports::{
    CompiledImportRule, compile_import_rules, rules_failing_their_probe,
};
use goodbones_core::modules::policy::domain::members::{
    CompiledMemberRule, compile_member_rules, member_rules_failing_their_probe,
};
use goodbones_core::modules::policy::domain::structure::{
    CompiledStructure, compile_structure, structure_rules_failing_their_probe,
};
use goodbones_core::modules::policy::domain::surface::{
    CompiledSurfaceRule, compile_surface_rules, surface_rules_failing_their_probe,
};
use goodbones_core::modules::policy::use_cases::evaluate_file::{
    PerFileRules, UnresolvedPolicy, evaluate_file_use_case,
};
use goodbones_core::ports::{ModuleResolver, ResolvedTarget};
use goodbones_core::testing::{FactExtractorFake, FileSystemFake, rewrote};
use serde::Deserialize;
use serde_json::{Value, json};
use support::{rewrite, updating};

const CORPUS: &str = "tests/fixtures/evaluations";

/// The lowered rules of the per-file families, as a manifest case recorded them.
#[derive(Deserialize)]
struct Lowered {
    #[serde(default)]
    imports: Vec<ImportRule>,
    #[serde(default)]
    exports: Vec<ExportRule>,
    #[serde(default)]
    members: Vec<MemberRule>,
    #[serde(default)]
    surface: Vec<SurfaceRule>,
    structure: StructureConfig,
}

struct Compiled {
    imports: Vec<CompiledImportRule>,
    exports: Vec<CompiledExportRule>,
    members: Vec<CompiledMemberRule>,
    surface: Vec<CompiledSurfaceRule>,
    structure: CompiledStructure,
}

impl Compiled {
    fn of(lowered: &Lowered) -> Self {
        Self {
            imports: compile_import_rules(&lowered.imports).unwrap(),
            exports: compile_export_rules(&lowered.exports).unwrap(),
            members: compile_member_rules(&lowered.members).unwrap(),
            surface: compile_surface_rules(&lowered.surface).unwrap(),
            structure: compile_structure(&lowered.structure).unwrap(),
        }
    }

    fn rules(&self) -> PerFileRules<'_> {
        PerFileRules {
            imports: &self.imports,
            exports: &self.exports,
            members: &self.members,
            surface: &self.surface,
            structure: &self.structure,
        }
    }
}

/// A resolver keyed by importer and specifier, with `*` answering for any importer.
struct CaseResolver(HashMap<String, HashMap<String, ResolvedTarget>>);

impl ModuleResolver for CaseResolver {
    fn resolve(
        &self,
        from_file: &str,
        specifier: &str,
    ) -> Result<ResolvedTarget, ImportUnresolved> {
        self.0
            .get(from_file)
            .and_then(|table| table.get(specifier))
            .or_else(|| self.0.get("*").and_then(|table| table.get(specifier)))
            .cloned()
            .ok_or_else(|| ImportUnresolved {
                from_file: from_file.to_owned(),
                specifier: specifier.to_owned(),
                detail: "not staged in the case".to_owned(),
            })
    }
}

/// Facts as a case writes them: bindings as `[specifier, bindings]` pairs, sites without a file.
fn facts_of(file: &str, json: &Value) -> SourceFacts {
    let with_file = |site: &Value| {
        let mut site = site.clone();
        site["file"] = json!(file);
        site
    };
    let list = |key: &str| {
        json.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    SourceFacts {
        specifiers: serde_json::from_value(json!(list("specifiers"))).unwrap(),
        bindings: list("bindings")
            .iter()
            .map(|pair| {
                let specifier: String = serde_json::from_value(pair[0].clone()).unwrap();
                let bindings: Vec<Binding> = serde_json::from_value(pair[1].clone()).unwrap();
                (specifier, bindings)
            })
            .collect(),
        member_sites: list("memberSites")
            .iter()
            .map(|site| serde_json::from_value::<MemberSite>(with_file(site)).unwrap())
            .collect(),
        export_sites: list("exportSites")
            .iter()
            .map(|site| serde_json::from_value::<ExportSite>(with_file(site)).unwrap())
            .collect(),
        sites: serde_json::from_value(json!(list("sites"))).unwrap(),
        items: serde_json::from_value(json!(list("items"))).unwrap(),
        limits: Vec::new(),
        ..SourceFacts::default()
    }
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn cases_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    entries.sort();
    for entry in entries {
        if entry.join("case.json").exists() {
            found.push(entry);
        } else {
            found.extend(cases_under(&entry));
        }
    }
    found
}

/// What the Rust engine makes of one case, in the shape `expected.json` holds.
fn evaluate_case(dir: &Path) -> Value {
    let spec = read_json(&dir.join("case.json"));
    let (lowered, mut probe_facts) = match spec.get("loweredFrom") {
        Some(from) => {
            let recorded = read_json(&dir.join(from.as_str().unwrap()));
            (
                recorded["lowered"].clone(),
                recorded["probeFacts"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
            )
        }
        None => (spec["lowered"].clone(), Vec::new()),
    };
    probe_facts.extend(spec["probeFacts"].as_array().cloned().unwrap_or_default());
    let lowered: Lowered = serde_json::from_value(lowered).unwrap();
    let compiled = Compiled::of(&lowered);

    let resolver = CaseResolver(
        serde_json::from_value(spec.get("resolve").cloned().unwrap_or(json!({}))).unwrap(),
    );
    let exists: Vec<String> =
        serde_json::from_value(spec.get("exists").cloned().unwrap_or(json!([]))).unwrap();
    let file_system = FileSystemFake::new(exists, &[]);
    let ignore: Vec<JsRegex> = spec
        .get("ignoreUnresolved")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|one| JsRegex::new(one.as_str().unwrap()).unwrap())
        .collect();
    let policy = UnresolvedPolicy {
        off: spec.get("unresolved").and_then(Value::as_str) == Some("off"),
        ignore: &ignore,
    };

    let mut violations: Vec<Violation> = Vec::new();
    let mut unresolved = Vec::new();
    let mut edges = Vec::new();
    for (file, facts) in spec["files"].as_object().unwrap() {
        let findings = evaluate_file_use_case(
            compiled.rules(),
            policy,
            &file_system,
            &resolver,
            file,
            &Texts::new(&|_| std::rc::Rc::default(), &|_| Read::default()),
            || facts_of(file, facts),
        );
        violations.extend(findings.violations);
        unresolved.extend(findings.unresolved);
        edges.extend(findings.edges);
    }

    let mut extractor = FactExtractorFake::new();
    for one in &probe_facts {
        let file = one["file"].as_str().unwrap();
        extractor = extractor.with(
            one["source"].as_str().unwrap(),
            facts_of(file, &one["facts"]),
        );
    }
    let names = |rules: Vec<String>| json!(rules);

    json!({
        "violations": violations,
        "fingerprints": violations.iter().map(Violation::fingerprint).collect::<Vec<_>>(),
        "unresolved": unresolved,
        "edges": edges,
        "probeFailures": {
            "imports": names(rules_failing_their_probe(&compiled.imports).iter().map(|rule| rule.name.clone()).collect()),
            "exports": names(export_rules_failing_their_probe(&compiled.exports, &extractor).iter().map(|rule| rule.name.clone()).collect()),
            "members": names(member_rules_failing_their_probe(&compiled.members, &extractor).iter().map(|rule| rule.name.clone()).collect()),
            "surface": names(surface_rules_failing_their_probe(&compiled.surface, &extractor).iter().map(|rule| rule.name.clone()).collect()),
            "structure": names(structure_rules_failing_their_probe(&compiled.structure)),
        },
    })
}

#[test]
fn the_per_file_families_answer_as_recorded() {
    let cases = cases_under(Path::new(CORPUS));
    assert!(!cases.is_empty(), "no cases under {CORPUS}");
    let updating = updating();
    let mut rewritten = Vec::new();
    for dir in cases {
        let expected = read_json(&dir.join("expected.json"));
        let actual = evaluate_case(&dir);
        if updating {
            if actual != expected {
                rewritten.push(rewrite(&dir, &actual, &[]));
            }
            continue;
        }
        for key in [
            "violations",
            "fingerprints",
            "unresolved",
            "edges",
            "probeFailures",
        ] {
            assert_eq!(actual[key], expected[key], "{}: {key}", dir.display());
        }
    }
    assert!(
        rewritten.is_empty(),
        "{}",
        rewrote("UPDATE_CORPUS", &rewritten)
    );
}
