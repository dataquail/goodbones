//! Git over the `git` binary (`git.client-live.ts`), each run a process handed a list of
//! arguments. What a user names is resolved to a commit first, and only the commit is passed on.

#![expect(
    clippy::disallowed_methods,
    reason = "a base tree is a folder on the disk"
)]

use std::path::Path;
use std::process::{Command, Stdio};

use goodbones_core::kernel::js_text::decode_text;
use goodbones_core::kernel::js_text::is_js_whitespace;
use goodbones_core::ports::file_system::{FileSystem, ReadError};

use super::git_process::git;
use crate::modules::ledgers::domain::git::{Commit, Diff};
use crate::modules::ledgers::domain::ports::clients::{GitClient, GitFailed, MaterializedTree};

pub struct GitLive {
    repo_root: String,
}

impl GitLive {
    pub fn new(repo_root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
        }
    }

    fn ask(&self, args: &[&str]) -> Result<String, GitFailed> {
        let failed = || GitFailed::Command(format!("git {}", args.join(" ")));
        let run = git(&self.repo_root)
            .args(args)
            .output()
            .map_err(|_| failed())?;
        if run.status.success() {
            Ok(decode_text(&run.stdout))
        } else {
            Err(failed())
        }
    }
}

/// A commit's tree. Git reads a path from the top of its repository, whichever folder the tool
/// runs in.
struct GitTree<'g> {
    git: &'g GitLive,
    commit: &'g str,
}

impl GitTree<'_> {
    fn named(&self, path: &str) -> String {
        format!("{}:{path}", self.commit)
    }
}

impl FileSystem for GitTree<'_> {
    fn exists(&self, path: &str) -> bool {
        self.git.ask(&["cat-file", "-e", &self.named(path)]).is_ok()
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        self.git
            .ask(&["show", &self.named(path)])
            .map_err(|_| ReadError::NotFound)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let listed = self.git.ask(&["ls-tree", "--name-only", &self.named(dir)]);
        let mut names: Vec<String> = listed
            .unwrap_or_default()
            .split('\n')
            .filter(|one| !one.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        names.sort_by(|left, right| goodbones_core::kernel::ordering::compare_utf16(left, right));
        names
    }
}

