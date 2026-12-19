//! What the time a module may take is read from. It is a port so that a test says when a module
//! has run out of it, which a real clock cannot: a machine with no time to spare takes seconds
//! over what another does in one millisecond.

use std::time::Instant;

pub trait Stopwatch: Send + Sync {
    fn now(&self) -> Instant;
}
