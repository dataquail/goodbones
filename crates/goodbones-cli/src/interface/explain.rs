//! `explain`'s text (`explain.command.ts`).

use goodbones_campaigns::presentation::campaign_explanation::{
    render_campaign_explanation, render_measure_here, render_truth_table,
};
use goodbones_cargo::ManifestExplanation;
use goodbones_core::modules::policy::use_cases::explain_file::{Explanation, Named, Strictness};

use crate::interface::output::lines;
use crate::use_cases::campaigns::{CampaignHere, ObjectiveHere};

/// The message's first sentence, ending in one full stop.
fn first_sentence(message: &str) -> String {
    let first = message.split(". ").next().unwrap_or(message);
    format!("{}.", first.strip_suffix('.').unwrap_or(first))
}

fn named(rule: &Named) -> String {
    format!("    {} — {}", rule.name, first_sentence(&rule.message))
}

/// A `members` rule, with the file that has to list its names.
fn vocabulary((rule, list): &(Named, Option<String>)) -> String {
    match list {
        Some(list) => format!("{} (listed in {list})", named(rule)),
        None => named(rule),
    }
}

fn section(out: &mut Vec<String>, title: &str, body: Vec<String>) {
    if body.is_empty() {
        return;
    }
    out.push(String::new());
    out.push(title.to_owned());
    out.extend(body);
}

fn strictness_line(one: &Strictness) -> String {
    let said = |rule: &Named, what: &str| {
        format!(
            "  is in a strict folder: {what}  [{}] {}",
            rule.name,
            first_sentence(&rule.message)
        )
    };
    match one {
        Strictness::Admitted(rule) => said(rule, "a key names it"),
        Strictness::Refused(rule) => said(rule, "no key names it"),
        Strictness::Stray(rule) => said(rule, "no key names its folder"),
        Strictness::Unentered {
            folder,
            rule,
            allowed: true,
        } => said(
            rule,
            &format!("no walk enters {folder}, which a key allows"),
        ),
        Strictness::Unentered {
            folder,
            rule,
            allowed: false,
        } => said(
            rule,
            &format!("no walk enters {folder}, which is one finding if git keeps a file in it"),
        ),
        Strictness::Unreached { folder, rule } => said(
            rule,
            &format!("no walk enters {folder}, so it is judged only where a root leads into that"),
        ),
        Strictness::Ignored(rule) => said(
            rule,
            "a .gitignore names it, and the walk for source does not take it in, so it is not judged",
        ),
        Strictness::TakenOut { strict, key } => format!(
            "  is judged only as source: \"{key}\" takes the folder out of {strict}, which is strict"
        ),
    }
}

