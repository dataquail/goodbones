//! The policy's JavaScript in the server: held to `check`, followed as its modules change, and
//! never waited for by an editor.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use goodbones_js::bounds::Bounds;
use goodbones_js::ports::{Console, Stopwatch};
use lsp_types::{DiagnosticSeverity, FileChangeType};
use serde_json::json;

use crate::families_tests::{MANIFEST, ROOTS, fixture, saved, until, with_code};
use crate::tests::{
    Client, JavaScript, errors_at, expected, opened, owned, root_of, serve, serve_scripted,
    watched, write,
};

const CODE: &str = "campaign/legacy/calls";
const FETCHES: &str = "campaign/no-fetch/fetches";

/// A campaign whose predicate finds each line saying `legacy()`, beside `no-fetch`.
fn with_function(root: &Path) -> String {
    let campaigns = r#"campaigns:
  legacy:
    why: It is on its way out.
    how: Call modern() instead.
    scope: ["src/**"]
    staleAfter: 30d
    objectives:
      calls:
        intent: Nothing calls it.
        holdout: match
        match: { fn: "./rules/legacy.mjs#calls" }
        probes: { fires: [{ path: src/zz.ts, source: "legacy(); fetch(1); const a = 1;" }] }
"#;
    write(root, "rules/legacy.mjs", MODULE);
    write(root, "rules/word.js", "export const word = \"legacy()\";\n");
    write(root, "src/fine.ts", "export const fine = legacy();\n");
    MANIFEST.replace("campaigns:\n", campaigns)
}

/// It asks the file's syntax tree too, and never answers about a file that says `SPIN`.
const MODULE: &str = r#"import { word } from "./word.js";
export const calls = ({ text, syntax }) => {
  if (text.includes("SPIN")) { console.log(1); for (;;) {} }
  syntax.findAll({ pattern: "fetch($A)" });
  return text.split("\n").flatMap((line, at) =>
    line.includes(word)
      ? [{ subject: `${word}@${at}`, range: { start: { line: at, column: 0 }, end: { line: at, column: 5 } } }]
      : [],
  );
};
"#;

fn function_fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = fixture();
    let root = root_of(&dir);
    let manifest = with_function(&root);
    write(&root, "architecture.yaml", &manifest);
    (dir, root)
}

fn hits(client: &Client, root: &Path, file: &str) -> usize {
    with_code(client.at(root, file), CODE).len()
}

fn waits(client: &Client, root: &Path) -> bool {
    client
        .at(root, "architecture.yaml")
        .iter()
        .any(|one| one.message.contains("`fn` terms have answered"))
}

/// A `console` that counts who comes to print and may hold them there, and the stopwatch the
/// modules are timed by. It moves only when somebody comes to a gate that costs them their time,
/// or when a test says so. So a module is held for as long as a test means it to be and runs out
/// of time where it means it to, and one that is well never does, however slow the machine.
/// Nothing interrupts a module that is held: out of time there, it leaves its thread stuck.
pub(crate) struct Gate {
    state: Mutex<Comings>,
    moved: Condvar,
}

struct Comings {
    come: usize,
    through: usize,
    /// How many may go through; `None` is everyone.
    may: Option<usize>,
    costs_their_time: bool,
    now: Instant,
}

impl Gate {
    fn new(may: Option<usize>, costs_their_time: bool) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(Comings {
                come: 0,
                through: 0,
                may,
                costs_their_time,
                now: Instant::now(),
            }),
            moved: Condvar::new(),
        })
    }

    /// Holds whoever comes, for no time at all.
    pub(crate) fn shut() -> Arc<Self> {
        Self::new(Some(0), false)
    }

    /// Holds whoever comes until after their time.
    pub(crate) fn stuck() -> Arc<Self> {
        Self::new(Some(0), true)
    }

    /// Lets whoever comes go on, with no time left.
    pub(crate) fn late() -> Arc<Self> {
        Self::new(None, true)
    }

    pub(crate) fn come(&self) -> usize {
        self.state.lock().unwrap().come
    }

    /// Whoever is there goes on, and whoever comes is as if it were not there.
    pub(crate) fn open(&self) {
        let mut state = self.state.lock().unwrap();
        state.may = None;
        state.costs_their_time = false;
        self.moved.notify_all();
    }

    pub(crate) fn let_one_through(&self) {
        let mut state = self.state.lock().unwrap();
        state.may = state.may.map(|may| may + 1);
        self.moved.notify_all();
    }

    /// Whoever runs is out of time.
    pub(crate) fn time_passes(&self) {
        self.state.lock().unwrap().now += FOREVER * 2;
    }
}

