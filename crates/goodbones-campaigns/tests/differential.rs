//! The differential corpus of the campaigns family (#172): each case under
//! `tests/fixtures/campaigns/<case>/repo` is a repository with a manifest, and `expected.json`
//! beside it is what the engine makes of it: the load's refusal, or the lowered campaigns and, per campaign, the files it sees, every
//! objective's hits, `explain` lines and measured parts per file, and the sectors its perimeter
//! births, as JSON values. The TypeScript engine wrote the first answers;
//! `UPDATE_CORPUS=1 cargo test -p goodbones-campaigns --test differential` rewrites the ones that
//! differ. A new case is a folder with a `repo/` and an `expected.json` of `{}`, and a `locale` where
//! it is not to be answered under `en_US.UTF-8`.
#![forbid(unsafe_code)]

use std::path::Path;
use std::rc::Rc;

use goodbones_campaigns::infrastructure::campaign_functions_live::CampaignFunctionsLive;
use goodbones_campaigns::infrastructure::report_source_live::ReportSourceLive;
use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
use goodbones_campaigns::load::campaign_policy::{CampaignPolicy, campaigns_of};
use goodbones_campaigns::load::extension::CampaignsExtension;
use goodbones_campaigns::modules::detectors::domain::compile::{
    CompiledMeasure, CompiledObjective, CompiledPerimeter,
};
use goodbones_campaigns::modules::detectors::domain::evaluate::{
    CampaignInput, EvaluationError, candidates_of, evaluate_objective, explain_detector,
    measure_file,
};
use goodbones_campaigns::modules::sectors::domain::sectors::{
    Project, SectorDiscovery, SectorError, discover_sectors,
};
use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::infrastructure::walk::list_workspace_projects;
use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::ordering::{Collation, compare_utf16};
use goodbones_core::kernel::value::number_to_serde;
use goodbones_core::modules::policy::load::LoadPolicyFileInput;
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::load_policy_file::load_policy_file_use_case;
use goodbones_core::ports::syntax_matcher::{SyntaxMatcher, SyntaxTree};
use goodbones_core::ports::{FactExtractor, Language};
use goodbones_core::testing::{brought_up_to_date, rewrote, updating};
use goodbones_js::{JsEngine, JsOptions};
use goodbones_typescript::typescript_language;
use serde_json::{Value as Json, json};

const SKIPPED: [&str; 3] = ["node_modules", ".architecture-campaigns", ".git"];

fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if SKIPPED.contains(&name.as_str()) {
            continue;
        }
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if entry.path().is_dir() {
            walk(&entry.path(), &relative, out);
        } else {
            out.push(relative);
        }
    }
}

fn extension_of(file: &str) -> String {
    let base = file.rsplit('/').next().unwrap_or(file);
    match base.rfind('.') {
        Some(dot) if dot > 0 => base.get(dot..).unwrap_or("").to_owned(),
        _ => String::new(),
    }
}

struct World<'w, 'a> {
    root: &'w str,
    policy: &'w LoadedPolicy<'a>,
    family: &'w CampaignPolicy,
    file_system: &'w FileSystemLive,
    collation: &'w Collation,
}

/// One file as the evaluator reads it, owned.
struct FileInput {
    file: String,
    text: String,
    facts: goodbones_core::kernel::facts::SourceFacts,
    syntax: Option<Box<dyn SyntaxTree>>,
}

impl World<'_, '_> {
    fn read(&self, file: &str) -> FileInput {
        let text = std::fs::read_to_string(Path::new(self.root).join(file)).unwrap_or_default();
        let facts = self.policy.extractor().facts_of(file, &text);
        let matcher: Option<&dyn SyntaxMatcher> = self
            .policy
            .routes
            .iter()
            .find(|route| route.scope.files.test(file))
            .and_then(|route| self.family.matcher_for(route.language.id()));
        FileInput {
            syntax: matcher.and_then(|one| one.parse(file, &text)),
            file: file.to_owned(),
            text,
            facts,
        }
    }

    fn input<'i>(&'i self, one: &'i FileInput) -> CampaignInput<'i> {
        CampaignInput {
            file: &one.file,
            text: &one.text,
            as_is: &one.text,
            facts: &one.facts,
            resolver: &self.policy.resolver,
            file_system: self.file_system,
            syntax: one.syntax.as_deref(),
            reports: self
                .family
                .reports
                .as_deref()
                .unwrap_or(&goodbones_campaigns::ports::NoReports),
            functions: self.family.functions.as_ref(),
            collation: self.collation,
        }
    }
}

fn scrub(text: &str, root: &str) -> String {
    text.replace(root, "<root>")
}

