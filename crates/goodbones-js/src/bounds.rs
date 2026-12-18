//! Every bound a module runs under, in one place. A policy comes from a repository someone
//! cloned, so a module that loops, recurses or allocates without end becomes an error that names
//! the bound, never a hang or a crash. A healthy predicate answers in well under 10 ms.

use std::time::Duration;

const MIB: usize = 1024 * 1024;

/// What one import or one call may take, not counting the time the engine itself spends
/// answering it (a `syntax.findAll`).
pub const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// The most of the engine's own answering that is left out of [`CALL_TIMEOUT`]. Past it, that time
/// counts too: a module that asks costly questions in a loop would otherwise spend next to none
/// of its own.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(60);

/// How long past the timeout the caller waits for the module to notice it, before it abandons
/// the thread. The interrupt stops loops, calls and regular expressions; a few built-ins written
/// in C never look (`new Array(2 ** 31).join("")`).
pub const ABANDON_GRACE: Duration = Duration::from_secs(1);

/// The stack a module may use. `rquickjs` reads a limit ABOVE 16 MiB as no limit at all, and
/// recursion then overflows the thread's real stack and aborts the process: this is the most it
/// may be. It is deeper than Node's default for a simple function.
pub const STACK_BYTES: usize = 16 * MIB;

/// The real stack of the thread `QuickJS` runs on: room past [`STACK_BYTES`] for the native
/// frames its check does not count.
pub const THREAD_STACK_BYTES: usize = 64 * MIB;

/// What `QuickJS` may allocate.
pub const MEMORY_BYTES: usize = 512 * MIB;

/// The largest module file read.
pub const MODULE_BYTES: u64 = 16 * 1024 * 1024;

/// How deep a manifest's value may nest. A value that holds itself has no depth at all.
pub const VALUE_DEPTH: usize = 512;

/// What the values a module hands back may hold together, strings and places counted: a small
/// module can name one large value many times over.
pub const VALUE_BYTES: usize = 64 * MIB;

/// The bounds one engine runs its modules under: the constants above, but for a test that cannot
/// wait for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub call_timeout: Duration,
    pub answer_timeout: Duration,
    pub abandon_grace: Duration,
    pub memory_bytes: usize,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            call_timeout: CALL_TIMEOUT,
            answer_timeout: ANSWER_TIMEOUT,
            abandon_grace: ABANDON_GRACE,
            memory_bytes: MEMORY_BYTES,
        }
    }
}
