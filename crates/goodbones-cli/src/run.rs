//! Reads argv and dispatches (`packages/cli/src/run.ts`): the policy, run with no linter in the
//! loop. Each verb is a use-case and a renderer; this file only chooses between them.

use goodbones_browse::modules::live::infrastructure::live_server::LiveServer;
use goodbones_browse::modules::site::domain::ports::PageFile;
use goodbones_browse::modules::site::infrastructure::SiteWriterLive;
use goodbones_browse::modules::site::use_cases::export_site::export_site_use_case;
use goodbones_browse::modules::site::use_cases::render_documents::render_documents_use_case;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::ledgers_at_live::LedgersAtLive;
use goodbones_core::modules::baseline::infrastructure::baseline_repository_live::BaselineRepositoryLive;

use goodbones_cargo::{cargo_of, explain_manifest_use_case};
use goodbones_core::kernel::clock::iso_date;
use goodbones_core::kernel::paths;

use crate::browse::collect;
use crate::browse_live::RepositoryLive;
use crate::campaigns::read_reports;
use crate::composition::{
    evaluate_base_tree, js_engine, ledgers, load_policy_from_file, load_policy_from_manifest,
    manifest_path_of,
};
use crate::domain::CliFailure;
use crate::domain::browse_args::{BrowseArgs, ServeArgs, parse_browse_args};
use crate::domain::campaign_args::{Argv, split_value_flags};
use crate::domain::verb::Verb;
use crate::evaluation::{Tree, family_of};
use crate::host::Host;
use crate::interface;
use crate::planted::judge_plants;
use crate::use_cases::campaign_verbs::CampaignVerbs;
use crate::use_cases::{
    self,
    infer::{PolicyLoads, parse_infer_flags},
    test_policy::TEST_USAGE,
};
use goodbones_core::modules::policy::use_cases::explain_file::explain_file_use_case;

fn infer(host: &Host<'_>, rest: &[String]) -> Result<(), CliFailure> {
    let flags = parse_infer_flags(rest).map_err(CliFailure::new)?;
    let loads = PolicyLoads {
        from_file: &|config| load_policy_from_file(host, config).map(|one| one.policy),
        from_manifest: &|manifest| load_policy_from_manifest(host, manifest),
    };
    let outcome = use_cases::infer_use_case(host, &loads, &flags, &iso_date(host.clock))?;
    interface::infer::render(&outcome, host.terminal);
    Ok(())
}

/// `browse`: the page, served over the repository and redrawn as it changes. It returns only when
/// it could not begin.
fn browse_serve(host: &Host<'_>, args: &ServeArgs, page: Vec<PageFile>) -> Result<(), CliFailure> {
    let server = LiveServer::bind(&args.host, args.port, page).map_err(CliFailure::new)?;
    host.terminal.out(&interface::browse::render_serving(
        server.url(),
        &host.repo_root,
        &args.roots,
    ));
    if args.open {
        host.opener.open(server.url());
    }
    let repository = RepositoryLive::new(host, &args.roots, args.nudge);
    let say = |said: &str| host.terminal.err(&format!("warning: {said}"));
    match server.run(&host.repo_root, &repository, &say) {
        Ok(never) => match never {},
        Err(error) => Err(CliFailure::new(error)),
    }
}

/// `browse build`: the two browsers' models, written beside the page.
fn browse_build(host: &Host<'_>, out: &str, roots: &[String]) -> Result<(), CliFailure> {
    let read = load_policy_from_file(host, host.config.as_deref())?;
    let baselines = BaselineRepositoryLive::new(host.file_system, &host.repo_root);
    if let Some(said) = use_cases::baseline_unread_use_case(&read.policy, &baselines, "browse") {
        host.terminal.err(&format!("warning: {said}"));
    }
    let collected = collect(host, &read, &baselines, roots, false)?;
    let failed = |error: &dyn std::fmt::Display| CliFailure::new(error.to_string());
    let documents = render_documents_use_case(&collected, false).map_err(|one| failed(&one))?;
    let out = paths::resolve(&host.repo_root, out);
    export_site_use_case(host.page, &SiteWriterLive::new(&out), &documents)
        .map_err(|one| failed(&one))?;
    host.terminal.out(&interface::browse::render_export(
        &host.repo_root,
        &out,
        &collected,
    ));
    Ok(())
}

