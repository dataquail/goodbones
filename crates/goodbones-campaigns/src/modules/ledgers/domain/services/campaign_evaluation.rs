//! Every campaign evaluated over the files it sees (`campaign-evaluation.service.ts`): each
//! sector's state read off the ledgers, an `endState` evaluated per sector with the core's own
//! evaluators. It reads no file and runs no program of its own: the text and the facts come
//! through the [`Readers`] it is handed, the workspace's projects and a `command` measure's
//! output through [`WorldAsks`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::violation::{Violation, ViolationKind};
use goodbones_core::modules::manifest::domain::lower::ProbeLanguage;
use goodbones_core::modules::policy::domain::evaluate::file::{
    PerFileRules, UnresolvedPolicy, evaluate_file,
};
use goodbones_core::modules::policy::domain::exports::compile_export_rules;
use goodbones_core::modules::policy::domain::imports::compile_import_rules;
use goodbones_core::modules::policy::domain::members::compile_member_rules;
use goodbones_core::modules::policy::domain::structure::compile_structure;
use goodbones_core::modules::policy::domain::surface::compile_surface_rules;
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::ports::FileSystem;
use indexmap::IndexMap;

use super::campaign_ledgers::CampaignLedgers;
use crate::load::extension::CampaignPolicy;
use crate::modules::detectors::domain::compile::{
    CompiledCampaign, CompiledMeasure, CompiledPerimeter,
};
use crate::modules::detectors::domain::evaluate::{needs_syntax, number_from_output};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::manifest::domain::lower::{LowerContext, lower_end_state};
use crate::modules::manifest::domain::rules::PhaseRule;
use crate::modules::phases::domain::campaign_state::{
    CampaignEvaluation, CampaignEvaluationInput, FileReading, Surroundings, evaluate_campaign,
};
use crate::modules::sectors::domain::sectors::{Project, Sector, SectorError, SectorIndex};
use crate::ports::{NoReports, ReportSource};

/// The files as the host reads them, each at most once.
pub struct Readers<'e> {
    pub text_of: &'e dyn Fn(&str) -> Rc<str>,
    pub facts_of: &'e dyn Fn(&str) -> Rc<SourceFacts>,
    pub file_system: &'e dyn FileSystem,
    /// The order `localeCompare` sorts by in this process's locale.
    pub collation: &'e Collation,
}

/// What an evaluation asks of the world beyond the files: the workspace's projects, asked only
/// when a perimeter is `nx`, and a command's output.
pub struct WorldAsks<'e> {
    pub projects: &'e dyn Fn() -> Result<Vec<Project>, String>,
    pub output_of: &'e dyn Fn(&str) -> Option<String>,
}

/// The files a campaign sees: those in its scope with an extension a pack walks, or one the
/// campaign's scope widens the walk to.
fn files_for(policy: &LoadedPolicy<'_>, rule: &CompiledCampaign, files: &[String]) -> Vec<String> {
    files
        .iter()
        .filter(|file| {
            let extension = paths::extname(file);
            rule.scope.iter().any(|pattern| pattern.test(file))
                && (policy
                    .languages
                    .iter()
                    .any(|one| one.extensions().contains(&extension))
                    || rule.extensions.contains(&extension))
        })
        .cloned()
        .collect()
}

fn thrown(error: impl std::fmt::Display) -> SectorError {
    SectorError::Thrown(error.to_string())
}

/// The five families of an end state against one sector: the tree lowered with the sector's root,
/// compiled, and evaluated over the sector's files the way the repository's own tree is.
fn end_state_violations(
    policy: &LoadedPolicy<'_>,
    readers: &Readers<'_>,
    index: &SectorIndex,
    sector: &Sector,
    phase: &PhaseRule,
) -> Result<Vec<Violation>, SectorError> {
    let Some(tree) = &phase.end_state else {
        return Ok(Vec::new());
    };
    let first_root = |one: &Sector| one.roots.first().cloned().unwrap_or_default();
    let roots: Vec<(String, String)> = index
        .sectors
        .values()
        .map(|one| (one.name.clone(), first_root(one)))
        .collect();
    let no_aliases = IndexMap::new();
    let aliases = policy.config.aliases.as_ref().unwrap_or(&no_aliases);
    let scopes = policy.capabilities().scopes();
    let languages: Vec<ProbeLanguage> = policy
        .languages
        .iter()
        .map(|one| ProbeLanguage {
            id: one.id().to_owned(),
            extensions: one.extensions().to_vec(),
        })
        .collect();
    let context = LowerContext {
        aliases,
        resolve: &policy.config.resolve,
        scopes: &scopes,
        languages: &languages,
    };
    let lowered = lower_end_state(tree, &first_root(sector), &roots, &context, aliases)
        .map_err(|cause| SectorError::Thrown(cause.0))?;
    let imports = compile_import_rules(&lowered.imports).map_err(thrown)?;
    let exports = compile_export_rules(&lowered.exports).map_err(thrown)?;
    let members = compile_member_rules(&lowered.members).map_err(thrown)?;
    let surface = compile_surface_rules(&lowered.surface).map_err(thrown)?;
    let structure = compile_structure(&lowered.structure).map_err(thrown)?;
    let rules = PerFileRules {
        imports: &imports,
        structure: &structure,
        exports: &exports,
        members: &members,
        surface: &surface,
    };
    let unresolved = UnresolvedPolicy {
        off: true,
        ignore: &[],
    };
    let mut found = Vec::new();
    for file in &sector.files {
        found.extend(
            evaluate_file(
                rules,
                unresolved,
                readers.file_system,
                &policy.resolver,
                file,
                || (readers.facts_of)(file),
            )
            .violations,
        );
    }
    Ok(found)
}

