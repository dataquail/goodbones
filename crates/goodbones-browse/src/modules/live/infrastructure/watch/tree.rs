//! The folders that are watched, and what a change in one is a change to.
//!
//! Only what a collection reads is watched: the roots the walk is given, less the folders it
//! never enters, the ledgers, and the folders of the files that were asked for. Where the system
//! watches a tree from its top, that is the repository's: it allows few tops (on macOS a tenth of
//! the files a process may open), and starts afresh for each.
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
use goodbones_core::kernel::paths::{basename, dirname, resolve};

use super::relevance::{is_walked, takes_file, takes_folder, takes_unnamed, under};
use crate::modules::live::domain::watched::Watched;

/// What sets a watch.
pub trait Arms {
    /// Watches a folder's own entries, or, `deep`, everything below it as well. Whether it does.
    fn arm(&mut self, folder: &str, deep: bool) -> bool;
    fn disarm(&mut self, folder: &str);
}

/// What an event says of its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// Made, removed or renamed.
    Moved,
    /// Its permissions changed, or another thing said of it: it may be read now, or no longer.
    Permitted,
    Written,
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
    /// The files that are links, by each path they lead through, there or not.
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

/// Where a path is with the links above it followed, as far down as there is anything.
fn place_of(path: &str) -> String {
    if let Some(real) = real_path(path) {
        return real;
    }
    let above = dirname(path);
    if above == path {
        return above;
    }
    child_of(&place_of(&above), &basename(path))
}

/// The paths a link leads through, one after another. None for what is no link.
fn way_of(file: &str) -> Vec<String> {
    let mut way = Vec::new();
    let mut at = file.to_owned();
    // As many as the system follows.
    while way.len() < 40 {
        let Ok(to) = std::fs::read_link(&at) else {
            break;
        };
        let next = resolve(&place_of(&dirname(&at)), &to.to_string_lossy());
        at = child_of(&place_of(&dirname(&next)), &basename(&next));
        way.push(at.clone());
    }
    way
}

/// Whether it was changed since then, or may have been. A file put in another's place keeps its
/// own date, and has a new `ctime`.
fn is_newer(metadata: &Metadata, since: Option<SystemTime>) -> bool {
    let Some(since) = since else {
        return false;
    };
    metadata.modified().is_ok_and(|at| at >= since) || is_placed_after(metadata, since)
}

#[cfg(unix)]
fn is_placed_after(metadata: &Metadata, since: SystemTime) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(since) = since.duration_since(SystemTime::UNIX_EPOCH) else {
        return true;
    };
    let at =
        |seconds: u64, nanos: u32| (i64::try_from(seconds).unwrap_or(i64::MAX), i64::from(nanos));
    (metadata.ctime(), metadata.ctime_nsec()) >= at(since.as_secs(), since.subsec_nanos())
}

#[cfg(not(unix))]
fn is_placed_after(_: &Metadata, _: SystemTime) -> bool {
    false
}