fn browse(host: &Host<'_>, rest: &[String]) -> Result<(), CliFailure> {
    let args = parse_browse_args(rest).map_err(CliFailure::new)?;
    // Before anything is read: a bin with no page has nothing to show it in.
    let page = host
        .page
        .files()
        .map_err(|error| CliFailure::new(error.to_string()))?;
    match args {
        BrowseArgs::Serve(args) => browse_serve(host, &args, page),
        BrowseArgs::Build { out, roots } => browse_build(host, &out, &roots),
    }
}

/// `test`: the policy held to its author's expectations. It walks and reads a tree only for those
/// that plant source in one.
fn test(host: &Host<'_>, rest: &[String]) -> Result<(), CliFailure> {
    let (flags, files): (Vec<String>, Vec<String>) =
        rest.iter().cloned().partition(|one| one.starts_with('-'));
    if let Some(other) = flags.iter().find(|one| *one != "--json") {
        return Err(CliFailure::new(format!(
            "test does not take {other}. Try: {TEST_USAGE}"
        )));
    }
    let read = load_policy_from_file(host, host.config.as_deref())?;
    for notice in &read.policy.notices {
        host.terminal.err(&format!("deprecated: {notice}"));
    }
    let tested = use_cases::test_policy_use_case(
        &read.policy,
        host.file_system,
        host.workspace,
        &read.config_path,
        &files,
        &|stated| judge_plants(host, &read, stated),
    )?;
    let (printed, failure) = interface::test_policy::render(&tested, !flags.is_empty());
    host.terminal.out(&printed);
    failure.map_or(Ok(()), Err)
}

