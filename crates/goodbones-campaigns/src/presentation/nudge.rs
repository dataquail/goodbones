//! The nudge, as text (`nudge.presenter.ts`).

use goodbones_core::kernel::clock::parse_date;
use goodbones_core::kernel::value::{js_number, json_quote};

use super::lines::{count_s, day};
use crate::modules::ledgers::use_cases::nudge_result::{
    Ahead, Ask, Direction, Mode, Nudge, NudgeHoldout, NudgeMeasure, SectorNudge, Verdict,
};

const MS_PER_DAY: f64 = 86_400_000.0;

fn days(from: Option<&str>, now: f64) -> String {
    let Some(from) = from else {
        return String::new();
    };
    let elapsed = ((now - parse_date(from).unwrap_or(f64::NAN)) / MS_PER_DAY).floor();
    let many = if (elapsed - 1.0).abs() < f64::EPSILON {
        ""
    } else {
        "s"
    };
    format!(", {} day{many} here", js_number(elapsed))
}

fn describe_ask(ask: Ask) -> &'static str {
    match ask {
        Ask::None => {
            "none — the holdouts above are context; paydown is welcome in its own commit, not asked for"
        }
        Ask::Note => "note",
        Ask::Hold => {
            "hold — leave the sector no worse; paydown is welcome in its own commit, not asked for"
        }
        Ask::PaydownOptional => {
            "paydown-optional — this diff edits no holdout; paydown is welcome in its own commit"
        }
        Ask::PaydownRequired => {
            "paydown-required — this diff edits a holdout, so the sector must leave with fewer"
        }
    }
}

fn done(id: Option<&String>) -> &str {
    id.map_or("done", String::as_str)
}

fn residue_of<'r>(entries: impl Iterator<Item = (&'r str, &'r f64)>) -> String {
    let parts: Vec<String> = entries
        .map(|(id, n)| format!("{id} {}", js_number(*n)))
        .collect();
    parts.join(" · ")
}

fn joined<T>(items: &[T], each: impl Fn(&T) -> String) -> String {
    let parts: Vec<String> = items.iter().map(each).collect();
    parts.join(" · ")
}

// `NaN` never gets here: a value that is no number is `None`.
fn unmoved(one: &NudgeMeasure) -> bool {
    one.before == one.after
}

