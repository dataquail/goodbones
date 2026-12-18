#![forbid(unsafe_code)]
//! Embedded QuickJS for `fn` terms and `.mjs` manifests, reading only through the engine's own tree, never the disk.
//!
//! A skeleton: ADR 3 (`docs/adr/0003-a-rust-engine.md`) says what this crate holds and which
//! crates it may name. The sub-issues of epic #162 fill it in.

// The crates ADR 3 lets this one name, named until the code that uses them lands.
use goodbones_core as _;