/// `run(repoRoot, argv, configFilename)`.
#[expect(
    clippy::too_many_lines,
    reason = "the verb dispatcher: one short arm per verb, each a use-case and its renderer"
)]
pub(crate) fn run(host: &Host<'_>, argv: &[String]) -> Result<(), CliFailure> {
    let (verb, rest) = match argv.split_first() {
        // Refused before anything is read, so that a slip is named in a folder with no manifest.
        Some((name, rest)) => match Verb::named(name) {
            Some(verb) => (verb, rest),
            None => return Err(CliFailure::new(interface::help::render_unknown(name))),
        },
        None => (Verb::Check, &[][..]),
    };
    let config = host.config.as_deref();

    // The three commands that write a manifest rather than read one.
    match verb {
        Verb::Init => {
            use_cases::init_use_case(&host.repo_root, host.languages, host.workspace, host.writer)?;
            host.terminal.out(&interface::init::render());
            return Ok(());
        }
        Verb::Migrate => {
            let from = manifest_path_of(host, config)?;
            let migrated = use_cases::migrate_use_case(
                &host.repo_root,
                &from,
                host.file_system,
                &js_engine(host),
                host.workspace,
                host.writer,
            )?;
            host.terminal.out(&interface::migrate::render(&migrated));
            return Ok(());
        }
        Verb::Infer => return infer(host, rest),
        // It has flags of its own, and reads the manifest as text beside the policy.
        Verb::Browse => return browse(host, rest),
        Verb::Test => return test(host, rest),
        Verb::Check
        | Verb::Conformance
        | Verb::Baseline
        | Verb::Campaigns
        | Verb::Objectives
        | Verb::Coverage
        | Verb::Explain
        | Verb::Facts => {}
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
    if against.is_some() && verb != Verb::Conformance {
        return Err(CliFailure::new(format!(
            "--against is a `conformance` flag; {} does not take it",
            verb.name()
        )));
    }
    let manifest_filename = against.or(config);

    let policy = load_policy_from_file(host, manifest_filename)?.policy;
    for notice in &policy.notices {
        host.terminal.err(&format!("deprecated: {notice}"));
    }
    // A baseline taken for empty is said once, by the commands that read it, before anything
    // they print (`READS_BASELINE` in `packages/cli/src/run.ts`).
    let baselines = BaselineRepositoryLive::new(host.file_system, &host.repo_root);
    if [Verb::Check, Verb::Conformance, Verb::Baseline].contains(&verb)
        && let Some(said) = use_cases::baseline_unread_use_case(&policy, &baselines, verb.name())
    {
        host.terminal.err(&format!("warning: {said}"));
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
    let default = vec!["packages".to_owned()];
    let roots: Vec<String> = if positional.is_empty() {
        default.clone()
    } else {
        positional.clone()
    };
    if verb.reads_reports() {
        read_reports(&policy)?;
    }
    let tree = Tree {
        policy: &policy,
        file_system: host.file_system,
        workspace: host.workspace,
        cargo: host.cargo,
        collation: host.collation,
        roots: &roots,
    };

    match verb {
        Verb::Campaigns | Verb::Objectives => {
            let manifest_path = manifest_path_of(host, config)?;
            let family = family_of(&policy);
            let ledger_dir = family.map_or("", |one| one.ledger_dir.as_str());
            let ledgers = ledgers(host, ledger_dir);
            let argv = split_value_flags(rest);
            let verbs = CampaignVerbs {
                tree: Tree {
                    roots: &default,
                    ..tree
                },
                config_path: &manifest_path,
                repositories: ledgers.repositories(),
                author: host.author,
                git: host.git,
                ledgers_at: &LedgersAtLive {
                    git: host.git,
                    ledger_dir,
                },
                evaluate_base: &|root, roots| evaluate_base_tree(host, root, roots),
                argv: Argv(&argv),
            };
            let answer = if verb == Verb::Campaigns {
                verbs.campaigns()?
            } else {
                verbs.objectives()?
            };
            for remark in interface::campaigns::remarks(&answer) {
                host.terminal.err(&remark);
            }
            host.terminal
                .out(&interface::campaigns::render(&answer, json));
            answer.failure().map_or(Ok(()), Err)
        }
        Verb::Check => {
            let manifest_path = manifest_path_of(host, config)?;
            let outcome = use_cases::check_use_case(&tree, &baselines, &manifest_path)?;
            let (printed, failure) = interface::check::render(&outcome, json);
            host.terminal.out(&printed);
            failure.map_or(Ok(()), Err)
        }
        Verb::Conformance => {
            let manifest_path = manifest_path_of(host, manifest_filename)?;
            let snapshot = use_cases::conformance_use_case(&tree, &baselines, &manifest_path)?;
            host.terminal
                .out(&interface::conformance::render(&snapshot, json));
            Ok(())
        }
        Verb::Baseline => {
            let manifest_path = manifest_path_of(host, config)?;
            let written = use_cases::write_baseline_use_case(&tree, &baselines, &manifest_path)?;
            host.terminal.out(&interface::baseline::render(&written));
            Ok(())
        }
        Verb::Explain => {
            let Some(file) = positional.first() else {
                return Err(CliFailure::new("explain needs a file path"));
            };
            let named = positional.get(1..).unwrap_or_default();
            let tree = Tree {
                roots: if named.is_empty() { &default } else { named },
                ..tree
            };
            // Who asks a file for some text is known only by looking.
            let asks = policy
                .structure
                .parity
                .iter()
                .any(|one| one.content.is_some());
            // The default root may not be there, and the file alone is asked about.
            let walked = if asks && !named.is_empty() {
                tree.walked()?
            } else {
                Vec::new()
            };
            // With no root named, any may be: the repository's stands for them all.
            let whole = [".".to_owned()];
            let under = if named.is_empty() { &whole } else { named };
            let found = tree.whereabouts(under, file);
            let explanation = explain_file_use_case(&policy, &walked, &found, file);
            let campaigns =
                use_cases::campaigns::explain_campaigns_use_case(&tree, &explanation.file)?;
            // As the rules name it, however it was asked for.
            let relative =
                paths::relative(&policy.repo_root, &paths::resolve(&policy.repo_root, file));
            let manifest =
                cargo_of(&policy).and_then(|cargo| explain_manifest_use_case(cargo, &relative));
            host.terminal
                .out(&interface::explain::render(&explanation, &campaigns));
            if asks && named.is_empty() {
                host.terminal.out(&interface::explain::render_unasked(file));
            }
            if let Some(manifest) = manifest {
                host.terminal
                    .out(&interface::explain::render_manifest(&manifest));
            }
            Ok(())
        }
        Verb::Coverage => {
            let measure = use_cases::coverage_use_case(&policy, host.workspace, &roots)?;
            host.terminal.out(&interface::coverage::render(
                &measure,
                &roots,
                &policy.lowered.adoption,
            ));
            Ok(())
        }
        Verb::Facts => {
            let Some(file) = positional.first() else {
                return Err(CliFailure::new("facts needs a file path"));
            };
            let read = use_cases::facts_use_case(&policy, host.file_system, file)?;
            host.terminal.out(&interface::facts::render(&read, json));
            Ok(())
        }
        // Answered above, before a policy was read.
        Verb::Test | Verb::Init | Verb::Infer | Verb::Migrate | Verb::Browse => Ok(()),
    }
}