impl Console for Gate {
    fn print(&self, _: &str) {
        let mut state = self.state.lock().unwrap();
        state.come += 1;
        if state.costs_their_time {
            state.now += FOREVER * 2;
        }
        while state.may.is_some_and(|may| state.through >= may) {
            state = self.moved.wait(state).unwrap();
        }
        state.through += 1;
    }
}

impl Stopwatch for Gate {
    fn now(&self) -> Instant {
        self.state.lock().unwrap().now
    }
}

/// With `gate` for a console and a stopwatch.
fn serve_behind(root: &Path, gate: &Arc<Gate>, body: impl FnOnce(&mut Client)) {
    let javascript = JavaScript {
        bounds: brief(),
        console: Arc::clone(gate) as _,
        stopwatch: Arc::clone(gate) as _,
        ..JavaScript::default()
    };
    serve_with_javascript(root, javascript, body);
}

/// By a stopwatch this is any time at all, and by the clock it is how long a test waits before
/// the server sees that a module is stuck.
fn brief() -> Bounds {
    Bounds {
        call_timeout: Duration::from_millis(100),
        abandon_grace: Duration::from_millis(50),
        ..Bounds::default()
    }
}

fn serve_with_javascript(root: &Path, javascript: JavaScript, body: impl FnOnce(&mut Client)) {
    serve_scripted(
        root,
        &json!({ "roots": ROOTS }),
        &json!({ "dynamicRegistration": true }),
        javascript,
        body,
    );
}

fn within(limit: Duration) -> Bounds {
    Bounds {
        call_timeout: limit,
        ..Bounds::default()
    }
}

fn serve_within(root: &Path, limit: Duration, body: impl FnOnce(&mut Client)) {
    let javascript = JavaScript {
        bounds: within(limit),
        ..JavaScript::default()
    };
    serve_with_javascript(root, javascript, body);
}

/// Longer than any test runs for: an answer that never comes while it looks.
const FOREVER: Duration = Duration::from_secs(600);

#[test]
fn a_function_is_held_to_check_and_follows_what_is_typed_and_its_modules() {
    let (_dir, root) = function_fixture();
    serve(&root, &ROOTS, |client| {
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
        assert!(!waits(client, &root));

        let uri = Client::uri(&root, "src/fine.ts");
        opened(client, &uri, "legacy();\nlegacy();\n");
        client.sync();
        until(client, "the typed text", |client| {
            hits(client, &root, "src/fine.ts") == 2
        });

        // A module it imports, by a save alone and then as a file the client watches.
        write(&root, "rules/word.js", "export const word = \"fetch\";\n");
        saved(client, &root, "rules/word.js");
        until(client, "the saved module", |client| {
            hits(client, &root, "src/old.ts") == 1 && hits(client, &root, "src/fine.ts") == 0
        });
        write(&root, "rules/word.js", "export const word = \"const a\";\n");
        watched(client, &root, "rules/word.js", FileChangeType::CHANGED);
        until(client, "the watched module", |client| {
            hits(client, &root, "src/new.ts") == 0 && hits(client, &root, "src/old.ts") == 1
        });
    });
}

