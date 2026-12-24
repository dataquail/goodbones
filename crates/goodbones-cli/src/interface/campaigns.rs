//! The campaign commands' text and `--json` (`packages/cli/src/campaigns/verbs.ts`).

use goodbones_campaigns::modules::ledgers::domain::services::concession::SentBack;
use goodbones_campaigns::modules::ledgers::use_cases::clear_objectives::{
    ClearOutcome, MeasureOutcome, Moved,
};
use goodbones_campaigns::modules::ledgers::use_cases::concede_objective::ConcedeOutcome;
use goodbones_campaigns::modules::ledgers::use_cases::preview_sector_moves::SectorMove;
use goodbones_campaigns::modules::ledgers::use_cases::replay_history::HistoryRow;
use goodbones_campaigns::presentation::campaign_rows::render_campaign_rows;
use goodbones_campaigns::presentation::history::render_history;
use goodbones_campaigns::presentation::nudge::render_nudge;
use goodbones_campaigns::presentation::sector_view::render_sector_view;
use goodbones_core::modules::policy::domain::report::SnapshotCampaign;
use serde::Serialize;

use crate::domain::text::{count_s, number};
use crate::interface::output::{json_document, lines};
use crate::use_cases::campaign_verbs::{BaseGap, CampaignAnswer};

const HELP: [&str; 7] = [
    "  goodbones campaigns status --changed [--base <ref>] [--json]   # what a diff touches, and what to do",
    "  goodbones campaigns status --sector <sector> [--json]          # where one sector stands, and what holds it",
    "  goodbones objectives clear [<campaign>[/<objective>]]        # reconcile the ledgers with the code",
    "  goodbones objectives concede <campaign>[/<objective>] --reason \"<why>\"   # record why a count may rise",
    "  goodbones campaigns attest <sector> <phase> --reason \"<why>\" [--evidence <url>]",
    "  goodbones campaigns note <sector> \"<text>\"",
    "  goodbones campaigns history [<campaign>] [--since <ref>]",
];

/// `count` of a tally a ledger keeps, which is a number rather than a length.
fn tally(n: f64, noun: &str) -> String {
    format!(
        "{} {noun}{}",
        number(n),
        if (n - 1.0).abs() < f64::EPSILON {
            ""
        } else {
            "s"
        }
    )
}

fn done(id: Option<&String>) -> &str {
    id.map_or("done", String::as_str)
}

fn sectors_line(sectors: &[String], verb: &str) -> Option<String> {
    (!sectors.is_empty()).then(|| {
        format!(
            "{} {verb} ({})",
            count_s(sectors.len(), "sector"),
            sectors.join(", ")
        )
    })
}

fn step(one: &Moved) -> String {
    format!("{} {} → {}", one.sector, number(one.from), number(one.to))
}

fn measure_line(outcome: &ClearOutcome, measure: &MeasureOutcome) -> String {
    let improved: Vec<String> = measure.improved.iter().map(step).collect();
    let grown: Vec<String> = measure
        .grown
        .iter()
        .map(|one| {
            let why = one.phase.as_ref().map_or_else(
                || "measured, not held".to_owned(),
                |phase| format!("as {phase} expects"),
            );
            format!("{}, {why}", step(&one.moved))
        })
        .collect();
    let parts: Vec<String> = [
        sectors_line(&outcome.entered, "entered"),
        sectors_line(&improved, "improved"),
        sectors_line(&grown, "grown"),
        (outcome.closed > 0.0).then(|| format!("{} closed", tally(outcome.closed, "sector"))),
        sectors_line(&outcome.rebaselined, "re-baselined"),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!(
        "{}/{}: {}; held to {}.",
        outcome.campaign,
        outcome.objective,
        said(&parts),
        number(measure.recorded)
    )
}

fn said(parts: &[String]) -> String {
    if parts.is_empty() {
        "nothing to clear".to_owned()
    } else {
        parts.join(", ")
    }
}

fn outcome_line(outcome: &ClearOutcome) -> String {
    if let Some(measure) = &outcome.measure {
        return measure_line(outcome, measure);
    }
    let parts: Vec<String> = [
        sectors_line(&outcome.entered, "entered"),
        (outcome.cleared > 0.0).then(|| format!("{} cleared", tally(outcome.cleared, "holdout"))),
        (outcome.rewritten > 0)
            .then(|| format!("{} rewritten", count_s(outcome.rewritten, "holdout"))),
        (outcome.closed > 0.0).then(|| format!("{} closed", tally(outcome.closed, "holdout"))),
        sectors_line(&outcome.rebaselined, "re-baselined"),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!(
        "{}/{}: {}; {} left.",
        outcome.campaign,
        outcome.objective,
        said(&parts),
        count_s(outcome.left, "holdout")
    )
}

fn move_line(one: &SectorMove) -> String {
    format!(
        "{}: {} {} {} → {}{}",
        one.campaign,
        one.sector,
        if one.back { "went back" } else { "moved" },
        done(one.from.as_ref()),
        done(one.to.as_ref()),
        if one.passed.is_empty() {
            ".".to_owned()
        } else {
            format!(
                ", passing {} in the same clear: nothing there was ever counted for it.",
                one.passed.join(", ")
            )
        }
    )
}

/// A concession that sends a sector back a phase says so, and names the attestations it revoked
/// on the way.
fn sent_back_lines(campaign: &str, one: &SentBack) -> Vec<String> {
    let sector = &one.sector;
    let mut out = vec![
        String::new(),
        format!(
            "this concession moves {sector} back {} → {}.",
            done(one.from.as_ref()),
            done(one.to.as_ref())
        ),
    ];
    if !one.revoked.is_empty() {
        out.push(format!(
            "It revokes {sector}'s attestation of {}: what was attested no longer holds. Once it does again, attest it anew:",
            one.revoked.join(", ")
        ));
        out.extend(one.revoked.iter().map(|phase| {
            format!(
                "  goodbones campaigns attest {sector} {phase} --reason \"…\" --campaign {campaign}"
            )
        }));
    }
    out
}

fn conceded_lines(campaign: &str, scalar: bool, by: &str, outcome: &ConcedeOutcome) -> Vec<String> {
    let head = format!("{campaign}/{}", outcome.objective);
    let (many, left) = (outcome.conceded.len(), outcome.left.len());
    if many == 0 {
        return vec![format!(
            "{head}: nothing to concede; {}.",
            if scalar {
                "no sector measures past its record"
            } else {
                "every hit is in the ledger"
            }
        )];
    }
    let mut out = vec![if scalar {
        format!(
            "{head}: a rise conceded in {}, recorded by {by}.",
            count_s(many, "sector")
        )
    } else {
        format!(
            "{head}: {} conceded, recorded by {by}.",
            count_s(many, "holdout")
        )
    }];
    let entries = outcome.conceded.iter();
    out.extend(entries.map(|one| format!("  {} · {}", one.sector, one.entry)));
    if left > 0 {
        out.push(String::new());
        out.push(if scalar {
            format!(
                "{} left past the record; check still fails on them.",
                count_s(left, "sector")
            )
        } else {
            format!(
                "{} left unrecorded; check still fails on them.",
                count_s(left, "hit")
            )
        });
    }
    for one in &outcome.sent_back {
        out.extend(sent_back_lines(campaign, one));
    }
    out
}

fn overview_lines(roots: &[String], campaigns: &[SnapshotCampaign]) -> Vec<String> {
    let mut out = vec![
        format!(
            "{} under {}",
            count_s(campaigns.len(), "campaign"),
            roots.join(", ")
        ),
        String::new(),
    ];
    out.extend(render_campaign_rows(campaigns));
    out.push(String::new());
    out.extend(HELP.map(ToOwned::to_owned));
    out
}

#[derive(Serialize)]
struct CampaignsDocument<'a> {
    version: u8,
    campaigns: &'a [SnapshotCampaign],
}

#[derive(Serialize)]
struct SectorsDocument<'a, S> {
    version: u8,
    sectors: &'a [S],
}

