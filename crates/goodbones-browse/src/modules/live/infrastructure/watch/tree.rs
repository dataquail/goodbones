//! The folders that are watched, and what a change in one is a change to.
//!
//! Only what a collection reads is watched: the roots the walk is given, less the folders it
//! never enters, the ledgers, and the folders of a few files by name. A `target/` beside the
//! roots costs nothing.
//!
//! A folder is watched at its real path and known by the name the walk gives it, which differ
//! below a symbolic link. The walk follows links, so they are followed here, a loop once.
//!
//! What a folder holds is never reported as it is first found: whatever made it appear is itself
//! a change, and a redraw reads it all.

#![expect(clippy::disallowed_methods, reason = "it lists the folders it watches")]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::Metadata;
use std::path::Path;
use std::time::SystemTime;

use goodbones_core::infrastructure::is_never_walked;
use goodbones_core::kernel::paths::{basename, dirname};

use super::relevance::{takes_file, takes_folder, under};
use crate::modules::live::domain::watched::Watched;

/// What sets a watch.
pub trait Arms {
    /// Watches a folder's own entries, or, `deep`, everything below it as well.
    fn arm(&mut self, folder: &str, deep: bool);
    fn disarm(&mut self, folder: &str);
}

/// How the system watches a tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// All of it from its top, as macOS does.
    Whole,
    /// A folder at a time, as Linux does.
    Folder,
}

