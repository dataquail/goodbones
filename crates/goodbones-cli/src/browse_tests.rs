//! `browse` over a repository on disk: the real server, watcher and collection, and a page of one
//! file. A client asks over a socket, as the page does.

use std::cell::RefCell;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use goodbones_browse::testing::PageFake;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::author_fake::AuthorFake;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::git_live::GitLive;
use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::kernel::clock::iso_instant;
use goodbones_core::kernel::ordering::Collation;
use goodbones_js::Quarantine;
use serde_json::{Value, json};

use crate::browse_live::watched_by;
use crate::composition::{ReadSoFar, clock_now, load_policy_to_watch};
use crate::host::Host;
use crate::infrastructure::{FileWriterLive, TerminalFake, WorkspaceLive};
use crate::ports::{Opener, Terminal};
use crate::run::run;
use crate::tests::write;

/// What a run said, as the process would have.
pub(crate) struct Said {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

fn hosting<R>(
    root: &Path,
    collation: &Collation,
    now: Option<&str>,
    terminal: &dyn Terminal,
    opener: &dyn Opener,
    then: impl FnOnce(&Host<'_>) -> R,
) -> R {
    let repo_root = root.to_string_lossy().into_owned();
    let file_system = FileSystemLive::new(&repo_root);
    let packs = crate::composition::packs(&file_system);
    let languages = packs.languages();
    let cargo = packs.cargo_workspace();
    let workspace = WorkspaceLive::new(repo_root.clone(), collation);
    let git = GitLive::new(&repo_root);
    then(&Host {
        repo_root,
        languages: &languages,
        file_system: &file_system,
        workspace: &workspace,
        cargo: &cargo,
        writer: &FileWriterLive,
        terminal,
        author: &AuthorFake(None),
        git: &git,
        collation,
        page: &PageFake::of(&[("index.html", "<title>t</title>")]),
        opener,
        config: None,
        now: now.map(str::to_owned),
        clock: clock_now(),
    })
}

pub(crate) fn run_in(root: &Path, argv: &[&str], collation: &Collation, now: Option<&str>) -> Said {
    let terminal = TerminalFake::default();
    let argv: Vec<String> = argv.iter().map(|one| (*one).to_owned()).collect();
    let done = hosting(
        root,
        collation,
        now,
        &terminal,
        &Tells(channel().0),
        |host| run(host, &argv),
    );
    let mut stderr: Vec<String> = terminal.stderr.take();
    // As `main` ends one that failed.
    stderr.extend(done.as_ref().err().map(|one| format!("\n{}", one.message)));
    Said {
        code: done.err().map_or(0, |one| one.code),
        stdout: terminal.stdout.take(),
        stderr: stderr.iter().map(|one| format!("{one}\n")).collect(),
    }
}

/// A terminal and a browser that pass on what they are told.
struct Tells(Sender<String>);

impl Terminal for Tells {
    fn out(&self, text: &str) {
        let _ = self.0.send(text.to_owned());
    }

    fn err(&self, line: &str) {
        let _ = self.0.send(line.to_owned());
    }

    fn ask(&self, _: &str) -> Option<bool> {
        None
    }

    fn interactive(&self) -> bool {
        false
    }
}

impl Opener for Tells {
    fn open(&self, url: &str) {
        let _ = self.0.send(format!("opened {url}"));
    }
}

const LONG: Duration = Duration::from_secs(60);

/// How long an edit is waited for before it is made again. macOS sends nothing for some of them,
/// and does not say so, while many files are made elsewhere, as by a build: it was seen of
/// `FSEvents` alone, for seconds on end. One that is not watched for is not heard however often
/// it is made. Linux says when it lost count, so there one edit has to do.
const AGAIN: Duration = if cfg!(target_os = "macos") {
    Duration::from_secs(3)
} else {
    LONG
};

/// The last edit, as it is made: told whether it was made before.
#[derive(Default)]
struct Edit {
    /// When it was first begun, in epoch milliseconds.
    began: f64,
    make: Option<Box<dyn Fn(bool)>>,
}

struct Serving {
    dir: tempfile::TempDir,
    told: Receiver<String>,
    at: String,
    edited: Rc<RefCell<Edit>>,
}

fn manifest(added: &Value) -> String {
    let mut manifest = json!({
        "resolve": {
            "scopes": [{ "files": "^src/", "language": "typescript", "options": { "tsconfig": "tsconfig.json" } }],
            "unresolved": "off",
        },
        "tree": { "src/": { "include": "rules/src.yaml" } },
        "campaigns": {
            "c": {
                "why": "w",
                "how": "h",
                "scope": ["src/**"],
                "objectives": {
                    "old": {
                        "holdout": "file",
                        "match": { "path": { "file": "^src/old" } },
                        "probes": { "fires": [{ "path": "src/old.ts" }], "ignores": [{ "path": "src/new.ts" }] },
                    },
                },
            },
        },
    });
    for (key, value) in added.as_object().unwrap() {
        manifest[key] = value.clone();
    }
    manifest.to_string()
}

fn ledger(initial: u32) -> String {
    let at = "2026-12-01T00:00:00.000Z";
    json!({
        "version": 2, "campaign": "c", "objective": "old", "created": at,
        "sectors": { "scope": {
            "entered": at, "initial": initial, "cleared": 0, "closed": 0, "lastCleared": at,
            "holdouts": ["src/old.ts"],
        } },
        "concessions": [],
    })
    .to_string()
}

const RULES: &str = "layout: open\nchildren: {}\n";

fn repository(manifest: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (file, text) in [
        ("tsconfig.json", "{}"),
        ("src/old.ts", "export const old = 1;\n"),
        ("rules/src.yaml", RULES),
        ("architecture.json", manifest),
    ] {
        write(dir.path(), file, text);
    }
    dir
}

/// A feed, past its `hello`.
struct Feed {
    stream: BufReader<TcpStream>,
    /// What was read of the next event.
    said: String,
    edited: Rc<RefCell<Edit>>,
}

/// Whether a change to one is a change to the other: a folder's report stands for what is in it.
fn is_of(one: &str, other: &str) -> bool {
    let (one, other) = (Path::new(one), Path::new(other));
    one.starts_with(other) || other.starts_with(one)
}

/// Whether a change stands for this file: one of no file stands for any, for the system lost
/// count, and so does one of a folder the repository is in, the only ones not named from it here.
fn tells_of(change: &Value, file: &str) -> bool {
    let files = change["files"].as_array().unwrap();
    files.is_empty()
        || files
            .iter()
            .filter_map(Value::as_str)
            .any(|one| Path::new(one).is_absolute() || is_of(one, file))
}

impl Feed {
    fn event(&mut self) -> String {
        self.event_by(Instant::now() + LONG).unwrap()
    }

    /// The next event, or a line that says the feed is there. None when neither came by then.
    fn event_by(&mut self, deadline: Instant) -> Option<String> {
        while !self.said.ends_with("\n\n") {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            self.stream.get_ref().set_read_timeout(Some(left)).unwrap();
            match self.stream.read_line(&mut self.said) {
                Ok(read) => assert!(read > 0, "closed: {}", self.said),
                Err(error) => assert!(
                    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
                    "{error}"
                ),
            }
        }
        Some(std::mem::take(&mut self.said))
    }

    /// All that is said for as long.
    fn within(&mut self, long: Duration) -> String {
        let deadline = Instant::now() + long;
        std::iter::from_fn(|| self.event_by(deadline)).collect()
    }

    /// Until a change made since the last edit began tells of this file.
    fn hears(&mut self, file: &str) {
        let deadline = Instant::now() + LONG;
        let mut again = Instant::now() + AGAIN;
        let began = iso_instant(self.edited.borrow().began);
        let mut heard = String::new();
        while Instant::now() < deadline {
            let Some(said) = self.event_by(again.min(deadline)) else {
                if Instant::now() < deadline {
                    heard.push_str("(made again)\n");
                    let edit = self.edited.borrow();
                    edit.make.as_ref().expect("an edit was made")(true);
                    again = Instant::now() + AGAIN;
                }
                continue;
            };
            let change = said.split_once("data: ").map(|(_, data)| data);
            let change = change.map(|data| serde_json::from_str::<Value>(data).unwrap());
            if change.is_some_and(|one| {
                one["at"].as_str().is_some_and(|at| *at >= *began) && tells_of(&one, file)
            }) {
                return;
            }
            heard.push_str(&said);
        }
        panic!("no \"{file}\" in {heard}");
    }
}

impl Serving {
    fn over(dir: tempfile::TempDir, flags: &[&str]) -> Self {
        Self::rooted(dir, "src", flags)
    }

    fn rooted(dir: tempfile::TempDir, within: &str, flags: &[&str]) -> Self {
        let root = dir.path().canonicalize().unwrap();
        let (tell, told) = channel();
        let mut argv = vec![
            "browse".to_owned(),
            within.to_owned(),
            "--port=0".to_owned(),
        ];
        argv.extend(flags.iter().map(|one| (*one).to_owned()));
        std::thread::spawn(move || {
            let tells = Tells(tell);
            let collation = Collation::root();
            let failed = hosting(&root, &collation, None, &tells, &tells, |host| {
                run(host, &argv)
            });
            tells.err(&format!("ended: {failed:?}"));
        });
        let said = told.recv_timeout(LONG).unwrap();
        let at = said.strip_prefix("browse: http://").unwrap();
        let at = at.split('/').next().unwrap().to_owned();
        let ending = format!(" ({within}); watching for changes.\n");
        assert!(said.ends_with(&ending), "{said}");
        Self {
            dir,
            told,
            at,
            edited: Rc::default(),
        }
    }

    /// Makes an edit: what is heard from now on is of it.
    fn edits(&self, make: impl Fn(bool) + 'static) {
        self.edited.borrow_mut().began = clock_now();
        make(false);
        self.edited.borrow_mut().make = Some(Box::new(make));
    }

    fn write(&self, file: &str, text: &str) {
        let (root, file, text) = (self.dir.path().to_owned(), file.to_owned(), text.to_owned());
        // What is new comes again only once it has gone, with the folders made for it.
        let made = Path::new(&file)
            .ancestors()
            .filter(|one| !one.as_os_str().is_empty() && !root.join(one).exists())
            .last()
            .map(|one| root.join(one));
        self.edits(move |is_again| {
            if let Some(made) = made.as_ref().filter(|_| is_again) {
                if made.is_dir() {
                    std::fs::remove_dir_all(made).unwrap();
                } else {
                    std::fs::remove_file(made).unwrap();
                }
            }
            write(&root, &file, &text);
        });
    }

    fn remove(&self, file: &str) {
        let at = self.dir.path().join(file);
        self.edits(move |is_again| {
            if is_again {
                std::fs::write(&at, "").unwrap();
            }
            std::fs::remove_file(&at).unwrap();
        });
    }

    fn ask(&self, target: &str, host: &str) -> TcpStream {
        let mut stream = TcpStream::connect(&self.at).unwrap();
        stream.set_read_timeout(Some(LONG)).unwrap();
        let request = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        stream
    }

    /// The status, and the body.
    fn get(&self, target: &str) -> (String, String) {
        let mut answer = String::new();
        self.ask(target, &self.at)
            .read_to_string(&mut answer)
            .unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap();
        (status.to_owned(), body.to_owned())
    }

    fn document(&self, name: &str) -> Value {
        let (status, body) = self.get(&format!("/__goodbones/{name}.json"));
        assert_eq!(status, "200", "{body}");
        serde_json::from_str(&body).unwrap()
    }

    fn refusal(&self) -> String {
        let (status, body) = self.get("/__goodbones/atlas.json");
        assert_eq!(status, "500", "{body}");
        let body: Value = serde_json::from_str(&body).unwrap();
        body["error"].as_str().unwrap().to_owned()
    }

    fn feed(&self) -> Feed {
        let mut feed = Feed {
            stream: BufReader::new(self.ask("/__goodbones/events", &self.at)),
            said: String::new(),
            edited: Rc::clone(&self.edited),
        };
        while !feed.event().contains("event: hello") {}
        feed
    }
}

/// The acceptance of #277: each of what the page is drawn from redraws it.
#[test]
fn an_edit_to_anything_it_is_drawn_from_redraws_an_open_page() {
    let dir = repository(&manifest(&json!({ "baseline": "state/baseline.json" })));
    write(dir.path(), "state/baseline.json", "[]");
    write(dir.path(), ".architecture-campaigns/c/old.json", &ledger(1));
    let serving = Serving::over(dir, &["--no-nudge"]);
    assert_eq!(serving.document("status")["live"], json!(true));
    let mut feed = serving.feed();

    serving.write("src/new.ts", "import \"./old.js\";\n");
    feed.hears("src/new.ts");
    let atlas = serving.document("atlas");
    assert!(
        atlas["edges"][0]["from"].to_string().contains("src/new.ts"),
        "{atlas}"
    );

    serving.write(
        "architecture.json",
        &manifest(&json!({ "aliases": { "@s": "src" }, "baseline": "state/baseline.json" })),
    );
    feed.hears("architecture.json");
    assert!(serving.document("atlas").to_string().contains("@s"));

    serving.write(
        "rules/src.yaml",
        &format!("message: \"Said here.\"\n{RULES}"),
    );
    feed.hears("rules/src.yaml");
    assert!(serving.document("atlas").to_string().contains("Said here."));

    serving.write(".architecture-campaigns/c/old.json", &ledger(7));
    feed.hears(".architecture-campaigns/c/old.json");
    assert!(
        serving
            .document("campaigns")
            .to_string()
            .contains("\"initial\":7")
    );

    serving.write("state/baseline.json", "{");
    feed.hears("state/baseline.json");
    serving.document("atlas");
    let said = serving.told.recv_timeout(LONG).unwrap();
    assert!(
        said.starts_with("warning: ") && said.contains("state/baseline.json"),
        "{said}"
    );

    serving.write("tsconfig.json", "{ }");
    feed.hears("tsconfig.json");
}

/// What git leaves out of the walk is said in files the walk reads past the port, one of them
/// above the roots.
#[test]
fn a_gitignore_that_moves_the_walk_redraws() {
    let dir = repository(&manifest(&json!({})));
    write(dir.path(), "src/built.js", "");
    write(dir.path(), "src/.gitignore", "");
    let serving = Serving::over(dir, &["--no-nudge"]);
    let is_drawn = || {
        let atlas = serving.document("atlas").to_string();
        atlas.contains("built.js")
    };
    assert!(is_drawn());
    let mut feed = serving.feed();
    for (file, text, expected) in [
        (".gitignore", "*.js\n", false),
        ("src/.gitignore", "!built.js\n", true),
        ("src/.gitignore", "built.js\n", false),
    ] {
        serving.write(file, text);
        feed.hears(file);
        assert_eq!(is_drawn(), expected, "{file}: {text}");
    }
}

#[test]
fn a_broken_manifest_is_answered_500_and_its_repair_redraws() {
    let serving = Serving::over(repository("{"), &[]);
    assert!(serving.refusal().contains("architecture.json"));
    assert_eq!(serving.get("/").1, "<title>t</title>");
    let mut feed = serving.feed();
    serving.write("architecture.json", &manifest(&json!({ "ledger": "kept" })));
    feed.hears("architecture.json");
    serving.document("atlas");
    // What the repaired manifest names is watched from here on, though it is not there yet.
    serving.write("kept/c/old.json", &ledger(2));
    feed.hears("kept");
    serving.write("kept/c/old.json", &ledger(3));
    feed.hears("kept/c/old.json");
    assert!(
        serving
            .document("campaigns")
            .to_string()
            .contains("\"initial\":3")
    );

    // An included file, which only the refused read can name.
    serving.write("rules/src.yaml", "layout: [\n");
    feed.hears("rules/src.yaml");
    assert!(serving.refusal().contains("rules/src.yaml"));
    serving.write("rules/src.yaml", RULES);
    feed.hears("rules/src.yaml");
    serving.document("atlas");
}

#[test]
fn it_answers_to_its_own_name_and_never_outside_the_page() {
    let serving = Serving::over(repository(&manifest(&json!({}))), &["--open"]);
    let opened = serving.told.recv_timeout(LONG).unwrap();
    assert_eq!(opened, format!("opened http://{}/", serving.at));
    for target in [
        "/../architecture.json",
        "/%2e%2e/architecture.json",
        "/architecture.json",
    ] {
        assert_eq!(serving.get(target).0, "404", "{target}");
    }
    let mut answer = String::new();
    let mut stream = serving.ask("/__goodbones/atlas.json", "evil.example");
    stream.read_to_string(&mut answer).unwrap();
    assert!(
        answer.starts_with("HTTP/1.1 4") && !answer.contains("src/old.ts"),
        "{answer}"
    );
}

/// What only the engine knows it asked for: a sibling a rule owes, the config another extends,
/// a report, and the manifests of crates outside the roots.
#[test]
fn what_a_collection_asked_for_redraws_wherever_it_is() {
    let tree = json!({ "src/": {
        "layout": "open", "children": {
            "*.ts": { "message": "Owed.", "requires": ["{base}.md"] },
        },
    } });
    let reported = json!({ "c": {
        "why": "w", "how": "h", "scope": ["src/**"],
        "objectives": { "typed": {
            "holdout": "file",
            "match": { "report": { "file": "reports/tsc.txt", "format": "tsc" } },
            "probes": { "fires": [{ "path": "src/a.ts", "report": [{ "line": 1, "code": "TS1", "message": "m" }] }] },
        } },
    } });
    let dir = repository(&manifest(&json!({ "tree": tree, "campaigns": reported })));
    let extends = |to: &str| format!("{{ \"extends\": \"{to}\" }}");
    write(dir.path(), "tsconfig.json", &extends("./config/base.json"));
    write(dir.path(), "config/base.json", "{}");
    write(dir.path(), "src/new.ts", "import \"@s/old.js\";\n");
    write(dir.path(), "reports/tsc.txt", "");
    let serving = Serving::over(dir, &["--no-nudge"]);
    let atlas = || serving.document("atlas").to_string();
    assert!(atlas().contains("Owed."));
    let mut feed = serving.feed();

    for file in ["src/old.md", "src/new.md"] {
        serving.write(file, "");
        feed.hears(file);
    }
    assert_eq!(serving.document("atlas")["edges"], json!([]));
    serving.remove("src/old.md");
    feed.hears("src/old.md");

    let paths = json!({ "compilerOptions": { "paths": { "@s/*": ["../src/*"] } } });
    serving.write("config/base.json", &paths.to_string());
    feed.hears("config/base.json");
    let edges = serving.document("atlas")["edges"].to_string();
    assert!(edges.contains("src/old.ts"), "{edges}");

    let campaigns = || serving.document("campaigns")["campaigns"].clone();
    let earlier = campaigns();
    serving.write(
        "reports/tsc.txt",
        "src/old.ts(1,1): error TS2304: Cannot find name 'x'.\n",
    );
    feed.hears("reports/tsc.txt");
    assert!(earlier.is_array());
    assert_ne!(campaigns(), earlier);
}

/// The text of a file that no pack walks, which a rule reads.
#[test]
fn a_required_file_that_changes_redraws() {
    let tree = json!({ "src/": {
        "layout": "open",
        "requires": [{
            "message": "Owed.", "files": "old.ts", "paths": ["{dir}/old.md"], "content": { "regex": "^because" },
        }],
    } });
    let dir = repository(&manifest(&json!({ "tree": tree })));
    write(dir.path(), "src/old.md", "because\n");
    let serving = Serving::over(dir, &["--no-nudge"]);
    let owed = || {
        let atlas = serving.document("atlas");
        let files = atlas["files"].as_array().unwrap();
        let old = files.iter().find(|one| one["path"] == "src/old.ts");
        old.unwrap()["requires"][0].clone()
    };
    assert_eq!(owed()["holds"], true);
    let mut feed = serving.feed();
    serving.write("src/old.md", "no\n");
    feed.hears("src/old.md");
    assert_eq!(
        (&owed()["present"], &owed()["holds"]),
        (&json!(true), &json!(false))
    );
}

/// The list is outside the roots: only a rule reads it.
#[test]
fn a_list_that_changes_redraws() {
    let tree = json!({ "src/": {
        "layout": "open",
        "members": [{
            "message": "Lost.", "files": "used.ts", "subject": "members",
            "listedIn": { "file": "lists/names.ts", "subject": "members" },
        }],
    } });
    let dir = repository(&manifest(&json!({
        "tree": tree,
        "resolve": {
            "scopes": [{ "files": "", "language": "typescript", "options": { "tsconfig": "tsconfig.json" } }],
            "unresolved": "off",
        },
    })));
    write(
        dir.path(),
        "src/used.ts",
        "export type A = { save(): void };\n",
    );
    write(
        dir.path(),
        "lists/names.ts",
        "export type B = { save(): void };\n",
    );
    let serving = Serving::over(dir, &["--no-nudge"]);
    let is_lost = || {
        serving
            .document("atlas")
            .to_string()
            .contains("does not list it")
    };
    assert!(!is_lost());
    let mut feed = serving.feed();
    serving.write("lists/names.ts", "export type B = { load(): void };\n");
    feed.hears("lists/names.ts");
    assert!(is_lost());
    serving.write("lists/names.ts", "export type B = {");
    feed.hears("lists/names.ts");
    let atlas = serving.document("atlas").to_string();
    assert!(atlas.contains("lists/names.ts does not parse, so it lists nothing"));
}

#[test]
fn a_crate_outside_the_roots_redraws() {
    let dir = tempfile::tempdir().unwrap();
    let member = |name: &str, rest: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n{rest}")
    };
    let rules = json!({
        "resolve": { "scopes": [{ "files": "^rust/", "language": "rust", "options": { "manifest": "rust/Cargo.toml" } }] },
        "cargo": { "manifest": "rust/Cargo.toml" },
        "tree": { "rust/crates/": {
            "layout": "open", "children": { "b/": {
                "layout": "open", "children": {},
                "cargo": { "message": "Alone.", "package": "b", "workspace": [], "external": [] },
            } },
        } },
    });
    for (file, text) in [
        ("architecture.json", rules.to_string()),
        (
            "rust/Cargo.toml",
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n".to_owned(),
        ),
        ("rust/crates/a/Cargo.toml", member("a", "")),
        ("rust/crates/a/src/lib.rs", String::new()),
        (
            "rust/crates/b/Cargo.toml",
            member("b", "[dependencies]\na = { path = \"../a\" }\n"),
        ),
        ("rust/crates/b/src/lib.rs", String::new()),
    ] {
        write(dir.path(), file, &text);
    }
    let serving = Serving::rooted(dir, "rust/crates/a", &["--no-nudge"]);
    let atlas = || serving.document("atlas").to_string();
    atlas();
    let mut feed = serving.feed();
    serving.write("rust/crates/b/Cargo.toml", &member("b", ""));
    feed.hears("rust/crates/b/Cargo.toml");
    atlas();
    serving.write("rust/crates/c/src/lib.rs", "");
    feed.hears("rust/crates/c");
    atlas();
    serving.write("rust/crates/c/Cargo.toml", &member("c", ""));
    feed.hears("rust/crates/c/Cargo.toml");
}

/// The targets of a package decide what an orphans rule says of its files, and its `Cargo.toml` may
/// lie above the roots.
#[test]
fn a_cargo_toml_that_names_another_target_redraws() {
    let dir = tempfile::tempdir().unwrap();
    let rules = json!({
        "resolve": { "scopes": [{ "files": "", "language": "rust" }] },
        "graph": { "orphans": [{ "name": "declared", "message": "m", "within": "a/**", "buildTargets": true }] },
        "tree": { "a/": { "layout": "open", "children": {} } },
    });
    let package = "[package]\nname = \"a\"\nedition = \"2024\"\n";
    for (file, text) in [
        ("architecture.json", rules.to_string().as_str()),
        ("Cargo.toml", "[workspace]\nmembers = [\"a\"]\n"),
        ("a/Cargo.toml", package),
        ("a/src/lib.rs", ""),
        ("a/src/x.rs", "fn main() {}\n"),
    ] {
        write(dir.path(), file, text);
    }
    let serving = Serving::rooted(dir, "a/src", &["--no-nudge"]);
    let is_reported = || {
        let atlas = serving.document("atlas").to_string();
        atlas.contains("graph|declared|a/src/x.rs|")
    };
    assert!(is_reported());
    let mut feed = serving.feed();
    let bin = "[[bin]]\nname = \"x\"\npath = \"src/x.rs\"\n";
    serving.write("a/Cargo.toml", &format!("{package}{bin}"));
    feed.hears("a/Cargo.toml");
    assert!(!is_reported());
}

/// A `mod` in the arguments of a macro is an edge once its file is there, and both are heard of.
#[test]
fn a_mod_in_a_macro_and_its_file_redraw() {
    let dir = tempfile::tempdir().unwrap();
    let rules = json!({
        "resolve": { "scopes": [{ "files": "", "language": "rust" }] },
        "tree": { "a/": { "layout": "open", "children": {} } },
    });
    for (file, text) in [
        ("architecture.json", rules.to_string().as_str()),
        ("Cargo.toml", "[workspace]\nmembers = [\"a\"]\n"),
        (
            "a/Cargo.toml",
            "[package]\nname = \"a\"\nedition = \"2024\"\n",
        ),
        ("a/src/lib.rs", "m! { mod x; }\n"),
    ] {
        write(dir.path(), file, text);
    }
    let serving = Serving::rooted(dir, "a", &["--no-nudge"]);
    let edges = || serving.document("atlas")["edges"].to_string();
    let mut feed = serving.feed();
    assert_eq!(edges(), "[]");
    serving.write("a/src/x.rs", "");
    feed.hears("a/src/x.rs");
    assert!(edges().contains("a/src/x.rs"), "{}", edges());
    serving.write("a/src/lib.rs", "m! { }\n");
    feed.hears("a/src/lib.rs");
    assert_eq!(edges(), "[]");
}

/// An import leads to a file of any extension, under a root or beside it, by a path or an alias.
#[test]
fn a_file_an_import_may_lead_to_redraws_as_it_comes_and_goes() {
    let dir = repository(&manifest(&json!({})));
    let paths = json!({ "compilerOptions": { "paths": { "@lib/*": ["./lib/*"] } } });
    write(dir.path(), "tsconfig.json", &paths.to_string());
    std::fs::create_dir(dir.path().join("lib")).unwrap();
    let files = [
        "src/data.json",
        "src/legacy.js",
        "src/x.css",
        "lib/beside.json",
    ];
    let imports = "import \"./data.json\";\nimport \"./legacy.js\";\nimport \"./x.css\";\nimport \"@lib/beside.json\";\n";
    write(dir.path(), "src/new.ts", imports);
    let serving = Serving::over(dir, &["--no-nudge"]);
    let edges = || serving.document("atlas")["edges"].to_string();
    assert_eq!(edges(), "[]");
    let mut feed = serving.feed();
    for file in files {
        serving.write(file, "");
        feed.hears(file);
        assert!(edges().contains(file), "{file}: {}", edges());
        serving.remove(file);
        feed.hears(file);
        assert_eq!(edges(), "[]", "{file}");
    }
}

/// A collection that fails runs its commands again each time, so what they write must not ask for
/// the next one. What the walk failed on must.
#[cfg(unix)]
#[test]
fn a_walk_that_failed_is_heard_to_be_mended_and_does_not_ask_for_itself() {
    let command = "sh -c 'echo x >> src/.cache; echo x >> runs'";
    let dir = repository(&manifest(&json!({ "campaigns": { "c": {
        "why": "w", "how": "h", "scope": ["src/**"],
        "objectives": { "typed": {
            "holdout": "file",
            "match": { "report": { "command": command, "format": "tsc" } },
            "probes": { "fires": [{ "path": "src/a.ts", "report": [{ "line": 1, "code": "TS1", "message": "m" }] }] },
        } },
    } } })));
    write(dir.path(), "src/.cache", "");
    write(dir.path(), "runs", "");
    let lost = dir.path().join("src/lost");
    let runs = dir.path().join("runs");
    let serving = Serving::over(dir, &["--no-nudge"]);
    serving.document("atlas");
    let mut feed = serving.feed();
    // It fails from here on, which is a change too.
    serving.edits(move |is_again| {
        if is_again {
            std::fs::remove_file(&lost).unwrap();
        }
        std::os::unix::fs::symlink("nowhere", &lost).unwrap();
    });
    feed.hears("src/lost");
    let before = std::fs::read_to_string(&runs).unwrap();
    for _ in 0..3 {
        serving.refusal();
        let heard = feed.within(Duration::from_millis(700));
        assert!(!heard.contains("src/.cache"), "{heard}");
    }
    assert!(std::fs::read_to_string(&runs).unwrap().len() > before.len());
    serving.remove("src/lost");
    feed.hears("src/lost");
    serving.document("atlas");
}

/// Every way a manifest can say where its ledgers are, whether or not the policy then loads.
#[test]
fn the_ledger_folder_watched_is_the_one_the_manifest_names() {
    for (added, folder) in [
        (json!({}), ".architecture-campaigns"),
        (json!({ "ledger": "kept" }), "kept"),
        (json!({ "ledger": "./kept/" }), "kept"),
        (
            json!({ "defs": { "where": "kept" }, "ledger": { "use": "where" } }),
            "kept",
        ),
        (
            json!({ "defs": { "base": { "ledger": "kept" } }, "use": "base" }),
            "kept",
        ),
    ] {
        for text in [ledger(1), "{".to_owned()] {
            let dir = repository(&manifest(&added));
            write(dir.path(), &format!("{folder}/c/old.json"), &text);
            let root = dir.path().canonicalize().unwrap();
            let tells = Tells(channel().0);
            let watched = hosting(&root, &Collation::root(), None, &tells, &tells, |host| {
                let loaded = load_policy_to_watch(host, &Quarantine::new());
                assert_eq!(loaded.policy.is_ok(), text != "{", "{added}");
                watched_by(
                    host,
                    &["src".to_owned()],
                    false,
                    &loaded,
                    ReadSoFar::default(),
                )
            });
            let named = root.join(folder).to_string_lossy().into_owned();
            assert!(!watched.folders.is_empty());
            assert!(
                watched.folders.iter().all(|one| *one == named),
                "{added}: {watched:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn a_ledger_repaired_by_its_permissions_alone_redraws() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repository(&manifest(&json!({})));
    let file = ".architecture-campaigns/c/old.json";
    write(dir.path(), file, &ledger(1));
    let at = dir.path().join(file);
    let allow = |at: &Path, mode| {
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(&at, 0o200);
    // Root reads anything: there the change is heard, and nothing was refused.
    let is_refused = std::fs::read(&at).is_err();
    let serving = Serving::over(dir, &["--no-nudge"]);
    if is_refused {
        assert!(serving.refusal().contains("permission denied"));
    } else {
        serving.document("atlas");
    }
    let mut feed = serving.feed();
    serving.edits(move |is_again| {
        if is_again {
            allow(&at, 0o200);
        }
        allow(&at, 0o644);
    });
    feed.hears(file);
    serving.document("atlas");
}

pub(crate) fn git_in(root: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    let done = command
        .current_dir(root)
        .args(["-c", "user.name=me", "-c", "user.email=me@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

#[test]
fn a_campaign_that_is_held_hides_no_verdict_of_another() {
    let mut both: Value = serde_json::from_str(&manifest(&json!({}))).unwrap();
    both["campaigns"]["read"] = json!({
        "why": "w",
        "how": "h",
        "scope": ["src/**"],
        "objectives": { "legacy": {
            "holdout": "declaration",
            "match": { "exports": { "name": "legacy*" } },
            "probes": { "fires": [{ "path": "src/x.ts", "source": "export const legacyX = 1;" }] },
        } },
    });
    let dir = repository(&both.to_string());
    git_in(dir.path(), &["init", "-q"]);
    git_in(dir.path(), &["add", "-A"]);
    git_in(dir.path(), &["commit", "-q", "-m", "one"]);
    write(dir.path(), "src/old2.ts", "export {};\n");
    write(dir.path(), "src/broken.ts", "export const legacyA = ;\n");
    let view = Serving::over(dir, &[]).document("campaigns");
    let sectors = view["nudge"]["sectors"].as_array().unwrap();
    assert_eq!(sectors.len(), 1, "{sectors:?}");
    assert_eq!(sectors[0]["campaign"], "c");
    assert!(sectors[0]["added"].to_string().contains("src/old2.ts"));
    let held = view["campaigns"].as_array().unwrap();
    let held = held.iter().find(|one| one["id"] == "read").unwrap();
    assert_eq!(held["unparsed"], json!(["src/broken.ts"]));
}

#[test]
fn a_commit_redraws_what_the_working_tree_owes() {
    let dir = repository(&manifest(&json!({})));
    let root = dir.path().to_owned();
    let git = |args: &[&str]| git_in(&root, args);
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "one"]);
    write(dir.path(), "src/old2.ts", "export {};\n");
    let serving = Serving::over(dir, &[]);
    let touched = |view: &Value| view["nudge"]["sectors"].as_array().map(Vec::len);
    assert_eq!(touched(&serving.document("campaigns")), Some(1));
    let mut feed = serving.feed();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "two"]);
    let deadline = Instant::now() + LONG;
    loop {
        // Only what was heard of is collected again.
        let heard = feed.event_by((Instant::now() + AGAIN).min(deadline));
        if touched(&serving.document("campaigns")) == Some(0) {
            return;
        }
        assert!(Instant::now() < deadline);
        if heard.is_none() {
            git(&["commit", "-q", "--allow-empty", "-m", "again"]);
        }
    }
}

#[test]
fn a_bin_with_no_page_says_so_before_it_reads_anything() {
    for argv in [&["browse"][..], &["browse", "build", "--out", "site"]] {
        let dir = tempfile::tempdir().unwrap();
        let tells = Tells(channel().0);
        let argv: Vec<String> = argv.iter().map(|one| (*one).to_owned()).collect();
        let failed = hosting(
            dir.path(),
            &Collation::root(),
            None,
            &tells,
            &tells,
            |host| {
                run(
                    &Host {
                        page: &PageFake::missing(),
                        repo_root: host.repo_root.clone(),
                        config: None,
                        now: None,
                        ..*host
                    },
                    &argv,
                )
            },
        );
        assert_eq!(failed.unwrap_err().message, "there is no page");
    }
}

/// A file that no pack reads has no row, so what a strict folder says of it is at its folder.
#[test]
fn a_file_of_any_ending_redraws_a_strict_folder_and_is_shown_there() {
    let mut policy = manifest(&json!({}));
    policy = policy.replace("rules/src.yaml", "rules/strict.yaml");
    let dir = repository(&policy);
    let rules = "layout: strict\nchildren: { old.ts: {}, part/: {} }\n";
    write(dir.path(), "rules/strict.yaml", rules);
    std::fs::create_dir_all(dir.path().join("src/part")).unwrap();
    let serving = Serving::over(dir, &["--no-nudge"]);
    let drawn = || {
        let atlas = serving.document("atlas");
        let list = |key: &str, field: &str| -> Vec<String> {
            let all = atlas[key].as_array().unwrap().iter();
            all.map(|one| one[field].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(list("files", "path"), ["src/old.ts"]);
        assert_eq!(atlas["manifest"]["nodes"][0]["layout"], "strict");
        (list("violations", "file"), list("folders", "path"))
    };
    let own = |all: &[&str]| -> Vec<String> { all.iter().map(|one| (*one).to_owned()).collect() };
    assert_eq!(drawn(), (Vec::new(), own(&["src"])));
    let mut feed = serving.feed();
    serving.write("src/part/notes.md", "");
    feed.hears("src/part/notes.md");
    assert_eq!(
        drawn(),
        (own(&["src/part/notes.md"]), own(&["src", "src/part"]))
    );
    serving.write(".gitignore", "*.md\n");
    feed.hears(".gitignore");
    assert_eq!(drawn(), (Vec::new(), own(&["src"])));
    serving.write(".gitignore", "");
    feed.hears(".gitignore");
    serving.remove("src/part/notes.md");
    feed.hears("src/part/notes.md");
    assert_eq!(drawn(), (Vec::new(), own(&["src"])));
}

/// Strings are read only where a rule asks for them, so what was read before the reload has none.
#[test]
fn a_rule_over_strings_that_comes_with_a_reload_is_judged() {
    let manifest = |members: Value| {
        json!({
            "resolve": { "scopes": [{ "files": "", "language": "rust" }], "unresolved": "off" },
            "tree": { "src/": { "layout": "open", "members": members } },
        })
        .to_string()
    };
    let rule = json!({
        "message": "m",
        "subject": "literals",
        "extract": { "find": { "regex": "@[a-z]+", "as": "a mention" } },
        "probe": { "source": "const A: &str = \"@a\";", "name": "a mention" },
    });
    let dir = tempfile::tempdir().unwrap();
    for (file, text) in [
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        ("src/lib.rs", "const A: &str = \"@cd\";\n"),
        ("architecture.json", &manifest(json!([]))),
    ] {
        write(dir.path(), file, text);
    }
    let serving = Serving::over(dir, &["--no-nudge"]);
    let says = || serving.document("atlas").to_string().contains("a mention");
    assert!(!says());
    let mut feed = serving.feed();
    serving.write("architecture.json", &manifest(json!([rule])));
    feed.hears("architecture.json");
    assert!(says());
}

/// The one that says a folder no walk enters is left out is read past the port.
#[test]
fn a_gitignore_in_a_folder_no_walk_enters_redraws() {
    let policy = manifest(&json!({})).replace("rules/src.yaml", "rules/strict.yaml");
    let dir = repository(&policy);
    write(
        dir.path(),
        "rules/strict.yaml",
        "layout: strict\nchildren: { old.ts: {} }\n",
    );
    write(dir.path(), "src/dist/x.bin", "");
    let serving = Serving::over(dir, &["--no-nudge"]);
    let found = || {
        serving.document("atlas")["violations"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(found(), 1);
    let mut feed = serving.feed();
    for (text, count) in [("*\n", 0), ("nothing\n", 1), ("*\n", 0)] {
        serving.write("src/dist/.gitignore", text);
        feed.hears("src/dist/.gitignore");
        assert_eq!(found(), count, "{text}");
    }
}
