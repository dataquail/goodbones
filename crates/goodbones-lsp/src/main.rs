#![forbid(unsafe_code)]
//! `goodbones-lsp`: the language server over the Rust engine (#175). It speaks the protocol over
//! stdio, holds the whole repository, and shows every family's findings — the graph family's
//! included — where `check` would report them. This is the composition root: it reads the
//! process and picks the packs and the families the server is composed with.

// The crates ADR 3 lets this one name, named until the code that uses them lands: the Rust pack
// (#170), the cargo family (#171), the campaigns family (#172) and the embedded JavaScript (#173).
use goodbones_campaigns as _;
use goodbones_cargo as _;
use goodbones_js as _;
use goodbones_rust as _;

mod campaigns;
mod composition;
mod hover;
mod mount;
mod ratchets;
mod rules;
mod server;
mod sites;
#[cfg(test)]
mod tests;
mod text;
mod workspace;

use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use goodbones_core::ports::Language;
use goodbones_typescript::typescript_language;
use lsp_server::Connection;

use crate::campaigns::CampaignsNone;
use crate::composition::{Composition, TypescriptSites};
use crate::server::Environment;
use crate::sites::SiteReader;

fn env(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}

fn main() -> ExitCode {
    let typescript = typescript_language();
    let languages: [&dyn Language; 1] = [&typescript];
    let typescript_sites = TypescriptSites {
        language: &typescript,
    };
    let site_readers: [&dyn SiteReader; 1] = [&typescript_sites];
    let composition = Composition {
        languages: &languages,
        site_readers: &site_readers,
        campaigns: &CampaignsNone,
    };
    #[allow(clippy::cast_precision_loss)]
    let clock = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64);
    let environment = Environment {
        cwd: std::env::current_dir()
            .map(|cwd| cwd.to_string_lossy().into_owned())
            .unwrap_or_default(),
        config: env("ARCHITECTURE_CONFIG"),
        now: env("ARCHITECTURE_NOW"),
        clock,
    };

    let (connection, threads) = Connection::stdio();
    let served = server::run(&connection, composition, environment);
    drop(connection);
    if let Err(error) = served {
        eprintln!("goodbones-lsp: {error}");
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
            eprintln!("goodbones-lsp: {error}");
            ExitCode::FAILURE
        }
    }
}
