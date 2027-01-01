//! A campaign's failures, as `check` prints them, with the command that answers each
//! (`campaign-reports.presenter.ts`).

use std::collections::HashMap;

use goodbones_core::kernel::value::js_number;

use super::lines::{count, count_s, shell_word};
use crate::modules::ledgers::domain::services::campaign_report::{
    BY_HAND, CampaignReport, ReportedEntry, never_cleared, unrecorded_sectors_of,
};

/// A hit as the report's readers know it: where it is, and what it says.
#[derive(Debug, Clone, Copy)]
pub struct PresentedHit<'h> {
    pub objective: &'h str,
    pub sector: &'h str,
    pub entry: &'h str,
    pub file: &'h str,
    pub message: &'h str,
}

fn at(one: &ReportedEntry) -> String {
    format!("  {} · {} · {}", one.objective, one.sector, one.entry)
}

/// The windows no ledger has recorded, and the command that records them.
fn unrecorded_lines(campaign: &CampaignReport, out: &mut Vec<String>) {
    let mut unrecorded = Vec::new();
    for objective in &campaign.objectives {
        for one in objective.sectors.iter().filter(|one| one.enters(objective)) {
            let found = match &one.measure {
                None => count_s(one.count, "hit"),
                Some(measure) => format!(
                    "measures {}",
                    measure.value.map_or("no number".to_owned(), js_number)
                ),
            };
            unrecorded.push(format!("  {} · {}  ({found})", objective.id, one.sector));
        }
    }
    out.push(String::new());
    out.push(if never_cleared(campaign) {
        format!(
            "campaign {}: {} in an objective's window that no ledger has seen. Record them before they count as growth:",
            campaign.id,
            count_s(unrecorded.len(), "sector")
        )
    } else {
        format!(
            "campaign {}: {} entered a window since the last clear, and its objectives have no ledger entries for it yet. Record what is there before it counts as growth:",
            campaign.id,
            unrecorded_sectors_of(campaign).join(", ")
        )
    });
    out.extend(unrecorded);
    out.push(String::new());
    out.push(format!("  goodbones objectives clear {}", campaign.id));
}