#[derive(Serialize)]
struct HistoryDocument<'a> {
    campaign: &'a str,
    rows: &'a [HistoryRow],
}

/// What is said on stderr beside the answer, which `--json` keeps off stdout: what the trees the
/// nudge judged by did not say.
pub(crate) fn remarks(answer: &CampaignAnswer<'_>) -> Vec<String> {
    let CampaignAnswer::Nudged(_, _, gaps) = answer else {
        return Vec::new();
    };
    gaps.iter()
        .map(|gap| match gap {
            BaseGap::NoManifest(at) => format!(
                "note: the tree at {at} holds no manifest, so it is read as a base with no campaigns."
            ),
            BaseGap::Held(at, held) => format!(
                "note: goodbones could not parse {} in the tree at {at}, so campaign {} is judged by its ledgers, and work ahead of a sector's phase is not looked for.",
                held.files.join(", "),
                held.id
            ),
        })
        .collect()
}

pub(crate) fn render(answer: &CampaignAnswer<'_>, json: bool) -> String {
    lines(&match answer {
        CampaignAnswer::NoCampaigns => vec!["this policy declares no campaigns.".to_owned()],
        CampaignAnswer::Overview { campaigns, .. } if json => {
            return json_document(&CampaignsDocument {
                version: 1,
                campaigns,
            });
        }
        CampaignAnswer::Overview { roots, campaigns } => overview_lines(roots, campaigns),
        CampaignAnswer::Sector(sectors) if json => {
            return json_document(&SectorsDocument {
                version: 1,
                sectors,
            });
        }
        CampaignAnswer::Sector(views) => {
            let views: Vec<Vec<String>> = views.iter().map(render_sector_view).collect();
            views.join(&String::new())
        }
        CampaignAnswer::Nudged(nudge, _, _) if json => return json_document(nudge),
        CampaignAnswer::Nudged(nudge, now, _) => render_nudge(nudge, *now),
        // One document per campaign.
        CampaignAnswer::History(all) if json => {
            let documents = all.iter().map(|(rule, rows)| {
                json_document(&HistoryDocument {
                    campaign: &rule.id,
                    rows,
                })
            });
            return documents.collect();
        }
        CampaignAnswer::History(all) => {
            let all: Vec<Vec<String>> = all
                .iter()
                .map(|(rule, rows)| render_history(rule, rows))
                .collect();
            all.join(&String::new())
        }
        CampaignAnswer::Attested {
            campaign,
            sector,
            phase,
            by,
            saved,
        } => vec![
            format!("{campaign}: sector {sector} attested at {phase} by {by}, in {saved}."),
            "Run `objectives clear` to move it on.".to_owned(),
        ],
        CampaignAnswer::Noted {
            campaign,
            sector,
            saved,
        } => vec![format!("{campaign}: note left on {sector}, in {saved}.")],
        CampaignAnswer::Cleared(all) => all
            .iter()
            .flat_map(|one| {
                let outcomes = one.outcomes.iter().map(outcome_line);
                outcomes.chain(one.moves.iter().map(move_line))
            })
            .collect(),
        CampaignAnswer::Conceded {
            campaign,
            scalar,
            by,
            outcome,
        } => conceded_lines(campaign, *scalar, by, outcome),
    })
}
