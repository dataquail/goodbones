//! How git is run here: to read, as a process given a list of arguments, in the repository the
//! tool runs in.

use std::process::{Command, Stdio};

/// What a git hook sets for its children. Inherited, it would point every read here at the
/// repository whose hook is running, or at its index.
const AMBIENT_GIT: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CEILING_DIRECTORIES",
    "GIT_QUARANTINE_PATH",
];

/// `git`, in `dir`, taking no lock it can do without.
pub fn git(dir: &str) -> Command {
    let mut command = Command::new("git");
    for name in AMBIENT_GIT {
        command.env_remove(name);
    }
    // The tests run under a git hook too, where `git -c` and the rest would answer for the
    // repository a test made.
    #[cfg(test)]
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}