/// Each sector's violations per phase's end state, every family's together.
type EndStates = HashMap<(String, String), Rc<Vec<Violation>>>;

/// Which family a violation came from, as an `endState` objective names it.
fn family_of(kind: ViolationKind) -> &'static str {
    match kind {
        ViolationKind::Import => "imports",
        ViolationKind::Export => "exports",
        ViolationKind::Member => "members",
        ViolationKind::Surface => "surface",
        ViolationKind::Structure => "structure",
        ViolationKind::Graph | ViolationKind::Campaign | ViolationKind::Cargo => "",
    }
}

/// Every campaign, evaluated over `files`.
pub fn evaluate_campaigns_over<'r>(
    policy: &LoadedPolicy<'_>,
    family: &'r CampaignPolicy,
    ledgers: &CampaignLedgers,
    files: &[String],
    readers: &Readers<'_>,
    asks: &WorldAsks<'_>,
) -> Result<Vec<CampaignEvaluation<'r>>, SectorError> {
    let by_project = family
        .campaign_rules
        .iter()
        .any(|rule| matches!(rule.perimeter, Some(CompiledPerimeter::Nx)));
    let projects = if by_project {
        (asks.projects)().map_err(SectorError::Thrown)?
    } else {
        Vec::new()
    };

    // Each command is asked once: a number about the repository is one number however many
    // sectors ask. One that could not be run, or that prints no number, measures `NaN`, which
    // `check` refuses.
    let outputs: RefCell<HashMap<String, Option<String>>> = RefCell::new(HashMap::new());
    let command_value_of = |measure: &CompiledMeasure| -> f64 {
        let CompiledMeasure::Command { command, .. } = measure else {
            return f64::NAN;
        };
        let mut outputs = outputs.borrow_mut();
        let output = outputs
            .entry(command.clone())
            .or_insert_with(|| (asks.output_of)(command));
        output
            .as_deref()
            .map_or(f64::NAN, |output| number_from_output(measure, output))
    };
    let no_reports = NoReports;
    let reports: &dyn ReportSource = family.reports.as_deref().unwrap_or(&no_reports);

    let mut out = Vec::new();
    for rule in &family.campaign_rules {
        let parses = needs_syntax(&rule.detectors());
        let readings: RefCell<HashMap<String, Rc<FileReading>>> = RefCell::new(HashMap::new());
        let read = |file: &str| -> Rc<FileReading> {
            if let Some(known) = readings.borrow().get(file) {
                return Rc::clone(known);
            }
            let text = (readers.text_of)(file);
            let syntax = if parses {
                family.parse(policy, file, &text)
            } else {
                None
            };
            let made = Rc::new(FileReading {
                facts: (readers.facts_of)(file),
                syntax,
                text,
            });
            readings
                .borrow_mut()
                .insert(file.to_owned(), Rc::clone(&made));
            made
        };
        // One family's violations are computed with the rest of that sector's, and kept for the
        // other families' asks.
        let end_states: RefCell<EndStates> = RefCell::new(HashMap::new());
        let end_state_of = |index: &SectorIndex,
                            sector: &Sector,
                            phase: &PhaseRule,
                            wanted: &str|
         -> Result<Vec<Violation>, SectorError> {
            let key = (sector.name.clone(), phase.id.clone());
            let known = end_states.borrow().get(&key).map(Rc::clone);
            let found = match known {
                Some(found) => found,
                None => {
                    let found =
                        Rc::new(end_state_violations(policy, readers, index, sector, phase)?);
                    end_states.borrow_mut().insert(key, Rc::clone(&found));
                    found
                }
            };
            Ok(found
                .iter()
                .filter(|one| family_of(one.kind) == wanted)
                .cloned()
                .collect())
        };
        let seen = files_for(policy, rule, files);
        out.push(evaluate_campaign(
            rule,
            &CampaignEvaluationInput {
                files: &seen,
                read: &read,
                read_text: &|file| Some((readers.text_of)(file).to_string()),
                surroundings: Surroundings {
                    resolver: &policy.resolver,
                    file_system: readers.file_system,
                    reports,
                    collation: readers.collation,
                },
                projects: &projects,
                record_of: &|sector| ledgers.record_of(rule, sector).map(SectorRecord::recorded),
                end_state_of: &end_state_of,
                command_value_of: &command_value_of,
            },
        )?);
    }
    Ok(out)
}
