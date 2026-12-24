//! The explain paragraph (`campaign-explanation.presenter.ts`), and each objective's truth table
//! beneath it: one line per leaf term and what it answered here.

use goodbones_core::kernel::value::js_number;

use super::lines::held_lines;
use crate::modules::detectors::domain::compile::CompiledObjective;
use crate::modules::detectors::domain::evaluate::TermAnswer;
use crate::modules::ledgers::domain::services::campaign_ledgers::{HOLDOUT_CAP, describe_value};
use crate::modules::ledgers::use_cases::explain_campaign::CampaignExplanation;

pub fn render_campaign_explanation(explained: &CampaignExplanation) -> Vec<String> {
    let phase = explained.phase.as_ref();
    let attested = phase.filter(|one| one.attested);
    let at = if explained.shared {
        " — held by every sector, on no phase".to_owned()
    } else if explained.phases == 0 {
        String::new()
    } else {
        format!(
            " — phase {} ({} of {}{})",
            phase.map_or("done", |one| one.id.as_str()),
            explained.index + 1,
            explained.phases,
            if phase.is_some_and(|one| one.open) {
                ", open"
            } else if attested.is_some() {
                ", attested"
            } else {
                ""
            }
        )
    };
    let mut out = vec![format!(
        "    {}: sector {}{at}{}",
        explained.name,
        explained.sector,
        explained
            .reached
            .as_ref()
            .map_or(String::new(), |one| format!(", reached {one}"))
    )];
    out.extend(held_lines(&explained.unparsed, "      "));
    if let Some(intent) = phase.and_then(|one| one.intent.as_ref()) {
        out.push(format!("      intent: {intent}"));
    }
    if let Some(phase) = attested {
        out.push(format!(
            "      attested, not detected: goodbones campaigns attest {} {} --reason \"…\" --campaign {}",
            explained.sector, phase.id, explained.campaign
        ));
    }
    let in_window: Vec<String> = explained
        .in_window
        .iter()
        .map(|one| format!("{}{}", one.id, if one.firing { " ✗" } else { "" }))
        .collect();
    out.push(format!(
        "      in window: {}",
        if in_window.is_empty() {
            "(nothing)".to_owned()
        } else {
            in_window.join(", ")
        }
    ));
    out.extend(explained.measures.iter().map(|one| {
        format!(
            "      {}: the sector measures {}{}{}",
            one.id,
            describe_value(one.value),
            one.recorded.map_or(", unrecorded".to_owned(), |recorded| {
                format!(", held to {}", js_number(recorded))
            }),
            one.target.map_or(String::new(), |target| format!(
                ", target {}",
                js_number(target)
            ))
        )
    }));
    if !explained.holdouts.is_empty() {
        out.push("      nearest holdouts in this file:".to_owned());
        out.extend(explained.holdouts.iter().take(HOLDOUT_CAP).map(|hit| {
            format!(
                "        {}{}{}",
                hit.line.map_or(String::new(), |line| format!(":{line}  ")),
                hit.objective,
                hit.subject
                    .as_ref()
                    .map_or(String::new(), |subject| format!("  {subject}"))
            )
        }));
    }
    out
}

/// The message's first sentence, ending in one full stop.
fn first_sentence(message: &str) -> String {
    let first = message.split(". ").next().unwrap_or(message);
    format!("{}.", first.strip_suffix('.').unwrap_or(first))
}

fn heading(objective: &CompiledObjective, said: &str) -> String {
    format!(
        "      {} — {} ({said})",
        objective.name,
        first_sentence(objective.intent.as_ref().unwrap_or(&objective.message))
    )
}

/// A scalar: what this file adds to its sector's number.
pub fn render_measure_here(objective: &CompiledObjective, here: &str) -> String {
    heading(
        objective,
        &format!("measure, {}; {here} here", objective.direction),
    )
}

/// An objective's truth table; nothing for one with no detector.
pub fn render_truth_table(objective: &CompiledObjective, table: &[TermAnswer]) -> Vec<String> {
    if table.is_empty() {
        return Vec::new();
    }
    let verdict = if table.iter().all(|line| line.answer) {
        "fires here"
    } else {
        "no hit"
    };
    let holdout = objective.holdout.as_deref().unwrap_or("null");
    let mut out = vec![heading(objective, &format!("{holdout}; {verdict}"))];
    out.extend(table.iter().map(|line| {
        format!(
            "          {} {}{}",
            if line.answer { "✓" } else { "✗" },
            line.term,
            line.count
                .map_or(String::new(), |count| format!(" ({count})"))
        )
    }));
    out
}
