//! A command run through the shell with a limit on what it prints: Node's `maxBuffer`. A command
//! that prints more is killed as it passes the limit, so one that never stops printing cannot
//! hang the host, and both pipes are read at once, so a full one cannot either.

use std::io::{self, Read};
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// How many bytes a command may print.
#[derive(Debug, Clone, Copy)]
pub struct PrintLimits {
    pub stdout: usize,
    /// `None` where what it prints there is nobody's: it is discarded, however much.
    pub stderr: Option<usize>,
}

#[derive(Debug, thiserror::Error)]
pub enum ShellFailed {
    #[error("{0}")]
    NotRun(#[from] io::Error),
    #[error("{stream} exceeded {limit} bytes")]
    Exceeded { stream: &'static str, limit: usize },
    #[error("it was stopped")]
    Stopped,
}

type Drained = Result<Vec<u8>, ShellFailed>;

/// Reads a pipe to its end on a thread of its own, or to one byte past the limit. The pipe is
/// closed then, so whatever still writes to it is stopped by the write.
fn drain(
    pipe: impl Read + Send + 'static,
    stream: &'static str,
    limit: usize,
    done: Sender<(&'static str, Drained)>,
) -> io::Result<()> {
    let read = move || {
        let most = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
        let mut bytes = Vec::new();
        let found = match pipe.take(most).read_to_end(&mut bytes) {
            Err(error) => Err(error.into()),
            Ok(size) if size > limit => Err(ShellFailed::Exceeded { stream, limit }),
            Ok(_) => Ok(bytes),
        };
        // Nobody listens once the other pipe has passed its limit.
        let _ = done.send((stream, found));
    };
    thread::Builder::new().spawn(read).map(|_| ())
}

type Pipes = (Option<ChildStdout>, Option<ChildStderr>);

fn pipes_of(child: &mut Child) -> Pipes {
    (child.stdout.take(), child.stderr.take())
}

fn both((stdout, stderr): Pipes, limits: PrintLimits) -> Drained {
    let (done, drained) = channel();
    if let Some(pipe) = stdout {
        drain(pipe, "stdout", limits.stdout, done.clone())?;
    }
    if let (Some(pipe), Some(limit)) = (stderr, limits.stderr) {
        drain(pipe, "stderr", limit, done.clone())?;
    }
    drop(done);
    let mut printed = Vec::new();
    for (stream, found) in drained {
        let bytes = found?;
        if stream == "stdout" {
            printed = bytes;
        }
    }
    Ok(printed)
}

/// Makes a command the first of a process group, so that what it starts is stopped with it.
#[cfg(unix)]
fn lead(shell: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    shell.process_group(0);
}

/// Elsewhere only the shell itself is stopped.
#[cfg(not(unix))]
fn lead(_: &mut Command) {}

/// Kills a command that leads its group. One that has already gone is not there to kill.
#[cfg(unix)]
fn kill(child: &mut Child) {
    use rustix::process::{Pid, Signal, kill_process_group};
    let _ = kill_process_group(Pid::from_child(child), Signal::KILL);
}

#[cfg(not(unix))]
fn kill(child: &mut Child) {
    let _ = child.kill();
}

/// Holds one command that another thread may stop. Cutting it kills the command and whatever it
/// started that stayed in its process group, and a command not yet started on it never starts.
#[derive(Debug, Clone, Default)]
pub struct Leash(Arc<Mutex<Held>>);

#[derive(Debug, Default)]
struct Held {
    /// A command that has not been waited for, so its number is still its own.
    running: Option<Child>,
    cut: bool,
}

impl Leash {
    fn with<T>(&self, act: impl FnOnce(&mut Held) -> T) -> T {
        act(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn cut(&self) {
        self.with(|held| {
            if let Some(child) = &mut held.running {
                kill(child);
            }
            held.cut = true;
        });
    }
}

/// [`printed_by`], on a leash: the command leads a process group of its own.
pub fn printed_on(leash: &Leash, directory: &str, command: &str, limits: PrintLimits) -> Drained {
    let mut shell = shell(directory, command, limits);
    lead(&mut shell);
    let pipes = leash.with(|held| {
        if held.cut {
            return Err(ShellFailed::Stopped);
        }
        let mut child = shell.spawn()?;
        let pipes = pipes_of(&mut child);
        held.running = Some(child);
        Ok(pipes)
    })?;
    let printed = both(pipes, limits);
    if printed.is_err() {
        leash.cut();
    }
    // It may go on with its pipes closed, and is killed meanwhile if the leash is cut: the wait
    // that frees its number is never under way while another thread could be using it.
    let mut pause = Duration::from_millis(1);
    loop {
        let (ended, cut) = leash.with(|held| {
            let ended = held
                .running
                .as_mut()
                .map_or(Ok(true), |child| child.try_wait().map(|one| one.is_some()));
            if !matches!(ended, Ok(false)) {
                held.running = None;
            }
            (ended, held.cut)
        });
        if ended? {
            return if cut && printed.is_ok() {
                Err(ShellFailed::Stopped)
            } else {
                printed
            };
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(50));
    }
}

/// What `command` prints on stdout, run from `directory`, whatever its exit code.
pub fn printed_by(directory: &str, command: &str, limits: PrintLimits) -> Drained {
    let mut child = shell(directory, command, limits).spawn()?;
    let printed = both(pipes_of(&mut child), limits);
    if printed.is_err() {
        // One that has already exited is not there to kill.
        let _ = child.kill();
    }
    child.wait()?;
    printed
}

/// The shell; elsewhere than on Unix, whichever `sh` the path has.
const SHELL: &str = if cfg!(unix) { "/bin/sh" } else { "sh" };

fn shell(directory: &str, command: &str, limits: PrintLimits) -> Command {
    let mut shell = Command::new(SHELL);
    shell
        .arg("-c")
        .arg(command)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if limits.stderr.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    shell
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{Leash, PrintLimits, ShellFailed, printed_by, printed_on};

    const LIMITS: PrintLimits = PrintLimits {
        stdout: 1 << 20,
        stderr: Some(1 << 20),
    };

    fn exceeded(command: &str, limits: PrintLimits) -> Option<&'static str> {
        match printed_by("/", command, limits) {
            Err(ShellFailed::Exceeded { stream, .. }) => Some(stream),
            _ => None,
        }
    }

    #[test]
    fn a_command_that_never_stops_printing_is_killed_past_the_limit() {
        assert_eq!(exceeded("yes", LIMITS), Some("stdout"));
        assert_eq!(exceeded("yes >&2", LIMITS), Some("stderr"));
        // The shell is not the one printing, and has more to do.
        assert_eq!(exceeded("yes; true", LIMITS), Some("stdout"));
        // A pipeline's first command is not the shell's last.
        assert_eq!(exceeded("yes | cat", LIMITS), Some("stdout"));
    }

    #[test]
    fn the_limit_itself_is_within_it() {
        let limits = PrintLimits {
            stdout: 4,
            stderr: Some(4),
        };
        assert_eq!(printed_by("/", "printf 1234", limits).unwrap(), b"1234");
        assert_eq!(exceeded("printf 12345", limits), Some("stdout"));
    }

    #[test]
    fn a_full_stderr_holds_nothing_up() {
        // More than a pipe holds, before the first byte of stdout.
        let loud = "head -c 900000 /dev/zero >&2; printf done; exit 3";
        assert_eq!(printed_by("/", loud, LIMITS).unwrap(), b"done");
        // Discarded, it has no limit.
        let limits = PrintLimits {
            stdout: 4,
            stderr: None,
        };
        assert_eq!(printed_by("/", loud, limits).unwrap(), b"done");
    }

    fn until(what: &str, holds: impl Fn() -> bool) {
        let start = Instant::now();
        while !holds() {
            assert!(start.elapsed() < Duration::from_secs(20), "never: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Whether a process a command wrote the number of is still there.
    fn alive(pid_file: &Path) -> bool {
        let pid = std::fs::read_to_string(pid_file).unwrap();
        // A zombie nobody has reaped yet is gone for what this asks.
        let state = printed_by("/", &format!("ps -o state= -p {}", pid.trim()), LIMITS).unwrap();
        !state.is_empty() && !state.starts_with(b"Z")
    }

    #[test]
    fn cutting_a_leash_kills_the_command_and_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let (inner, outer) = (dir.path().join("inner"), dir.path().join("outer"));
        for command in [
            "sleep 600 & echo $! > inner.tmp; mv inner.tmp inner; echo $$ > outer.tmp; mv outer.tmp outer; wait",
            // With its pipes closed there is nothing left to read, and it is still waited for.
            "exec >&- 2>&-; sleep 600 & echo $! > inner.tmp; mv inner.tmp inner; echo $$ > outer.tmp; mv outer.tmp outer; wait",
        ] {
            let leash = Leash::default();
            let run = {
                let (leash, root) = (leash.clone(), root.clone());
                thread::spawn(move || printed_on(&leash, &root, command, LIMITS))
            };
            until("the command starts", || outer.exists());
            assert!(alive(&inner) && alive(&outer));
            leash.cut();
            assert!(matches!(run.join().unwrap(), Err(ShellFailed::Stopped)));
            until("both go", || !alive(&inner) && !alive(&outer));
            assert!(matches!(
                printed_on(&leash, &root, "touch late", LIMITS),
                Err(ShellFailed::Stopped)
            ));
            assert!(!dir.path().join("late").exists());
            std::fs::remove_file(&inner).unwrap();
            std::fs::remove_file(&outer).unwrap();
        }
    }

    #[test]
    fn on_a_leash_a_command_prints_as_it_does_off_one() {
        let on = |command: &str| printed_on(&Leash::default(), "/", command, LIMITS);
        assert_eq!(on("printf 1; exit 3").unwrap(), b"1");
        assert!(matches!(on("yes"), Err(ShellFailed::Exceeded { .. })));
    }

    #[test]
    fn a_folder_that_is_not_there_is_a_command_not_run() {
        assert!(matches!(
            printed_by("/nowhere/at/all", "true", LIMITS),
            Err(ShellFailed::NotRun(_))
        ));
    }
}
