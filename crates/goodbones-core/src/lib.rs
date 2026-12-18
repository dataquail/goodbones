#![forbid(unsafe_code)]
//! The core of the Rust engine: the manifest, its lowering, the per-file families, graph, limits and the baseline, and the ports a language pack implements, as traits. It names no family, pack or host.
//!
//! A skeleton: ADR 3 (`docs/adr/0003-a-rust-engine.md`) says what this crate holds and which
//! crates it may name. The sub-issues of epic #162 fill it in.
