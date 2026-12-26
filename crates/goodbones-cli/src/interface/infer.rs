//! `infer`'s output (`infer.ts`): the manifest on stdout unless it was written, and the summary,
//! the unresolved imports and the next steps on stderr.

use crate::domain::text::count_s;
use crate::ports::Terminal;
use crate::use_cases::infer::InferOutcome;

pub(crate) fn render(outcome: &InferOutcome, terminal: &dyn Terminal) {
    if !outcome.written {
        terminal.out(&outcome.yaml);
    }
    let summary = format!(
        "{} files under {}: {} nodes{}{}",
        outcome.files,
        outcome.roots.join(", "),
        outcome.nodes,
        if outcome.generalized > 0 {
            format!(", {} generalized", outcome.generalized)
        } else {
            String::new()
        },
        if outcome.has_cycles {
            "; the graph has a cycle, so no no-cycles rule was written"
        } else {
            ""
        }
    );
    terminal.err(&if outcome.written {
        format!("wrote architecture.yaml. {summary}.")
    } else {
        summary
    });
    if !outcome.unresolved.is_empty() {
        terminal.err("");
        terminal.err(&format!(
            "{} imports could not be resolved, and are in no allowlist. `check` will report them until the resolver can see them or `ignoreUnresolved` names them:",
            outcome.unresolved.len()
        ));
        for one in &outcome.unresolved {
            terminal.err(&format!("  {one}"));
        }
    }
    if !outcome.unparsed.is_empty() {
        terminal.err("");
        terminal.err(&format!(
            "goodbones could not parse {}, so what is imported there is in no allowlist. `check` fails until each parses, or until no `resolve.scopes` pattern covers it:",
            count_s(outcome.unparsed.len(), "file")
        ));
        for one in &outcome.unparsed {
            terminal.err(&format!("  {one}"));
        }
    }
    if !outcome.unstated.is_empty() {
        terminal.err("");
        terminal.err(&format!(
            "{} no allowlist, since no pack reads some of the files there. Cover them with a `resolve.scopes` entry, and infer again:",
            if outcome.unstated.len() == 1 { "1 node states" } else { "these nodes state" }
        ));
        for one in &outcome.unstated {
            terminal.err(&format!("  {one}"));
        }
    }
    if outcome.written {
        terminal.err("");
        terminal.err("  goodbones check       # should be clean: the manifest describes today");
        terminal
            .err("  goodbones coverage    # every node is unrestricted; review them one by one");
    }
}