/// Where the sector stands. A campaign with no phases has one implicit one: its objectives.
fn standing_of(one: &SectorNudge) -> String {
    let phase = &one.phase;
    if one.shared {
        "held by every sector, on no phase".to_owned()
    } else if phase.of == 0 {
        "its objectives".to_owned()
    } else {
        format!(
            "phase {} ({} of {}{})",
            done(phase.id.as_ref()),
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
    }
}

/// Whether the diff said nothing to the sector. An attested phase is never quiet: the sector is
/// waiting on a hand, and the one who touched it is the nearest.
fn is_quiet(one: &SectorNudge) -> bool {
    one.holdouts.total == 0
        && one.measures.iter().all(unmoved)
        && one.direction == Direction::Neutral
        && one.judged.index == one.phase.index
        && !one.phase.open
        && !one.phase.attested
        && one.verdict == Verdict::Ok
        && one.prerequisites.iter().all(|two| two.count == 0.0)
        && one.belongs_in_sector.is_empty()
        && one.ahead.is_empty()
        && one.conceded.is_empty()
        && one.sent_back.is_none()
}

/// What the phase asks of whoever is here: its intent, and the hand an open or an attested one
/// waits on.
fn phase_lines(one: &SectorNudge, say: &mut Vec<String>) {
    let (phase, sector, campaign) = (&one.phase, &one.sector, &one.campaign);
    let id = phase.id.as_deref().unwrap_or_default();
    // An open phase is nothing but its intent, so there its absence is said too.
    if phase.open || one.intent.is_some() {
        say.push(format!(
            "    intent: {}",
            one.intent.as_deref().unwrap_or("(none stated)")
        ));
    }
    if phase.open {
        if !one.notes.is_empty() {
            say.push(format!(
                "    notes ({}, data, left at this phase): {}",
                one.notes.len(),
                joined(&one.notes, |note| format!(
                    "{} {}",
                    day(&note.at),
                    json_quote(&note.text)
                ))
            ));
        }
        say.extend([
            format!("    if this change taught you something about that shape: refine phase `{id}` in the manifest"),
            "    (a defined phase needs at least one objective with a probe), in its own commit — or leave a note:".to_owned(),
            format!("      goodbones campaigns note {sector} \"…\" --campaign {campaign}"),
        ]);
    }
    if phase.attested {
        say.extend([
            "    this phase is attested, not detected: no objective sees it done. When it is, record it —".to_owned(),
            format!("      goodbones campaigns attest {sector} {id} --reason \"…\" [--evidence <url>] --campaign {campaign}"),
        ]);
    }
}

/// What must reach zero, each objective's own intent beside its count.
fn toward_lines(one: &SectorNudge, say: &mut Vec<String>) {
    if !one.toward.is_empty() {
        say.push(format!(
            "    toward the next phase: {}",
            residue_of(one.toward.iter())
        ));
    }
    for objective in &one.objectives {
        if let Some(intent) = &objective.intent {
            say.push(format!("      {} — {intent}", objective.id));
        }
        if objective.shared {
            say.push(format!(
                "      {}: a prerequisite — met on the shared files, and every sector at this phase waits on it",
                objective.id
            ));
        }
    }
    let owed = || one.prerequisites.iter().filter(|two| two.count > 0.0);
    if owed().next().is_some() {
        say.push(
            "    prerequisites, which hold every sector at the phase that names them:".to_owned(),
        );
    }
    say.extend(owed().map(|two| {
        let held = match &two.phase {
            None => "named by no phase".to_owned(),
            Some(phase) if two.waiting.is_empty() => {
                format!("{phase}, where no sector stands yet")
            }
            Some(phase) => format!("{phase}: {}", two.waiting.join(", ")),
        };
        format!("      {} {} — {held}", two.objective, js_number(two.count))
    }));
}

fn holdout_line(one: &NudgeHoldout) -> String {
    if let Some(entry) = &one.required {
        return format!("      {entry}  {}", one.objective);
    }
    let subject = one.subject.as_ref().map_or(String::new(), |subject| {
        format!("#{}", subject.split('#').next().unwrap_or_default())
    });
    let line = one.line.map_or(String::new(), |line| format!(":{line}"));
    format!("      {}{subject}{line}  {}", one.file, one.objective)
}

fn holdout_lines(one: &SectorNudge, say: &mut Vec<String>) {
    let holdouts = &one.holdouts;
    if !holdouts.sector.is_empty() {
        say.push("    of the sector as a whole:".to_owned());
        let whole = holdouts.sector.iter();
        say.extend(whole.map(|two| format!("      {}: {}", two.objective, two.message)));
        let unmatched = one.unmatched_owns.iter();
        say.extend(
            unmatched
                .map(|glob| format!("      (its marker owns `{glob}`, which no file matches)")),
        );
    }
    if !holdouts.shown.is_empty() {
        say.push(format!(
            "    in the files you touched, nearest your change ({} of {}; {} in the sector):",
            holdouts.shown.len(),
            holdouts.touched,
            holdouts.total
        ));
        say.extend(holdouts.shown.iter().map(holdout_line));
    }
}

/// What the diff did to the holdouts, by entry, or by count where a holdout outside the files
/// touched moved. A scalar has its own line.
#[expect(
    clippy::float_cmp,
    reason = "a residue moved or it did not: JavaScript's `!==` over whole counts"
)]
fn diff_line(one: &SectorNudge) -> Option<String> {
    let direction = one.direction.as_str();
    if !one.added.is_empty() || !one.removed.is_empty() {
        let removed = one.removed.iter().map(|entry| format!("−{entry}"));
        let added = one.added.iter().map(|entry| format!("+{entry}"));
        let delta: Vec<String> = removed.chain(added).collect();
        return Some(format!("    this diff: {}  {direction}", delta.join(" · ")));
    }
    let (before, after) = (&one.residue.before, &one.residue.after);
    let moved = |id: &str| {
        !one.measures.iter().any(|two| two.objective == id)
            && before.get(id).copied().unwrap_or(0.0) != after.get(id).copied().unwrap_or(0.0)
    };
    after.keys().any(moved).then(|| {
        format!(
            "    this diff: {} → {}  {direction}",
            residue_of(before.iter().filter(|(id, _)| moved(id))),
            residue_of(after.iter().filter(|(id, _)| moved(id)))
        )
    })
}

/// In the ledger mode `before` is the record; in the exact mode it is the base tree's value, and
/// the record is named beside it.
fn measure_line(one: &NudgeMeasure, sector: &SectorNudge, mode: Mode) -> String {
    let from_record = mode == Mode::Ledger;
    let recorded = one.recorded.filter(|_| !from_record);
    let bounds: Vec<String> = [
        ("recorded", recorded),
        ("target", one.target),
        ("tolerance", Some(one.tolerance).filter(|one| *one != 0.0)),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.map(|value| format!("{name} {}", js_number(value))))
    .collect();
    let said = |value: Option<f64>, word: &str, none: &str| match value {
        None => none.to_owned(),
        Some(value) if from_record => format!("{word} {}", js_number(value)),
        Some(value) => js_number(value),
    };
    format!(
        "    {}: {} → {}{}{}",
        one.objective,
        said(one.before, "recorded", "unrecorded"),
        said(one.after, "now", "no number"),
        if bounds.is_empty() {
            String::new()
        } else {
            format!(" ({})", bounds.join(", "))
        },
        if one.back {
            "  back".to_owned()
        } else if one.conceded {
            "  conceded".to_owned()
        } else if one.grows && sector.shared {
            "  measured, not held".to_owned()
        } else if one.grows {
            format!(
                "  grows in {}",
                sector.judged.id.as_deref().unwrap_or("this phase")
            )
        } else {
            String::new()
        }
    )
}

