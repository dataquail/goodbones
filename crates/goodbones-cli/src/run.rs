//! Reads argv and dispatches (`packages/cli/src/run.ts`): the policy, run with no linter in the
//! loop. Each verb is a use-case and a renderer; this file only chooses between them.

use goodbones_core::modules::baseline::infrastructure::baseline_repository_live::BaselineRepositoryLive;

use crate::config_loader::{civil_from_days, load_policy_from_file, manifest_path_of};
use crate::domain::CliFailure;
use crate::host::Host;
use crate::interface;
use crate::use_cases::{
    self,
    infer::{Answers, parse_infer_flags},
};

const UNKNOWN: &str = "Try: check [--json] | conformance [--json] [--against <manifest>] | baseline | campaigns [status --changed | attest | note | history] | objectives [clear | concede] | coverage | explain <file> | facts <file> [--json] | init | infer | migrate";

fn the_date(clock: f64) -> String {
    #[allow(clippy::cast_possible_truncation)]
    let days = (clock / 86_400_000.0).floor() as i64;
    civil_from_days(days)
}

fn infer(host: &Host<'_>, rest: &[String]) -> Result<(), CliFailure> {
    let flags = parse_infer_flags(rest).map_err(CliFailure::new)?;
    let unasked = flags.answers == Answers::Ask && !host.terminal.interactive();
    let answers = if unasked {
        Answers::Exhaustive
    } else {
        flags.answers
    };
    let outcome = use_cases::infer_use_case(host, &flags, answers, &the_date(host.clock))?;
    if unasked {
        host.terminal.err(interface::infer::NOT_A_TERMINAL);
    }
    interface::infer::render(&outcome, host.terminal);
    Ok(())
}

/// `run(repoRoot, argv, configFilename)`.
pub fn run(host: &Host<'_>, argv: &[String]) -> Result<(), CliFailure> {
    let (command, rest) = match argv.split_first() {
        Some((command, rest)) => (command.as_str(), rest),
        None => ("check", &[][..]),
    };
    let config = host.config.as_deref();

    // The three commands that write a manifest rather than read one.
    match command {
        "init" => {
            use_cases::init_use_case(&host.repo_root, host.workspace, host.writer)?;
            host.terminal.out(&interface::init::render());
            return Ok(());
        }
        "migrate" => {
            let from = manifest_path_of(host, config)?;
            let migrated = use_cases::migrate_use_case(
                &host.repo_root,
                &from,
                host.file_system,
                host.workspace,
                host.writer,
            )?;
            host.terminal.out(&interface::migrate::render(&migrated));
            return Ok(());
        }
        "infer" => return infer(host, rest),
        _ => {}
    }

    // `--against <file>` measures the tree against a manifest other than the repository's own.
    // Only `conformance` takes it.
    let against_at = rest.iter().position(|one| one == "--against");
    let against = against_at
        .and_then(|at| rest.get(at + 1))
        .map(String::as_str);
    if against_at.is_some() && against.is_none_or(|one| one.starts_with("--")) {
        return Err(CliFailure::new("--against needs a manifest path"));
    }
    if against.is_some() && command != "conformance" {
        return Err(CliFailure::new(format!(
            "--against is a `conformance` flag; {command} does not take it"
        )));
    }
    let manifest_filename = against.or(config);

    let (policy, _) = load_policy_from_file(host, manifest_filename)?;
    for notice in &policy.notices {
        host.terminal.err(&format!("deprecated: {notice}"));
    }

    let json = rest.iter().any(|one| one == "--json");
    let positional: Vec<String> = rest
        .iter()
        .enumerate()
        .filter(|(index, argument)| {
            argument.as_str() != "--json"
                && argument.as_str() != "--against"
                && against_at.is_none_or(|at| *index != at + 1)
        })
        .map(|(_, argument)| argument.clone())
        .collect();
    let roots: Vec<String> = if positional.is_empty() {
        vec!["packages".to_owned()]
    } else {
        positional.clone()
    };
    let baselines = BaselineRepositoryLive::new(host.file_system, &host.repo_root);

    match command {
        "campaigns" | "objectives" => Err(CliFailure::new(format!(
            "`{command}` is not in this engine yet: it arrives with #174 of epic #162. Until then, run the TypeScript bin (@goodbones/cli) for it."
        ))),
        "check" => {
            let manifest_path = manifest_path_of(host, config)?;
            let outcome = use_cases::check_use_case(
                &policy,
                host.file_system,
                host.workspace,
                &baselines,
                &roots,
                &manifest_path,
            )?;
            let (printed, failure) = interface::check::render(&outcome, json);
            host.terminal.out(&printed);
            failure.map_or(Ok(()), Err)
        }
        "conformance" => {
            let manifest_path = manifest_path_of(host, manifest_filename)?;
            let snapshot = use_cases::conformance_use_case(
                &policy,
                host.file_system,
                host.workspace,
                &baselines,
                &roots,
                &manifest_path,
                host.collation,
            )?;
            host.terminal
                .out(&interface::conformance::render(&snapshot, json));
            Ok(())
        }
        "baseline" => {
            let manifest_path = manifest_path_of(host, config)?;
            let written = use_cases::write_baseline_use_case(
                &policy,
                host.file_system,
                host.workspace,
                &baselines,
                &roots,
                &manifest_path,
            )?;
            host.terminal.out(&interface::baseline::render(&written));
            Ok(())
        }
        "explain" => {
            let Some(file) = positional.first() else {
                return Err(CliFailure::new("explain needs a file path"));
            };
            let explanation = use_cases::explain_use_case(&policy, file);
            host.terminal.out(&interface::explain::render(&explanation));
            Ok(())
        }
        "coverage" => {
            let measure = use_cases::coverage_use_case(&policy, host.workspace, &roots)?;
            host.terminal.out(&interface::coverage::render(
                &measure,
                &roots,
                &policy.lowered.adoption,
            ));
            Ok(())
        }
        "facts" => {
            let Some(file) = positional.first() else {
                return Err(CliFailure::new("facts needs a file path"));
            };
            let read = use_cases::facts_use_case(&policy, host.workspace, file)?;
            host.terminal.out(&interface::facts::render(&read, json));
            Ok(())
        }
        other => Err(CliFailure::new(format!(
            "unknown command \"{other}\". {UNKNOWN}"
        ))),
    }
}
