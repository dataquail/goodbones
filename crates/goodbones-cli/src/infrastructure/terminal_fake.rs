//! A terminal that records what was written and answers from a script.

use std::cell::RefCell;

use crate::ports::Terminal;

#[derive(Debug, Default)]
pub(crate) struct TerminalFake {
    pub stdout: RefCell<String>,
    pub stderr: RefCell<Vec<String>>,
    pub questions: RefCell<Vec<String>>,
    answers: RefCell<Vec<bool>>,
    interactive: bool,
    /// Standard input ends once the answers run out, rather than every later answer being yes.
    closes: bool,
}

impl TerminalFake {
    /// A terminal a human sits at, answering `answers` in turn, then yes.
    pub(crate) fn answering(answers: &[bool]) -> Self {
        Self {
            answers: RefCell::new(answers.iter().rev().copied().collect()),
            interactive: true,
            ..Self::default()
        }
    }

    /// A terminal that answers `answers` in turn, then reaches the end of its input (Ctrl-D).
    pub(crate) fn closing_after(answers: &[bool]) -> Self {
        Self {
            closes: true,
            ..Self::answering(answers)
        }
    }
}

impl Terminal for TerminalFake {
    fn out(&self, text: &str) {
        self.stdout.borrow_mut().push_str(text);
    }

    fn err(&self, line: &str) {
        self.stderr.borrow_mut().push(line.to_owned());
    }

    fn ask(&self, question: &str) -> Option<bool> {
        self.questions.borrow_mut().push(question.to_owned());
        match self.answers.borrow_mut().pop() {
            Some(answer) => Some(answer),
            None if self.closes => None,
            None => Some(true),
        }
    }

    fn interactive(&self) -> bool {
        self.interactive
    }
}
