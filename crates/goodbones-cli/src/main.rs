#![forbid(unsafe_code)]
//! The `goodbones` bin (ADR 3): the policy, run from the command line. This is the
//! composition root: it reads the process (the working directory, argv, the environment), builds
//! the TypeScript and Rust packs, the live file system and the walker, and hands them to `run`.

#[cfg(test)]
mod attribute_path_tests;
mod browse;
#[cfg(test)]
mod browse_corpus_tests;
mod browse_live;
#[cfg(test)]
mod browse_tests;
#[cfg(test)]
mod call_tests;
mod campaigns;
#[cfg(test)]
mod cargo_tests;
mod composition;
mod domain;
mod evaluation;
#[cfg(test)]
mod expectation_tests;
#[cfg(test)]
mod families_tests;
mod host;
mod infrastructure;
mod interface;
#[cfg(test)]
mod listed_in_tests;
#[cfg(test)]
mod literal_tests;
#[cfg(test)]
mod macro_call_tests;
#[cfg(test)]
mod macro_module_tests;
#[cfg(test)]
mod macro_path_tests;
#[cfg(test)]
mod macro_use_tests;
#[cfg(test)]
mod omni_parts_tests;
#[cfg(test)]
mod omni_tests;
#[cfg(test)]
mod orphan_tests;
mod planted;
#[cfg(test)]
mod planted_tests;
mod ports;
#[cfg(test)]
mod quoted_tests;
#[cfg(test)]
mod required_text_tests;
mod run;
#[cfg(test)]
mod schema_tests;
#[cfg(test)]
mod tests;
mod use_cases;
#[cfg(test)]
mod use_leaf_tests;
#[cfg(test)]
mod value_tests;

use std::process::ExitCode;

use goodbones_browse::modules::site::infrastructure::PageEmbeddedLive;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::author_live::AuthorLive;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::git_live::GitLive;
use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::kernel::ordering::Collation;

use crate::host::Host;
use crate::infrastructure::{FileWriterLive, OpenerLive, TerminalLive, WorkspaceLive};
use crate::ports::Terminal;

/// musl's own allocator takes one lock for every thread, which `planted.rs` has many of.
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn env(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}

fn main() -> ExitCode {
    let terminal = TerminalLive;
    // Lossily, as `env` reads: `std::env::args` panics on an argument that is not UTF-8.
    let argv: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|one| one.to_string_lossy().into_owned())
        .collect();
    // Before the process is read any further: it is the same in every folder.
    if let Some(said) = interface::help::answer(&argv) {
        terminal.out(&said);
        return ExitCode::SUCCESS;
    }
    let Ok(cwd) = std::env::current_dir() else {
        terminal.err("\nthe working directory cannot be read");
        return ExitCode::FAILURE;
    };
    let repo_root = cwd.to_string_lossy().into_owned();

    let file_system = FileSystemLive::new(&repo_root);
    let packs = composition::packs(&file_system);
    let languages = packs.languages();
    let cargo = packs.cargo_workspace();
    let collation = Collation::from_env(
        env("LC_ALL").as_deref(),
        env("LC_MESSAGES").as_deref(),
        env("LANG").as_deref(),
    );
    let workspace = WorkspaceLive::new(repo_root.clone(), &collation);
    let author = AuthorLive::new(&repo_root, env("GIT_AUTHOR_EMAIL"));

    let git = GitLive::new(&repo_root);

    let host = Host {
        repo_root,
        languages: &languages,
        file_system: &file_system,
        workspace: &workspace,
        cargo: &cargo,
        writer: &FileWriterLive,
        terminal: &terminal,
        author: &author,
        git: &git,
        collation: &collation,
        config: env("ARCHITECTURE_CONFIG"),
        now: env("ARCHITECTURE_NOW"),
        page: &PageEmbeddedLive,
        opener: &OpenerLive,
        clock: composition::clock_now(),
    };

    match run::run(&host, &argv) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            // `\n{message}\n`: `err` ends the line.
            terminal.err(&format!("\n{}", failure.message));
            ExitCode::from(failure.code)
        }
    }
}