/// The lines, trimmed, that are not blank.
fn trimmed<'t>(lines: impl Iterator<Item = &'t str>) -> Vec<String> {
    lines
        .map(|one| one.trim_matches(is_js_whitespace))
        .filter(|one| !one.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

impl GitClient for GitLive {
    fn commit_of(&self, named: &str) -> Result<String, GitFailed> {
        let none = || GitFailed::NoCommit(named.to_owned());
        if named.is_empty() || named.starts_with('-') {
            return Err(none());
        }
        let object = |named: &str| {
            let found = self
                .ask(&["rev-parse", "--verify", "--quiet", named])
                .ok()?;
            let found = found.trim();
            let sha = !found.is_empty() && found.bytes().all(|one| one.is_ascii_hexdigit());
            sha.then(|| found.to_owned())
        };
        // The name first and then its commit: `:/text^{commit}` would look for that very text. A
        // short sha that a blob or a tree shares names nothing until git is told a commit is meant;
        // no other name is asked again, since the hint's brace would close `HEAD@{2`.
        let short = named.len() >= 4 && named.bytes().all(|one| one.is_ascii_hexdigit());
        let asked = match object(named) {
            Some(sha) => format!("{sha}^{{commit}}"),
            None if short => format!("{named}^{{commit}}"),
            None => return Err(none()),
        };
        object(&asked).ok_or_else(none)
    }

    fn diff(&self, base: Option<&str>) -> Result<Diff, GitFailed> {
        let against = self.commit_of(base.unwrap_or("HEAD"))?;
        let text = self.ask(&["diff", "-U0", "--no-color", "--no-ext-diff", &against, "--"])?;
        let untracked = self.ask(&["ls-files", "--others", "--exclude-standard"])?;
        Ok(Diff {
            base: base.map(ToOwned::to_owned),
            against,
            ..Diff::parse(&text).with_untracked(trimmed(untracked.split('\n')))
        })
    }

    fn tree_at<'g>(&'g self, commit: &'g str) -> Box<dyn FileSystem + 'g> {
        Box::new(GitTree { git: self, commit })
    }

    fn materialize(&self, commit: &str) -> Result<MaterializedTree, GitFailed> {
        let failed = |what: &str| GitFailed::Command(what.to_owned());
        let folder = tempfile::Builder::new()
            .prefix("goodbones-base-")
            .tempdir()
            .map_err(|error| failed(&format!("mkdtemp: {error}")))?;
        let root = folder
            .path()
            .canonicalize()
            .map_err(|error| failed(&format!("realpath: {error}")))?;

        let named = format!("git archive {commit}");
        let mut archive = git(&self.repo_root)
            .args(["archive", "--format=tar", commit])
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| failed(&named))?;
        // `tar` without `-P` writes under the folder alone: it refuses an absolute path, a `..`
        // and a path through a link it has just made.
        let extracted = archive.stdout.take().map(|out| {
            Command::new("tar")
                .args(["-x", "-f", "-", "-C"])
                .arg(&root)
                .env_remove("TAR_OPTIONS")
                .stdin(Stdio::from(out))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
        });
        // Waited for whatever `tar` did: its end of the pipe is closed by now.
        let archived = archive.wait().is_ok_and(|status| status.success());
        if !matches!(extracted, Some(Ok(status)) if status.success()) {
            return Err(failed(&format!("{named} | tar -x")));
        }
        if !archived {
            return Err(failed(&named));
        }

        link_modules(&self.repo_root, &root).map_err(|error| failed(&format!("ln: {error}")))?;
        Ok(MaterializedTree {
            root: root.to_string_lossy().into_owned(),
            kept: Box::new(folder),
        })
    }

    fn commits_touching(
        &self,
        paths: &[String],
        since: Option<&str>,
    ) -> Result<Vec<Commit>, GitFailed> {
        let range = since
            .map(|since| self.commit_of(since))
            .transpose()?
            .map(|since| format!("{since}..HEAD"));
        let mut args = vec![
            "log",
            "--reverse",
            "--format=%x00%H%x09%aI%x09%s",
            "--name-only",
        ];
        args.extend(range.as_deref());
        args.push("--");
        args.extend(paths.iter().map(String::as_str));
        let log = self.ask(&args)?;
        Ok(log
            .split('\0')
            .filter(|block| !block.trim_matches(is_js_whitespace).is_empty())
            .map(|block| {
                let mut lines = block.split('\n');
                let mut head = lines.next().unwrap_or_default().splitn(3, '\t');
                let mut field = || head.next().unwrap_or_default().to_owned();
                Commit {
                    sha: field(),
                    at: field(),
                    subject: field(),
                    files: trimmed(lines),
                }
            })
            .collect())
    }
}

/// The repository's `node_modules` beside a tree that has none of its own.
fn link_modules(repo_root: &str, tree: &Path) -> std::io::Result<()> {
    let (modules, link) = (
        Path::new(repo_root).join("node_modules"),
        tree.join("node_modules"),
    );
    if !modules.exists() || link.exists() {
        return Ok(());
    }
    #[cfg(unix)]
    return std::os::unix::fs::symlink(modules, link);
    #[cfg(windows)]
    return std::os::windows::fs::symlink_dir(modules, link);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Repo(tempfile::TempDir);

    impl Repo {
        fn new() -> Self {
            let repo = Self(tempfile::tempdir().unwrap());
            repo.run(&["init", "-q", "-b", "main"]);
            repo
        }

        fn root(&self) -> String {
            self.0.path().to_string_lossy().into_owned()
        }

        fn run(&self, args: &[&str]) -> String {
            let done = git(&self.root())
                .args(["-c", "user.name=me", "-c", "user.email=me@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(done.status.success(), "{args:?}");
            decode_text(&done.stdout).trim().to_owned()
        }

        fn write(&self, at: &str, text: &str) {
            let full = self.0.path().join(at);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        }

        fn commit(&self, subject: &str) -> String {
            self.run(&["add", "-A"]);
            self.run(&["commit", "-q", "-m", subject]);
            self.run(&["rev-parse", "HEAD"])
        }
    }

    #[test]
    fn it_resolves_a_ref_and_nothing_that_is_an_option() {
        let repo = Repo::new();
        let live = GitLive::new(&repo.root());
        assert!(live.diff(None).is_err(), "there is no HEAD yet");
        repo.write("a.ts", "1\n");
        let first = repo.commit("one");
        repo.run(&["tag", "-a", "v1", "-m", "v1"]);
        assert_eq!(live.commit_of("v1"), Ok(first.clone()));
        for named in [
            "",
            "-R",
            "--output=x",
            "a.ts",
            "HEAD:a.ts",
            "HEAD~9",
            "main..main",
            "^main",
            ":/nothing",
            "HEAD@{2",
            "HEAD@{0",
            "HEAD@{yesterday",
        ] {
            assert_eq!(
                live.commit_of(named),
                Err(GitFailed::NoCommit(named.to_owned()))
            );
            assert!(live.diff(Some(named)).is_err(), "{named}");
            assert!(live.commits_touching(&[], Some(named)).is_err(), "{named}");
        }
        assert_eq!(live.commit_of(":/one"), Ok(first.clone()));
        assert_eq!(
            live.commit_of("HEAD^{tree}"),
            Err(GitFailed::NoCommit("HEAD^{tree}".to_owned()))
        );
        // A branch may be named almost anything, and is a name all the same.
        let odd = "x$(touch${IFS}ran);y`id`";
        repo.run(&["branch", "--", odd]);
        assert_eq!(live.commit_of(odd), Ok(first));
        assert!(live.diff(Some(odd)).is_ok());
        assert!(!repo.0.path().join("ran").exists());
    }

    /// A commit and a blob whose shas start with the same four digits, 8982.
    #[test]
    fn it_takes_a_short_sha_for_the_commit_where_a_blob_starts_with_it_too() {
        let repo = Repo::new();
        let object = |kind: &str, text: &str| {
            repo.write("object", text);
            repo.run(&["hash-object", "-t", kind, "-w", "object"])
        };
        object("tree", "");
        let commit = object(
            "commit",
            "tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n\
             author A <a@example.com> 1 +0000\n\
             committer A <a@example.com> 1 +0000\n\nshort\n",
        );
        let blob = object("blob", "5035\n");
        assert!(commit.starts_with("8982") && blob.starts_with("8982"));
        let live = GitLive::new(&repo.root());
        assert_eq!(live.commit_of("8982"), Ok(commit));
        assert!(live.commit_of(&blob).is_err());
    }

    #[test]
    fn it_reads_the_diff_the_tree_at_a_commit_and_the_log() {
        let repo = Repo::new();
        let live = GitLive::new(&repo.root());
        repo.write("src/a.ts", "1\n2\n");
        repo.write("src/b.ts", "1\n");
        let first = repo.commit("one");
        repo.write("src/a.ts", "1\n3\n");
        let second = repo.commit("two\twith a tab");
        std::fs::remove_file(repo.0.path().join("src/b.ts")).unwrap();
        repo.write("new.ts", "");

        let diff = live.diff(None).unwrap();
        assert_eq!((diff.base, diff.against), (None, second.clone()));
        assert_eq!(diff.deleted, ["src/b.ts"]);
        assert_eq!(diff.added, ["new.ts"]);
        let diff = live.diff(Some("HEAD~1")).unwrap();
        assert_eq!(diff.base.as_deref(), Some("HEAD~1"));
        assert_eq!(diff.distance("src/a.ts", 2, 2), Some(0));

        let tree = live.tree_at(&first);
        assert_eq!(tree.read_text("src/a.ts").as_deref(), Ok("1\n2\n"));
        assert!(tree.read_text("src/z.ts").is_err());
        assert!(tree.exists("src") && !tree.exists("new.ts"));
        assert_eq!(tree.list("src"), ["a.ts", "b.ts"]);
        assert_eq!(tree.list("nope"), Vec::<String>::new());

        let paths = ["src/a.ts".to_owned()];
        let log = live.commits_touching(&paths, None).unwrap();
        let subjects: Vec<&str> = log.iter().map(|one| one.subject.as_str()).collect();
        assert_eq!(subjects, ["one", "two\twith a tab"]);
        assert_eq!(log[0].files, ["src/a.ts"]);
        let after = live.commits_touching(&paths, Some("HEAD~1")).unwrap();
        assert_eq!(after[0].sha, second);
    }

    #[test]
    fn a_materialized_tree_is_the_commits_and_is_gone_when_dropped() {
        let repo = Repo::new();
        let live = GitLive::new(&repo.root());
        repo.write("src/a.ts", "1\n");
        repo.write(".gitignore", "node_modules\n");
        repo.write("node_modules/dep/index.js", "kept");
        let first = repo.commit("one");
        repo.write("src/a.ts", "2\n");

        let tree = live.materialize(&first).unwrap();
        let root = std::path::PathBuf::from(&tree.root);
        let text = |at: &str| std::fs::read_to_string(root.join(at)).unwrap();
        assert_eq!(text("src/a.ts"), "1\n");
        assert_eq!(text("node_modules/dep/index.js"), "kept");
        drop(tree);
        assert!(!root.exists());
        // The link went, and not what it named.
        assert!(repo.0.path().join("node_modules/dep/index.js").exists());
        assert!(live.materialize(&"0".repeat(40)).is_err());
    }
}
