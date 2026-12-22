//! The watcher's thread. `notify` reports from a thread of its own, which must not be kept
//! waiting; what it says is sent here, and here alone are watches set.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Instant, SystemTime};

use notify::event::ModifyKind;
use notify::{
    Config, ErrorKind, Event, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher,
};

use super::tree::{Arms, Reach, Tree, What};
use crate::modules::live::domain::burst::{Burst, Pace};
use crate::modules::live::domain::watched::Watched;

pub struct WatchOptions {
    pub reach: Reach,
    pub pace: Pace,
    /// The files that changed, by name. None when it is known only that something did.
    pub changed: Box<dyn FnMut(Vec<String>) + Send>,
    /// What the user should know, once.
    pub say: Box<dyn FnMut(&str) + Send>,
}

enum Message {
    Happened(notify::Result<Event>),
    Aim(Box<Watched>, SystemTime, Sender<()>),
    Stop,
}

struct Notified {
    watcher: RecommendedWatcher,
    say: Box<dyn FnMut(&str) + Send>,
    is_limited: bool,
}

impl Arms for Notified {
    fn arm(&mut self, folder: &str, deep: bool) -> bool {
        let mode = if deep {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        let Err(error) = self.watcher.watch(folder.as_ref(), mode) else {
            return true;
        };
        // One that is gone already is its parent's to report.
        if matches!(error.kind, ErrorKind::MaxFilesWatch) && !self.is_limited {
            self.is_limited = true;
            (self.say)(
                "the system's limit on watched folders was met; a change in a folder past it does not redraw the page until another change does (on Linux, raise fs.inotify.max_user_watches)",
            );
        }
        false
    }

    fn disarm(&mut self, folder: &str) {
        // It may have ended with its folder.
        let _ = self.watcher.unwatch(folder.as_ref());
    }
}

/// Watches until it is dropped.
pub struct RepositoryWatcher(Sender<Message>);

fn what(kind: EventKind) -> What {
    match kind {
        EventKind::Any
        | EventKind::Create(_)
        | EventKind::Remove(_)
        | EventKind::Modify(ModifyKind::Name(_) | ModifyKind::Any) => What::Moved,
        EventKind::Modify(ModifyKind::Metadata(_)) => What::Permitted,
        EventKind::Access(_)
        | EventKind::Other
        | EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Other) => What::Written,
    }
}

fn heard<A: Arms>(tree: &mut Tree<A>, burst: &mut Burst, event: notify::Result<Event>) {
    let now = Instant::now();
    let Ok(event) = event else {
        // The system could not say what happened: anything may have.
        tree.start_over();
        burst.touch(now);
        return;
    };
    if event.need_rescan() {
        tree.start_over();
        burst.touch(now);
        return;
    }
    let what = what(event.kind);
    for path in &event.paths {
        for file in tree.happened(&path.to_string_lossy(), what) {
            burst.add(file, now);
        }
    }
}

fn run<A: Arms>(
    mut tree: Tree<A>,
    messages: &Receiver<Message>,
    pace: Pace,
    changed: &mut dyn FnMut(Vec<String>),
) {
    let mut burst = Burst::default();
    loop {
        let message = match burst.due(Instant::now(), pace) {
            Some(left) if left.is_zero() => {
                // First, so that what appeared is watched before it is read.
                tree.catch_up();
                changed(burst.take());
                continue;
            }
            Some(left) => match messages.recv_timeout(left) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match messages.recv() {
                Ok(message) => message,
                Err(_) => return,
            },
        };
        match message {
            Message::Happened(event) => heard(&mut tree, &mut burst, event),
            Message::Aim(watched, since, armed) => {
                for file in tree.aim(*watched, since) {
                    burst.add(file, Instant::now());
                }
                let _ = armed.send(());
            }
            Message::Stop => return,
        }
    }
}

