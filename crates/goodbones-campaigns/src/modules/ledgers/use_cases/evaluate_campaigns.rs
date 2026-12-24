//! Every campaign over the files it sees (`evaluate-campaigns.use-case.ts`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use goodbones_core::kernel::violation::Violation;
use goodbones_core::modules::policy::load::LoadedPolicy;

use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::detectors::domain::compile::{CompiledMeasure, CompiledPerimeter};
use crate::modules::detectors::domain::evaluate::{needs_syntax, number_from_output};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::ledgers::domain::services::campaign_evaluation::{
    AskProjects, EndStates, Readers, SeenFiles, end_state_violations, family_of, files_for,
};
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
            let found = if let Some(found) = known {
                found
            } else {
                let found = Rc::new(end_state_violations(policy, readers, index, sector, phase)?);
                end_states.borrow_mut().insert(key, Rc::clone(&found));
                found
            };
            Ok(found
                .iter()
                .filter(|one| family_of(one.kind) == wanted)
                .cloned()
                .collect())
        };
        let seen = files_for(policy, rule, files);
        let unparsed = if rule.reads_a_parse() {
            seen.iter()
                .filter(|file| (readers.is_unparsed)(file))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        out.push(evaluate_campaign(
            rule,
            &CampaignEvaluationInput {
                files: &seen,
                unparsed,
                read: &read,
                read_text: &|file| Some((readers.text_of)(file).to_string()),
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
        )?);
    }
    Ok(out)
}
