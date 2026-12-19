//! A `command` measure run from the repository root through the shell
//! (`measure-commands.client-live.ts`).

use goodbones_core::kernel::js_text::decode_text;

use crate::infrastructure::shell::{PrintLimits, printed_by};
use crate::modules::ledgers::domain::ports::clients::MeasureCommandsClient;

/// The oracle's `maxBuffer`, of stdout and of stderr each: a command that prints more is killed,
/// and measures nothing.
const MAX_BUFFER: usize = 64 * 1024 * 1024;

/// What a measure command may print.
pub const LIMITS: PrintLimits = PrintLimits {
    stdout: MAX_BUFFER,
    stderr: Some(MAX_BUFFER),
};

pub struct MeasureCommandsLive {
    repo_root: String,
    max_buffer: usize,
}

impl MeasureCommandsLive {
    pub fn new(repo_root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            max_buffer: MAX_BUFFER,
        }
    }
}

impl MeasureCommandsClient for MeasureCommandsLive {
    fn output_of(&self, command: &str) -> Option<String> {
        let limits = PrintLimits {
            stdout: self.max_buffer,
            stderr: Some(self.max_buffer),
        };
        printed_by(&self.repo_root, command, limits)
            .ok()
            .map(|bytes| decode_text(&bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::MeasureCommandsLive;
    use crate::modules::ledgers::domain::ports::clients::MeasureCommandsClient;

    #[test]
    fn it_runs_in_the_repository_and_answers_whatever_the_exit_code() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("count"), "12\n").unwrap();
        let client = MeasureCommandsLive::new(&dir.path().to_string_lossy());
        assert_eq!(
            client.output_of("cat count; echo loud >&2; exit 3"),
            Some("12\n".to_owned())
        );
        let gone = MeasureCommandsLive::new("/nowhere/at/all");
        assert_eq!(gone.output_of("echo 1"), None);
    }

    #[test]
    fn a_command_that_prints_without_end_measures_nothing() {
        let client = MeasureCommandsLive {
            max_buffer: 1 << 20,
            ..MeasureCommandsLive::new("/")
        };
        assert_eq!(client.output_of("yes"), None);
        assert_eq!(client.output_of("echo 1; yes >&2"), None);
    }
}
