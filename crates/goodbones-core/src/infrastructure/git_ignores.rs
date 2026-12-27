//! What the repository's `.gitignore` files say of a file a tool may have written (ADR 5). They
//! are read as they are committed: the user's own excludes and `.git/info/exclude` are not, so
//! that every machine walks the same files, and no git is run.

#![expect(clippy::disallowed_methods, reason = "the walker reads the disk")]

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::kernel::paths;

const GITIGNORE: &str = ".gitignore";

fn within(folder: &str, name: &str) -> String {
    if folder.ends_with('/') {
        format!("{folder}{name}")
    } else {
        format!("{folder}/{name}")
    }
}

/// `folder`, then each folder above it.
fn upwards(folder: &str) -> impl Iterator<Item = String> {
    std::iter::successors(Some(folder.to_owned()), |one| {
        let above = paths::dirname(one);
        (above != *one).then_some(above)
    })
}

/// The top of the git repository `folder` is in, by the `.git` it holds: a folder, or a file in a
/// linked worktree and a submodule. `None` outside any.
fn top_of(folder: &str) -> Option<String> {
    upwards(folder).find(|one| Path::new(&within(one, ".git")).exists())
}

/// A pattern as the `ignore` crate has to be told it: a brace is an ordinary character to git, and
/// opens a list of alternatives there. In a character class it is one to both.
fn literal_braces(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern.chars().peekable();
    let mut in_class = false;
    while let Some(one) = rest.next() {
        if !in_class && matches!(one, '{' | '}') {
            out.push('\\');
        }
        out.push(one);
        match one {
            '\\' => out.extend(rest.next()),
            '[' if !in_class => {
                in_class = true;
                out.extend(rest.next_if(|next| matches!(next, '!' | '^')));
                // The first character is of the class, whatever it is.
                out.extend(rest.next_if_eq(&']'));
            }
            ']' => in_class = false,
            _ => {}
        }
    }
    out
}

/// What the file in `folder` says. git reads none through a symbolic link.
fn file_of(folder: &str) -> Option<Gitignore> {
    let at = within(folder, GITIGNORE);
    if !std::fs::symlink_metadata(&at).is_ok_and(|one| one.is_file()) {
        return None;
    }
    let bytes = std::fs::read(&at).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut builder = GitignoreBuilder::new(folder);
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        // A pattern that does not read names nothing, and the others still do.
        let _ = builder.add_line(None, &literal_braces(line));
    }
    builder.build().ok()
}

/// One folder: what its own file says, and the folders above it as far as the repository goes.
struct Level {
    file: Option<Gitignore>,
    above: Option<Rc<Self>>,
    /// Whether the folder is itself ignored, which nothing inside it can undo.
    is_ignored: bool,
}

impl Level {
    /// The nearest file with a say decides, as git has it.
    fn names(&self, absolute: &str, is_folder: bool) -> bool {
        let mut level = Some(self);
        while let Some(one) = level {
            match one
                .file
                .as_ref()
                .map_or(Match::None, |file| file.matched(absolute, is_folder))
            {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => level = one.above.as_deref(),
            }
        }
        false
    }
}

/// The `.gitignore` files that have a say under one walk root, each read once.
pub(super) struct GitIgnores {
    /// Where the files start when no folder above is a repository's top.
    repo_root: String,
    /// Named by the user, so walked whatever is said of it or of a folder it is in.
    root: String,
    levels: RefCell<HashMap<String, Rc<Level>>>,
}

impl GitIgnores {
    pub(super) fn of(repo_root: &str, root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            root: root.to_owned(),
            levels: RefCell::default(),
        }
    }

    fn is_top(&self, folder: &str) -> bool {
        Path::new(&within(folder, ".git")).exists()
            || (folder == self.repo_root && top_of(folder).is_none())
    }

    fn level(&self, folder: &str) -> Rc<Level> {
        let mut missing = Vec::new();
        let mut above = None;
        for one in upwards(folder) {
            if let Some(known) = self.levels.borrow().get(&one) {
                above = Some(Rc::clone(known));
                break;
            }
            let is_top = self.is_top(&one);
            missing.push(one);
            if is_top {
                break;
            }
        }
        let mut level = above;
        for one in missing.into_iter().rev() {
            let is_named = self.root == one || self.root.starts_with(&within(&one, ""));
            let made = Rc::new(Level {
                file: file_of(&one),
                is_ignored: !is_named
                    && level
                        .as_ref()
                        .is_some_and(|above| above.is_ignored || above.names(&one, true)),
                above: level,
            });
            self.levels.borrow_mut().insert(one, Rc::clone(&made));
            level = Some(made);
        }
        level.unwrap_or_else(|| {
            Rc::new(Level {
                file: None,
                above: None,
                is_ignored: false,
            })
        })
    }

    /// Whether git leaves an absolute path out, or a folder it is in below the root. A path that
    /// is tracked all the same is left out too: only git's index knows of one.
    pub(super) fn leave_out(&self, absolute: &str) -> bool {
        self.leave_out_entry(absolute, false)
    }

    /// [`Self::leave_out`], of a path that may be a folder. A walk that asks as it goes down enters
    /// no ignored folder, so it is never in a repository whose own files would answer there.
    pub(super) fn leave_out_entry(&self, absolute: &str, is_folder: bool) -> bool {
        let level = self.level(&paths::dirname(absolute));
        level.is_ignored || level.names(absolute, is_folder)
    }
}