impl Reach {
    pub fn of_this_system() -> Self {
        if cfg!(target_os = "macos") {
            Self::Whole
        } else {
            Self::Folder
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Depth {
    /// Watched for a file in it, or for a folder that is to appear in it.
    Entries,
    /// As the walk goes.
    Walked,
    /// Into every folder: the ledgers'.
    Everything,
}

#[derive(Debug)]
struct Folder {
    real: String,
    depth: Depth,
}

pub struct Tree<A> {
    arms: A,
    reach: Reach,
    watched: Watched,
    /// By name.
    folders: BTreeMap<String, Folder>,
    /// The names a real path goes by.
    names: BTreeMap<String, BTreeSet<String>>,
    /// The files a link names, by their real path.
    linked: BTreeMap<String, BTreeSet<String>>,
    /// The real paths watched, and whether all that is below each is.
    armed: BTreeMap<String, bool>,
}

fn real_path(path: &str) -> Option<String> {
    let real = Path::new(path).canonicalize().ok()?;
    Some(real.to_string_lossy().into_owned())
}

fn is_folder(path: &str) -> bool {
    Path::new(path).is_dir()
}

fn child_of(folder: &str, name: &str) -> String {
    if folder.ends_with('/') {
        format!("{folder}{name}")
    } else {
        format!("{folder}/{name}")
    }
}

/// Whether it was changed since then, or may have been.
fn is_newer(metadata: &Metadata, since: Option<SystemTime>) -> bool {
    since.is_some_and(|since| metadata.modified().is_ok_and(|at| at >= since))
}

impl<A: Arms> Tree<A> {
    pub fn new(arms: A, reach: Reach) -> Self {
        Self {
            arms,
            reach,
            watched: Watched::default(),
            folders: BTreeMap::new(),
            names: BTreeMap::new(),
            linked: BTreeMap::new(),
            armed: BTreeMap::new(),
        }
    }

    /// Watches this from now on. What was found out by reading the repository is watched only
    /// after it was read, so what has changed `since` in a folder not watched until now is
    /// answered as a change.
    pub fn aim(&mut self, watched: Watched, since: SystemTime) -> BTreeSet<String> {
        let mut changed = BTreeSet::new();
        let new_files: Vec<String> = watched
            .files
            .iter()
            .filter(|one| !self.watched.files.contains(one))
            .cloned()
            .collect();
        self.watched = watched;
        self.settle(Some(since), &mut changed);
        for file in new_files {
            if std::fs::metadata(&file).is_ok_and(|found| is_newer(&found, Some(since))) {
                changed.insert(file);
            }
        }
        changed
    }

    /// Watches what is there now of what is to be watched. A target that is not there is waited
    /// for in the nearest folder above it that is.
    pub fn catch_up(&mut self) {
        self.settle(None, &mut BTreeSet::new());
    }

    fn settle(&mut self, since: Option<SystemTime>, changed: &mut BTreeSet<String>) {
        // The files and the ledgers first: when the system allows so many watches and no more,
        // it is the last folders of the source that go without.
        for file in self.watched.files.clone() {
            self.look_out(&dirname(&file));
            self.link(&file);
        }
        let ledgers = self.watched.folders.clone().into_iter();
        let roots = self.watched.roots.clone().into_iter();
        let targets = ledgers
            .map(|one| (one, Depth::Everything))
            .chain(roots.map(|one| (one, Depth::Walked)));
        for (target, depth) in targets {
            self.look_out(&dirname(&target));
            if is_folder(&target) {
                self.enter(&target, depth, since, changed);
            }
        }
    }

    fn look_out(&mut self, folder: &str) {
        let mut at = folder.to_owned();
        while !is_folder(&at) {
            let above = dirname(&at);
            if above == at {
                return;
            }
            at = above;
        }
        self.enter(&at, Depth::Entries, None, &mut BTreeSet::new());
    }

    /// A file that is a link changes where it leads.
    fn link(&mut self, file: &str) {
        if !Path::new(file).is_symlink() {
            return;
        }
        let Some(real) = real_path(file).filter(|real| !is_folder(real)) else {
            return;
        };
        self.arm(&dirname(&real), false);
        self.linked.entry(real).or_default().insert(file.to_owned());
    }

    fn arm(&mut self, real: &str, deep: bool) {
        let deep = deep && self.reach == Reach::Whole;
        let covered = self.armed.get(real).is_some_and(|whole| *whole >= deep)
            || (self.reach == Reach::Whole
                && self
                    .armed
                    .iter()
                    .any(|(at, whole)| *whole && under(at, real).is_some()));
        if !covered {
            self.arms.arm(real, deep);
            self.armed.insert(real.to_owned(), deep);
        }
    }

    /// Whether a folder is, by a link, one of those it is in.
    fn is_loop(&self, folder: &str, real: &str) -> bool {
        let mut at = folder.to_owned();
        loop {
            let above = dirname(&at);
            if above == at {
                return false;
            }
            match self.folders.get(&above) {
                Some(one) if one.depth > Depth::Entries && one.real == real => return true,
                Some(_) => at = above,
                None => return false,
            }
        }
    }

    fn enter(
        &mut self,
        folder: &str,
        depth: Depth,
        since: Option<SystemTime>,
        changed: &mut BTreeSet<String>,
    ) {
        let mut pending = VecDeque::from([folder.to_owned()]);
        while let Some(folder) = pending.pop_front() {
            let Some(real) = real_path(&folder) else {
                continue;
            };
            match self.folders.get(&folder) {
                Some(known) if known.real != real => self.forget(&folder),
                Some(known) if known.depth >= depth => continue,
                _ => {}
            }
            if self.is_loop(&folder, &real) {
                continue;
            }
            // Watched, then read: what is made in between is an event.
            self.arm(&real, depth > Depth::Entries);
            self.names
                .entry(real.clone())
                .or_default()
                .insert(folder.clone());
            self.folders.insert(folder.clone(), Folder { real, depth });
            if depth == Depth::Entries {
                continue;
            }
            if std::fs::metadata(&folder).is_ok_and(|found| is_newer(&found, since)) {
                changed.insert(folder.clone());
            }
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.filter_map(Result::ok) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if depth == Depth::Walked && is_never_walked(&name) {
                    continue;
                }
                let child = child_of(&folder, &name);
                let Ok(found) = std::fs::metadata(&child) else {
                    continue;
                };
                if found.is_dir() {
                    pending.push_back(child);
                } else if takes_file(&self.watched, &child) {
                    self.link(&child);
                    if is_newer(&found, since) {
                        changed.insert(child);
                    }
                }
            }
        }
    }

    fn forget(&mut self, folder: &str) {
        let known: Vec<String> = self
            .folders
            .keys()
            .filter(|one| under(folder, one).is_some())
            .cloned()
            .collect();
        for name in known {
            let Some(gone) = self.folders.remove(&name) else {
                continue;
            };
            let last = self.names.get_mut(&gone.real).is_none_or(|names| {
                names.remove(&name);
                names.is_empty()
            });
            if last {
                self.names.remove(&gone.real);
                // A tree watched from its top is watched by its path, whatever is there.
                if self.reach == Reach::Folder && self.armed.remove(&gone.real).is_some() {
                    self.arms.disarm(&gone.real);
                }
            }
        }
        self.linked.retain(|_, names| {
            names.retain(|one| under(folder, one).is_none());
            !names.is_empty()
        });
    }

    /// Events were lost: everything is looked at again.
    pub fn start_over(&mut self) {
        self.forget("/");
        self.catch_up();
    }

    /// What the walk calls a path an event names.
    fn names_of(&mut self, path: &str) -> BTreeSet<String> {
        let mut found = self.linked.get(path).cloned().unwrap_or_default();
        found.extend(self.names.get(path).into_iter().flatten().cloned());
        let mut above = dirname(path);
        while !self.names.contains_key(&above) {
            let next = dirname(&above);
            if next == above {
                return found;
            }
            above = next;
        }
        let Some(rest) = under(&above, path) else {
            return found;
        };
        for folder in self.names.get(&above).cloned().unwrap_or_default() {
            // Below a folder not heard of yet: its own event is late, or was never sent.
            if let Some((first, _)) = rest.split_once('/') {
                self.discover(&child_of(&folder, first));
            }
            found.insert(child_of(&folder, rest));
        }
        found
    }

    /// Enters a folder that appeared in one that is walked.
    fn discover(&mut self, folder: &str) {
        let depth = self
            .folders
            .get(&dirname(folder))
            .map_or(Depth::Entries, |one| one.depth);
        let is_entered = match depth {
            Depth::Entries => false,
            Depth::Walked => !is_never_walked(&basename(folder)),
            Depth::Everything => true,
        };
        if is_entered && is_folder(folder) {
            self.enter(folder, depth, None, &mut BTreeSet::new());
        }
    }

    /// An event at a real path: what it changes, by name, if that is anything to redraw for.
    /// `moved` is for one that says the path was made, removed or renamed.
    pub fn happened(&mut self, path: &str, moved: bool) -> BTreeSet<String> {
        let mut changed = BTreeSet::new();
        for name in self.names_of(path) {
            let is_known = self.folders.contains_key(&name);
            let is_folder = is_folder(&name);
            if moved && (is_known || is_folder) {
                // One made again in the same place is another folder: it is watched afresh.
                self.forget(&name);
                self.discover(&name);
                if takes_folder(&self.watched, &name) {
                    changed.insert(name);
                }
            } else if !is_folder && takes_file(&self.watched, &name) {
                if moved {
                    self.link(&name);
                }
                changed.insert(name);
            }
        }
        changed
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::fs;
    use std::sync::{Arc, Mutex};
    use std::time::SystemTime;

    use super::{Arms, Reach, Tree};
    use crate::modules::live::domain::watched::Watched;

    /// The folders watched now.
    #[derive(Clone, Default)]
    pub(in super::super) struct ArmsFake(pub Arc<Mutex<Vec<String>>>);

    impl Arms for ArmsFake {
        fn arm(&mut self, folder: &str, _: bool) {
            self.0.lock().unwrap().push(folder.to_owned());
        }

        fn disarm(&mut self, folder: &str) {
            self.0.lock().unwrap().retain(|one| one != folder);
        }
    }

    /// What is watched, below the repository, when `src` is walked.
    fn armed(make: impl Fn(&str)) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let root = root.to_string_lossy().into_owned();
        fs::create_dir_all(format!("{root}/src/a/deep")).unwrap();
        make(&root);
        let arms = ArmsFake::default();
        let mut tree = Tree::new(arms.clone(), Reach::Folder);
        let watched = Watched {
            roots: vec![format!("{root}/src")],
            ..Watched::default()
        };
        tree.aim(watched, SystemTime::now());
        let mut armed: Vec<String> = (tree.folders.keys())
            .map(|one| one.replace(&root, "."))
            .collect();
        armed.sort();
        assert_eq!(arms.0.lock().unwrap().len(), tree.names.len());
        armed
    }

    #[test]
    fn a_folder_the_walk_never_enters_costs_no_watch() {
        let armed = armed(|root| {
            for folder in ["src/node_modules/m", "src/a/build/x", "target/debug"] {
                fs::create_dir_all(format!("{root}/{folder}")).unwrap();
            }
        });
        assert_eq!(armed, [".", "./src", "./src/a", "./src/a/deep"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_back_is_not_followed_and_one_aside_is() {
        let armed = armed(|root| {
            std::os::unix::fs::symlink(root, format!("{root}/src/a/deep/up")).unwrap();
            std::os::unix::fs::symlink(format!("{root}/src/a"), format!("{root}/src/b")).unwrap();
            std::os::unix::fs::symlink(format!("{root}/src"), format!("{root}/src/a/loop"))
                .unwrap();
        });
        assert!(armed.contains(&"./src/b/deep".to_owned()));
        assert!(!armed.contains(&"./src/a/loop".to_owned()));
        assert!(!armed.contains(&"./src/a/deep/up/src/a".to_owned()));
    }
}
