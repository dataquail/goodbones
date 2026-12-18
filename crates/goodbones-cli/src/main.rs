#![forbid(unsafe_code)]
//! The `architecture` bin: a drop-in for the npm one, at parity with it (ADR 3). This is the
//! composition root: it reads the process (the working directory, argv, the environment), builds
//! the TypeScript and Rust packs, the live file system and the walker, and hands them to `run`.

#[cfg(test)]
mod cargo_tests;
mod composition;
mod domain;
mod evaluation;
#[cfg(test)]
mod families_tests;
mod host;
mod infrastructure;
mod interface;
#[cfg(test)]
mod omni_tests;
mod ports;
mod run;
#[cfg(test)]
mod tests;
mod use_cases;

use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use goodbones_campaigns::modules::ledgers::infrastructure::clients::author_live::AuthorLive;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::base_sides_live::BaseSidesLive;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::git_live::GitLive;
use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::kernel::ordering::Collation;

use crate::host::Host;
use crate::infrastructure::{FileWriterLive, TerminalLive, WorkspaceLive};
use crate::ports::Terminal;

fn env(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}

fn main() -> ExitCode {
    let terminal = TerminalLive;
    let Ok(cwd) = std::env::current_dir() else {
        terminal.err("\nthe working directory cannot be read");
        return ExitCode::FAILURE;
    };
    let repo_root = cwd.to_string_lossy().into_owned();
    // Lossily, as `env` reads: `std::env::args` panics on an argument that is not UTF-8.
    let argv: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|one| one.to_string_lossy().into_owned())
        .collect();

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
    #[allow(clippy::cast_precision_loss)]
    let clock = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64);

    let author = AuthorLive::new(&repo_root, env("GIT_AUTHOR_EMAIL"));

    let git = GitLive::new(&repo_root);
    let base_sides = BaseSidesLive::new(&repo_root);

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
        base_sides: &base_sides,
        collation: &collation,
        config: env("ARCHITECTURE_CONFIG"),
        now: env("ARCHITECTURE_NOW"),
        clock,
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
