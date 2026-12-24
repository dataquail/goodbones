//! The status table (`campaign-rows.presenter.ts`): one row per campaign, its phase distribution
//! beneath when it has phases, its objectives beneath that. Stalled and complete first, then by
//! progress.

use goodbones_core::kernel::value::js_number;
use goodbones_core::modules::policy::domain::report::{SnapshotCampaign, SnapshotObjective};

use super::lines::{held_lines, pad_end, pad_start};

/// `—` for an objective no sector has entered: not 0%, and not 100%.
fn percent(fraction: Option<f64>) -> String {
    fraction.map_or("—".to_owned(), |one| {
        format!("{}%", js_number((one * 100.0 + 0.5).floor()))
    })
}

fn files(count: u64) -> String {
    format!("{count} file{}", if count == 1 { "" } else { "s" })
}

fn rank(one: &SnapshotCampaign) -> u8 {
    if one.stalled {
        0
    } else if one.complete && one.ledgered {
        1
    } else {
        2
    }
}

fn objective_row(objective: &SnapshotObjective, width: usize) -> String {
    let head = format!(
        "    {}  {}",
        pad_end(&objective.id, width),
        pad_start(&percent(objective.progress), 4)
    );
    let unledgered = if objective.ledgered {
        ""
    } else {
        "  no ledger"
    };
    if let Some(measure) = &objective.measure {
        return format!(
            "{head}  measures {}, held to {}{}{unledgered}",
            js_number(measure.value),
            js_number(measure.recorded),
            measure.target.map_or(String::new(), |target| format!(
                ", target {}",
                js_number(target)
            ))
        );
    }
    let paid = if objective.entered == 0 && objective.count == 0 {
        "  no sector has entered its window".to_owned()
    } else {
        format!(
            "  {} cleared  {} conceded{}",
            js_number(objective.cleared),
            js_number(objective.allowed),
            if objective.closed > 0.0 {
                format!("  {} closed", js_number(objective.closed))
            } else {
                String::new()
            }
        )
    };
    format!(
        "{head}  {} left{paid}{}{unledgered}",
        pad_start(&objective.count.to_string(), 5),
        if objective.over.is_some() {
            "  over the shared files"
        } else {
            ""
        }
    )
}

pub fn render_campaign_rows(campaigns: &[SnapshotCampaign]) -> Vec<String> {
    let mut ordered: Vec<&SnapshotCampaign> = campaigns.iter().collect();
    ordered.sort_by(|left, right| {
        rank(left).cmp(&rank(right)).then(
            left.progress
                .partial_cmp(&right.progress)
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    let mut out = Vec::new();
    for one in ordered {
        let state = if !one.ledgered {
            "  no ledger"
        } else if one.complete {
            "  complete"
        } else if one.stalled {
            "  stalled"
        } else {
            ""
        };
        out.push(format!(
            "  {}  {}  {} left{}{state}",
            one.id,
            pad_start(&percent(Some(one.progress)), 4),
            pad_start(&one.count.to_string(), 5),
            one.owner
                .as_ref()
                .map_or(String::new(), |owner| format!("  {owner}"))
        ));
        out.extend(held_lines(&one.unparsed, "    "));
        if !one.phases.is_empty() {
            let phases: Vec<String> = one
                .phases
                .iter()
                .map(|phase| {
                    let mark = match (phase.defined, phase.attested) {
                        (false, _) => " (open)",
                        (true, true) => " (attested)",
                        (true, false) => "",
                    };
                    format!("{}{mark} {}", phase.id, phase.sectors)
                })
                .collect();
            out.push(format!(
                "    phases: {}{}{}",
                phases.join(" → "),
                if one.legacy.files > 0 {
                    format!("  · legacy {}", files(one.legacy.files))
                } else {
                    String::new()
                },
                one.shared.as_ref().map_or(String::new(), |shared| format!(
                    "  · shared {}",
                    files(shared.files)
                ))
            ));
        }
        let width = one
            .objectives
            .iter()
            .map(|objective| objective.id.encode_utf16().count())
            .max()
            .unwrap_or(0);
        out.extend(
            one.objectives
                .iter()
                .map(|objective| objective_row(objective, width)),
        );
    }
    out
}
