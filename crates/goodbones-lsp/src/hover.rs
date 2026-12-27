//! Hover: which rules govern the file under the pointer, and why (`explain`), and, on an import,
//! where it lands.

use std::fmt::Write as _;

use goodbones_cargo::{ManifestExplanation, cargo_of, explain_manifest_use_case};
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::explain_file::{
    Explanation, Named, Strictness, explain_file_use_case,
};
use goodbones_core::ports::ModuleResolver;
use lsp_types::Position;

use crate::text::{LineIndex, contains};
use crate::workspace::Workspace;

/// The message's first sentence, ending in one full stop.
fn first_sentence(message: &str) -> String {
    let first = message.split(". ").next().unwrap_or(message);
    format!("{}.", first.strip_suffix('.').unwrap_or(first))
}

fn named(out: &mut String, rule: &Named) {
    let _ = writeln!(out, "- `{}`: {}", rule.name, first_sentence(&rule.message));
}

fn section(out: &mut String, title: &str, rules: &[Named]) {
    if rules.is_empty() {
        return;
    }
    let _ = writeln!(out, "\n**{title}**\n");
    for rule in rules {
        named(out, rule);
    }
}

fn strictness(out: &mut String, one: &Strictness) {
    let (rule, what) = match one {
        Strictness::Admitted(rule) => (rule, "a key names it".to_owned()),
        Strictness::Refused(rule) => (rule, "no key names it".to_owned()),
        Strictness::Stray(rule) => (rule, "no key names its folder".to_owned()),
        Strictness::Unentered {
            folder,
            rule,
            allowed: true,
        } => (
            rule,
            format!("no walk enters `{folder}`, which a key allows"),
        ),
        Strictness::Unentered {
            folder,
            rule,
            allowed: false,
        } => (
            rule,
            format!("no walk enters `{folder}`, which is one finding if git keeps a file in it"),
        ),
        Strictness::Unreached { folder, rule } => (
            rule,
            format!("no walk enters `{folder}`, so it is judged only where a root leads into that"),
        ),
        Strictness::Ignored(rule) => (
            rule,
            "a `.gitignore` names it, and the walk for source does not take it in, so it is not judged".to_owned(),
        ),
        Strictness::TakenOut { strict, key } => {
            let _ = writeln!(
                out,
                "\nJudged only as source: `{key}` takes the folder out of `{strict}`, which is strict."
            );
            return;
        }
    };
    let _ = writeln!(
        out,
        "\nIn a strict folder, `{}`: {what}. {}",
        rule.name,
        first_sentence(&rule.message)
    );
}

