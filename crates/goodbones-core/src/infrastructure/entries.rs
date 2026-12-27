//! The walk for strict folders (`layout: strict`): everything that is no folder, whatever its
//! ending, and by the name the disk has it under. A link is one entry and is never followed. What a
//! `.gitignore` names is left out, and a folder it names is not entered: asked from inside, a
//! repository there would answer for itself.

use std::fs::{metadata, read_dir, symlink_metadata};
use std::path::Path;

use crate::infrastructure::git_ignores::GitIgnores;
use crate::kernel::ordering::compare_utf16;
use crate::kernel::paths;
use crate::kernel::walked::{Entries, Entry, Standing, WalkError, is_never_walked};

/// A clone, a linked worktree or a submodule: git's own, and in no commit.
const GIT: &str = ".git";

/// What was found, and what could not be read, both in the order of their paths.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadableEntries {
    pub entries: Entries,
    pub errors: Vec<WalkError>,
}

/// One entry of a folder: its name, and whether it is a folder itself and no link to one.
type Named = (String, bool);

fn named_in(folder: &str) -> Result<Vec<Named>, WalkError> {
    let failed = |error: std::io::Error| WalkError::of(&error, "scandir", folder);
    let mut out = Vec::new();
    for one in read_dir(folder).map_err(failed)? {
        let one = one.map_err(failed)?;
        let is_folder = one.file_type().map_err(failed)?.is_dir();
        out.push((one.file_name().to_string_lossy().into_owned(), is_folder));
    }
    Ok(out)
}

