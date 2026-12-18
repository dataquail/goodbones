//! A terminal that records what was written and answers from a script.

use std::cell::RefCell;

use crate::ports::Terminal;

#[derive(Debug, Default)]
pub struct TerminalFake {
    pub stdout: RefCell<String>,
    pub stderr: RefCell<Vec<String>>,
    pub questions: RefCell<Vec<String>>,
    answers: RefCell<Vec<bool>>,
    interactive: bool,
}

impl TerminalFake {
    /// A terminal a human sits at, answering `answers` in turn, then yes.
    pub fn answering(answers: &[bool]) -> Self {
        Self {
            answers: RefCell::new(answers.iter().rev().copied().collect()),
            interactive: true,
            ..Self::default()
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

    fn ask(&self, question: &str) -> bool {
        self.questions.borrow_mut().push(question.to_owned());
        self.answers.borrow_mut().pop().unwrap_or(true)
    }

    fn interactive(&self) -> bool {
        self.interactive
    }
}
