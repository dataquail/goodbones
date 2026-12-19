//! The policy's JavaScript in the server: held to `check`, followed as its modules change, and
//! never waited for by an editor.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use goodbones_js::bounds::Bounds;
use lsp_types::{DiagnosticSeverity, FileChangeType};
use serde_json::json;

use crate::families_tests::{MANIFEST, ROOTS, fixture, saved, until, with_code};
use crate::tests::{
    Client, errors_at, expected, opened, owned, root_of, serve, serve_bounded, watched, write,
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
  if (text.includes("SPIN")) for (;;) {}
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

fn within(limit: Duration) -> Bounds {
    Bounds {
        call_timeout: limit,
        ..Bounds::default()
    }
}

fn serve_within(root: &Path, limit: Duration, body: impl FnOnce(&mut Client)) {
    serve_bounded(
        root,
        &json!({ "roots": ROOTS }),
        &json!({ "dynamicRegistration": true }),
        within(limit),
        body,
    );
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
    serve_within(&root, Duration::from_millis(500), |client| {
        until(client, "the first answers", |client| {
            hits(client, &root, "src/fine.ts") == 1
        });
        let uri = Client::uri(&root, "src/old.ts");
        opened(client, &uri, "legacy(); // SPIN\n");
        client.sync();
        until(client, "the end of its time", |client| {
            errors_at(client, &root, "architecture.yaml")
                .iter()
                .any(|one| one.message.contains("ran past the 0.5 s"))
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
    serve_within(&root, Duration::from_millis(500), |client| {
        let timed_out = |client: &Client| {
            !waits(client, &root)
                && errors_at(client, &root, "architecture.yaml")
                    .iter()
                    .any(|one| one.message.contains("ran past the 0.5 s"))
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
        until(client, "the save that mends nothing", |client| {
            waits(client, &root)
        });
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
