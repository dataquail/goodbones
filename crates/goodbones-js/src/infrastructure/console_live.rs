//! `console` on standard error.

use std::io::Write as _;

use crate::ports::Console;

pub struct ConsoleLive;

impl Console for ConsoleLive {
    fn print(&self, text: &str) {
        // A closed standard error is no reason to fail the module.
        let _ = writeln!(std::io::stderr().lock(), "{text}");
    }
}
