//! The latest documents, shared by the thread that collects them and those that serve them.
//!
//! One collection runs at a time, on the thread that owns the policy, and only when a request
//! wants one: a repository that changes with no page open is not read. A request is answered by a
//! collection that began after every change made before it, so what it is given is never stale. A
//! success is kept until the next change. A failure is not: the requests that waited for it are
//! told, and the next one tries again.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::modules::site::use_cases::render_documents::Documents;

pub type Outcome = Result<Arc<Documents>, Arc<str>>;

/// How often one who waits is asked whether it still does.
const LOOK: Duration = Duration::from_secs(1);

struct Done {
    /// How many changes had been made when it began.
    changes: u64,
    /// Which collection it was.
    run: u64,
    outcome: Outcome,
}

#[derive(Default)]
struct State {
    changes: u64,
    runs: u64,
    /// The `changes` the collection running now began at.
    running: Option<u64>,
    wanted: bool,
    done: Option<Done>,
    feeds: Vec<Sender<Arc<str>>>,
}

#[derive(Default)]
pub struct Latest {
    state: Mutex<State>,
    moved: Condvar,
}

impl Latest {
    /// The first collection is wanted before anyone asks: it says what to watch.
    pub fn new() -> Self {
        let latest = Self::default();
        latest.state().wanted = true;
        latest
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'s>(&self, state: MutexGuard<'s, State>) -> MutexGuard<'s, State> {
        self.moved
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The documents as of now, waited for. `None` once `has_left` says that nobody waits: a
    /// collection may take as long as the commands it runs, and each who waits holds a connection.
    pub fn current(&self, has_left: &dyn Fn() -> bool) -> Option<Outcome> {
        let mut state = self.state();
        let (changes, run) = (state.changes, state.runs);
        loop {
            if let Some(done) = &state.done
                && done.changes >= changes
                && (done.outcome.is_ok() || done.run > run)
            {
                return Some(done.outcome.clone());
            }
            if state.running.is_none_or(|began| began < changes) && !state.wanted {
                state.wanted = true;
                self.moved.notify_all();
            }
            let (held, waited) = self
                .moved
                .wait_timeout(state, LOOK)
                .unwrap_or_else(PoisonError::into_inner);
            state = held;
            if waited.timed_out() {
                // Not under the lock: it asks the system.
                drop(state);
                if has_left() {
                    return None;
                }
                state = self.state();
            }
        }
    }

    /// The repository changed: every feed is told, and the documents are collected again when
    /// they are next asked for.
    pub fn changed(&self, change: &Arc<str>) {
        let mut state = self.state();
        state.changes += 1;
        state
            .feeds
            .retain(|feed| feed.send(Arc::clone(change)).is_ok());
    }

    /// Each change from now on.
    pub fn subscribe(&self) -> Receiver<Arc<str>> {
        let (sender, receiver) = channel();
        self.state().feeds.push(sender);
        receiver
    }

    /// The collecting thread's: waits until a collection is wanted, and begins it.
    pub fn begin(&self) {
        let mut state = self.state();
        while !state.wanted {
            state = self.wait(state);
        }
        state.wanted = false;
        state.running = Some(state.changes);
    }

    pub fn finish(&self, outcome: Result<Documents, String>) {
        let mut state = self.state();
        let Some(changes) = state.running.take() else {
            return;
        };
        state.runs += 1;
        state.done = Some(Done {
            changes,
            run: state.runs,
            outcome: outcome.map(Arc::new).map_err(Arc::from),
        });
        self.moved.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use super::{Documents, Latest, Outcome};

    fn documents(stamp: usize) -> Documents {
        Documents {
            atlas: stamp.to_string(),
            campaigns: String::new(),
            status: String::new(),
        }
    }

    fn current(latest: &Latest) -> Outcome {
        latest.current(&|| false).unwrap()
    }

    fn atlas(outcome: &Outcome) -> Result<&str, &str> {
        match outcome {
            Ok(documents) => Ok(&documents.atlas),
            Err(message) => Err(message),
        }
    }

    /// The nth collection answers `n`, or fails when `fails` says so.
    fn collecting(slow: Duration) -> (Arc<Latest>, Arc<AtomicUsize>, Arc<AtomicBool>) {
        let latest = Arc::new(Latest::new());
        let runs = Arc::new(AtomicUsize::new(0));
        let fails = Arc::new(AtomicBool::new(false));
        let (theirs, counted, failing) =
            (Arc::clone(&latest), Arc::clone(&runs), Arc::clone(&fails));
        std::thread::spawn(move || {
            loop {
                theirs.begin();
                let run = counted.fetch_add(1, Ordering::SeqCst) + 1;
                std::thread::sleep(slow);
                theirs.finish(if failing.load(Ordering::SeqCst) {
                    Err(format!("failed {run}"))
                } else {
                    Ok(documents(run))
                });
            }
        });
        (latest, runs, fails)
    }

    #[test]
    fn a_success_is_kept_until_something_changes() {
        let (latest, runs, _) = collecting(Duration::ZERO);
        assert_eq!(atlas(&current(&latest)), Ok("1"));
        assert_eq!(atlas(&current(&latest)), Ok("1"));
        latest.changed(&Arc::from("x"));
        assert_eq!(atlas(&current(&latest)), Ok("2"));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failure_is_told_and_then_tried_again() {
        let (latest, _, fails) = collecting(Duration::ZERO);
        fails.store(true, Ordering::SeqCst);
        latest.changed(&Arc::from("x"));
        let failed = current(&latest);
        assert!(atlas(&failed).is_err());
        fails.store(false, Ordering::SeqCst);
        assert!(current(&latest).is_ok());
    }

    #[test]
    fn requests_that_wait_together_share_a_collection() {
        let (latest, runs, _) = collecting(Duration::from_millis(100));
        assert_eq!(atlas(&current(&latest)), Ok("1"));
        latest.changed(&Arc::from("x"));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| assert_eq!(atlas(&current(&latest)), Ok("2")));
            }
        });
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_change_made_while_one_is_collected_is_not_missed() {
        let latest = Latest::new();
        latest.begin();
        latest.changed(&Arc::from("x"));
        std::thread::scope(|scope| {
            let asked = scope.spawn(|| current(&latest));
            // The one that began before the change does not answer what was asked after it.
            latest.finish(Ok(documents(1)));
            latest.begin();
            latest.finish(Ok(documents(2)));
            assert_eq!(atlas(&asked.join().unwrap()), Ok("2"));
        });
    }

    #[test]
    fn a_feed_hears_each_change_and_one_gone_is_forgotten() {
        let latest = Latest::new();
        let feed = latest.subscribe();
        drop(latest.subscribe());
        latest.changed(&Arc::from("a"));
        latest.changed(&Arc::from("b"));
        assert_eq!(feed.recv().as_deref(), Ok("a"));
        assert_eq!(feed.recv().as_deref(), Ok("b"));
        assert_eq!(latest.state().feeds.len(), 1);
    }
}