fn within(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

/// Whether a folder is above one of `strict`, or is one, or is beneath one.
fn leads_to(strict: &[String], folder: &str) -> bool {
    let holds = |above: &str, below: &str| {
        let rest = below.strip_prefix(above);
        above.is_empty() || rest.is_some_and(|one| one.is_empty() || one.starts_with('/'))
    };
    strict
        .iter()
        .any(|one| holds(one, folder) || holds(folder, one))
}

fn named_roots(top: &str, roots: &[String]) -> Vec<String> {
    roots.iter().map(|one| paths::resolve(top, one)).collect()
}

/// Whether a folder has something in it that git does not leave out. Each it looks in joins `listed`.
fn is_kept(
    folder: &str,
    ignores: &GitIgnores,
    listed: &mut Vec<String>,
) -> Result<bool, WalkError> {
    let mut pending = vec![folder.to_owned()];
    while let Some(folder) = pending.pop() {
        let names = named_in(&folder)?;
        listed.push(folder.clone());
        for (name, is_folder) in names {
            let child = within(&folder, &name);
            if name == GIT || ignores.leave_out_entry(&child, is_folder) {
                continue;
            }
            if !is_folder {
                return Ok(true);
            }
            pending.push(child);
        }
    }
    Ok(false)
}

/// What the strict folders under `roots` hold, sorted by path. `strict` is a folder above each of
/// them, repo-relative, and no other part of the tree is entered. `is_refused` is asked of a folder
/// that no walk enters: one that a key allows is not looked in, and is no entry.
pub fn list_entries(
    repo_root: &Path,
    roots: &[String],
    strict: &[String],
    is_refused: &dyn Fn(&str) -> bool,
) -> Result<Entries, WalkError> {
    let found = list_readable_entries(repo_root, roots, strict, is_refused);
    match found.errors.into_iter().next() {
        Some(error) => Err(error),
        None => Ok(found.entries),
    }
}

/// [`list_entries`] for a host that goes on past what it cannot read.
pub fn list_readable_entries(
    repo_root: &Path,
    roots: &[String],
    strict: &[String],
    is_refused: &dyn Fn(&str) -> bool,
) -> ReadableEntries {
    let top = paths::normalize(&repo_root.to_string_lossy());
    let mut out = ReadableEntries::default();
    if strict.is_empty() {
        return out;
    }
    let mut found = Vec::new();
    let mut listed = Vec::new();
    let entry = |absolute: &str, unentered: bool| Entry {
        path: paths::relative(&top, absolute),
        unentered,
    };
    let named = named_roots(&top, roots);
    // One that is a root itself has a walk of its own.
    let is_asked = |absolute: &str| {
        let folder = paths::relative(&top, absolute);
        leads_to(strict, &folder) && is_refused(&folder) && !named.iter().any(|one| one == absolute)
    };
    for absolute in named.clone() {
        let ignores = GitIgnores::of(&top, &absolute);
        let mut pending = Vec::new();
        match metadata(&absolute) {
            Ok(there) if there.is_dir() => pending.push(absolute),
            Ok(_) => found.push(entry(&absolute, false)),
            Err(error) => out.errors.push(WalkError::of(&error, "stat", &absolute)),
        }
        while let Some(folder) = pending.pop() {
            if !leads_to(strict, &paths::relative(&top, &folder)) {
                continue;
            }
            let names = match named_in(&folder) {
                Ok(names) => names,
                Err(error) => {
                    out.errors.push(error);
                    continue;
                }
            };
            listed.push(folder.clone());
            for (name, is_folder) in names {
                let child = within(&folder, &name);
                if name == GIT || ignores.leave_out_entry(&child, is_folder) {
                    continue;
                }
                if !is_folder {
                    found.push(entry(&child, false));
                } else if !is_never_walked(&name) {
                    pending.push(child);
                } else if is_asked(&child) {
                    match is_kept(&child, &ignores, &mut listed) {
                        Ok(true) => found.push(entry(&child, true)),
                        Ok(false) => {}
                        Err(error) => out.errors.push(error),
                    }
                }
            }
        }
    }
    found.sort_by(|left, right| compare_utf16(&left.path, &right.path));
    found.dedup();
    let folders = listed.iter().map(|one| paths::relative(&top, one));
    out.entries = Entries {
        folders: folders.collect(),
        found,
    };
    out.errors.sort_by(|left, right| left.path.cmp(&right.path));
    out
}

/// Whether git keeps something of a folder that no walk enters (repo-relative). One that cannot be read
/// may hold anything.
pub fn still_holds(repo_root: &Path, roots: &[String], folder: &str) -> bool {
    let top = paths::normalize(&repo_root.to_string_lossy());
    let absolute = paths::resolve(&top, folder);
    if !symlink_metadata(&absolute).is_ok_and(|one| one.is_dir()) {
        return false;
    }
    let mut above = named_roots(&top, roots).into_iter();
    above.any(|root| {
        absolute.starts_with(&within(&root, ""))
            && is_kept(&absolute, &GitIgnores::of(&top, &root), &mut Vec::new()).unwrap_or(true)
    })
}

/// What the walk makes of a file (repo-relative, or absolute), there or not, by its path alone. One
/// in a folder that is never entered stands for that folder, unless a root leads into it.
pub fn standing_of(repo_root: &Path, roots: &[String], strict: &[String], file: &str) -> Standing {
    let top = paths::normalize(&repo_root.to_string_lossy());
    let absolute = paths::resolve(&top, file);
    let mut out = Standing::Outside;
    for root in named_roots(&top, roots) {
        match standing_under(&top, &root, strict, &absolute) {
            Standing::Outside => {}
            Standing::Entry(entry) if !entry.unentered => return Standing::Entry(entry),
            // What one root's walk makes of it is no less so for what another leaves out.
            found @ (Standing::Entry(_) | Standing::Ignored) => {
                if !matches!(out, Standing::Entry(_)) {
                    out = found;
                }
            }
        }
    }
    out
}

fn standing_under(top: &str, root: &str, strict: &[String], absolute: &str) -> Standing {
    let entry = |absolute: &str, unentered: bool| {
        Standing::Entry(Entry {
            path: paths::relative(top, absolute),
            unentered,
        })
    };
    if strict.is_empty() {
        return Standing::Outside;
    }
    if absolute == root {
        return entry(absolute, false);
    }
    let Some(under) = absolute.strip_prefix(&within(root, "")) else {
        return Standing::Outside;
    };
    let ignores = GitIgnores::of(top, root);
    let mut names = under.split('/').peekable();
    let mut at = root.to_owned();
    let mut unentered = None;
    while let Some(name) = names.next() {
        if !leads_to(strict, &paths::relative(top, &at)) || name == GIT {
            return Standing::Outside;
        }
        at = within(&at, name);
        let is_above = names.peek().is_some();
        if is_above && symlink_metadata(&at).is_ok_and(|one| one.is_symlink()) {
            return Standing::Outside;
        }
        let is_folder = is_above || symlink_metadata(&at).is_ok_and(|one| one.is_dir());
        if ignores.leave_out_entry(&at, is_folder) {
            return Standing::Ignored;
        }
        if is_folder && unentered.is_none() && is_never_walked(name) {
            unentered = Some(at.clone());
        }
    }
    unentered.map_or_else(|| entry(&at, false), |folder| entry(&folder, true))
}

#[cfg(test)]
mod tests {
    use super::{list_entries, list_readable_entries, standing_of};
    use crate::kernel::walked::Standing;

    fn write(root: &std::path::Path, files: &[(&str, &str)]) {
        for (file, text) in files {
            let at = root.join(file);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
    }

    fn all_of(root: &str) -> [String; 1] {
        [root.to_owned()]
    }

    /// Each path of the walk, a folder it does not enter with a `/`. Every file of `files` is asked
    /// for by its path too, and answers the same.
    fn walked(root: &std::path::Path, strict: &str, files: &[(&str, &str)]) -> Vec<String> {
        let found = list_entries(root, &all_of("src"), &all_of(strict), &|_| true)
            .unwrap()
            .found;
        for (file, _) in files {
            match standing_of(root, &all_of("src"), &all_of(strict), file) {
                Standing::Entry(entry) => assert!(found.contains(&entry), "{file}"),
                Standing::Ignored | Standing::Outside => {
                    assert!(found.iter().all(|one| one.path != *file), "{file}");
                }
            }
        }
        let shown =
            |one: &super::Entry| format!("{}{}", one.path, ["", "/"][usize::from(one.unentered)]);
        found.iter().map(shown).collect()
    }

    #[test]
    fn it_takes_every_file_and_leaves_out_what_git_does() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            (".gitignore", "*.log\n/src/out/\n.env\n"),
            ("lib/a.md", ""),
            ("src/.hidden", ""),
            ("src/.env", ""),
            ("src/README.md", ""),
            ("src/a.ts", ""),
            ("src/build", ""),
            ("src/deep/er/no ending", ""),
            ("src/deep/x.log", ""),
            ("src/only/x.log", ""),
            ("src/out/a.md", ""),
            // A clone in a folder git ignores: from inside, only its own file would be asked.
            ("src/out/clone/.git/HEAD", ""),
            ("src/out/clone/a.md", ""),
            ("src/nested/.git/HEAD", ""),
            ("src/nested/a.md", ""),
            ("src/module/.git", "gitdir: x\n"),
        ];
        write(dir.path(), &files);
        std::fs::create_dir(dir.path().join("src/empty")).unwrap();
        assert_eq!(
            walked(dir.path(), "", &files),
            [
                "src/.hidden",
                "src/README.md",
                "src/a.ts",
                "src/build",
                "src/deep/er/no ending",
                "src/nested/a.md",
            ]
        );
        let ignored = standing_of(
            dir.path(),
            &all_of("src"),
            &all_of(""),
            "src/out/clone/a.md",
        );
        assert_eq!(ignored, Standing::Ignored);
    }

    #[test]
    fn a_folder_no_walk_enters_is_one_entry_where_git_keeps_something_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            (".gitignore", "/src/a/dist/\n*.log\n"),
            ("src/a/dist/x.js", ""),
            ("src/b/dist/deep/x.js", ""),
            ("src/b/dist/y.js", ""),
            ("src/c/.next/x.log", ""),
        ];
        write(dir.path(), &files);
        std::fs::create_dir(dir.path().join("src/coverage")).unwrap();
        assert_eq!(walked(dir.path(), "", &files), ["src/b/dist/"]);
    }

    #[test]
    fn a_folder_no_walk_enters_is_not_looked_in_where_a_key_allows_it_or_a_root_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            ("src/a.md", ""),
            ("src/dist/a.md", ""),
            ("src/dist/in/b.md", ""),
        ];
        write(dir.path(), &files);
        let of = |roots: &[&str], is_refused: bool| {
            let roots: Vec<String> = roots.iter().map(|one| (*one).to_owned()).collect();
            let found = list_entries(dir.path(), &roots, &all_of(""), &|_| is_refused).unwrap();
            for one in &found.found {
                let standing = standing_of(dir.path(), &roots, &all_of(""), &one.path);
                assert_eq!(standing, Standing::Entry(one.clone()));
            }
            let paths = found
                .found
                .iter()
                .map(|one| (one.path.clone(), one.unentered));
            (paths.collect::<Vec<_>>(), found.folders)
        };
        let one = |path: &str, unentered: bool| (path.to_owned(), unentered);
        assert_eq!(
            of(&["src"], false),
            (vec![one("src/a.md", false)], all_of("src").to_vec())
        );
        let (found, folders) = of(&["src"], true);
        assert_eq!(found, [one("src/a.md", false), one("src/dist", true)]);
        assert_eq!(folders, ["src", "src/dist"]);
        assert_eq!(
            of(&["src", "src/dist"], true).0,
            [
                one("src/a.md", false),
                one("src/dist/a.md", false),
                one("src/dist/in/b.md", false)
            ]
        );
    }

    #[test]
    fn only_what_is_under_a_strict_folder_is_walked() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            ("src/a/x", ""),
            ("src/ab/x", ""),
            ("src/x", ""),
            ("srcs/a/x", ""),
        ];
        write(dir.path(), &files);
        // What is on the way there is listed too: a strict folder's rule has no say in it.
        assert_eq!(walked(dir.path(), "src/a", &files), ["src/a/x", "src/x"]);
        assert_eq!(walked(dir.path(), "lib", &files), [""; 0]);
        let none = list_entries(dir.path(), &all_of("nowhere"), &[], &|_| true).unwrap();
        assert_eq!(none, super::Entries::default());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_an_entry_wherever_it_leads() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &[("lib/a.ts", ""), ("src/a.ts", "")]);
        let src = dir.path().join("src");
        for (to, name) in [
            ("../lib", "folder"),
            ("nowhere", "gone.md"),
            (".", "itself"),
            ("a.ts", "same.ts"),
            ("/", "top"),
        ] {
            symlink(to, src.join(name)).unwrap();
        }
        assert_eq!(
            walked(dir.path(), "", &[("src/folder/a.ts", "")]),
            [
                "src/a.ts",
                "src/folder",
                "src/gone.md",
                "src/itself",
                "src/same.ts",
                "src/top"
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_is_named_and_a_file_is_not_opened() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &[("src/a.md", ""), ("src/shut/b.md", "")]);
        let allow = |path: &str, mode: u32| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(dir.path().join(path), mode).unwrap();
        };
        allow("src/a.md", 0);
        allow("src/shut", 0);
        // One who may read everything has nothing to be refused.
        let is_refused = std::fs::read_dir(dir.path().join("src/shut")).is_err();
        let found = list_readable_entries(dir.path(), &all_of("src"), &all_of(""), &|_| true);
        let failed = list_entries(dir.path(), &all_of("src"), &all_of(""), &|_| true);
        allow("src/shut", 0o755);
        assert_eq!(found.entries.found.first().unwrap().path, "src/a.md");
        if is_refused {
            assert_eq!(found.errors.len(), 1);
            assert!(failed.unwrap_err().to_string().ends_with("/src/shut'"));
        }
    }
}
