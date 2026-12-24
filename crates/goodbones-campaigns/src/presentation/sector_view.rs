//! One sector's status, as text (`sector-view.presenter.ts`).

use goodbones_core::kernel::value::{js_number, json_quote};

use super::lines::{count_s, day, held_lines};
use crate::modules::ledgers::domain::services::campaign_ledgers::describe_value;
use crate::modules::ledgers::use_cases::view_sector::{SectorView, ViewedHoldout, ViewedMeasure};

fn holdout_line(one: &ViewedHoldout) -> String {
    let Some(file) = &one.file else {
        return "    (the sector as a whole)".to_owned();
    };
    let line = one.line.map_or(String::new(), |line| format!(":{line}"));
    let subject = one.subject.as_ref().map_or(String::new(), |subject| {
        format!("  {}", subject.split('#').next().unwrap_or_default())
    });
    format!("    {file}{line}{subject}")
}

fn measure_line(one: &ViewedMeasure) -> String {
    let mut bounds = vec![one.recorded.map_or("unrecorded".to_owned(), |recorded| {
        format!("held to {}", js_number(recorded))
    })];
    if let Some(target) = one.target {
        bounds.push(format!("target {}", js_number(target)));
    }
    if one.tolerance != 0.0 {
        bounds.push(format!("tolerance {}", js_number(one.tolerance)));
    }
    format!(
        "  {}: {} ({})",
        one.objective,
        describe_value(one.value.unwrap_or(f64::NAN)),
        bounds.join(", ")
    )
}

pub fn render_sector_view(view: &SectorView) -> Vec<String> {
    let phase = &view.phase;
    let at = phase.id.as_ref().map_or_else(
        || "past every phase".to_owned(),
        |id| {
            format!(
                "phase {id} ({} of {}{})",
                phase.index + 1,
                phase.of,
                if phase.open {
                    ", open"
                } else if phase.attested {
                    ", attested"
                } else {
                    ""
                }
            )
        },
    );
    let mut out = vec![format!(
        "{} · {} — {at}{}{}",
        view.campaign,
        view.sector,
        view.reached
            .as_ref()
            .map_or(", never cleared".to_owned(), |one| format!(
                ", reached {one}"
            )),
        view.since
            .as_ref()
            .map_or(String::new(), |one| format!(" since {}", day(one)))
    )];
    out.extend(held_lines(&view.unparsed, "  "));
    if let Some(intent) = &phase.intent {
        out.push(format!("  intent: {intent}"));
    }
    if phase.attested {
        out.push(format!(
            "  this phase is attested, not detected: goodbones campaigns attest {} {} --reason \"…\" --campaign {}",
            view.sector,
            phase.id.as_deref().unwrap_or_default(),
            view.campaign
        ));
    }
    out.extend(view.attestations.iter().map(|one| {
        format!(
            "  attested {}: {} by {} — {}{}",
            one.phase,
            day(&one.at),
            one.by,
            one.reason,
            one.revoked.as_ref().map_or(String::new(), |two| format!(
                " (revoked {} by {}: {})",
                day(&two.at),
                two.by,
                two.reason
            ))
        )
    }));
    let toward: Vec<String> = view
        .toward
        .iter()
        .map(|(id, n)| format!("{id} {}", js_number(*n)))
        .collect();
    out.push(format!(
        "  toward the next phase: {}",
        if toward.is_empty() {
            "nothing counted".to_owned()
        } else {
            toward.join(" · ")
        }
    ));
    for objective in view.objectives.iter().filter(|one| one.count > 0) {
        out.push(format!(
            "  {} — {} in window: {}",
            objective.id,
            count_s(objective.count, "holdout"),
            objective.how
        ));
        out.extend(objective.holdouts.iter().map(holdout_line));
    }
    out.extend(view.measures.iter().map(measure_line));
    if !view.notes.is_empty() {
        out.push(format!("  notes ({}, data):", view.notes.len()));
        out.extend(view.notes.iter().map(|one| {
            format!(
                "    {} {}{}: {}",
                day(&one.at),
                one.by,
                one.phase
                    .as_ref()
                    .map_or(String::new(), |phase| format!(" at {phase}")),
                json_quote(&one.text)
            )
        }));
    }
    out
}