/// One objective's answers on one file: its hits, its explanation and what it measures.
fn dump_objective_file(
    objective: &CompiledObjective,
    input: &CampaignInput<'_>,
) -> Result<Json, EvaluationError> {
    let mut one = serde_json::Map::new();
    if objective.detect.is_some() {
        let hits: Vec<Json> = evaluate_objective(objective, input)?
            .into_iter()
            .map(|hit| json!({ "subject": hit.violation.subject, "range": hit.range }))
            .collect();
        one.insert("hits".to_owned(), Json::Array(hits));
    }
    if let Some(detect) = objective.detector() {
        let lines: Vec<Json> = explain_detector(Some(detect), input)?
            .into_iter()
            .map(|line| {
                let mut entry = json!({ "term": line.term, "answer": line.answer });
                if let (Some(count), Some(object)) = (line.count, entry.as_object_mut()) {
                    object.insert("count".to_owned(), json!(count));
                }
                entry
            })
            .collect();
        one.insert("explain".to_owned(), Json::Array(lines));
    }
    if let Some(measure) = &objective.measure
        && !matches!(measure, CompiledMeasure::Command { .. })
    {
        let parts = measure_file(measure, input)?;
        one.insert(
            "measured".to_owned(),
            json!({ "of": number_to_serde(parts.of), "per": number_to_serde(parts.per) }),
        );
    }
    Ok(Json::Object(one))
}

fn dump_campaigns(
    world: &World<'_, '_>,
    files: &[String],
    known: &[String],
) -> Result<Json, EvaluationError> {
    let mut out = Vec::new();
    for rule in &world.family.campaign_rules {
        let seen: Vec<String> = files
            .iter()
            .filter(|file| {
                let extension = extension_of(file);
                rule.scope.iter().any(|pattern| pattern.test(file))
                    && (known.contains(&extension) || rule.extensions.contains(&extension))
            })
            .cloned()
            .collect();
        let mut objectives = serde_json::Map::new();
        for objective in &rule.objectives {
            let mut per_file = serde_json::Map::new();
            for file in &seen {
                let read = world.read(file);
                let one = dump_objective_file(objective, &world.input(&read))?;
                per_file.insert(file.clone(), one);
            }
            objectives.insert(objective.id.clone(), Json::Object(per_file));
        }

        let projects: Vec<Project> = if matches!(rule.perimeter, Some(CompiledPerimeter::Nx)) {
            list_workspace_projects(Path::new(world.root), &[".".to_owned()], &Collation::root())
                .unwrap_or_default()
                .into_iter()
                .map(|one| Project {
                    name: one.name,
                    root: one.root,
                })
                .collect()
        } else {
            Vec::new()
        };
        let read_text = |file: &str| std::fs::read_to_string(Path::new(world.root).join(file)).ok();
        let matches = |file: &str| -> Result<Vec<String>, EvaluationError> {
            let Some(CompiledPerimeter::Match { detect, unit, .. }) = &rule.perimeter else {
                return Ok(Vec::new());
            };
            let read = world.read(file);
            Ok(candidates_of(detect, *unit, &world.input(&read))?
                .into_iter()
                .map(|one| one.key.split('#').next().unwrap_or("").to_owned())
                .collect())
        };
        let index = discover_sectors(
            rule,
            &SectorDiscovery {
                files: &seen,
                read_text: &read_text,
                perimeter_matches: Some(&matches),
                projects: &projects,
            },
        )
        .map_err(|error| match error {
            SectorError::Evaluation(one) => one,
            thrown @ SectorError::Thrown(_) => {
                EvaluationError::Syntax(goodbones_core::ports::syntax_matcher::SyntaxRuleInvalid {
                    detail: thrown.to_string(),
                })
            }
        })?;
        let sectors: Vec<Json> = index
            .sectors
            .values()
            .map(|sector| {
                json!({
                    "name": sector.name,
                    "roots": sector.roots,
                    "files": sector.files,
                    "marker": sector.marker,
                    "declaration": sector.declaration.as_ref().map(|one| json!({ "file": one.file, "anchor": one.anchor })),
                    "unmatchedOwns": sector.unmatched_owns,
                })
            })
            .collect();
        let sector_of: serde_json::Map<String, Json> = seen
            .iter()
            .map(|file| (file.clone(), json!(index.sector_of(file))))
            .collect();
        out.push(json!({
            "id": rule.id,
            "files": seen,
            "objectives": objectives,
            "sectors": sectors,
            "legacy": index.legacy,
            "shared": index.shared,
            "drift": index.drift.iter().map(|one| json!({ "file": one.file, "sectors": one.sectors })).collect::<Vec<_>>(),
            "sectorOf": sector_of,
        }));
    }
    Ok(Json::Array(out))
}

