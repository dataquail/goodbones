//! A `command` measure run from the repository root through the shell
//! (`measure-commands.client-live.ts`).

use std::process::{Command, Stdio};

use goodbones_core::ports::decode_text;

use crate::modules::ledgers::domain::ports::clients::MeasureCommandsClient;

/// The oracle's `maxBuffer`: a command that prints more is killed, and measures nothing.
const MAX_BUFFER: usize = 64 * 1024 * 1024;

pub struct MeasureCommandsLive {
    repo_root: String,
}

impl MeasureCommandsLive {
    pub fn new(repo_root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
        }
    }
}

impl MeasureCommandsClient for MeasureCommandsLive {
    fn output_of(&self, command: &str) -> Option<String> {
        let run = Command::new("/bin/sh")
            .arg("-c")
            .arg(command)
            .current_dir(&self.repo_root)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        (run.stdout.len() <= MAX_BUFFER).then(|| decode_text(&run.stdout))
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
}