/// Each campaign selecting the file: the sector the file is in, its phase, what fires here and the
/// nearest holdouts, then each objective's truth table, so a detector that "should fire" and does
/// not shows which term is not saying what its author thinks.
fn campaign_lines(campaigns: &[CampaignHere<'_>]) -> Vec<String> {
    let mut out = Vec::new();
    for one in campaigns {
        if let Some(explanation) = &one.explanation {
            out.extend(render_campaign_explanation(explanation));
        }
        for objective in &one.objectives {
            match objective {
                ObjectiveHere::Measure(objective, here) => {
                    out.push(render_measure_here(objective, here));
                }
                ObjectiveHere::Detector(objective, table) => {
                    out.extend(render_truth_table(objective, table));
                }
            }
        }
    }
    out
}

pub(crate) fn render(explanation: &Explanation, campaigns: &[CampaignHere<'_>]) -> String {
    let mut out = vec![explanation.file.clone()];
    if let Some(why) = &explanation.unread {
        out.push(format!(
            "  no pack reads it: {why}, so no rule about what it says is asked"
        ));
    }
    out.extend([
        String::new(),
        if explanation.allowlists.is_empty() {
            "  may import: anything (no tier above this file states an allowlist)".to_owned()
        } else {
            "  may import:".to_owned()
        },
    ]);
    for rule in &explanation.allowlists {
        out.push(format!("    — {}", rule.name));
        out.extend(
            rule.patterns
                .iter()
                .map(|pattern| format!("        {pattern}")),
        );
        out.extend(
            rule.externals
                .iter()
                .map(|name| format!("        external: {name}")),
        );
    }
    out.push(String::new());
    out.push("  may not import:".to_owned());
    if explanation.prohibitions.is_empty() {
        out.push("    (nothing beyond the allowlist above)".to_owned());
    } else {
        out.extend(explanation.prohibitions.iter().map(named));
    }
    out.push(String::new());
    out.push(format!(
        "  lives in: {}",
        if explanation.lives_in.is_empty() {
            "a folder no rule governs".to_owned()
        } else {
            explanation.lives_in.join(", ")
        }
    ));
    out.extend(explanation.strictness.as_ref().map(strictness_line));
    if !explanation.named_by.is_empty() {
        out.push("  is named by:".to_owned());
        out.extend(
            explanation
                .named_by
                .iter()
                .map(|(name, by)| format!("    {name} — {by}")),
        );
    }
    if !explanation.owes.is_empty() {
        out.push("  owes:".to_owned());
        out.extend(explanation.owes.iter().map(|one| match &one.entry {
            None => format!("    {}", one.path),
            Some(entry) => format!(
                "    {}{}  [{}] {}",
                one.path,
                one.holding
                    .as_ref()
                    .map_or_default(|regex| format!(", with {regex} in it")),
                entry.name,
                first_sentence(&entry.message)
            ),
        }));
    }
    if !explanation.asked.is_empty() {
        out.push("  is asked for:".to_owned());
        out.extend(explanation.asked.iter().map(|one| {
            format!(
                "    {}, by {}  [{}] {}",
                one.holding,
                one.askers(),
                one.entry.name,
                first_sentence(&one.entry.message)
            )
        }));
    }
    if !explanation.lines.is_empty() {
        out.push("  has at most:".to_owned());
        out.extend(explanation.lines.iter().map(|(rule, max)| {
            format!(
                "    {max} {}  [{}] {}",
                if *max == 1 { "line" } else { "lines" },
                rule.name,
                first_sentence(&rule.message)
            )
        }));
    }
    section(
        &mut out,
        "  may not name (exports):",
        explanation.exports.iter().map(named).collect(),
    );
    section(
        &mut out,
        "  vocabulary (members):",
        explanation.members.iter().map(vocabulary).collect(),
    );
    section(
        &mut out,
        "  may export or declare (surface):",
        explanation.surface.iter().map(named).collect(),
    );
    section(
        &mut out,
        "  graph:",
        explanation
            .graph
            .iter()
            .map(|(rule, kind)| format!("{} ({kind})", named(rule)))
            .collect(),
    );
    section(&mut out, "  campaigns:", campaign_lines(campaigns));
    lines(&out)
}

/// What `explain` leaves out where no root is named: it is in the other files.
pub(crate) fn render_unasked(file: &str) -> String {
    lines(&[
        "  who asks this file for a text is not looked for: no root is named".to_owned(),
        format!("    goodbones explain {file} <roots...>"),
    ])
}

/// What the cargo family says of a `Cargo.toml`, after what the core says of the file.
pub(crate) fn render_manifest(explanation: &ManifestExplanation) -> String {
    let mut out = Vec::new();
    let mut body: Vec<String> = explanation
        .rules
        .iter()
        .map(|(name, message)| format!("    {name} — {}", first_sentence(message)))
        .collect();
    body.extend(
        explanation
            .package
            .iter()
            .map(|name| format!("    package: {name}")),
    );
    body.extend(
        explanation
            .takes
            .iter()
            .map(|(list, names)| format!("    {list}: {}", names.join(", "))),
    );
    body.extend(
        explanation
            .conditions
            .iter()
            .map(|one| format!("    {one}")),
    );
    section(&mut out, "  as a Cargo.toml (cargo):", body);
    lines(&out)
}

#[cfg(test)]
mod tests {
    use super::first_sentence;

    #[test]
    fn it_keeps_the_first_sentence() {
        assert_eq!(first_sentence("One. Two."), "One.");
        assert_eq!(first_sentence("Only one."), "Only one.");
        assert_eq!(first_sentence("No stop"), "No stop.");
    }
}
