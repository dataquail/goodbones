//! `infer`'s output (`infer.ts`): the manifest on stdout unless it was written, and the summary,
//! the unresolved imports and the next steps on stderr.

use crate::ports::Terminal;
use crate::use_cases::infer::InferOutcome;

/// The notice when no one is at the terminal to answer.
pub const NOT_A_TERMINAL: &str = "not a terminal, so no questions: every folder gets a node of its own. Pass --yes to accept every generalization, or run this at a terminal.";

pub fn render(outcome: &InferOutcome, terminal: &dyn Terminal) {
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
    if outcome.written {
        terminal.err("");
        terminal.err("  architecture check       # should be clean: the manifest describes today");
        terminal
            .err("  architecture coverage    # every node is unrestricted; review them one by one");
    }
}
