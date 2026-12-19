//! The process's monotonic clock.

use std::time::Instant;

use crate::ports::Stopwatch;

pub struct StopwatchLive;

impl Stopwatch for StopwatchLive {
    fn now(&self) -> Instant {
        Instant::now()
    }
}
