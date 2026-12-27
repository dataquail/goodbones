//! What the campaigns say of one file, for `explain`.

use std::rc::Rc;

use goodbones_campaigns::load::campaign_policy::CampaignPolicy;
use goodbones_campaigns::modules::detectors::domain::compile::{
    CompiledCampaign, CompiledMeasure, CompiledObjective,
};
use goodbones_campaigns::modules::detectors::domain::evaluate::{
    CampaignInput, EvaluationError, TermAnswer, explain_detector, measure_file, value_of_parts,
};
use goodbones_campaigns::modules::ledgers::use_cases::explain_campaign::{
    CampaignExplanation, explain_campaign_use_case,
};
use goodbones_campaigns::modules::phases::domain::campaign_state::{FileReading, Surroundings};
use goodbones_campaigns::ports::NoReports;
use goodbones_core::kernel::value::js_number;
use goodbones_core::ports::FactExtractor;

use crate::domain::CliFailure;
use crate::evaluation::{Tree, family_of};

/// What an objective says of one file.
pub(crate) enum ObjectiveHere<'t> {
    /// A scalar, and what this file adds to its sector's number.
    Measure(&'t CompiledObjective, String),
    /// One line per leaf term, and what it answered.
    Detector(&'t CompiledObjective, Vec<TermAnswer>),
}

/// One campaign selecting a file: where the file's sector stands, if it is in one, and each
/// objective's answers here.
pub(crate) struct CampaignHere<'t> {
    pub explanation: Option<CampaignExplanation>,
    pub objectives: Vec<ObjectiveHere<'t>>,
}

fn objective_here<'t>(
    objective: &'t CompiledObjective,
    input: &CampaignInput<'_>,
) -> Result<Option<ObjectiveHere<'t>>, EvaluationError> {
    let Some(measure) = &objective.measure else {
        let table = explain_detector(objective.detector(), input)?;
        return Ok(Some(ObjectiveHere::Detector(objective, table)));
    };
    let here = match measure {
        CompiledMeasure::Command { .. } => return Ok(None),
        CompiledMeasure::Ratio { .. } => {
            let parts = measure_file(measure, input)?;
            format!("{} of {}", js_number(parts.of), js_number(parts.per))
        }
        CompiledMeasure::Sum(_) => {
            js_number(value_of_parts(measure, measure_file(measure, input)?))
        }
    };
    Ok(Some(ObjectiveHere::Measure(objective, here)))
}

/// Each campaign selecting the file. The campaigns are evaluated over their files only when one
/// does: a sector's phase is derived from all of them.
pub(crate) fn explain_campaigns_use_case<'t>(
    tree: &Tree<'t, '_>,
    file: &str,
) -> Result<Vec<CampaignHere<'t>>, CliFailure> {
    let Some(family): Option<&CampaignPolicy> = family_of(tree.policy) else {
        return Ok(Vec::new());
    };
    let selects = |rule: &&CompiledCampaign| rule.scope.iter().any(|pattern| pattern.test(file));
    if !family.campaign_rules.iter().any(|rule| selects(&rule)) {
        return Ok(Vec::new());
    }
    let evaluations = tree.campaigns(family)?;

    let text = tree.file_system.read_text(file).unwrap_or_default();
    let text: Rc<str> = text.into();
    let reading = FileReading {
        as_is: Rc::clone(&text),
        facts: tree.policy.extractor().facts_of(file, &text).into(),
        syntax: family.parse(tree.policy, file, &text),
        text,
    };
    let no_reports = NoReports;
    let surroundings = Surroundings {
        resolver: &tree.policy.resolver,
        file_system: tree.file_system,
        reports: family.reports.as_deref().unwrap_or(&no_reports),
        functions: family.functions.as_ref(),
        collation: tree.collation,
    };
    let input = surroundings.input(file, &reading);
    let mut out = Vec::new();
    for rule in family.campaign_rules.iter().filter(selects) {
        let mut objectives = Vec::new();
        for objective in &rule.objectives {
            objectives.extend(
                objective_here(objective, &input)
                    .map_err(|error| CliFailure::new(error.to_string()))?,
            );
        }
        out.push(CampaignHere {
            explanation: evaluations
                .iter()
                .find(|one| one.rule.id == rule.id)
                .and_then(|one| explain_campaign_use_case(family, one, file)),
            objectives,
        });
    }
    Ok(out)
}
