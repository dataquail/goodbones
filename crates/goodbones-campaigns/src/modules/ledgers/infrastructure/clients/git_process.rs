//! How git is run here: to read, as a process given a list of arguments, in the repository the
//! tool runs in.

use std::process::{Command, Stdio};

/// What a git hook sets for its children. Inherited, it would point every read here at the
/// repository whose hook is running, or at its index. `GIT_DIFF_OPTS` is the one that is not
/// about which repository: it wins over `-U0`, and no flag wins over it.
const AMBIENT_GIT: [&str; 11] = [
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
    "GIT_DIFF_OPTS",
];

/// How git prints a path, whatever the configuration of whoever runs this: quoted unless it is
/// ASCII, so that no path holds a line break.
///
/// The tool runs in the manifest's folder, which may lie below the top of the git repository, and
/// every path is relative to it. Git is not of one mind about that: a diff and a log answer from
/// the top unless given `--relative`, `<commit>:<path>` is read from there unless the path starts
/// with `./`, and `ls-tree` drops what is outside the folder's own name unless given
/// `--full-tree`. `ls-files` and a pathspec are relative to the folder already.
const PATHS: [&str; 4] = ["-c", "core.quotePath=true", "-c", "diff.relative=false"];

/// How it prints a diff, likewise: `Diff::parse` reads this form and no other, and where the
/// hunks fall is part of what the nudge answers. The values are git's own defaults. The algorithm
/// is a flag because a file's attributes win over the configuration; the heuristic is not, since
/// older gits refuse it.
pub const DIFF: [&str; 16] = [
    "-c",
    "diff.indentHeuristic=true",
    "diff",
    "--relative",
    "-U0",
    "--diff-algorithm=myers",
    "--inter-hunk-context=0",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--submodule=short",
    "--ignore-submodules=untracked",
    "-M",
    "-l1000",
];

/// How it prints a log, likewise. `log.showRoot=false` would list no files for the root commit,
/// `log.showSignature=true` would put a line about a signed commit among the files of the one
/// before it, `i18n.logOutputEncoding` would re-encode a subject that is read here as UTF-8, and
/// `diff.renames` and `diff.orderFile` would change which files a commit lists and in what order.
pub const LOG: [&str; 8] = [
    "-c",
    "log.showRoot=true",
    "-c",
    "log.showSignature=false",
    "log",
    "--encoding=UTF-8",
    "-M",
    "-O/dev/null",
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
        .args(PATHS)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}