/// The `.gitignore` files above the roots, absolute, there or not: a host that watches what is
/// under them has to be told of these.
pub fn gitignores_above(repo_root: &Path, roots: &[String]) -> Vec<String> {
    let repo_root = paths::normalize(&repo_root.to_string_lossy());
    let mut found = Vec::new();
    for root in roots {
        let root = paths::resolve(&repo_root, root);
        let top = top_of(&root).unwrap_or_else(|| repo_root.clone());
        for folder in upwards(&root) {
            let at = within(&folder, GITIGNORE);
            if !found.contains(&at) {
                found.push(at);
            }
            if folder == top {
                break;
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{GitIgnores, gitignores_above};

    fn write(root: &std::path::Path, files: &[(&str, &str)]) {
        for (file, text) in files {
            let at = root.join(file);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
    }

    fn left_out(top: &std::path::Path, repo_root: &str, root: &str, file: &str) -> bool {
        let at = |one: &str| {
            let joined = top.join(one).to_string_lossy().into_owned();
            joined.trim_end_matches('/').to_owned()
        };
        GitIgnores::of(&at(repo_root), &at(root)).leave_out(&at(file))
    }

    #[test]
    fn the_nearest_file_decides_and_an_ignored_folder_holds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                (
                    ".gitignore",
                    "*.js\n!keep.js\n/src/out/\n/src/lib/*.d.ts\n!/src/lib/app.d.ts\n",
                ),
                ("src/own/.gitignore", "!*.js\nbad.js\n"),
                ("src/out/.gitignore", "!*.js\n"),
            ],
        );
        for (file, expected) in [
            ("src/a.js", true),
            ("src/keep.js", false),
            ("src/own/a.js", false),
            ("src/own/deep/a.js", false),
            ("src/own/bad.js", true),
            ("src/out/a.js", true),
            ("src/out/keep.js", true),
            ("src/lib/a.d.ts", true),
            ("src/lib/app.d.ts", false),
            ("src/b.jsx", false),
        ] {
            assert_eq!(left_out(dir.path(), "", "src", file), expected, "{file}");
        }
    }

    /// As `git check-ignore` answers for each.
    #[test]
    fn a_brace_is_a_character_and_a_linked_file_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                (
                    ".gitignore",
                    "/src/*.{js,map}\n{a}.js\n\\{b}.js\n[{]c.js\n[]{]d.js\nlast.js\r\n",
                ),
                ("rules", "*.js\n"),
            ],
        );
        for (file, expected) in [
            ("src/a.js", false),
            ("src/x.{js,map}", true),
            ("src/{a}.js", true),
            ("src/{b}.js", true),
            ("src/{c.js", true),
            ("src/]d.js", true),
            ("src/{d.js", true),
            ("src/last.js", true),
        ] {
            assert_eq!(left_out(dir.path(), "", "src", file), expected, "{file}");
        }
        #[cfg(unix)]
        {
            std::fs::create_dir(dir.path().join("src")).unwrap();
            std::os::unix::fs::symlink("../rules", dir.path().join("src/.gitignore")).unwrap();
            assert!(!left_out(dir.path(), "", "src", "src/a.js"));
        }
    }

    #[test]
    fn a_root_that_is_named_is_walked_though_it_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &[(".gitignore", "generated/\n*.gen.js\n")]);
        assert!(left_out(dir.path(), "", "", "generated/a.js"));
        for root in ["generated", "generated/deep"] {
            assert!(!left_out(dir.path(), "", root, "generated/deep/a.js"));
            assert!(left_out(dir.path(), "", root, "generated/deep/a.gen.js"));
        }
    }

    #[test]
    fn the_files_above_the_manifest_count_as_far_as_the_repository_goes() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                (".gitignore", "outside.js\n"),
                ("repo/.gitignore", "above.js\n"),
                ("repo/app/.gitignore", "own.js\n"),
                ("repo/app/sub/.git", "gitdir: ../../.git/modules/sub\n"),
            ],
        );
        let out = |file: &str| left_out(dir.path(), "repo/app", "repo/app/src", file);
        // No repository: the manifest's folder is where the files start.
        assert!(out("repo/app/src/own.js"));
        assert!(!out("repo/app/src/above.js"));

        std::fs::create_dir(dir.path().join("repo/.git")).unwrap();
        assert!(out("repo/app/src/own.js"));
        assert!(out("repo/app/src/above.js"));
        assert!(!out("repo/app/src/outside.js"));
        // A submodule is a repository of its own.
        assert!(!out("repo/app/sub/above.js"));

        let above = gitignores_above(&dir.path().join("repo/app"), &["src".to_owned()]);
        let top = dir.path().to_string_lossy();
        assert_eq!(
            above,
            ["repo/app/src", "repo/app", "repo"].map(|one| format!("{top}/{one}/.gitignore"))
        );
    }
}