/// One weight for the line when every entry owes the same; each its own when they differ.
fn ahead_line(one: &SectorNudge) -> Option<String> {
    let first = one.ahead.first()?;
    let alike = one.ahead.iter().all(|two| two.on_ahead == first.on_ahead);
    let entry = |two: &Ahead| {
        let weight = if alike {
            String::new()
        } else {
            format!(" ({})", two.on_ahead)
        };
        format!(
            "{} −{} belongs to {}{weight}",
            two.objective,
            js_number(two.before - two.after),
            two.phase.as_deref().unwrap_or("no phase")
        )
    };
    Some(format!(
        "    ahead of plan: {}; {} is at {}{}{}",
        joined(&one.ahead, entry),
        one.sector,
        done(one.phase.id.as_ref()),
        if one.phase.attested {
            " (not yet attested)"
        } else {
            ""
        },
        if alike {
            format!(" — onAhead: {}", first.on_ahead)
        } else {
            String::new()
        }
    ))
}

/// What the ledgers carry of the diff, and what they do not yet count.
fn ledger_lines(one: &SectorNudge, mode: Mode, say: &mut Vec<String>) {
    if !one.conceded.is_empty() {
        say.push(format!(
            "    conceded {}, in the ledger: {}",
            if mode == Mode::Ledger {
                "in the working tree"
            } else {
                "on this branch"
            },
            one.conceded.join(" · ")
        ));
    }
    if let Some(sent) = &one.sent_back {
        say.push(format!(
            "    the concession sends {} back {} → {}{}",
            one.sector,
            done(sent.from.as_ref()),
            done(sent.to.as_ref()),
            if sent.revoked.is_empty() {
                String::new()
            } else {
                format!(
                    ", and revokes the attestation of {}: what was attested no longer holds, so attest it again once it does",
                    sent.revoked.join(", ")
                )
            }
        ));
    }
    let counted: Vec<String> = one
        .entered
        .iter()
        .filter(|entry| entry.count > 0.0)
        .map(|entry| format!("{} {}", entry.objective, js_number(entry.count)))
        .collect();
    if !counted.is_empty() {
        say.push(format!(
            "    now counted: {} — in window from {}, not growth",
            counted.join(" · "),
            one.phase.id.as_deref().unwrap_or("here")
        ));
    }
}

fn sector_lines(one: &SectorNudge, mode: Mode, now: f64, say: &mut Vec<String>) {
    let at = standing_of(one);
    if is_quiet(one) {
        say.push(format!(
            "  {} at {at} · nothing in your files, diff neutral",
            one.sector
        ));
        return;
    }
    say.push(format!(
        "  {} — {at}{}",
        one.sector,
        days(one.phase.since.as_deref(), now)
    ));
    let moved = one.judged.index != one.phase.index;
    let judged = done(one.judged.id.as_ref());
    if moved {
        say.push(format!(
            "    this diff moves it from {judged}: it is judged by the phase it was found at"
        ));
    }
    phase_lines(one, say);
    toward_lines(one, say);
    holdout_lines(one, say);
    say.extend(diff_line(one));
    ledger_lines(one, mode, say);
    let measures = one.measures.iter();
    say.extend(
        measures
            .filter(|two| !unmoved(two) || two.back)
            .map(|two| measure_line(two, one, mode)),
    );
    say.extend(ahead_line(one));
    say.extend(one.belongs_in_sector.iter().map(|file| {
        format!("    {file} landed in the legacy inside the scope: this belongs in a sector")
    }));
    if !one.held.is_empty() {
        say.push(format!(
            "    went back at an open phase, held by the phase that named it: {}",
            joined(&one.held, |two| format!(
                "{} ({}, {})",
                two.objective,
                two.phase.as_deref().unwrap_or("no phase"),
                two.on_touch
            ))
        ));
    }
    say.push(format!(
        "    onTouch: {}{} — {}",
        one.on_touch,
        if moved {
            format!(" (of {judged})")
        } else {
            String::new()
        },
        one.verdict.as_str()
    ));
    say.push(format!("    ask: {}", describe_ask(one.ask)));
}

pub fn render_nudge(nudge: &Nudge, now: f64) -> Vec<String> {
    if nudge.sectors.is_empty() && nudge.unbirths.is_empty() {
        return vec![format!(
            "nothing you touched is under a campaign ({} in the diff).",
            count_s(nudge.touched.len(), "file")
        )];
    }
    let mut say = Vec::new();
    for one in &nudge.unbirths {
        say.extend([
            one.campaign.clone(),
            format!(
                "  this diff un-births sector {}: {} was deleted; its files return to the legacy, where the first phase's objectives count for them.",
                one.sector, one.marker
            ),
            String::new(),
        ]);
    }
    let mut last = "";
    for one in &nudge.sectors {
        if one.campaign != last {
            if !last.is_empty() {
                say.push(String::new());
            }
            say.push(one.campaign.clone());
            last = &one.campaign;
        }
        sector_lines(one, nudge.mode, now, &mut say);
    }
    say.push(String::new());
    say.push(if nudge.ok { "ok" } else { "not ok" }.to_owned());
    say
}
