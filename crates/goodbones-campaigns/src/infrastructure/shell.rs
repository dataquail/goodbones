//! A command run through the shell with a limit on what it prints: Node's `maxBuffer`. A command
//! that prints more is killed as it passes the limit, so one that never stops printing cannot
//! hang the host, and both pipes are read at once, so a full one cannot either.

use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::thread;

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

fn both(child: &mut Child, limits: PrintLimits) -> Drained {
    let (done, drained) = channel();
    if let Some(pipe) = child.stdout.take() {
        drain(pipe, "stdout", limits.stdout, done.clone())?;
    }
    if let (Some(pipe), Some(limit)) = (child.stderr.take(), limits.stderr) {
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

/// What `command` prints on stdout, run from `directory`, whatever its exit code.
pub fn printed_by(directory: &str, command: &str, limits: PrintLimits) -> Drained {
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if limits.stderr.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()?;
    let printed = both(&mut child, limits);
    if printed.is_err() {
        // One that has already exited is not there to kill.
        let _ = child.kill();
    }
    child.wait()?;
    printed
}

#[cfg(test)]
mod tests {
    use super::{PrintLimits, ShellFailed, printed_by};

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

    #[test]
    fn a_folder_that_is_not_there_is_a_command_not_run() {
        assert!(matches!(
            printed_by("/nowhere/at/all", "true", LIMITS),
            Err(ShellFailed::NotRun(_))
        ));
    }
}
