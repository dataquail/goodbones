//! When a campaign's command runs, and what its last answer is worth. One table holds it all, so
//! that nothing about a run is kept in a flag beside it: whether a command is due is read off
//! what the policy names, what has moved, and what each answer was taken at.
//!
//! Two things make an answer old: a document was saved, or a ledger moved. Each is counted, and an
//! answer carries the counts it was started at. A ledger that moves while a command runs may be
//! its own doing, so that is counted apart: it is worth one more run of each command, and not
//! one more for what that run writes. Nothing here runs anything or reads a clock: the
//! server hands it what happened and starts what [`Jobs::next`] gives it.

use std::collections::HashMap;
use std::hash::Hash;

/// How often each of the things a command reads has moved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Moment {
    saves: u64,
    ledgers: u64,
    /// The ledgers, while a command ran.
    echoes: u64,
}

impl Moment {
    /// Whether nothing but a command may have moved anything since.
    fn only_echoes_since(&self, taken: &Self) -> bool {
        (self.saves, self.ledgers) == (taken.saves, taken.ledgers)
    }
}

/// What a command last said.
#[derive(Debug)]
pub(crate) struct Answer<A> {
    pub said: A,
    /// Which answer of all it is: another number is another answer.
    pub serial: u64,
    taken: Moment,
    /// It was asked for nothing but what a command may have written.
    echoed: bool,
}

impl<A> Answer<A> {
    fn is_due(&self, now: &Moment) -> bool {
        self.taken != *now && !(self.echoed && now.only_echoes_since(&self.taken))
    }
}

/// A command to start, and the number to hand its answer back with.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Job<C> {
    pub id: u64,
    pub command: C,
}

struct Running<C> {
    id: u64,
    command: C,
    started: Moment,
    echoed: bool,
}

pub(crate) struct Jobs<C, A> {
    now: Moment,
    /// What the policy names, in the order `check` asks it.
    named: Vec<C>,
    /// By command, whatever policy asked it: one named again finds the answer it had.
    answers: HashMap<C, Answer<A>>,
    running: Option<Running<C>>,
    /// The last number given out, to a job or to an answer.
    last: u64,
}

impl<C: Clone + Eq + Hash, A> Jobs<C, A> {
    pub(crate) fn new() -> Self {
        Self {
            now: Moment::default(),
            named: Vec::new(),
            answers: HashMap::new(),
            running: None,
            last: 0,
        }
    }

    /// A document was saved: what every command read may have changed.
    pub(crate) fn saved(&mut self) {
        self.now.saves += 1;
    }

    /// A ledger moved. A command may read it, but the sources are as they were.
    pub(crate) fn ledger_moved(&mut self) {
        if self.running.is_some() {
            self.now.echoes += 1;
        } else {
            self.now.ledgers += 1;
        }
    }

    /// A policy was loaded, and names these. `true` when the command that is running is not among
    /// them: it is to be killed, and what it says is for nobody.
    pub(crate) fn name(&mut self, commands: Vec<C>) -> bool {
        self.named = commands;
        let orphaned = self
            .running
            .as_ref()
            .is_some_and(|one| !self.named.contains(&one.command));
        if orphaned {
            self.running = None;
        }
        orphaned
    }

    /// The command to start now, if any: one at a time, the one whose answer is oldest first, so
    /// that saving often starves none. However often things moved while it ran, it is due once.
    pub(crate) fn next(&mut self) -> Option<Job<C>> {
        if self.running.is_some() {
            return None;
        }
        let now = self.now;
        let command = self
            .named
            .iter()
            .map(|one| (self.answers.get(one), one))
            .filter(|(answer, _)| answer.is_none_or(|one| one.is_due(&now)))
            .min_by_key(|(answer, _)| answer.map(|one| one.taken))
            .map(|(_, one)| one.clone())?;
        let echoed = self
            .answers
            .get(&command)
            .is_some_and(|one| now.only_echoes_since(&one.taken));
        self.last += 1;
        self.running = Some(Running {
            id: self.last,
            command: command.clone(),
            started: now,
            echoed,
        });
        Some(Job {
            id: self.last,
            command,
        })
    }

    /// A job answered; `false` for one that was let go meanwhile, whose answer is dropped.
    pub(crate) fn finished(&mut self, id: u64, said: A) -> bool {
        let Some(job) = self.running.take_if(|one| one.id == id) else {
            return false;
        };
        self.last += 1;
        let answer = Answer {
            said,
            serial: self.last,
            taken: job.started,
            echoed: job.echoed,
        };
        self.answers.insert(job.command, answer);
        true
    }

    /// The last answer there is, however old.
    pub(crate) fn answer(&self, command: &C) -> Option<&Answer<A>> {
        self.answers.get(command)
    }

    /// Whether the last answer is about the sources as they are saved now.
    pub(crate) fn reads_what_is_saved(&self, command: &C) -> bool {
        self.answers
            .get(command)
            .is_some_and(|one| one.taken.saves == self.now.saves)
    }
}

#[cfg(test)]
mod tests {
    use super::Jobs;

    type Table = Jobs<&'static str, &'static str>;

    fn started(jobs: &mut Table) -> (u64, &'static str) {
        let job = jobs.next().unwrap();
        (job.id, job.command)
    }

