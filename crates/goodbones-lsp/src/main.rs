#![forbid(unsafe_code)]
//! `goodbones-lsp`: the language server over the Rust engine (#175). It speaks the protocol over
//! stdio, holds the whole repository, and shows every family's findings — the graph family's
//! included — where `check` would report them. This is the composition root: it reads the
//! process; the server composes the packs and the families once it knows the repository.

mod campaigns;
mod cargo;
mod composition;
#[cfg(test)]
mod families_tests;
mod hover;
mod jobs;
mod ledgers;
mod matcher;
mod mount;
mod options;
mod overlay;
mod programs;
mod ratchets;
mod rules;
mod rust_pack;
mod scripts;
#[cfg(test)]
mod scripts_tests;
mod server;
mod sites;
#[cfg(test)]
mod tests;
mod text;
mod transport;
mod workspace;

use std::io::Write as _;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use goodbones_core::kernel::ordering::Collation;
use goodbones_js::bounds::Bounds;
use goodbones_js::infrastructure::{ConsoleLive, StopwatchLive};
use lsp_server::Connection;

use crate::server::Environment;

fn env(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}

fn clock() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

/// `goodbones-lsp --version`, and no protocol after it.
#[expect(
    clippy::disallowed_methods,
    reason = "the one thing said on stdout that is not the protocol's, which has not begun"
)]
fn say_version() -> ExitCode {
    let mut stdout = std::io::stdout().lock();
    match writeln!(stdout, "goodbones-lsp {}", env!("CARGO_PKG_VERSION")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn main() -> ExitCode {
    // First and alone: an editor passes arguments of its own, which are let be.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|one| one == "--version")
    {
        return say_version();
    }
    let environment = Environment {
        cwd: std::env::current_dir().map_or_default(|cwd| cwd.to_string_lossy().into_owned()),
        config: env("ARCHITECTURE_CONFIG"),
        now: env("ARCHITECTURE_NOW"),
        clock,
        collation: Collation::from_env(
            env("LC_ALL").as_deref(),
            env("LC_MESSAGES").as_deref(),
            env("LANG").as_deref(),
        ),
        bounds: Bounds::default(),
        patience: scripts::PATIENCE,
        console: Arc::new(ConsoleLive),
        stopwatch: Arc::new(StopwatchLive),
    };

    #[expect(
        clippy::disallowed_methods,
        reason = "the composition root hands the server its stdin"
    )]
    let first = match transport::until_initialize(&mut std::io::stdin().lock()) {
        Ok(first) => first,
        Err(error) => {
            server::log(format_args!("{error}"));
            return ExitCode::FAILURE;
        }
    };
    let (stdio, threads) = Connection::stdio();
    let connection = transport::preceded_by(first, stdio);
    let served = server::run(&connection, environment);
    drop(connection);
    if let Err(error) = served {
        server::log(format_args!("{error}"));
        // The reader waits on stdin for as long as the client holds it open, so it is not waited
        // for: only long enough for the writer to have sent what it was given.
        let (done, joined) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(threads.join().is_ok()));
        let _ = joined.recv_timeout(Duration::from_secs(1));
        return ExitCode::FAILURE;
    }
    match threads.join() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            server::log(format_args!("{error}"));
            ExitCode::FAILURE
        }
    }
}
