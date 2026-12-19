#![forbid(unsafe_code)]
//! Embedded `QuickJS` for `fn` terms and JavaScript manifests (ADR 3, "The JavaScript sandbox").
//!
//! A policy comes from a repository someone cloned, so this is a security boundary. A module sees
//! the language, its relative siblings inside the repository, and what the engine hands it: no
//! file, network, process or clock. Every bound it runs under is in [`bounds`].

pub mod bounds;
mod engine;
mod error;
pub mod infrastructure;
pub mod ports;
mod quarantine;
mod sandbox;
pub mod testing;
mod wire;

pub use engine::{CallInput, JsEngine, JsOptions};
pub use error::JsError;
pub use quarantine::Quarantine;
pub use wire::{Answer, Exported, FunctionId, ModuleId, Subject};
