//! `explain`'s text (`explain.command.ts`).

use crate::interface::lines;
use goodbones_cargo::ManifestExplanation;
use goodbones_core::modules::policy::use_cases::explain_file::{Explanation, Named};

/// The message's first sentence, ending in one full stop.
fn first_sentence(message: &str) -> String {
    let first = message.split(". ").next().unwrap_or(message);
    format!("{}.", first.strip_suffix('.').unwrap_or(first))
}

fn named(rule: &Named) -> String {
    format!("    {} — {}", rule.name, first_sentence(&rule.message))
}

fn section(out: &mut Vec<String>, title: &str, body: Vec<String>) {
    if body.is_empty() {
        return;
    }
    out.push(String::new());
    out.push(title.to_owned());
    out.extend(body);
}

pub fn render(explanation: &Explanation) -> String {
    let mut out = vec![
        explanation.file.clone(),
        String::new(),
        if explanation.allowlists.is_empty() {
            "  may import: anything (no tier above this file states an allowlist)".to_owned()
        } else {
            "  may import:".to_owned()
        },
    ];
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
        out.extend(explanation.owes.iter().map(|one| format!("    {one}")));
    }
    section(
        &mut out,
        "  may not name (exports):",
        explanation.exports.iter().map(named).collect(),
    );
    section(
        &mut out,
        "  vocabulary (members):",
        explanation.members.iter().map(named).collect(),
    );
    section(
        &mut out,
        "  may export (surface):",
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
    lines(&out)
}

/// What the cargo family says of a `Cargo.toml`, after what the core says of the file.
pub fn render_manifest(explanation: &ManifestExplanation) -> String {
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
