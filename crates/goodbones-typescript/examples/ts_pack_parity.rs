#![forbid(unsafe_code)]
//! The Rust half of the TypeScript pack's differential test: reads a dump written by
//! `scripts/rust-parity/ts-pack-dump.mjs` and answers every file and specifier in it through the
//! Rust pack. Prints each difference and exits non-zero on any.
//!
//!   cargo run --example ts_pack_parity -- <dump.jsonl>
//!
//! `pnpm run parity:ts-pack -- <root>` runs both halves.

#[path = "../tests/support/parity.rs"]
mod ts_pack_parity_harness;

use std::process::ExitCode;

fn read(root: &str, file: &str) -> Option<String> {
    let bytes = std::fs::read(std::path::Path::new(root).join(file)).ok()?;
    // As Node's `readFileSync(…, "utf8")`, through the core's one definition of it.
    Some(goodbones_core::kernel::js_text::decode_text(&bytes))
}

#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a developer's tool: the differences are its output, and its usage and errors go to stderr"
)]
fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: ts_pack_parity <dump.jsonl>");
        return ExitCode::from(2);
    };

    let report = std::fs::read_to_string(&path)
        .map_err(|error| format!("{path}: {error}"))
        .and_then(|dump| ts_pack_parity_harness::compare(&dump, None, &read, true));

    match report {
        Err(error) => {
            eprintln!("ts_pack_parity: {error}");
            ExitCode::from(2)
        }
        Ok(report) => {
            for difference in &report.differences {
                println!("{difference}\n");
            }
            println!(
                "ts_pack_parity: {} files, {} differences",
                report.files,
                report.differences.len()
            );
            if report.differences.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