fn dump_case(dir: &Path) -> Json {
    let repo = dir.join("repo");
    let root = repo.to_string_lossy().into_owned();
    // The `LC_ALL` this case is answered under.
    let locale = std::fs::read_to_string(dir.join("locale")).ok();
    let collation = Collation::for_locale(locale.as_deref().map(str::trim));
    let typescript = typescript_language();
    let languages: [&dyn Language; 1] = [&typescript];
    let file_system = FileSystemLive::new(&root);
    let engine = Rc::new(JsEngine::new(JsOptions::live(&root, collation.locale())));
    let functions = Rc::new(CampaignFunctionsLive::new(Rc::clone(&engine)));
    let import_functions =
        |config_path: &str, files: &[String], manifest: &goodbones_core::kernel::value::Value| {
            functions.load(config_path, files, manifest)
        };
    let config = if repo.join("architecture.json").exists() {
        "architecture.json"
    } else {
        "architecture.config.mjs"
    };
    let extension = CampaignsExtension::new()
        .with_functions(Rc::<CampaignFunctionsLive>::clone(&functions))
        .with_reports(Rc::new(ReportSourceLive::new(&root)))
        .with_matcher("typescript", Rc::new(AstGrepMatcher::typescript()));
    let extensions: [&dyn goodbones_core::modules::policy::load::PolicyExtension; 1] = [&extension];
    let loaded = load_policy_file_use_case(&LoadPolicyFileInput {
        repo_root: &root,
        config: Some(config),
        languages: &languages,
        file_system: &file_system,
        modules: Some(engine.as_ref()),
        extensions: &extensions,
        uninstalled: &[],
        screen: Some(&import_functions),
        pinned_now: Some("0"),
        clock: 0.0,
    });
    let policy = match loaded.map_err(|refused| refused.error) {
        Ok(loaded) => loaded.policy,
        Err(LoadError::Thrown(message)) => {
            return json!({ "load": { "thrown": scrub(&message, &root) } });
        }
        Err(other) => return json!({ "load": { "error": scrub(&other.to_string(), &root) } }),
    };
    let Some(family) = policy
        .extensions
        .iter()
        .find(|(id, _)| id == "campaigns")
        .and_then(|(_, value)| campaigns_of(value.as_ref()))
    else {
        return json!({ "load": { "error": "no campaigns state" } });
    };
    let lowered: Vec<Json> = family
        .lowered
        .iter()
        .map(|rule| rule.to_value().to_serde())
        .collect();
    let mut files = Vec::new();
    walk(&repo, "", &mut files);
    files.sort_by(|left, right| compare_utf16(left, right));
    let known: Vec<String> = languages
        .iter()
        .flat_map(|one| one.extensions().to_vec())
        .collect();
    let world = World {
        root: &root,
        policy: &policy,
        family,
        file_system: &file_system,
        collation: &collation,
    };
    match dump_campaigns(&world, &files, &known) {
        Ok(campaigns) => {
            json!({ "load": { "ok": true }, "lowered": lowered, "campaigns": campaigns })
        }
        Err(error) => json!({
            "load": { "ok": true },
            "lowered": lowered,
            "evaluation": { "thrown": scrub(&error.to_string(), &root) },
        }),
    }
}

/// The first place two values part, as a path.
fn first_difference(path: &str, left: &Json, right: &Json) -> Option<String> {
    match (left, right) {
        (Json::Object(one), Json::Object(other)) => {
            for key in one.keys().chain(other.keys()) {
                let at = format!("{path}.{key}");
                match (one.get(key), other.get(key)) {
                    (Some(a), Some(b)) => {
                        if let Some(found) = first_difference(&at, a, b) {
                            return Some(found);
                        }
                    }
                    (a, b) => return Some(format!("{at}: {a:?} != {b:?}")),
                }
            }
            None
        }
        (Json::Array(one), Json::Array(other)) if one.len() == other.len() => one
            .iter()
            .zip(other)
            .enumerate()
            .find_map(|(index, (a, b))| first_difference(&format!("{path}[{index}]"), a, b)),
        (a, b) if a == b => None,
        (a, b) => Some(format!("{path}: {a} != {b}")),
    }
}

#[test]
fn every_case_answers_as_recorded() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/campaigns");
    let mut cases: Vec<_> = std::fs::read_dir(&corpus)
        .expect("the corpus is there")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    cases.sort();
    assert!(!cases.is_empty());
    let updating = updating("UPDATE_CORPUS", |name| std::env::var_os(name)).unwrap();
    let (mut failures, mut rewritten) = (Vec::new(), Vec::new());
    for case in &cases {
        let expected: Json = serde_json::from_str(
            &std::fs::read_to_string(case.join("expected.json")).expect("expected.json is there"),
        )
        .expect("expected.json parses");
        let actual = dump_case(case);
        if let Some(difference) = first_difference("", &expected, &actual) {
            if updating {
                let answer = brought_up_to_date(&expected, &actual);
                let text = serde_json::to_string_pretty(&answer).expect("JSON is written");
                let at = case.join("expected.json");
                std::fs::write(&at, format!("{text}\n")).expect("expected.json is written");
                rewritten.push(at.display().to_string());
                continue;
            }
            failures.push(format!(
                "{}: {difference}",
                case.file_name()
                    .map_or_default(|one| one.to_string_lossy().into_owned())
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
        cases.len(),
        failures.join("\n")
    );
}
