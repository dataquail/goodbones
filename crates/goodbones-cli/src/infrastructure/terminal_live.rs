//! The process's own standard streams.

#![expect(
    clippy::disallowed_methods,
    reason = "this is the adapter that holds the process's streams"
)]

use std::io::{BufRead, IsTerminal, Write};

use crate::ports::Terminal;

pub(crate) struct TerminalLive;

impl Terminal for TerminalLive {
    fn out(&self, text: &str) {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(text.as_bytes());
        let _ = stdout.flush();
    }

    fn err(&self, line: &str) {
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "{line}");
    }

    fn ask(&self, question: &str) -> Option<bool> {
        // The question goes to stderr, so stdout stays the manifest.
        {
            let mut stderr = std::io::stderr().lock();
            let _ = write!(stderr, "{question} [Y/n] ");
            let _ = stderr.flush();
        }
        let mut answer = String::new();
        match std::io::stdin().lock().read_line(&mut answer) {
            Ok(0) | Err(_) => None,
            Ok(_) => {
                let answer = answer.trim().to_lowercase();
                Some(answer.is_empty() || answer == "y" || answer == "yes")
            }
        }
    }

    fn interactive(&self) -> bool {
        std::io::stdin().is_terminal()
    }
}
