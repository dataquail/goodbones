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

#[expect(
    clippy::cast_precision_loss,
    reason = "epoch milliseconds stay exact in an f64 for another 285,000 years"
)]
fn clock() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

fn main() -> ExitCode {
    let environment = Environment {
        cwd: std::env::current_dir()
            .map(|cwd| cwd.to_string_lossy().into_owned())
            .unwrap_or_default(),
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
