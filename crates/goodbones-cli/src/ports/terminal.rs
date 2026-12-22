//! The terminal: standard output, standard error, and a yes/no question.

pub(crate) trait Terminal {
    /// Writes `text` to standard output as it is.
    fn out(&self, text: &str);
    /// Writes one line to standard error.
    fn err(&self, line: &str);
    /// Asks a yes/no question on standard error; an empty answer is yes. `None` when no answer
    /// can come: standard input ended (Ctrl-D) or could not be read.
    fn ask(&self, question: &str) -> Option<bool>;
    /// Whether standard input is a terminal a human answers at.
    fn interactive(&self) -> bool;
}