/// The hits no ledger carries, each with the first place it fires, and the commands that record
/// them: one for each objective, since `concede` takes one, and over the roots of this run, since
/// over any other it records other hits.
fn new_hit_lines(
    campaign: &CampaignReport,
    hits: &[PresentedHit<'_>],
    roots: &[String],
    out: &mut Vec<String>,
) {
    let id = &campaign.id;
    out.push(String::new());
    out.push(format!(
        "campaign {id}: {} the ledger does not carry. Fix them, or record why the count may rise:",
        count_s(campaign.new.len(), "new hit")
    ));
    // The first hit of each entry says what it is.
    let mut first: HashMap<(&str, &str, &str), &PresentedHit<'_>> = HashMap::new();
    for hit in hits {
        first
            .entry((hit.objective, hit.sector, hit.entry))
            .or_insert(hit);
    }
    for one in &campaign.new {
        out.push(at(one));
        let hit = first.get(&(
            one.objective.as_str(),
            one.sector.as_str(),
            one.entry.as_str(),
        ));
        out.extend(hit.map(|hit| format!("      {}: {}", hit.file, hit.message)));
    }
    out.push(String::new());
    let roots: String = roots
        .iter()
        .map(|root| format!(" {}", shell_word(root)))
        .collect();
    let mut objectives: Vec<&str> = Vec::new();
    for one in &campaign.new {
        if !objectives.contains(&one.objective.as_str()) {
            objectives.push(&one.objective);
        }
    }
    out.extend(objectives.iter().map(|objective| {
        format!("  goodbones objectives concede {id}/{objective} --reason \"<why>\"{roots}")
    }));
}

/// The files that hold it, and the ways to free it.
fn held_by_lines(campaign: &CampaignReport) -> Vec<String> {
    if campaign.unparsed.is_empty() {
        return Vec::new();
    }
    let mut out = vec![
        String::new(),
        format!(
            "campaign {} is held: what it counts may depend on what goodbones could not parse, so it was not compared with its ledgers.",
            campaign.id
        ),
    ];
    let refused = campaign.refused();
    if !refused.is_empty() {
        out.push(
            "Fix what does not parse. A source, not a manifest, can be left out of `resolve.scopes` instead:"
                .to_owned(),
        );
        out.extend(refused.iter().map(|file| format!("  {file}")));
    }
    if !campaign.missed.is_empty() {
        out.push(format!(
            "{} of a ledger {} not found in a component where a script, or its tag, was refused that may be its own. {BY_HAND}",
            count(campaign.missed.len(), "entry", "entries"),
            if campaign.missed.len() == 1 { "is" } else { "are" }
        ));
        out.extend(campaign.missed.iter().map(|one| {
            format!(
                "  {} · {} · {}  ({})",
                one.objective, one.sector, one.entry, one.file
            )
        }));
    }
    out
}

fn campaign_lines(
    campaign: &CampaignReport,
    hits: &[PresentedHit<'_>],
    roots: &[String],
) -> Vec<String> {
    let id = &campaign.id;
    let mut out: Vec<String> = Vec::new();
    let say = |out: &mut Vec<String>, line: String| {
        out.push(String::new());
        out.push(line);
    };

    out.extend(held_by_lines(campaign));
    if !campaign.drift.is_empty() {
        say(
            &mut out,
            format!(
                "campaign {id}: {} in two sectors. A perimeter nests another; narrow one:",
                count(campaign.drift.len(), "file is", "files are")
            ),
        );
        out.extend(
            campaign
                .drift
                .iter()
                .map(|one| format!("  {}  ({})", one.file, one.sectors.join(", "))),
        );
    }
    let unreceipted = &campaign.plan.unreceipted;
    if !unreceipted.is_empty() {
        say(
            &mut out,
            format!(
                "campaign {id}: {} changed since the last clear with no concession: {}. Add a `concessions` entry to the phase with a reason and a date, then run `objectives clear`.",
                count_s(unreceipted.len(), "defined phase"),
                unreceipted.join(", ")
            ),
        );
    }
    if campaign.missing_ledger {
        unrecorded_lines(campaign, &mut out);
    }
    if !campaign.unmeasured.is_empty() {
        say(
            &mut out,
            format!(
                "campaign {id}: {} where a scalar objective measured no number — a function that answered something other than a number of zero or more, or a command that did not run or printed none:",
                count_s(campaign.unmeasured.len(), "sector")
            ),
        );
        out.extend(
            campaign
                .unmeasured
                .iter()
                .map(|one| format!("  {} · {}", one.objective, one.sector)),
        );
    }
    if !campaign.new.is_empty() && !campaign.missing_ledger {
        new_hit_lines(campaign, hits, roots, &mut out);
    }
    if !campaign.stale.is_empty() {
        say(
            &mut out,
            format!(
                "campaign {id}: {} no longer fire, or fire past their window. The code was fixed, or the sector moved on; clear them:",
                count(campaign.stale.len(), "ledger entry", "ledger entries")
            ),
        );
        out.extend(campaign.stale.iter().map(at));
        say(&mut out, format!("  goodbones objectives clear {id}"));
    }
    if !campaign.arithmetic {
        say(
            &mut out,
            format!(
                "campaign {id}: a ledger does not add up (holdouts ≠ initial + conceded − cleared − closed; for a scalar, recorded ≠ initial + risen − improved). The ledger was edited by hand; restore it, or record the change with `objectives concede`."
            ),
        );
    }
    let complete = campaign.complete && !campaign.missing_ledger;
    if complete && campaign.on_complete == "remove" {
        say(
            &mut out,
            format!(
                "campaign {id} is complete and declares onComplete: remove. Delete it from the manifest, and its ledgers."
            ),
        );
    }
    if campaign.stalled {
        say(
            &mut out,
            format!(
                "notice: campaign {id} has stalled — nothing has left a ledger, and no sector has been attested or noted, within its staleAfter."
            ),
        );
    }
    if complete && campaign.on_complete == "keep" {
        say(
            &mut out,
            format!("notice: campaign {id} is complete, and stays as a guard."),
        );
    }
    if !campaign.plan.changed.is_empty() && unreceipted.is_empty() {
        say(
            &mut out,
            format!(
                "notice: campaign {id}: plan changed — {} (receipted; the next clear re-baselines the sectors in window).",
                campaign.plan.changed.join(", ")
            ),
        );
    }
    if !campaign.plan.refined.is_empty() {
        say(
            &mut out,
            format!(
                "notice: campaign {id}: plan refined — {}.",
                campaign.plan.refined.join(", ")
            ),
        );
    }
    out
}

/// `roots` are those the run walked, named or not.
pub fn render_campaign_reports(
    reports: &[CampaignReport],
    hits: &[PresentedHit<'_>],
    roots: &[String],
) -> Vec<String> {
    reports
        .iter()
        .flat_map(|campaign| campaign_lines(campaign, hits, roots))
        .collect()
}
