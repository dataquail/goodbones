//! Several events, taken for one change. An editor's save is a few of them and a checkout is
//! thousands, and each change is a pass over the repository.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// How long nothing more must happen, and how long is waited in all: a repository written to
/// without a pause is still redrawn.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    pub quiet: Duration,
    pub longest: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            quiet: Duration::from_millis(150),
            longest: Duration::from_secs(2),
        }
    }
}

#[derive(Debug, Default)]
pub struct Burst {
    files: BTreeSet<String>,
    /// When it began, and when it was last added to.
    span: Option<(Instant, Instant)>,
}

impl Burst {
    pub fn add(&mut self, file: String, now: Instant) {
        self.files.insert(file);
        self.touch(now);
    }

    /// Something changed that no file is known for.
    pub fn touch(&mut self, now: Instant) {
        let began = self.span.map_or(now, |(began, _)| began);
        self.span = Some((began, now));
    }

    /// How long until it is one change: nothing when nothing has happened, zero when it is due.
    pub fn due(&self, now: Instant, pace: Pace) -> Option<Duration> {
        let (began, last) = self.span?;
        let at = (last + pace.quiet).min(began + pace.longest);
        Some(at.saturating_duration_since(now))
    }

    pub fn take(&mut self) -> Vec<String> {
        self.span = None;
        std::mem::take(&mut self.files).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Burst, Pace};

    const PACE: Pace = Pace {
        quiet: Duration::from_millis(100),
        longest: Duration::from_millis(250),
    };

    fn after(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    #[test]
    fn a_burst_is_one_change_once_it_is_quiet() {
        let start = Instant::now();
        let mut burst = Burst::default();
        assert_eq!(burst.due(start, PACE), None);
        burst.add("b".to_owned(), start);
        burst.add("a".to_owned(), after(start, 60));
        burst.add("b".to_owned(), after(start, 60));
        let left = burst.due(after(start, 100), PACE);
        assert_eq!(left, Some(Duration::from_millis(60)));
        assert_eq!(burst.due(after(start, 160), PACE), Some(Duration::ZERO));
        assert_eq!(burst.take(), ["a", "b"]);
        assert_eq!(burst.due(after(start, 160), PACE), None);
    }

    #[test]
    fn a_burst_that_never_goes_quiet_is_still_due() {
        let start = Instant::now();
        let mut burst = Burst::default();
        for at in [0, 80, 160, 240] {
            burst.add("a".to_owned(), after(start, at));
        }
        let left = burst.due(after(start, 240), PACE);
        assert_eq!(left, Some(Duration::from_millis(10)));
        assert_eq!(burst.due(after(start, 250), PACE), Some(Duration::ZERO));
    }

    #[test]
    fn a_change_with_no_file_is_a_change() {
        let start = Instant::now();
        let mut burst = Burst::default();
        burst.touch(start);
        assert_eq!(burst.due(after(start, 100), PACE), Some(Duration::ZERO));
        assert!(burst.take().is_empty());
    }
}
