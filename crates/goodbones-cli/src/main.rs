#![forbid(unsafe_code)]
//! The `architecture` bin: a drop-in for the npm one, at parity with it (ADR 3).
//!
//! A skeleton: ADR 3 (`docs/adr/0003-a-rust-engine.md`) says what this host holds. Until the
//! sub-issues of epic #162 fill it in, it refuses every invocation rather than pretend.

// The crates ADR 3 lets this one name, named until the code that uses them lands.
use goodbones_campaigns as _;
use goodbones_cargo as _;
use goodbones_core as _;
use goodbones_js as _;
use goodbones_rust as _;
use goodbones_typescript as _;

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("architecture: not implemented yet (epic #162)");
    ExitCode::FAILURE
}
