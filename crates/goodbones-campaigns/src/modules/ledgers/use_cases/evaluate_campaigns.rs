//! Every campaign over the files it sees (`evaluate-campaigns.use-case.ts`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use goodbones_core::kernel::violation::Violation;
use goodbones_core::modules::policy::domain::evaluate::structure::{Read, Texts};
use goodbones_core::modules::policy::load::LoadedPolicy;

use crate::kernel::stamps::sorted_unique;
use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::detectors::domain::compile::{CompiledMeasure, CompiledPerimeter};
use crate::modules::detectors::domain::evaluate::{needs_syntax, number_from_output};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::ledgers::domain::services::campaign_evaluation::{
    AskProjects, EndStateOf, EndStates, Readers, SeenFiles, end_state_violations, family_of,
    files_for,
};
use crate::modules::ledgers::domain::services::campaign_report::missed_of;
use crate::modules::manifest::domain::rules::PhaseRule;
use crate::modules::phases::domain::campaign_state::{
    CampaignEvaluation, CampaignEvaluationInput, FileReading, Surroundings, evaluate_campaign,
};
use crate::modules::sectors::domain::sectors::{Sector, SectorError, SectorIndex};
use crate::ports::{NoReports, ReportSource};

/// Every campaign, evaluated over `files`.
pub fn evaluate_campaigns_use_case<'r>(
    policy: &LoadedPolicy<'_>,
    family: &'r CampaignPolicy,
    files: SeenFiles<'_>,
    readers: &Readers<'_>,
    projects: &AskProjects<'_>,
) -> Result<Vec<CampaignEvaluation<'r>>, SectorError> {
    let ledgers = &family.ledgers;
    let by_project = family
        .campaign_rules
        .iter()
        .any(|rule| matches!(rule.perimeter, Some(CompiledPerimeter::Nx)));
    let projects = if by_project {
        projects().map_err(SectorError::Thrown)?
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
        let output = outputs.entry(command.clone()).or_insert_with(|| {
            family
                .commands
                .as_ref()
                .and_then(|one| one.output_of(command))
        });
        output
            .as_deref()
            .map_or(f64::NAN, |output| number_from_output(measure, output))
    };
    let no_reports = NoReports;
    let reports: &dyn ReportSource = family.reports.as_deref().unwrap_or(&no_reports);

    let list = |file: &str| Read {
        facts: (readers.facts_of)(file),
        unparsed: (readers.is_unparsed)(file),
    };
    let texts = Texts::new(readers.as_is_of, &list);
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
                as_is: (readers.as_is_of)(file),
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
        let required = RefCell::new(BTreeMap::new());
        let end_states: RefCell<EndStates> = RefCell::new(HashMap::new());
        let of = EndStateOf {
            campaign: &rule.id,
            shown: RefCell::new(HashSet::new()),
        };
        let end_state_of = |index: &SectorIndex,
                            sector: &Sector,
                            phase: &PhaseRule,
                            wanted: &str|
         -> Result<Vec<Violation>, SectorError> {
            let key = (sector.name.clone(), phase.id.clone());
            let known = end_states.borrow().get(&key).map(Rc::clone);
            let found = if let Some(found) = known {
                found
            } else {
                let found = Rc::new(end_state_violations(
                    policy, readers, &texts, index, &of, sector, phase,
                )?);
                end_states.borrow_mut().insert(key, Rc::clone(&found));
                found
            };
            if !found.required.is_empty() {
                let mut required = required.borrow_mut();
                for file in &found.required {
                    let by: &mut BTreeSet<String> = required.entry(file.clone()).or_default();
                    by.insert(sector.name.clone());
                }
            }
            Ok(found
                .violations
                .iter()
                .filter(|one| family_of(one.kind) == wanted)
                .cloned()
                .collect())
        };
        let seen = files_for(policy, rule, files);
        let mut evaluation = evaluate_campaign(
            rule,
            &CampaignEvaluationInput {
                files: &seen,
                read: &read,
                read_text: &|file| Some((readers.as_is_of)(file).to_string()),
                surroundings: Surroundings {
                    resolver: &policy.resolver,
                    file_system: readers.file_system,
                    reports,
                    functions: family.functions.as_ref(),
                    collation: readers.collation,
                },
                projects: &projects,
                record_of: &|sector| ledgers.record_of(rule, sector).map(SectorRecord::recorded),
                end_state_of: &end_state_of,
                command_value_of: &command_value_of,
            },
        )?;
        evaluation.required = required.into_inner();
        out.push(evaluation);
    }
    hold(policy, family, files, (readers, &texts), &mut out);
    Ok(out)
}

/// Finds what holds each campaign (ADR 6), once all are evaluated: a pack says what it could not
/// parse to resolve with only when it has resolved everything.
///
/// Every file of the policy's walk that is unparsed holds every campaign that needs a parse, in its
/// scope or not. What an import leads to may be decided in another file, and which one is the
/// pack's to know. So does a file that has to list the names of a sector, which no walk need take in.
fn hold(
    policy: &LoadedPolicy<'_>,
    family: &CampaignPolicy,
    files: SeenFiles<'_>,
    (readers, texts): (&Readers<'_>, &Texts<'_>),
    evaluations: &mut [CampaignEvaluation<'_>],
) {
    if !evaluations.iter().any(|one| one.rule.reads_a_parse()) {
        return;
    }
    let walked = policy.unparsed_among(&policy.evaluated(files.walked), readers.is_unparsed);
    for evaluation in evaluations {
        let rule = evaluation.rule;
        if !rule.reads_a_parse() {
            continue;
        }
        let seen = files_for(policy, rule, files);
        let unsure: Vec<&String> = seen
            .iter()
            .filter(|file| (readers.is_unsure)(file))
            .collect();
        let missed = missed_of(&family.ledgers, policy.now, evaluation, &unsure);
        let own = seen.iter().filter(|file| (readers.is_unparsed)(file));
        let asked = evaluation.required.keys();
        let lists = asked.filter(|file| texts.is_unparsed_list(file));
        let unparsed = walked
            .iter()
            .chain(own)
            .chain(lists)
            .chain(missed.iter().map(|one| &one.file));
        evaluation.unparsed = sorted_unique(unparsed.cloned());
        evaluation.missed = missed;
    }
}