impl RepositoryWatcher {
    /// It watches nothing until it is aimed.
    pub fn start(options: WatchOptions) -> Result<Self, String> {
        let WatchOptions {
            reach,
            pace,
            mut changed,
            say,
        } = options;
        let (sender, messages) = channel();
        let events = sender.clone();
        let watcher = RecommendedWatcher::new(
            move |event| {
                let _ = events.send(Message::Happened(event));
            },
            // Not that a file was opened: a collection opens them all, and would ask for the next.
            Config::default().with_event_kinds(EventKindMask::CORE),
        )
        .map_err(|error| error.to_string())?;
        std::thread::Builder::new()
            .name("browse-watcher".to_owned())
            .spawn(move || {
                let arms = Notified {
                    watcher,
                    say,
                    is_limited: false,
                };
                run(Tree::new(arms, reach), &messages, pace, &mut *changed);
            })
            .map_err(|error| error.to_string())?;
        Ok(Self(sender))
    }

    /// Watches this from now on. What has changed `since` the reading that found it out is
    /// reported too. The answer hears when the watches are set; nobody needs to wait for it.
    pub fn aim(&self, watched: Watched, since: SystemTime) -> Receiver<()> {
        let (armed, is_armed) = channel();
        let _ = self.0.send(Message::Aim(Box::new(watched), since, armed));
        is_armed
    }
}

impl Drop for RepositoryWatcher {
    fn drop(&mut self) {
        let _ = self.0.send(Message::Stop);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant, SystemTime};

    use notify::event::Flag;
    use notify::{Event, EventKind};

    use super::super::relevance::under;
    use super::super::tree::tests::ArmsFake;
    use super::super::tree::{Reach, Tree};
    use super::{Message, RepositoryWatcher, WatchOptions, run};
    use crate::modules::live::domain::burst::Pace;
    use crate::modules::live::domain::watched::{Named, Watched};

    const PACE: Pace = Pace {
        quiet: Duration::from_millis(20),
        longest: Duration::from_millis(200),
    };

    struct Watching {
        _dir: tempfile::TempDir,
        root: String,
        watcher: RepositoryWatcher,
        reach: Reach,
        /// Each report, and when it was made.
        changes: Receiver<(Instant, Vec<String>)>,
    }