    fn said(jobs: &Table, command: &'static str) -> Option<&'static str> {
        jobs.answer(&command).map(|one| one.said)
    }

    #[test]
    fn a_command_runs_once_until_something_moves() {
        let mut jobs = Table::new();
        assert_eq!(jobs.next(), None);
        jobs.name(vec!["a", "b"]);
        let (id, command) = started(&mut jobs);
        assert_eq!(command, "a");
        // Loaded again while it runs: nothing more is due for that.
        assert!(!jobs.name(vec!["a", "b"]));
        assert_eq!(jobs.next(), None);
        assert!(jobs.finished(id, "a1"));
        let (id, command) = started(&mut jobs);
        assert_eq!(command, "b");
        assert!(jobs.finished(id, "b1"));
        jobs.name(vec!["a", "b"]);
        assert_eq!(jobs.next(), None);
    }

    #[test]
    fn however_often_a_document_is_saved_a_run_is_followed_by_one_more() {
        let mut jobs = Table::new();
        jobs.name(vec!["a"]);
        let (first, _) = started(&mut jobs);
        for _ in 0..5 {
            jobs.saved();
            assert_eq!(jobs.next(), None);
        }
        // Its answer counts, old as it is.
        assert!(jobs.finished(first, "a1"));
        assert_eq!(said(&jobs, "a"), Some("a1"));
        assert!(!jobs.reads_what_is_saved(&"a"));
        let (second, _) = started(&mut jobs);
        assert!(jobs.finished(second, "a2"));
        assert!(jobs.reads_what_is_saved(&"a"));
        assert_eq!(jobs.next(), None);
    }

    #[test]
    fn saving_at_every_run_starves_no_command() {
        let mut jobs = Table::new();
        jobs.name(vec!["a", "b", "c"]);
        let mut ran = Vec::new();
        for _ in 0..6 {
            let (id, command) = started(&mut jobs);
            ran.push(command);
            jobs.saved();
            jobs.finished(id, "x");
        }
        assert_eq!(ran, ["a", "b", "c", "a", "b", "c"]);
    }

    #[test]
    fn a_command_no_longer_named_is_let_go_and_its_answer_dropped() {
        let mut jobs = Table::new();
        jobs.name(vec!["hangs"]);
        let (old, _) = started(&mut jobs);
        assert!(jobs.name(vec!["b"]));
        let (id, command) = started(&mut jobs);
        assert_eq!(command, "b");
        assert!(!jobs.finished(old, "late"));
        assert_eq!(said(&jobs, "hangs"), None);
        assert!(jobs.finished(id, "b1"));
    }

    #[test]
    fn a_policy_that_names_a_command_again_finds_the_answer_it_had() {
        let mut jobs = Table::new();
        jobs.name(vec!["a"]);
        let (id, _) = started(&mut jobs);
        jobs.finished(id, "a1");
        jobs.name(vec!["b"]);
        let (id, _) = started(&mut jobs);
        jobs.finished(id, "b1");
        jobs.name(vec!["a"]);
        assert_eq!(said(&jobs, "a"), Some("a1"));
        assert_eq!(jobs.next(), None);
    }

    #[test]
    fn what_moves_while_nothing_is_named_is_not_forgotten() {
        let mut jobs = Table::new();
        jobs.name(vec!["a"]);
        let (id, _) = started(&mut jobs);
        jobs.finished(id, "a1");
        jobs.name(Vec::new());
        jobs.saved();
        assert_eq!(jobs.next(), None);
        jobs.name(vec!["a"]);
        assert_eq!(started(&mut jobs).1, "a");
    }

    #[test]
    fn a_ledger_asks_again_and_leaves_the_answer_about_what_is_saved() {
        let mut jobs = Table::new();
        jobs.name(vec!["a"]);
        let (id, _) = started(&mut jobs);
        jobs.finished(id, "a1");
        jobs.ledger_moved();
        assert!(jobs.reads_what_is_saved(&"a"));
        assert_eq!(started(&mut jobs).1, "a");
    }

    #[test]
    fn commands_that_write_a_ledger_each_time_they_run_do_not_run_for_ever() {
        let mut jobs = Table::new();
        jobs.name(vec!["a", "b"]);
        let run_out = |jobs: &mut Table| {
            let mut ran = 0;
            while let Some(job) = jobs.next() {
                jobs.ledger_moved();
                jobs.finished(job.id, "x");
                ran += 1;
                assert!(ran < 10);
            }
            ran
        };
        assert_eq!(run_out(&mut jobs), 4);
        // What somebody else moves asks them all again.
        jobs.ledger_moved();
        assert_eq!(run_out(&mut jobs), 4);
        jobs.saved();
        assert_eq!(run_out(&mut jobs), 4);
    }

    #[test]
    fn an_answer_says_it_is_another() {
        let mut jobs = Table::new();
        jobs.name(vec!["a"]);
        let (id, _) = started(&mut jobs);
        jobs.finished(id, "same");
        let first = jobs.answer(&"a").unwrap().serial;
        jobs.saved();
        let (id, _) = started(&mut jobs);
        jobs.finished(id, "same");
        assert_ne!(jobs.answer(&"a").unwrap().serial, first);
    }
}