#[test]
fn a_module_that_is_not_there_is_said_and_read_once_it_is() {
    let (_dir, root) = function_fixture();
    std::fs::remove_file(root.join("rules/word.js")).unwrap();
    serve(&root, &ROOTS, |client| {
        until(client, "the refusal", |client| {
            errors_at(client, &root, "architecture.yaml")
                .iter()
                .any(|one| one.message.contains("word.js"))
        });
        write(
            &root,
            "rules/word.js",
            "export const word = \"legacy()\";\n",
        );
        watched(client, &root, "rules/word.js", FileChangeType::CREATED);
        until(client, "the module", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn typing_goes_on_while_a_function_runs() {
    let (_dir, root) = function_fixture();
    let started = Instant::now();
    serve_within(&root, FOREVER, |client| {
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        let uri = Client::uri(&root, "src/old.ts");
        opened(client, &uri, "legacy();\nlegacy(); // SPIN\n");
        client.sync();
        assert!(waits(client, &root));

        // Every other campaign follows each edit, and this one keeps what it last held.
        let typing = Instant::now();
        for calls in 1..=20 {
            opened(
                client,
                &uri,
                &format!("{}// SPIN\n", "fetch(1);\n".repeat(calls)),
            );
            client.sync();
            assert_eq!(
                with_code(client.at(&root, "src/old.ts"), FETCHES).len(),
                calls
            );
            assert_eq!(hits(client, &root, "src/fine.ts"), 1);
        }
        // The function runs for ten minutes: one edit that waited for it would show.
        assert!(typing.elapsed() < Duration::from_secs(60));
        assert!(waits(client, &root));
    });
    // Nor does the server wait for it to end.
    assert!(started.elapsed() < Duration::from_secs(60));
}

#[test]
fn the_policy_that_stood_goes_on_while_the_next_one_imports_its_modules() {
    let dir = fixture();
    let root = root_of(&dir);
    serve_within(&root, FOREVER, |client| {
        let manifest = with_function(&root);
        write(
            &root,
            "rules/word.js",
            "for (;;) {}\nexport const word = 1;\n",
        );
        write(&root, "architecture.yaml", &manifest);
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        client.sync();
        let uri = Client::uri(&root, "src/old.ts");
        for calls in 1..=3 {
            opened(client, &uri, &"fetch(1);\n".repeat(calls));
            client.sync();
            assert_eq!(
                with_code(client.at(&root, "src/old.ts"), FETCHES).len(),
                calls
            );
        }
    });
}

#[test]
fn a_function_out_of_time_is_said_and_runs_again_once_its_module_changes() {
    let (_dir, root) = function_fixture();
    serve_behind(&root, &Gate::late(), |client| {
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        let uri = Client::uri(&root, "src/old.ts");
        opened(client, &uri, "legacy(); // SPIN\n");
        client.sync();
        until(client, "the end of its time", |client| {
            errors_at(client, &root, "architecture.yaml")
                .iter()
                .any(|one| one.message.contains("ran past the 0.1 s"))
        });
        // The policy loading again does not run it again, nor lose what else it says.
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        client.sync();
        assert!(!with_code(client.at(&root, "src/new.ts"), FETCHES).is_empty());

        write(&root, "rules/legacy.mjs", &MODULE.replace("SPIN", "NEVER"));
        watched(client, &root, "rules/legacy.mjs", FileChangeType::CHANGED);
        until(client, "the mended module", |client| {
            hits(client, &root, "src/old.ts") == 1
        });
    });
}

#[test]
fn a_save_or_a_change_on_the_disk_lets_a_function_out_of_time_run_again() {
    let (_dir, root) = function_fixture();
    let gate = Gate::late();
    serve_behind(&root, &gate, |client| {
        let timed_out = |client: &Client| {
            !waits(client, &root)
                && errors_at(client, &root, "architecture.yaml")
                    .iter()
                    .any(|one| one.message.contains("ran past the 0.1 s"))
        };
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        let uri = Client::uri(&root, "src/old.ts");
        opened(client, &uri, "legacy(); // SPIN\n");
        client.sync();
        until(client, "the end of its time", timed_out);

        // Mended, it is asked again at a save of any document, and not before.
        opened(client, &uri, "legacy();\n");
        client.sync();
        assert!(timed_out(client));
        saved(client, &root, "src/fine.ts");
        until(client, "the save", |client| {
            hits(client, &root, "src/old.ts") == 1
        });
        assert!(!timed_out(client));

        // One that still runs out of time is back where it was.
        opened(client, &uri, "legacy(); // SPIN\n");
        client.sync();
        until(client, "the end of its time again", timed_out);
        saved(client, &root, "src/old.ts");
        until(client, "the save that mends nothing", |_| gate.come() == 3);
        until(client, "the end of its time once more", timed_out);

        // A change on the disk is one to the file it was asked about.
        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        watched(client, &root, "src/fine.ts", FileChangeType::CHANGED);
        client.sync();
        std::thread::sleep(Duration::from_millis(300));
        client.sync();
        assert!(timed_out(client));
        write(&root, "src/old.ts", "legacy();\nlegacy();\n");
        watched(client, &root, "src/old.ts", FileChangeType::CHANGED);
        until(client, "the change on the disk", |client| {
            hits(client, &root, "src/old.ts") == 2
        });
    });
}

#[test]
fn what_a_module_kept_from_earlier_edits_is_not_held_against_it() {
    let (_dir, root) = function_fixture();
    // Enough for the files of one run of `check`, and not for a day of edits.
    write(
        &root,
        "rules/legacy.mjs",
        "let calls_ = 0;\nexport const calls = ({ text }) => {\n  if (++calls_ > 8) throw new Error(\"worn out\");\n  return text.split(\"legacy()\").slice(1).map((_, at) => ({ subject: `legacy@${at}` }));\n};\n",
    );
    serve(&root, &ROOTS, |client| {
        let uri = Client::uri(&root, "src/fine.ts");
        for calls in 1..=20 {
            opened(client, &uri, &"legacy();\n".repeat(calls));
            client.sync();
            until(client, "the answer", |client| {
                hits(client, &root, "src/fine.ts") == calls
            });
        }
        assert!(
            !errors_at(client, &root, "architecture.yaml")
                .iter()
                .any(|one| one.message.contains("worn out"))
        );
    });
}

#[test]
fn a_module_manifest_is_loaded_and_followed_through_what_it_imports() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(&root, "tsconfig.json", "{}\n");
    write(&root, "src/a.ts", "legacy();\n");
    write(
        &root,
        "architecture.config.mjs",
        r#"import { word } from "./word.mjs";
export default {
  resolve: { scopes: [{ files: "^src/", language: "typescript", options: { tsconfig: "tsconfig.json" } }] },
  campaigns: { legacy: {
    why: "Out.", how: "Not.", scope: ["src/**"], staleAfter: "30d",
    objectives: { calls: {
      holdout: "match",
      match: { fn: ({ text }) => (text.includes(word) ? [{ subject: word }] : []) },
      probes: { fires: [{ path: "src/zz.ts", source: word }] },
    } },
  } },
  tree: { "src/": { layout: "open", children: {} } },
};
"#,
    );
    write(&root, "word.mjs", "export const word = \"legacy()\";\n");
    serve(&root, &["src"], |client| {
        until(client, "the policy", |client| {
            hits(client, &root, "src/a.ts") == 1
        });
        assert_eq!(client.published(), expected(&root, &owned(&["src"])));
        assert_eq!(
            with_code(client.at(&root, "src/a.ts"), CODE)[0].severity,
            Some(DiagnosticSeverity::ERROR)
        );

        write(&root, "word.mjs", "export const word = \"modern()\";\n");
        watched(client, &root, "word.mjs", FileChangeType::CHANGED);
        until(client, "the edited import", |client| {
            hits(client, &root, "src/a.ts") == 0
        });
        assert!(errors_at(client, &root, "architecture.config.mjs").is_empty());
    });
}

/// A second campaign with a predicate, in a module of its own.
const OTHER: &str = r#"campaigns:
  todo:
    why: Say it in the tracker.
    how: Open an issue.
    scope: ["src/**"]
    staleAfter: 30d
    objectives:
      todos:
        intent: None is written down here.
        holdout: match
        match: { fn: "./rules/todo.mjs#todos" }
        probes: { fires: [{ path: src/zz.ts, source: "// TODO" }] }
"#;
const TODOS: &str = "campaign/todo/todos";
const TODO_MODULE: &str = "export const todos = ({ text }) => text.split(\"TODO\").slice(1).map((_, at) => ({ subject: `todo@${at}` }));\n";

fn two_functions() -> (tempfile::TempDir, PathBuf) {
    let (dir, root) = function_fixture();
    let manifest = std::fs::read_to_string(root.join("architecture.yaml")).unwrap();
    write(
        &root,
        "architecture.yaml",
        &manifest.replace("campaigns:\n", OTHER),
    );
    write(&root, "rules/todo.mjs", TODO_MODULE);
    (dir, root)
}

fn todos(client: &Client, root: &Path, file: &str) -> usize {
    with_code(client.at(root, file), TODOS).len()
}

/// A module that stops at the [`Gate`] as it is imported.
fn gated() -> String {
    format!("console.log(1);\n{MODULE}")
}

#[test]
fn a_policy_with_many_probes_of_one_path_loads() {
    let (_dir, root) = function_fixture();
    let manifest = std::fs::read_to_string(root.join("architecture.yaml")).unwrap();
    let probes: Vec<String> = (0..9)
        .map(|one| format!("{{ path: src/zz.ts, source: \"legacy(); const a{one} = 1;\" }}"))
        .collect();
    let one = r#"{ path: src/zz.ts, source: "legacy(); fetch(1); const a = 1;" }"#;
    assert!(manifest.contains(one));
    write(
        &root,
        "architecture.yaml",
        &manifest.replace(one, &probes.join(", ")),
    );
    // No load waits for even one of them, so each has to find what those before it asked.
    let javascript = JavaScript {
        patience: Duration::ZERO,
        ..JavaScript::default()
    };
    serve_with_javascript(&root, javascript, |client| {
        until(client, "the policy", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[cfg(unix)]
#[test]
fn a_campaign_over_a_command_is_judged_by_the_policy_that_waited_for_its_javascript() {
    let (_dir, root) = function_fixture();
    let manifest = std::fs::read_to_string(root.join("architecture.yaml")).unwrap();
    let campaigns = r#"campaigns:
  type-errors:
    why: The types hold.
    how: The first reason.
    scope: ["src/**"]
    staleAfter: 30d
    objectives:
      tsc:
        intent: Nothing fails to check.
        holdout: match
        match: { report: { command: cat errors.txt, format: tsc } }
        probes: { fires: [{ path: src/a.ts, report: [{ line: 1, code: TS1, message: m }] }] }
"#;
    let manifest = manifest.replace("campaigns:\n", campaigns);
    write(&root, "architecture.yaml", &manifest);
    write(&root, "errors.txt", "src/fine.ts(1,14): error TS1: no.\n");
    let says = |client: &Client, reason: &str| {
        with_code(client.at(&root, "src/fine.ts"), "campaign/type-errors/tsc")
            .iter()
            .any(|one| one.message.contains(reason))
    };
    let gate = Gate::shut();
    serve_behind(&root, &gate, |client| {
        until(client, "the report", |client| {
            says(client, "The first reason")
        });
        write(&root, "rules/legacy.mjs", &gated());
        write(
            &root,
            "architecture.yaml",
            &manifest.replace("The first reason", "The second reason"),
        );
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        until(client, "the import", |_| gate.come() == 1);
        client.sync();
        assert!(says(client, "The first reason"));
        gate.open();
        until(client, "the new policy's word", |client| {
            says(client, "The second reason")
        });
    });
}

#[test]
fn events_without_pause_do_not_keep_a_slow_module_from_loading() {
    let (_dir, root) = function_fixture();
    write(&root, "rules/legacy.mjs", &gated());
    let gate = Gate::shut();
    serve_behind(&root, &gate, |client| {
        let events = |client: &mut Client| {
            for file in ["tsconfig.json", "package.json", "src/new.ts"] {
                watched(client, &root, file, FileChangeType::CREATED);
            }
            client.sync();
        };
        until(client, "the import", |_| gate.come() == 1);
        for _ in 0..10 {
            events(client);
        }
        assert_eq!(hits(client, &root, "src/fine.ts"), 0);
        // The one that was under way all along is the one the policy loads with.
        gate.open();
        until(client, "the policy", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        events(client);
        assert_eq!(gate.come(), 1);
    });
}

#[test]
fn a_manifest_that_holds_no_number_says_so() {
    let (_dir, root) = function_fixture();
    let manifest = std::fs::read_to_string(root.join("architecture.yaml")).unwrap();
    write(
        &root,
        "architecture.yaml",
        &manifest.replace("staleAfter: 30d\n", "staleAfter: .nan\n"),
    );
    serve(&root, &ROOTS, |client| {
        until(client, "the error", |client| {
            errors_at(client, &root, "architecture.yaml")
                .iter()
                .any(|one| one.message.contains("staleAfter"))
        });
    });
}

#[test]
fn a_function_out_of_time_stops_its_own_module_and_no_other() {
    let (_dir, root) = two_functions();
    serve_behind(&root, &Gate::late(), |client| {
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        let (old, new) = (
            Client::uri(&root, "src/old.ts"),
            Client::uri(&root, "src/new.ts"),
        );
        opened(client, &old, "legacy(); // SPIN\n");
        let said = |client: &Client| {
            errors_at(client, &root, "architecture.yaml")
                .into_iter()
                .filter(|one| one.message.contains("ran past"))
                .map(|one| one.message)
                .collect::<Vec<_>>()
        };
        until(client, "the end of its time", |client| {
            !said(client).is_empty()
        });
        // Whichever file is asked about first from now on, it is this one it ran out of time on.
        for count in 1..=3 {
            opened(client, &new, &"// TODO\n".repeat(count));
            until(client, "the other function", |client| {
                todos(client, &root, "src/new.ts") == count
            });
            let said = said(client);
            assert_eq!(said.len(), 1, "{said:?}");
            assert!(said[0].contains("legacy.mjs#calls"), "{said:?}");
            assert!(said[0].contains("failed on src/old.ts"), "{said:?}");
        }
        // The other's module may change too, and the policy loads with the stopped one in it.
        write(
            &root,
            "rules/todo.mjs",
            &TODO_MODULE.replace("\"TODO\"", "\"DO\""),
        );
        watched(client, &root, "rules/todo.mjs", FileChangeType::CHANGED);
        opened(client, &new, "// TO DO DO\n");
        until(client, "the other's new module", |client| {
            todos(client, &root, "src/new.ts") == 2
        });
        assert_eq!(said(client).len(), 1);
        assert!(said(client)[0].contains("failed on src/old.ts"));

        opened(client, &old, "legacy();\n");
        saved(client, &root, "src/old.ts");
        until(client, "the mended file", |client| {
            hits(client, &root, "src/old.ts") == 1 && said(client).is_empty()
        });
        assert_eq!(todos(client, &root, "src/new.ts"), 2);
    });
}

#[test]
fn with_as_many_stuck_as_may_be_the_policy_stands_until_one_ends() {
    let (_dir, root) = two_functions();
    let sticks = |version: usize| {
        let module = MODULE.replace(
            "console.log(1); for (;;) {}",
            &format!("console.log({version});"),
        );
        write(&root, "rules/legacy.mjs", &module);
    };
    sticks(1);
    let crowded = |client: &Client| {
        client
            .at(&root, "architecture.yaml")
            .iter()
            .filter(|one| one.message.contains("no other is started until one ends"))
            .count()
    };
    let gate = Gate::stuck();
    serve_behind(&root, &gate, |client| {
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        let uri = Client::uri(&root, "src/old.ts");
        opened(client, &uri, "legacy(); // SPIN\n");
        until(client, "the first to stick", |_| gate.come() == 1);
        // Each edit lets the module run, and leaves one more thread behind.
        for version in 2..=5 {
            sticks(version);
            watched(client, &root, "rules/legacy.mjs", FileChangeType::CHANGED);
            if version < 5 {
                until(client, "the next to stick", |_| gate.come() == version);
            }
        }
        until(client, "the cap", |client| crowded(client) > 0);
        // Everything else goes on, under the last policy that loaded.
        opened(client, &uri, "fetch(1);\nfetch(2);\nfetch(3);\n");
        client.sync();
        assert!(crowded(client) > 0);
        assert_eq!(with_code(client.at(&root, "src/old.ts"), FETCHES).len(), 3);
        assert!(!with_code(client.at(&root, "src/new.ts"), FETCHES).is_empty());

        // Nobody saves anything: the server tries again by itself, as soon as one has ended.
        gate.let_one_through();
        until(client, "the first to end", |client| {
            crowded(client) == 0 && hits(client, &root, "src/fine.ts") == 1
        });
        assert!(
            !errors_at(client, &root, "architecture.yaml")
                .iter()
                .any(|one| one.message.contains("ran past"))
        );
        assert_eq!(gate.come(), 4);
    });
}

#[test]
fn a_module_that_sticks_as_it_is_imported_gives_the_last_policy_back() {
    let (_dir, root) = two_functions();
    let sticks = |version: usize| {
        let module = format!("console.log({version});\n{MODULE}");
        write(&root, "rules/legacy.mjs", &module);
    };
    let gate = Gate::stuck();
    serve_behind(&root, &gate, |client| {
        let is_judged =
            |client: &Client| !with_code(client.at(&root, "src/new.ts"), FETCHES).is_empty();
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        for version in 1..=4 {
            sticks(version);
            watched(client, &root, "rules/legacy.mjs", FileChangeType::CHANGED);
            until(client, "the next to stick", |_| gate.come() == version);
            if version == 1 {
                until(client, "the refusal", |client| !is_judged(client));
            }
        }
        write(&root, "rules/legacy.mjs", MODULE);
        watched(client, &root, "rules/legacy.mjs", FileChangeType::CHANGED);
        until(client, "the last policy", is_judged);
        assert!(client.at(&root, "architecture.yaml").iter().any(|one| {
            one.message
                .contains("the findings shown come from that earlier policy")
        }));
        gate.let_one_through();
        until(client, "the mended module", |client| {
            client.published() == expected(&root, &owned(&ROOTS))
        });
    });
}

#[cfg(unix)]
#[test]
fn a_module_reached_through_a_link_is_followed_by_every_name_it_has() {
    let (_dir, root) = function_fixture();
    std::fs::rename(root.join("rules"), root.join("shared")).unwrap();
    std::os::unix::fs::symlink("shared", root.join("rules")).unwrap();
    std::os::unix::fs::symlink("shared", root.join("alias")).unwrap();
    serve(&root, &ROOTS, |client| {
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        let mut found = 1;
        for name in ["rules/word.js", "shared/word.js", "alias/word.js"] {
            found = 1 - found;
            let word = if found == 1 { "legacy()" } else { "const a" };
            write(
                &root,
                "shared/word.js",
                &format!("export const word = \"{word}\";\n"),
            );
            watched(client, &root, name, FileChangeType::CHANGED);
            until(client, name, |client| {
                hits(client, &root, "src/fine.ts") == found
            });
        }
        // The link leads elsewhere.
        write(&root, "next/legacy.mjs", MODULE);
        write(&root, "next/word.js", "export const word = \"const a\";\n");
        write(
            &root,
            "shared/word.js",
            "export const word = \"legacy()\";\n",
        );
        watched(client, &root, "rules/word.js", FileChangeType::CHANGED);
        until(client, "the shared word", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        std::fs::remove_file(root.join("rules")).unwrap();
        std::os::unix::fs::symlink("next", root.join("rules")).unwrap();
        watched(client, &root, "rules", FileChangeType::CHANGED);
        until(client, "the next folder", |client| {
            hits(client, &root, "src/fine.ts") == 0
        });
    });
}

#[test]
fn a_built_folder_with_a_module_in_it_may_be_replaced_whole() {
    let (_dir, root) = function_fixture();
    let manifest = std::fs::read_to_string(root.join("architecture.yaml")).unwrap();
    write(
        &root,
        "architecture.yaml",
        &manifest.replace("./rules/", "./dist/"),
    );
    std::fs::rename(root.join("rules"), root.join("dist")).unwrap();
    serve(&root, &ROOTS, |client| {
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        std::fs::remove_dir_all(root.join("dist")).unwrap();
        watched(client, &root, "dist", FileChangeType::DELETED);
        until(client, "the refusal", |client| {
            hits(client, &root, "src/fine.ts") == 0
        });
        write(&root, "dist/legacy.mjs", MODULE);
        write(&root, "dist/word.js", "export const word = \"legacy()\";\n");
        watched(client, &root, "dist", FileChangeType::CREATED);
        until(client, "the new build", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
    });
}
