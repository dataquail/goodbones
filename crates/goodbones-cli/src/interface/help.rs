//! What the bin says of itself: its version, its verbs, and how each is used. It is all known
//! before anything is read, so it is answered in any folder.

use crate::domain::browse_args::{BUILD_USAGE, SERVE_USAGE};
use crate::domain::verb::Verb;
use crate::interface::output::lines;
use crate::use_cases::infer::INFER_USAGE;
use crate::use_cases::test_policy::TEST_USAGE;

const TRY: &str = "Try: check [--json] | test [<file>...] [--json] | conformance [--json] [--against <manifest>] | baseline | campaigns [status --changed | attest | note | history] | objectives [clear | concede] | coverage | explain <file> | facts <file> [--json] | init | infer | migrate | browse [build]";

/// The answer to `--version`, `--help` and `<verb> --help`, or `None` when a verb is to run.
pub(crate) fn answer(argv: &[String]) -> Option<String> {
    let (first, rest) = argv.split_first()?;
    match first.as_str() {
        "--version" => Some(format!("goodbones {}\n", env!("CARGO_PKG_VERSION"))),
        "--help" => Some(render_help()),
        name => Verb::named(name)
            .filter(|_| rest.iter().any(|one| one == "--help"))
            .map(render_usage),
    }
}

pub(crate) fn render_unknown(name: &str) -> String {
    format!("unknown command \"{name}\". {TRY}")
}

fn render_help() -> String {
    let mut out = vec![
        "goodbones checks a repository against the architecture its manifest states.".to_owned(),
        String::new(),
        "Usage: goodbones <verb> [<argument>...]".to_owned(),
        String::new(),
    ];
    for verb in Verb::ALL {
        out.push(format!("  {:<13}{}", verb.name(), summary(verb)));
    }
    out.extend([
        String::new(),
        "  goodbones <verb> --help    how a verb is used".to_owned(),
        "  goodbones --version        this build's version".to_owned(),
        String::new(),
        "With no verb it runs check. A <root> is a folder or a file to read; with none, it is packages."
            .to_owned(),
    ]);
    lines(&out)
}

fn render_usage(verb: Verb) -> String {
    let mut out = vec![summary(verb).to_owned(), String::new(), "Usage:".to_owned()];
    out.extend(usage(verb).iter().map(|one| format!("  goodbones {one}")));
    lines(&out)
}

fn summary(verb: Verb) -> &'static str {
    match verb {
        Verb::Check => "Report every violation, and fail on one the baseline does not carry.",
        Verb::Test => "Hold the policy to what its author expects it to allow and refuse.",
        Verb::Conformance => "Measure how far the tree is from the manifest. It never fails.",
        Verb::Baseline => "Record what fires today as debt, so that only new violations fail.",
        Verb::Campaigns => "Show where each refactor stands, and what a change owes it.",
        Verb::Objectives => "Reconcile the campaigns' ledgers with the code.",
        Verb::Coverage => {
            "Count the files each family reaches, and list the tiers not tightened yet."
        }
        Verb::Explain => "Name the rules that govern a file.",
        Verb::Facts => "Print what the parser reads in a file.",
        Verb::Init => "Write a starter manifest.",
        Verb::Infer => "Draft the manifest that describes the tree as it is.",
        Verb::Migrate => "Rewrite a JavaScript manifest as architecture.yaml.",
        Verb::Browse => "Serve the policy and its campaigns as a page, or export it.",
    }
}

fn usage(verb: Verb) -> &'static [&'static str] {
    match verb {
        Verb::Check => &["check [<root>...] [--json]"],
        Verb::Test => &[TEST_USAGE],
        Verb::Conformance => &["conformance [<root>...] [--json] [--against <manifest>]"],
        Verb::Baseline => &["baseline [<root>...]"],
        Verb::Campaigns => &[
            "campaigns [<root>...] [--json]",
            "campaigns status --changed [--base <ref>] [--json] [--hotfix <reason> [--by <email>]] [<root>...]",
            "campaigns status --sector <sector> [--campaign <campaign>] [--json] [<root>...]",
            "campaigns attest <sector> <phase> --reason <text> [--evidence <url>] [--campaign <campaign>] [--by <email>] [<root>...]",
            "campaigns note <sector> <text> [--campaign <campaign>] [--by <email>] [<root>...]",
            "campaigns history [<campaign>] [--since <ref>] [--json]",
        ],
        Verb::Objectives => &[
            "objectives clear [<campaign>[/<objective>]] [--by <email>] [<root>...]",
            "objectives concede <campaign>[/<objective>] --reason <text> [--by <email>] [--sector <name>] [--holdouts a,b] [<root>...]",
        ],
        Verb::Coverage => &["coverage [<root>...]"],
        Verb::Explain => &["explain <file> [<root>...]"],
        Verb::Facts => &["facts <file> [--json]"],
        Verb::Init => &["init"],
        Verb::Infer => &[INFER_USAGE],
        Verb::Migrate => &["migrate"],
        Verb::Browse => &[SERVE_USAGE, BUILD_USAGE],
    }
}

#[cfg(test)]
mod tests {
    use super::{answer, render_unknown};
    use crate::domain::verb::Verb;

    fn said(line: &str) -> Option<String> {
        let argv: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        answer(&argv)
    }

    #[test]
    fn the_version_and_the_help_come_first() {
        let version = format!("goodbones {}\n", env!("CARGO_PKG_VERSION"));
        assert_eq!(said("--version").as_ref(), Some(&version));
        assert_eq!(said("--version check"), Some(version));
        let help = said("--help").unwrap();
        for verb in Verb::ALL {
            let at = format!("  {} ", verb.name());
            assert_eq!(
                help.lines().filter(|one| one.starts_with(&at)).count(),
                1,
                "{help}"
            );
            assert!(render_unknown("frob").contains(verb.name()));
        }
    }

    #[test]
    fn a_verb_says_how_it_is_used_wherever_it_is_asked() {
        for verb in Verb::ALL {
            let usage = said(&format!("{} --help", verb.name())).unwrap();
            assert!(
                usage.contains(&format!("Usage:\n  goodbones {}", verb.name())),
                "{usage}"
            );
        }
        assert_eq!(said("campaigns status --help"), said("campaigns --help"));
    }

    #[test]
    fn anything_else_is_for_a_verb_to_answer() {
        for line in ["", "check", "check --version", "frob --help", "-h"] {
            assert_eq!(said(line), None, "{line}");
        }
    }
}