/// `explain`, as markdown.
pub(crate) fn explanation_markdown(explanation: &Explanation) -> String {
    let mut out = format!("**{}**\n\n", explanation.file);
    if explanation.allowlists.is_empty() {
        out.push_str("May import anything: no tier above this file states an allowlist.\n");
    } else {
        out.push_str("**May import**\n\n");
        for rule in &explanation.allowlists {
            let _ = writeln!(out, "- `{}`", rule.name);
            for pattern in &rule.patterns {
                let _ = writeln!(out, "  - `{pattern}`");
            }
            for name in &rule.externals {
                let _ = writeln!(out, "  - external `{name}`");
            }
        }
    }
    section(&mut out, "May not import", &explanation.prohibitions);
    let _ = writeln!(
        out,
        "\nLives in: {}",
        if explanation.lives_in.is_empty() {
            "a folder no rule governs".to_owned()
        } else {
            explanation
                .lives_in
                .iter()
                .map(|one| format!("`{one}`"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    if let Some(one) = &explanation.strictness {
        strictness(&mut out, one);
    }
    if !explanation.named_by.is_empty() {
        out.push_str("\n**Named by**\n\n");
        for (name, by) in &explanation.named_by {
            let _ = writeln!(out, "- `{name}`: {by}");
        }
    }
    if !explanation.owes.is_empty() {
        out.push_str("\n**Owes**\n\n");
        for one in &explanation.owes {
            let _ = match &one.entry {
                None => writeln!(out, "- `{}`", one.path),
                Some(entry) => writeln!(
                    out,
                    "- `{}`{}, by `{}`: {}",
                    one.path,
                    one.holding
                        .as_ref()
                        .map_or_default(|regex| format!(", with `{regex}` in it")),
                    entry.name,
                    first_sentence(&entry.message)
                ),
            };
        }
    }
    if !explanation.asked.is_empty() {
        out.push_str("\n**Is asked for**\n\n");
        for one in &explanation.asked {
            let _ = writeln!(
                out,
                "- `{}`, by {} in `{}`: {}",
                one.holding,
                one.askers(),
                one.entry.name,
                first_sentence(&one.entry.message)
            );
        }
    }
    if !explanation.lines.is_empty() {
        out.push_str("\n**Has at most**\n\n");
        for (rule, max) in &explanation.lines {
            let _ = writeln!(
                out,
                "- {max} {}, by `{}`: {}",
                if *max == 1 { "line" } else { "lines" },
                rule.name,
                first_sentence(&rule.message)
            );
        }
    }
    section(&mut out, "May not name (exports)", &explanation.exports);
    if !explanation.members.is_empty() {
        out.push_str("\n**Vocabulary (members)**\n\n");
        for (rule, list) in &explanation.members {
            let list = list
                .as_ref()
                .map_or_else(String::new, |list| format!(" (listed in `{list}`)"));
            let sentence = first_sentence(&rule.message);
            let _ = writeln!(out, "- `{}`{list}: {sentence}", rule.name);
        }
    }
    section(
        &mut out,
        "May export or declare (surface)",
        &explanation.surface,
    );
    if !explanation.graph.is_empty() {
        out.push_str("\n**Graph**\n\n");
        for (rule, kind) in &explanation.graph {
            let _ = writeln!(
                out,
                "- `{}` ({kind}): {}",
                rule.name,
                first_sentence(&rule.message)
            );
        }
    }
    out
}

/// The lines `explain` prints, as they stand.
fn verbatim(out: &mut String, title: &str, lines: &[String]) {
    if !lines.is_empty() {
        let _ = writeln!(out, "\n**{title}**\n\n```text\n{}\n```", lines.join("\n"));
    }
}

fn cargo_markdown(out: &mut String, explanation: &ManifestExplanation) {
    out.push_str("\n**As a Cargo.toml**\n\n");
    for (name, message) in &explanation.rules {
        let _ = writeln!(out, "- `{name}`: {}", first_sentence(message));
    }
    for name in &explanation.package {
        let _ = writeln!(out, "- package: `{name}`");
    }
    for (list, names) in &explanation.takes {
        let _ = writeln!(out, "- {list}: `{}`", names.join("`, `"));
    }
    for condition in &explanation.conditions {
        let _ = writeln!(out, "- {condition}");
    }
}

/// What governs a file, every family's word.
fn governs(workspace: &Workspace<'_>, policy: &LoadedPolicy<'_>, file: &str) -> String {
    let mut out = explanation_markdown(&explain_file_use_case(
        policy,
        workspace.walked(),
        &workspace.whereabouts(file),
        file,
    ));
    let cargo = cargo_of(policy).and_then(|cargo| explain_manifest_use_case(cargo, file));
    if let Some(cargo) = cargo {
        cargo_markdown(&mut out, &cargo);
    }
    verbatim(&mut out, "Campaigns", &workspace.campaign_lines(file));
    out
}

/// What the hover shows at a position of a repo-relative file: on an import, where it lands and
/// what governs that file; elsewhere, what governs this one.
pub(crate) fn hover_markdown(
    workspace: &Workspace<'_>,
    file: &str,
    text: &str,
    position: Position,
) -> Option<String> {
    let policy = workspace.policy()?;
    let lines = LineIndex::new(text);
    let sites = workspace.sites(file, text);
    let edge = sites
        .edges
        .iter()
        .find(|edge| contains(&lines.range(edge.span.start, edge.span.end), position));
    let Some(edge) = edge else {
        return Some(governs(workspace, policy, file));
    };
    let mut out = String::new();
    match policy.resolver.resolve(file, &edge.specifier) {
        Err(error) => {
            let _ = writeln!(
                out,
                "`{}` does not resolve: {}",
                edge.specifier, error.detail
            );
        }
        Ok(target) => {
            let kind = serde_json::to_value(target.kind)
                .ok()
                .and_then(|value| value.as_str().map(ToOwned::to_owned))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "`{}` → `{}` ({kind})\n\n---\n",
                edge.specifier, target.path
            );
            out.push_str(&governs(workspace, policy, file));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::first_sentence;

    #[test]
    fn keeps_the_first_sentence() {
        assert_eq!(first_sentence("One. Two."), "One.");
        assert_eq!(first_sentence("No stop"), "No stop.");
    }
}