    fn write(path: &str, text: &str) {
        fs::create_dir_all(Path::new(path).parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn watched(root: &str) -> Watched {
        let at = |path: &str| format!("{root}/{path}");
        Watched {
            top: root.to_owned(),
            roots: vec![at("src")],
            extensions: vec![".ts".to_owned()],
            named: vec![Named::Is("package.json".to_owned())],
            folders: vec![at(".ledgers")],
            files: ["architecture.yaml", "parts/one.yaml", "state/base.json"]
                .map(at)
                .into(),
            ..Watched::default()
        }
    }

    fn watching(reach: Reach) -> Watching {
        let dir = tempfile::tempdir().unwrap();
        // By the name it was made under: on macOS that is a link, `/var` to `/private/var`.
        let root = dir.path().to_string_lossy().into_owned();
        for file in [
            "src/a/x.ts",
            "src/node_modules/m/x.ts",
            ".ledgers/c/o.json",
            "architecture.yaml",
            "parts/one.yaml",
            "state/base.json",
        ] {
            write(&format!("{root}/{file}"), "0");
        }
        let (sender, changes) = channel();
        let watcher = RepositoryWatcher::start(WatchOptions {
            reach,
            pace: PACE,
            changed: Box::new(move |files| {
                let _ = sender.send((Instant::now(), files));
            }),
            say: Box::new(|said| panic!("{said}")),
        })
        .unwrap();
        let since = SystemTime::now() + Duration::from_hours(1);
        watcher.aim(watched(&root), since).recv().unwrap();
        let watching = Watching {
            _dir: dir,
            root,
            watcher,
            reach,
            changes,
        };
        // Made before the watch began, and heard of late.
        watching.quiet();
        watching
    }

    /// Both ways of watching, side by side: this system's own, and a folder at a time.
    fn each_way(test: impl Fn(&Watching) + Sync) {
        std::thread::scope(|scope| {
            for reach in [Reach::Whole, Reach::Folder] {
                if reach == Reach::Folder || Reach::of_this_system() == reach {
                    let test = &test;
                    std::thread::Builder::new()
                        .name(format!("{reach:?}"))
                        .spawn_scoped(scope, move || test(&watching(reach)))
                        .unwrap();
                }
            }
        });
    }

    impl Watching {
        fn at(&self, path: &str) -> String {
            format!("{}/{path}", self.root)
        }

        /// Until nothing has been reported for a while.
        fn quiet(&self) {
            while self
                .changes
                .recv_timeout(Duration::from_millis(400))
                .is_ok()
            {}
        }

        /// Until a report names this path.
        fn hears(&self, path: &str) {
            self.hears_one(path, |_, files| files.contains(&self.at(path)));
        }

        /// The same, of a file edited then. What has to hold is that a collection reads the last
        /// state, so the report is one made after the edit. By this system's own way it names the
        /// file. macOS made to watch a folder at a time may say that a folder is new once it was
        /// heard to be, and lets go of what came before it is watched again: then the report of
        /// that folder, made after that, stands for what is in it.
        fn hears_edit(&self, path: &str, edited: Instant) {
            let (is_own, at) = (self.reach == Reach::of_this_system(), self.at(path));
            self.hears_one(path, |made, files| {
                made >= edited
                    && files
                        .iter()
                        .any(|one| under(one, &at).is_some_and(|rest| rest.is_empty() || !is_own))
            });
        }

        fn hears_one(&self, path: &str, is_it: impl Fn(Instant, &[String]) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut heard = Vec::new();
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let Ok((made, files)) = self.changes.recv_timeout(left) else {
                    panic!("{path} was not reported, only {heard:?}");
                };
                if is_it(made, &files) {
                    return self.quiet();
                }
                heard.push(files);
            }
        }

        /// Edited where it is, and then replaced by another file under its name, as editors save.
        fn hears_edits_of(&self, path: &str) {
            for text in ["1", "22"] {
                let edited = Instant::now();
                fs::write(self.at(path), text).unwrap();
                self.hears_edit(path, edited);
                let beside = self.at("replacement");
                fs::write(&beside, format!("{text}+")).unwrap();
                let replaced = Instant::now();
                fs::rename(&beside, self.at(path)).unwrap();
                self.hears_edit(path, replaced);
            }
        }
    }

    #[test]
    fn it_reports_every_kind_of_file_edited_or_replaced() {
        each_way(|watching| {
            for file in [
                "src/a/x.ts",
                "architecture.yaml",
                "parts/one.yaml",
                ".ledgers/c/o.json",
                "state/base.json",
            ] {
                watching.hears_edits_of(file);
            }
        });
    }

    #[test]
    fn it_reports_nothing_else() {
        each_way(|watching| {
            write(&watching.at("src/node_modules/m/x.ts"), "1");
            write(&watching.at("src/node_modules/new/x.ts"), "1");
            write(&watching.at("src/a/notes.md"), "1");
            write(&watching.at("target/debug/x.ts"), "1");
            write(&watching.at("state/other.json"), "1");
            // Reading is not a change.
            fs::read(watching.at("architecture.yaml")).unwrap();
            fs::read_dir(watching.at("src/a")).unwrap().count();
            fs::write(watching.at("src/a/x.ts"), "1").unwrap();
            let mut heard = Vec::new();
            while let Ok((_, files)) = watching.changes.recv_timeout(Duration::from_millis(600)) {
                heard.extend(files);
            }
            heard.dedup();
            assert_eq!(heard, [watching.at("src/a/x.ts")]);
        });
    }

    #[test]
    fn a_folder_made_later_is_watched_and_so_is_one_made_again() {
        each_way(|watching| {
            write(&watching.at("src/b/c/new.ts"), "0");
            watching.hears("src/b");
            watching.hears_edits_of("src/b/c/new.ts");
            for folder in ["src/a", ".ledgers", "state", "src"] {
                let file = match folder {
                    ".ledgers" => ".ledgers/c/o.json",
                    "state" => "state/base.json",
                    _ => "src/a/x.ts",
                };
                // In one step, as a checkout does.
                fs::remove_dir_all(watching.at(folder)).unwrap();
                write(&watching.at(file), "again");
                watching.hears(folder);
                watching.hears_edits_of(file);
            }
        });
    }

    /// The case Node's watcher drops about one time in three on macOS under load. An edit made
    /// before the folder is watched again is the folder's report to cover.
    #[test]
    fn a_folder_made_again_over_and_over_is_never_lost() {
        each_way(|watching| {
            let is_reported_after = |edited: Instant, round: u64| {
                let deadline = Instant::now() + Duration::from_secs(20);
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    match watching.changes.recv_timeout(left) {
                        Ok((made, _)) if made >= edited => return,
                        Ok(_) => {}
                        Err(error) => panic!("round {round}, after its edit: {error}"),
                    }
                }
            };
            for round in 0..40 {
                fs::remove_dir_all(watching.at("src/a")).unwrap();
                write(&watching.at("src/a/x.ts"), &format!("made {round}"));
                // At once, as it is reported, and after that.
                std::thread::sleep(Duration::from_millis(round % 10 * 7));
                let edited = Instant::now();
                fs::write(watching.at("src/a/x.ts"), format!("edited {round}")).unwrap();
                is_reported_after(edited, round);
                // That may have been the folder's report. Now it is watched, or it is not.
                if round % 5 == 0 {
                    watching.quiet();
                    let edited = Instant::now();
                    fs::write(watching.at("src/a/x.ts"), format!("again {round}")).unwrap();
                    watching.hears_edit("src/a/x.ts", edited);
                }
            }
            watching.quiet();
            watching.hears_edits_of("src/a/x.ts");
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_change_of_permissions_alone_is_reported() {
        use std::os::unix::fs::PermissionsExt;
        each_way(|watching| {
            for file in [".ledgers/c/o.json", "state/base.json", "src/a/x.ts"] {
                for mode in [0o200, 0o644] {
                    let (mode, set) = (fs::Permissions::from_mode(mode), Instant::now());
                    fs::set_permissions(watching.at(file), mode).unwrap();
                    watching.hears_edit(file, set);
                }
            }
        });
    }

    #[test]
    fn a_folder_moved_away_is_reported_and_no_longer_watched() {
        each_way(|watching| {
            fs::rename(watching.at("src/a"), watching.at("gone")).unwrap();
            watching.hears("src/a");
            fs::write(watching.at("gone/x.ts"), "1").unwrap();
            let heard = watching.changes.recv_timeout(Duration::from_millis(600));
            assert!(heard.is_err(), "{heard:?}");
        });
    }

    #[test]
    fn what_was_not_there_is_waited_for() {
        each_way(|watching| {
            let mut more = watched(&watching.root);
            more.files.insert(watching.at("late/deep/base.json"));
            more.folders.push(watching.at("later/ledgers"));
            let since = SystemTime::now() + Duration::from_hours(1);
            watching.watcher.aim(more, since).recv().unwrap();
            write(&watching.at("late/deep/base.json"), "0");
            watching.hears("late");
            watching.hears_edits_of("late/deep/base.json");
            write(&watching.at("later/ledgers/c/o.json"), "0");
            watching.hears("later");
            watching.hears_edits_of("later/ledgers/c/o.json");
        });
    }

    #[test]
    fn what_changed_since_it_was_read_is_reported_once_it_is_watched() {
        each_way(|watching| {
            write(&watching.at("other/late.json"), "0");
            write(&watching.at("more/y.ts"), "0");
            let mut more = watched(&watching.root);
            more.files.insert(watching.at("other/late.json"));
            more.roots.push(watching.at("more"));
            let since = SystemTime::now() - Duration::from_hours(1);
            watching.watcher.aim(more, since).recv().unwrap();
            let (_, files) = watching
                .changes
                .recv_timeout(Duration::from_secs(20))
                .unwrap();
            assert!(files.contains(&watching.at("other/late.json")), "{files:?}");
            assert!(files.contains(&watching.at("more/y.ts")), "{files:?}");
            // What was watched already is an event's to report.
            assert!(!files.contains(&watching.at("src/a/x.ts")), "{files:?}");
        });
    }

    #[test]
    fn events_that_were_lost_are_made_up_for() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let root = root.to_string_lossy().into_owned();
        write(&format!("{root}/src/a/x.ts"), "0");
        let arms = ArmsFake::default();
        let armed = Arc::clone(&arms.0);
        let (sender, messages) = channel();
        let (reported, changes) = channel();
        std::thread::spawn(move || {
            let tree = Tree::new(arms, Reach::Folder);
            run(tree, &messages, PACE, &mut |files| {
                let _ = reported.send(files);
            });
        });
        let (done, is_aimed) = channel();
        let since = SystemTime::now() + Duration::from_hours(1);
        let aim = Message::Aim(Box::new(watched(&root)), since, done);
        sender.send(aim).unwrap();
        is_aimed.recv().unwrap();
        // Nothing says so but that something was lost, as when the queue overflows.
        write(&format!("{root}/src/b/c/y.ts"), "0");
        fs::remove_dir_all(format!("{root}/src/a")).unwrap();
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        sender.send(Message::Happened(Ok(lost))).unwrap();
        let files = changes.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(files.is_empty(), "{files:?}");
        let armed = armed.lock().unwrap();
        assert!(armed.contains(&format!("{root}/src/b/c")), "{armed:?}");
        assert!(!armed.contains(&format!("{root}/src/a")), "{armed:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_as_the_walk_follows_it() {
        use std::os::unix::fs::symlink;

        each_way(|watching| {
            let away = tempfile::tempdir().unwrap();
            let away_at = |path: &str| away.path().join(path).to_string_lossy().into_owned();
            write(&away_at("lib/deep/y.ts"), "0");
            write(&away_at("one/z.ts"), "0");
            symlink(away_at("lib"), watching.at("src/lib")).unwrap();
            watching.hears("src/lib");
            symlink(away_at("one/z.ts"), watching.at("src/a/z.ts")).unwrap();
            watching.hears("src/a/z.ts");
            // Back to where it is: followed, it would never end.
            symlink(watching.at("src"), watching.at("src/a/loop")).unwrap();
            watching.quiet();

            for text in ["1", "22"] {
                fs::write(away_at("lib/deep/y.ts"), text).unwrap();
                watching.hears("src/lib/deep/y.ts");
                fs::write(away_at("one/z.ts"), text).unwrap();
                watching.hears("src/a/z.ts");
            }
            watching.hears_edits_of("src/a/x.ts");
        });
    }
    /// What is reported when more is watched only after `then`, which happened as it was read.
    fn found_late(watching: &Watching, add: impl Fn(&mut Watched), then: impl Fn()) -> Vec<String> {
        let since = SystemTime::now();
        std::thread::sleep(Duration::from_millis(30));
        then();
        let mut more = watched(&watching.root);
        add(&mut more);
        watching.watcher.aim(more, since).recv().unwrap();
        let heard = watching.changes.recv_timeout(Duration::from_secs(5));
        watching.quiet();
        heard.map_or_default(|(_, files)| files)
    }

    #[cfg(unix)]
    #[test]
    fn what_was_removed_or_put_back_older_while_it_was_read_is_reported() {
        each_way(|watching| {
            for file in ["o/gone.json", "o/older.json", "o/same.json", "old"] {
                write(&watching.at(file), "0");
            }
            let hour = SystemTime::now() - Duration::from_hours(1);
            let old = fs::File::options().write(true).open(watching.at("old"));
            old.unwrap().set_modified(hour).unwrap();
            std::thread::sleep(Duration::from_millis(30));
            let heard = found_late(
                watching,
                |more| {
                    for file in ["o/gone.json", "o/older.json", "o/same.json"] {
                        more.files.insert(watching.at(file));
                    }
                },
                || {
                    fs::remove_file(watching.at("o/gone.json")).unwrap();
                    fs::rename(watching.at("old"), watching.at("o/older.json")).unwrap();
                },
            );
            assert!(heard.contains(&watching.at("o/gone.json")), "{heard:?}");
            assert!(heard.contains(&watching.at("o/older.json")), "{heard:?}");
            assert!(!heard.contains(&watching.at("o/same.json")), "{heard:?}");
        });
    }

    #[test]
    fn a_name_that_comes_or_goes_in_a_folder_that_was_listed_is_reported() {
        each_way(|watching| {
            write(&watching.at("members/a/x"), "0");
            let mut more = watched(&watching.root);
            more.listed.insert(watching.at("members"));
            let since = SystemTime::now() + Duration::from_hours(1);
            watching.watcher.aim(more, since).recv().unwrap();
            watching.quiet();
            let made = Instant::now();
            write(&watching.at("members/b/x"), "0");
            watching.hears_edit("members/b", made);
            let removed = Instant::now();
            fs::remove_dir_all(watching.at("members/a")).unwrap();
            watching.hears_edit("members/a", removed);
            let made = Instant::now();
            write(&watching.at("members/one"), "0");
            watching.hears_edit("members/one", made);
        });
    }

    #[test]
    fn a_file_that_was_looked_for_is_reported_as_it_comes_and_goes() {
        each_way(|watching| {
            let mut more = watched(&watching.root);
            for file in ["src/a/data.json", "lib/data.json"] {
                more.sought.insert(watching.at(file));
            }
            let since = SystemTime::now() + Duration::from_hours(1);
            watching.watcher.aim(more, since).recv().unwrap();
            watching.quiet();
            for file in ["src/a/data.json", "lib/data.json"] {
                let made = Instant::now();
                write(&watching.at(file), "0");
                // Its folder, where that is made with it.
                let named = file.strip_suffix("/data.json").filter(|one| *one == "lib");
                watching.hears_edit(named.unwrap_or(file), made);
                let removed = Instant::now();
                fs::remove_file(watching.at(file)).unwrap();
                watching.hears_edit(file, removed);
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_nothing_is_reported_where_the_walk_goes() {
        use std::os::unix::fs::symlink;
        each_way(|watching| {
            let made = Instant::now();
            symlink("nowhere", watching.at("src/a/lost")).unwrap();
            watching.hears_edit("src/a/lost", made);
            symlink("nowhere", watching.at("src/node_modules/lost")).unwrap();
            symlink("nowhere", watching.at("lost")).unwrap();
            let heard = watching.changes.recv_timeout(Duration::from_millis(600));
            assert!(heard.is_err(), "{heard:?}");
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_closed_and_opened_again_is_watched_to_its_depth() {
        use std::os::unix::fs::PermissionsExt;
        each_way(|watching| {
            write(&watching.at("src/shut/deep/y.ts"), "0");
            watching.hears("src/shut");
            for mode in [0o000, 0o755] {
                let mode = fs::Permissions::from_mode(mode);
                fs::set_permissions(watching.at("src/shut"), mode).unwrap();
                watching.hears("src/shut");
            }
            watching.hears_edits_of("src/shut/deep/y.ts");
        });
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_a_link_leads_to_may_be_made_again() {
        use std::os::unix::fs::symlink;
        each_way(|watching| {
            let away = tempfile::tempdir().unwrap();
            let away_at = |path: &str| away.path().join(path).to_string_lossy().into_owned();
            for (link, folder) in [
                ("architecture.yaml", watching.at("config")),
                ("state/base.json", away_at("config")),
            ] {
                let target = format!("{folder}/target");
                write(&target, "0");
                // By another link, which may change too.
                let between = format!("{folder}-between");
                symlink(&target, &between).unwrap();
                fs::remove_file(watching.at(link)).unwrap();
                symlink(&between, watching.at(link)).unwrap();
                watching.hears(link);
                for round in 0..3 {
                    fs::write(&target, format!("edited {round}")).unwrap();
                    watching.hears(link);
                    fs::remove_dir_all(&folder).unwrap();
                    watching.hears(link);
                    write(&target, "again");
                    watching.hears(link);
                }
                fs::remove_dir_all(&folder).unwrap();
                write(&target, "in one step");
                watching.hears(link);
                fs::write(&target, "edited").unwrap();
                watching.hears(link);
                write(&format!("{folder}/other"), "0");
                fs::remove_file(&between).unwrap();
                symlink(format!("{folder}/other"), &between).unwrap();
                watching.hears(link);
                fs::write(format!("{folder}/other"), "edited").unwrap();
                watching.hears(link);
            }
        });
    }
}
