//! Every bound a module runs under, in one place. A policy comes from a repository someone
//! cloned, so a module that loops, recurses or allocates without end becomes an error that names
//! the bound, never a hang or a crash. A healthy predicate answers in well under 10 ms.

use std::time::Duration;

const MIB: usize = 1024 * 1024;

/// What one import or one call may take, the `syntax.findAll` it asks for included.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// How long past the timeout the caller waits for the module to notice it, before it abandons
/// the thread. The interrupt stops loops, calls and regular expressions; a few built-ins written
/// in C never look (`new Array(2 ** 31).join("")`), and a syntax query looks only between one node
/// and the next.
pub const ABANDON_GRACE: Duration = Duration::from_secs(1);

/// How many threads whose module never noticed the timeout may be running at once, in a host that
/// loads policies for as long as it lives. Past it no module is run until one of them ends.
pub const STUCK_THREADS: usize = 4;

/// The stack a module may use. `rquickjs` reads a limit ABOVE 16 MiB as no limit at all, and
/// recursion then overflows the thread's real stack and aborts the process: this is the most it
/// may be. It is deeper than Node's default for a simple function.
pub const STACK_BYTES: usize = 16 * MIB;

/// The real stack of the thread `QuickJS` runs on: room past [`STACK_BYTES`] for the native
/// frames its check does not count, a syntax query's among them.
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

/// The longest `syntax.findAll` rule, as JSON.
pub const RULE_BYTES: usize = 64 * 1024;

/// How deep a rule may nest. The matcher recurses for each level.
pub const RULE_DEPTH: usize = 64;

/// The longest text in a rule, which is what bounds how deep a pattern's syntax nests: the matcher
/// recurses for each level of that too. A debug build spends about 1 KiB of stack on a level, so a
/// pattern this long stays well inside [`THREAD_STACK_BYTES`] past [`STACK_BYTES`].
pub const RULE_TEXT_BYTES: usize = 4 * 1024;

/// How many `regex` a rule may hold: each may compile to 10 MiB, outside [`MEMORY_BYTES`].
pub const RULE_REGEXES: usize = 32;

/// How many levels of a FILE's tree a query may have on the stack at once. Most never recurse over
/// the file, and are not asked; the matcher does for a metavariable written twice, whose captures
/// it compares node by node, and for a `has` whose `stopBy` is a rule, and it sees no end to
/// either but the stack's. Measured in a debug build, with all that the bounds above let a rule and
/// a module use already on the stack: see `fn_queries.rs` in `goodbones-campaigns`.
pub const SUBJECT_DEPTH: usize = 5_000;

/// What the matches of one query may hold together, outside [`MEMORY_BYTES`]: as the matcher finds
/// them, and again as the document `QuickJS` is handed.
pub const MATCH_BYTES: usize = 128 * MIB;

/// What the modules of one load may print.
pub const CONSOLE_BYTES: usize = MIB;

/// The bounds one engine runs its modules under: the constants above, but for a test that cannot
/// wait for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub call_timeout: Duration,
    pub abandon_grace: Duration,
    pub memory_bytes: usize,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            call_timeout: CALL_TIMEOUT,
            abandon_grace: ABANDON_GRACE,
            memory_bytes: MEMORY_BYTES,
        }
    }
}
