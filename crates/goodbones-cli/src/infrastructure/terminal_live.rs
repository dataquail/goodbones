//! The process's own standard streams.

use std::io::{BufRead, IsTerminal, Write};

use crate::ports::Terminal;

pub struct TerminalLive;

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

    fn ask(&self, question: &str) -> bool {
        // The question goes to stderr, so stdout stays the manifest.
        {
            let mut stderr = std::io::stderr().lock();
            let _ = write!(stderr, "{question} [Y/n] ");
            let _ = stderr.flush();
        }
        let mut answer = String::new();
        let _ = std::io::stdin().lock().read_line(&mut answer);
        let answer = answer.trim().to_lowercase();
        answer.is_empty() || answer == "y" || answer == "yes"
    }

    fn interactive(&self) -> bool {
        std::io::stdin().is_terminal()
    }
}
