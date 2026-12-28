//! `conformance`'s text and `--json` (`conformance.command.ts`). It never fails: it is a
//! measurement, and `ok` in the document says what `check` would have done.

use goodbones_campaigns::presentation::campaign_rows::render_campaign_rows;
use goodbones_core::modules::manifest::domain::rules::AllowanceKind;
use goodbones_core::modules::policy::domain::conformance::ConformanceMeasure;
use goodbones_core::modules::policy::domain::coverage::fraction_of;
use goodbones_core::modules::policy::domain::coverage_family::{COVERAGE_FAMILIES, CoverageFamily};
use goodbones_core::modules::policy::domain::report::{Snapshot, SnapshotVacancy};
use goodbones_core::modules::policy::domain::slack::is_concentrated;
use goodbones_core::modules::policy::domain::unread::unread_line;

use crate::domain::text::{
    count, count_s, describe, floor_mark, number, outside_note, pad_end, pad_start, percent,
    unreached_mark,
};
use crate::interface::check::family_name;
use crate::interface::output::{json_document, lines};

fn kind_name(kind: AllowanceKind) -> &'static str {
    match kind {
        AllowanceKind::Allow => "allow",
        AllowanceKind::External => "external",
    }
}

fn json_string(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

fn section(out: &mut Vec<String>, title: String, body: Vec<String>) {
    out.push(String::new());
    out.push(title);
    out.extend(body);
}

/// One family's coverage row.
fn coverage_row(snapshot: &Snapshot, family: CoverageFamily) -> String {
    let one = snapshot.coverage.row(family);
    let fraction = fraction_of(one.covered, one.total);
    format!(
        "  {} {}/{}  {}{}{}",
        pad_end(family_name(family), 10),
        pad_start(&one.covered.to_string(), 5),
        one.total,
        pad_start(&percent(fraction), 4),
        floor_mark(fraction, one.floor),
        unreached_mark(one.covered, one.total, one.ceiling)
    )
}

/// The ceiling beside each measure that has one, and the ratchet's nudge under it.
fn ceiling_mark(snapshot: &Snapshot, measure: ConformanceMeasure) -> String {
    let one = snapshot.conformance.row(measure);
    let Some(ceiling) = one.ceiling else {
        return String::new();
    };
    let actual = one.count as f64;
    if actual > ceiling {
        return format!("  > {} ✗", number(ceiling));
    }
    format!(
        "  ≤ {} ✓{}",
        number(ceiling),
        if actual < ceiling {
            format!(", lower it to {}", one.count)
        } else {
            String::new()
        }
    )
}

/// The files no family reaches, a folder wholly unreached by its name.
fn residue_section(snapshot: &Snapshot, out: &mut Vec<String>) {
    let residue = &snapshot.residue;
    let mut residue_lines: Vec<String> = residue
        .folders
        .iter()
        .map(|folder| format!("  {folder}/"))
        .collect();
    residue_lines.extend(
        residue
            .files
            .iter()
            .filter(|file| {
                !residue
                    .folders
                    .iter()
                    .any(|folder| file.starts_with(&format!("{folder}/")))
            })
            .map(|file| format!("  {file}")),
    );
    section(
        out,
        format!(
            "residue: {} no family reaches{}{}",
            count_s(residue.files.len(), "file"),
            if residue.folders.is_empty() {
                String::new()
            } else {
                format!(", {} wholly", count_s(residue.folders.len(), "folder"))
            },
            ceiling_mark(snapshot, ConformanceMeasure::Residue)
        ),
        residue_lines,
    );
}

/// The entry that selects no file, where that and no node is what is vacant: its family and its place.
fn vacant_entry(one: &SnapshotVacancy) -> Option<(&'static str, &str)> {
    let families = [
        ("requires", &one.requires),
        ("members", &one.members),
        ("surface", &one.surface),
        ("lines", &one.lines),
    ];
    families
        .into_iter()
        .find_map(|(family, place)| Some((family, place.as_deref()?)))
}

fn counted_vacancies(snapshot: &Snapshot) -> String {
    let all = &snapshot.vacant;
    let of = |family: &str| {
        let entries = all.iter().filter_map(vacant_entry);
        entries.filter(|(one, _)| *one == family).count()
    };
    let families = ["requires", "members", "surface", "lines"].map(|family| (family, of(family)));
    let entries: usize = families.iter().map(|(_, count)| count).sum();
    let patterns = all.iter().filter(|one| one.graph.is_some()).count();
    let nodes = all.len() - entries - patterns;
    let mut parts = Vec::new();
    if nodes > 0 || all.is_empty() {
        parts.push(count_s(nodes, "node"));
    }
    for (family, count) in families {
        match count {
            0 => {}
            1 => parts.push(format!("1 {family} entry")),
            _ => parts.push(format!("{count} {family} entries")),
        }
    }
    if patterns > 0 {
        parts.push(count_s(patterns, "graph pattern"));
    }
    parts.join(" and ")
}

/// The nodes that select no file, and the entries and patterns of `graph` that do not.
fn vacant_section(snapshot: &Snapshot, out: &mut Vec<String>) {
    let vacant_width = snapshot
        .vacant
        .iter()
        .filter(|one| vacant_entry(one).is_none())
        .map(|one| one.node.encode_utf16().count())
        .max()
        .unwrap_or(0);
    section(
        out,
        format!(
            "vacant: {} {} no file{}",
            counted_vacancies(snapshot),
            if snapshot.vacant.len() == 1 {
                "selects"
            } else {
                "select"
            },
            ceiling_mark(snapshot, ConformanceMeasure::Vacant)
        ),
        snapshot
            .vacant
            .iter()
            .map(|one| match vacant_entry(one) {
                Some((_, place)) => format!("  {place}"),
                None => format!(
                    "  {}  {}",
                    pad_end(&one.node, vacant_width),
                    one.graph.as_ref().map_or_else(
                        || count_s(one.allowances, "allowance"),
                        |rule| format!("of {rule}")
                    )
                ),
            })
            .collect(),
    );
}

/// What the check reports, nearest the ground first.
fn violations_section(snapshot: &Snapshot, out: &mut Vec<String>) {
    let reportable: Vec<_> = snapshot
        .violations
        .iter()
        .filter(|one| !one.baselined && !one.ledgered)
        .collect();
    let carried = snapshot.violations.len() - reportable.len();
    section(
        out,
        format!(
            "violations: {}{}{}{}",
            count_s(reportable.len(), "reportable"),
            if carried > 0 {
                format!(", {carried} carried by the baseline or a ledger")
            } else {
                String::new()
            },
            if snapshot.stale.is_empty() {
                String::new()
            } else {
                format!(
                    ", {}",
                    count(snapshot.stale.len(), "stale entry", "stale entries")
                )
            },
            if reportable.is_empty() {
                ""
            } else {
                " — nearest the ground first"
            }
        ),
        reportable.iter().map(|one| describe(one)).collect(),
    );
}

/// The imports that resolve to nothing, which no rule can police.
fn unresolved_section(snapshot: &Snapshot, out: &mut Vec<String>) {
    if !snapshot.unresolved.is_empty() {
        section(
            out,
            format!(
                "unresolved: {} no rule can police",
                count_s(snapshot.unresolved.len(), "import")
            ),
            snapshot
                .unresolved
                .iter()
                .map(|one| format!("  {} → {} ({})", one.file, one.specifier, one.detail))
                .collect(),
        );
    }
}

/// The files no rule saw the inside of, which every number above and below may be wrong by.
fn unparsed_section(snapshot: &Snapshot, out: &mut Vec<String>) {
    if !snapshot.unparsed.is_empty() {
        section(
            out,
            format!(
                "unparsed: {} goodbones could not parse, and measured without what is there",
                count_s(snapshot.unparsed.len(), "file")
            ),
            snapshot
                .unparsed
                .iter()
                .map(|file| format!("  {file}"))
                .collect(),
        );
    }
}

/// The files under a rule of a node that no pack reads.
fn unread_section(snapshot: &Snapshot, out: &mut Vec<String>) {
    if !snapshot.unread.is_empty() {
        section(
            out,
            "unread: files a node states a rule over, and no pack reads".to_owned(),
            snapshot
                .unread
                .iter()
                .map(|one| format!("  {}", unread_line(one)))
                .collect(),
        );
    }
}

/// The allowances nothing imports through.
fn slack_section(snapshot: &Snapshot, out: &mut Vec<String>) {
    section(
        out,
        format!(
            "slack: {} nothing imports through{}",
            count_s(snapshot.slack.len(), "allowance"),
            ceiling_mark(snapshot, ConformanceMeasure::Slack)
        ),
        snapshot
            .slack
            .iter()
            .map(|one| {
                format!(
                    "  {}: {} {}{}",
                    one.node,
                    kind_name(one.kind),
                    json_string(&one.entry),
                    one.of.map_or_else(String::new, |of| format!(
                        "  (via use, at {})",
                        count_s(of, "node")
                    ))
                )
            })
            .collect(),
    );
}

/// The allowances used at fewer than half the nodes granted them.
fn concentration_section(snapshot: &Snapshot, out: &mut Vec<String>) {
    // The document carries every partly-used fragment entry; the text shows the concentrated.
    let concentrated: Vec<_> = snapshot
        .concentration
        .iter()
        .filter(|one| is_concentrated(one))
        .collect();
    if !concentrated.is_empty() || snapshot.conformance.concentration.ceiling.is_some() {
        section(
            out,
            format!(
                "concentrated: {} used at fewer than half the nodes granted{}",
                count_s(concentrated.len(), "allowance"),
                ceiling_mark(snapshot, ConformanceMeasure::Concentration)
            ),
            concentrated
                .iter()
                .map(|one| {
                    format!(
                        "  {}: {} {}  used at {} of {}",
                        one.fragment,
                        kind_name(one.kind),
                        json_string(&one.entry),
                        one.used_at,
                        count_s(one.of, "node")
                    )
                })
                .collect(),
        );
    }
}

/// Each campaign's row.
fn campaigns_section(snapshot: &Snapshot, out: &mut Vec<String>) {
    if !snapshot.campaigns.is_empty() {
        let tally = |n: usize, word: &str| {
            if n == 0 {
                String::new()
            } else {
                format!(", {n} {word}")
            }
        };
        let stalled = snapshot.campaigns.iter().filter(|one| one.stalled).count();
        let complete = snapshot
            .campaigns
            .iter()
            .filter(|one| one.complete && one.ledgered)
            .count();
        section(
            out,
            format!(
                "campaigns: {}{}{}",
                count_s(snapshot.campaigns.len(), "campaign"),
                tally(stalled, "stalled"),
                tally(complete, "complete")
            ),
            render_campaign_rows(&snapshot.campaigns),
        );
    }
}

pub(crate) fn render_text(snapshot: &Snapshot) -> String {
    let mut out = vec![format!(
        "{} files under {}, against {}{}",
        snapshot.files,
        snapshot.roots.join(", "),
        snapshot.manifest.path,
        outside_note(snapshot.outside)
    )];
    section(
        &mut out,
        "coverage".to_owned(),
        COVERAGE_FAMILIES
            .iter()
            .map(|family| coverage_row(snapshot, *family))
            .collect(),
    );
    residue_section(snapshot, &mut out);
    vacant_section(snapshot, &mut out);
    violations_section(snapshot, &mut out);
    unresolved_section(snapshot, &mut out);
    unparsed_section(snapshot, &mut out);
    unread_section(snapshot, &mut out);
    slack_section(snapshot, &mut out);
    concentration_section(snapshot, &mut out);
    campaigns_section(snapshot, &mut out);
    out.push(String::new());
    out.push(format!("cycles: {}", snapshot.cycles));
    out.push(format!(
        "baseline: {}",
        count(snapshot.baseline.size, "entry", "entries")
    ));
    out.push(format!(
        "adoption: {}, {}",
        count_s(snapshot.adoption.unrestricted.len(), "unrestricted tier"),
        count_s(snapshot.adoption.partial.len(), "partial tier")
    ));
    lines(&out)
}

pub(crate) fn render(snapshot: &Snapshot, json: bool) -> String {
    if json {
        json_document(snapshot)
    } else {
        render_text(snapshot)
    }
}