/// [`is_newer`], of what may be gone: then the folder it was in says when that last changed.
fn is_changed(path: &str, since: SystemTime) -> bool {
    let mut at = path.to_owned();
    loop {
        if let Ok(found) = std::fs::metadata(&at) {
            return is_newer(&found, Some(since));
        }
        let above = dirname(&at);
        if above == at {
            return false;
        }
        at = above;
    }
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
    pub fn aim(&mut self, mut watched: Watched, since: SystemTime) -> BTreeSet<String> {
        // Every source file was asked for. The walk watches those.
        let mut files = std::mem::take(&mut watched.files);
        let mut sought = std::mem::take(&mut watched.sought);
        files.retain(|one| !takes_unnamed(&watched, one));
        sought.retain(|one| !takes_unnamed(&watched, one) && !files.contains(one));
        (watched.files, watched.sought) = (files, sought);
        let earlier = std::mem::replace(&mut self.watched, watched);
        let is_new = |one: &&String| {
            let known = [&earlier.roots, &earlier.folders];
            !earlier.files.contains(*one)
                && !earlier.listed.contains(*one)
                && !earlier.sought.contains(*one)
                && !known.iter().any(|all| all.contains(*one))
        };
        let watched = &self.watched;
        let gone = watched.roots.iter().chain(&watched.folders);
        // One asked for as a file, and a folder, is changed by nothing in it.
        let asked = watched.files.iter().chain(&watched.sought);
        let mut changed: BTreeSet<String> = asked
            .filter(|one| !is_folder(one))
            .chain(&watched.listed)
            // One that is there is looked through as it is entered.
            .chain(gone.filter(|one| !is_folder(one)))
            .filter(is_new)
            .filter(|one| is_changed(one, since))
            .cloned()
            .collect();
        self.settle(Some(since), &mut changed);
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
        let asked = self.watched.files.iter().chain(&self.watched.sought);
        let asked: Vec<String> = asked.cloned().collect();
        let mut folders: BTreeSet<String> = asked.iter().map(|one| dirname(one)).collect();
        folders.extend(self.watched.listed.iter().cloned());
        for folder in folders {
            self.look_out(&folder);
        }
        for file in asked {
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
        // One that could not be watched may be now: it was closed, or the system's limit was met.
        let known: Vec<(String, bool)> = (self.folders.values())
            .map(|one| (one.real.clone(), one.depth > Depth::Entries))
            .collect();
        for (real, deep) in known {
            self.arm(&real, deep);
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

    /// A file that is a link changes where it leads, and at each link on the way there. Where
    /// that is may be gone, and to come again.
    fn link(&mut self, file: &str) {
        self.linked.retain(|_, names| {
            names.remove(file);
            !names.is_empty()
        });
        let way = way_of(file);
        if way.last().is_none_or(|end| is_folder(end)) {
            return;
        }
        for place in way {
            self.look_out(&dirname(&place));
            self.linked
                .entry(place)
                .or_default()
                .insert(file.to_owned());
        }
    }

    fn arm(&mut self, real: &str, deep: bool) {
        let top = real_path(&self.watched.top)
            .filter(|top| self.reach == Reach::Whole && under(top, real).is_some());
        let deep = self.reach == Reach::Whole && (deep || top.is_some());
        let real = top.as_deref().unwrap_or(real);
        let covered = self.armed.get(real).is_some_and(|whole| *whole >= deep)
            || (self.reach == Reach::Whole
                && self
                    .armed
                    .iter()
                    .any(|(at, whole)| *whole && under(at, real).is_some()));
        if !covered && self.arms.arm(real, deep) {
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

    /// What the walk calls a path an event names. A folder first found by it is `changed`.
    fn names_of(&mut self, path: &str, changed: &mut BTreeSet<String>) -> BTreeSet<String> {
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
            // Below a folder not heard of yet: its own event is late, or was never sent. What was
            // written there before it was watched is reported by nobody else.
            if let Some((first, _)) = rest.split_once('/') {
                let first = child_of(&folder, first);
                self.discover(&first);
                if self.folders.contains_key(&first) && takes_folder(&self.watched, &first) {
                    changed.insert(first);
                }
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

    /// Whether a file counts for being there, or not: one an import may lead to, and a link to
    /// nothing, which the walk fails on.
    fn takes_as_it_moves(&self, file: &str) -> bool {
        self.watched.sought.contains(file)
            || (is_walked(&self.watched, file)
                && Path::new(file).is_symlink()
                && std::fs::metadata(file).is_err())
    }

    /// An event at a real path: what it changes, by name, if that is anything to redraw for.
    pub fn happened(&mut self, path: &str, what: What) -> BTreeSet<String> {
        let mut changed = BTreeSet::new();
        if what != What::Written {
            // A folder that comes or goes takes along what a link in another leads to.
            let below = self
                .linked
                .iter()
                .filter(|(place, _)| under(path, place).is_some());
            changed.extend(below.flat_map(|(_, names)| names.iter().cloned()));
        }
        for name in self.names_of(path, &mut changed) {
            let is_known = self.folders.contains_key(&name);
            let is_folder = is_folder(&name);
            if what == What::Moved && self.watched.listed.contains(&dirname(&name)) {
                changed.insert(name.clone());
            }
            if what != What::Written && (is_known || is_folder) {
                // One made again in the same place is another folder: it is watched afresh. So is
                // one that could not be entered before.
                self.forget(&name);
                self.discover(&name);
                if takes_folder(&self.watched, &name) {
                    changed.insert(name);
                }
            } else if !is_folder
                && (takes_file(&self.watched, &name)
                    || (what == What::Moved && self.takes_as_it_moves(&name)))
            {
                if what == What::Moved {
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

    use super::{Arms, Reach, Tree, What};
    use crate::modules::live::domain::watched::Watched;

    /// The folders watched now.
    #[derive(Clone, Default)]
    pub(in super::super) struct ArmsFake(pub Arc<Mutex<Vec<String>>>);

    impl Arms for ArmsFake {
        fn arm(&mut self, folder: &str, _: bool) -> bool {
            self.0.lock().unwrap().push(folder.to_owned());
            true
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

    #[test]
    fn a_tree_watched_from_its_top_has_one_watch_however_much_is_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let root = root.to_string_lossy().into_owned();
        let folders: Vec<String> = (0..50).map(|one| format!("{root}/crates/{one}")).collect();
        for folder in &folders {
            fs::create_dir_all(folder).unwrap();
        }
        let away = tempfile::tempdir().unwrap();
        let away = away.path().canonicalize().unwrap();
        let away = away.to_string_lossy().into_owned();
        let arms = ArmsFake::default();
        let mut tree = Tree::new(arms.clone(), Reach::Whole);
        let watched = Watched {
            top: root.clone(),
            roots: vec![format!("{root}/crates/1")],
            files: [format!("{away}/base.json")].into(),
            listed: folders.into_iter().collect(),
            ..Watched::default()
        };
        tree.aim(watched, SystemTime::now());
        let mut armed = arms.0.lock().unwrap().clone();
        armed.sort();
        let mut expected = [root, away];
        expected.sort();
        assert_eq!(armed, expected);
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
    #[test]
    fn a_folder_first_heard_of_by_a_file_in_it_is_reported_whole() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let root = root.to_string_lossy().into_owned();
        fs::create_dir_all(format!("{root}/src")).unwrap();
        let mut tree = Tree::new(ArmsFake::default(), Reach::Folder);
        let watched = Watched {
            roots: vec![format!("{root}/src")],
            extensions: vec![".ts".to_owned()],
            ..Watched::default()
        };
        tree.aim(watched, SystemTime::now());
        fs::create_dir_all(format!("{root}/src/new")).unwrap();
        fs::write(format!("{root}/src/new/unheard.ts"), "").unwrap();
        fs::write(format!("{root}/src/new/notes.md"), "").unwrap();
        let changed = tree.happened(&format!("{root}/src/new/notes.md"), What::Moved);
        assert_eq!(changed, [format!("{root}/src/new")].into());
    }

    #[test]
    fn a_folder_that_was_listed_counts_for_its_names_alone() {
        let mut tree = Tree::new(ArmsFake::default(), Reach::Folder);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let root = root.to_string_lossy().into_owned();
        let watched = Watched {
            listed: [root.clone()].into(),
            ..Watched::default()
        };
        tree.aim(watched, SystemTime::now());
        let one = format!("{root}/one");
        assert_eq!(tree.happened(&one, What::Moved), [one.clone()].into());
        assert!(tree.happened(&one, What::Written).is_empty());
        assert!(tree.happened(&format!("{one}/two"), What::Moved).is_empty());
    }

    /// A system that lets nothing be watched until it does.
    struct ArmsRefused(Arc<Mutex<Option<Vec<String>>>>);

    impl Arms for ArmsRefused {
        fn arm(&mut self, folder: &str, _: bool) -> bool {
            let mut armed = self.0.lock().unwrap();
            armed
                .as_mut()
                .map(|all| all.push(folder.to_owned()))
                .is_some()
        }

        fn disarm(&mut self, folder: &str) {
            panic!("{folder} was not watched");
        }
    }

    #[test]
    fn a_watch_that_was_refused_is_asked_for_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let root = root.to_string_lossy().into_owned();
        fs::create_dir_all(format!("{root}/src/a/deep")).unwrap();
        let armed = Arc::new(Mutex::new(None));
        let mut tree = Tree::new(ArmsRefused(Arc::clone(&armed)), Reach::Folder);
        let watched = Watched {
            roots: vec![format!("{root}/src")],
            ..Watched::default()
        };
        tree.aim(watched, SystemTime::now());
        *armed.lock().unwrap() = Some(Vec::new());
        tree.catch_up();
        let mut now = armed.lock().unwrap().clone().unwrap();
        now.sort();
        let below = ["", "/src", "/src/a", "/src/a/deep"].map(|one| format!("{root}{one}"));
        assert_eq!(now, below);
        tree.catch_up();
        assert_eq!(armed.lock().unwrap().as_ref().unwrap().len(), 4);
    }
}
