//! `console` on standard error.

#![expect(
    clippy::disallowed_methods,
    reason = "a module's `console` writes to standard error"
)]

use std::io::Write as _;

use crate::ports::Console;

pub struct ConsoleLive;

impl Console for ConsoleLive {
    fn print(&self, text: &str) {
        // A closed standard error is no reason to fail the module.
        let _ = writeln!(std::io::stderr().lock(), "{text}");
    }
}
