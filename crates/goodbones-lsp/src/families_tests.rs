//! The campaigns and cargo families in the server, and the Rust pack under it: held to `check`
//! as `tests.rs` holds the rest, and to when they are judged. A command a campaign names appends
//! a line to a log here, so that how often it ran can be read.

use std::path::Path;
use std::time::{Duration, Instant};

use lsp_types::{Diagnostic, DiagnosticSeverity, FileChangeType, NumberOrString};
use serde_json::{Value, json};

use crate::tests::{
    Client, LEDGERED, errors_at, expected, opened, owned, root_of, serve, serve_with, watched,
    write,
};

const ROOTS: [&str; 2] = ["src", "crates"];

const MANIFEST: &str = r#"resolve:
  scopes:
    - { files: "^src/", language: typescript, options: { tsconfig: tsconfig.json } }
    - { files: "^crates/", language: rust }
ledger: .ledgers
campaigns:
  no-fetch:
    why: A bare fetch has no retry.
    how: Call the client.
    scope: ["src/**"]
    staleAfter: 30d
    objectives:
      fetches:
        intent: Nothing fetches by itself. At all.
        holdout: match
        match: { syntax: { pattern: "fetch($A)" } }
        probes: { fires: [{ path: src/zz.ts, source: "fetch(1)" }] }
cargo:
  checks:
    lints: { message: Inherit the lints. }
  slack: { message: Nobody takes it. }
tree:
  src/: { layout: open, children: {} }
  "crates/{module}/":
    layout: open
    imports: { message: "A crate imports itself and kernel.", allow: ["crates/{module}/**", "crates/kernel/**"] }
    cargo: { message: A crate takes the kernel. Nothing else., workspace: [kernel], external: [unused] }
"#;

fn crate_of(name: &str, dependencies: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lints]\nworkspace = true\n\n[dependencies]\n{dependencies}"
    )
}

fn ledger(holdouts: &[&str]) -> String {
    json!({
        "version": 2,
        "campaign": "no-fetch",
        "objective": "fetches",
        "created": "2026-12-01T00:00:00.000Z",
        "sectors": { "scope": {
            "entered": "2026-12-01T00:00:00.000Z",
            "initial": holdouts.len(),
            "cleared": 0,
            "closed": 0,
            "lastCleared": "2026-12-01T00:00:00.000Z",
            "holdouts": holdouts,
        } },
        "concessions": [],
    })
    .to_string()
}

const LEDGER: &str = ".ledgers/no-fetch/fetches.json";

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "tsconfig.json",
        "{ \"compilerOptions\": { \"baseUrl\": \".\" } }\n",
    );
    write(&root, "architecture.yaml", MANIFEST);
    write(&root, LEDGER, &ledger(&["src/old.ts##328acefb"]));
    write(&root, "src/old.ts", "export const a = 1;\nfetch(a);\n");
    write(
        &root,
        "src/new.ts",
        "\nexport const load = () => fetch(2);\n",
    );
    write(&root, "src/fine.ts", "export const fine = 1;\n");
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    write(&root, "crates/kernel/Cargo.toml", &crate_of("kernel", ""));
    write(
        &root,
        "crates/kernel/src/lib.rs",
        "pub mod bus;\npub use bus::Bus;\n",
    );
    write(&root, "crates/kernel/src/bus.rs", "pub struct Bus;\n");
    write(
        &root,
        "crates/app/Cargo.toml",
        &crate_of(
            "app",
            "kernel = { path = \"../kernel\" }\nother = { path = \"../other\" }\nserde = \"1\"\n",
        ),
    );
    write(
        &root,
        "crates/app/src/lib.rs",
        "use kernel::Bus;\nuse other::Thing;\npub type Both = (Bus, Thing);\n",
    );
    write(&root, "crates/other/Cargo.toml", &crate_of("other", ""));
    write(&root, "crates/other/src/lib.rs", "pub struct Thing;\n");
    dir
}

fn with_code<'d>(diagnostics: &'d [Diagnostic], code: &str) -> Vec<&'d Diagnostic> {
    diagnostics
        .iter()
        .filter(|one| one.code == Some(NumberOrString::String(code.to_owned())))
        .collect()
}

fn line_of(root: &Path, file: &str, diagnostic: &Diagnostic) -> String {
    let text = std::fs::read_to_string(root.join(file)).unwrap();
    text.lines()
        .nth(diagnostic.range.start.line as usize)
        .unwrap()
        .to_owned()
}

fn saved(client: &Client, root: &Path, file: &str) {
    client.notify(
        "textDocument/didSave",
        json!({ "textDocument": { "uri": Client::uri(root, file) } }),
    );
}

#[test]
fn publishes_what_check_reports_of_campaigns_cargo_and_rust() {
    let dir = fixture();
    let root = root_of(&dir);
    let expected = expected(&root, &owned(&ROOTS));
    let has = |part: &str| expected.iter().any(|(_, key)| key.contains(part));
    for part in [
        "ledgered:campaign|campaign/no-fetch/fetches|src/old.ts",
        "campaign|campaign/no-fetch/fetches|src/new.ts",
        "cargo|crates-module/cargo|crates/app/Cargo.toml|serde",
        "cargo|crates-module/cargo|crates/app/Cargo.toml|other",
        "cargo|cargo/slack|architecture.yaml|",
        "import|crates-module/imports|crates/app/src/lib.rs",
    ] {
        assert!(has(part), "{part}: {expected:#?}");
    }
    serve(&root, &ROOTS, |client| {
        assert_eq!(client.published(), expected);

        // A hit stands where the detector found it: an error until its ledger carries it.
        let code = "campaign/no-fetch/fetches";
        let new = with_code(client.at(&root, "src/new.ts"), code);
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(
            (new[0].range.start.line, new[0].range.start.character),
            (1, 26)
        );
        let old = with_code(client.at(&root, "src/old.ts"), code);
        assert_eq!(old[0].severity, Some(DiagnosticSeverity::INFORMATION));
        assert_eq!(old[0].range.start.line, 1);

        // Cargo's, on the dependency's own line, and an import's on the name it takes.
        let app = client.at(&root, "crates/app/Cargo.toml");
        let mut lines: Vec<String> = with_code(app, "crates-module/cargo")
            .iter()
            .map(|one| line_of(&root, "crates/app/Cargo.toml", one))
            .collect();
        lines.sort();
        assert_eq!(lines, ["other = { path = \"../other\" }", "serde = \"1\""]);
        let import = with_code(
            client.at(&root, "crates/app/src/lib.rs"),
            "crates-module/imports",
        );
        assert_eq!(
            (import[0].range.start.line, import[0].range.start.character),
            (1, 11)
        );

        // Every one points at the manifest's word for it.
        let stated = |one: &Diagnostic| {
            let line = one.related_information.as_ref().unwrap()[0]
                .location
                .range
                .start
                .line;
            MANIFEST.lines().nth(line as usize).unwrap().to_owned()
        };
        assert!(stated(new[0]).contains("Nothing fetches") || stated(new[0]).contains("fetches:"));
        assert!(
            stated(
                app.iter()
                    .find(|one| one.message.contains("serde"))
                    .unwrap()
            )
            .contains("cargo:")
        );
        assert!(stated(import[0]).contains("imports:"));
        let manifest = client.at(&root, "architecture.yaml");
        let slack = with_code(manifest, "cargo/slack");
        assert!(line_of(&root, "architecture.yaml", slack[0]).contains("slack:"));
        let failing = with_code(manifest, "campaign/no-fetch");
        assert_eq!(failing[0].severity, Some(DiagnosticSeverity::ERROR));
        assert!(
            line_of(&root, "architecture.yaml", failing[0]).contains("no-fetch:")
                || line_of(&root, "architecture.yaml", failing[0]).contains("why:")
        );
    });
}

#[test]
fn a_ledger_is_read_again_when_it_changes_even_one_that_kept_the_policy_from_loading() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        let severity = |client: &Client| {
            with_code(client.at(&root, "src/new.ts"), "campaign/no-fetch/fetches")
                .first()
                .and_then(|one| one.severity)
        };
        assert_eq!(severity(client), Some(DiagnosticSeverity::ERROR));

        write(
            &root,
            LEDGER,
            &ledger(&["src/new.ts#load#b1cbe110", "src/old.ts##328acefb"]),
        );
        watched(client, &root, LEDGER, FileChangeType::CHANGED);
        client.sync();
        assert_eq!(severity(client), Some(DiagnosticSeverity::INFORMATION));
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));

        write(&root, LEDGER, "{");
        watched(client, &root, LEDGER, FileChangeType::CHANGED);
        client.sync();
        assert_eq!(severity(client), None);
        assert!(!errors_at(client, &root, "architecture.yaml").is_empty());

        // The whole folder going is one event, beside one that already asks for a reload.
        std::fs::remove_dir_all(root.join(".ledgers")).unwrap();
        watched(client, &root, "src/new.ts", FileChangeType::CREATED);
        watched(client, &root, ".ledgers", FileChangeType::DELETED);
        client.sync();
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_campaign_answered_by_the_files_follows_what_is_typed() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        let uri = Client::uri(&root, "src/new.ts");
        opened(client, &uri, "export const load = 1;\n");
        client.sync();
        assert!(client.at(&root, "src/new.ts").is_empty());
        opened(client, &uri, "\n\n\nfetch(3);\n");
        client.sync();
        assert_eq!(client.at(&root, "src/new.ts")[0].range.start.line, 3);

        let hover = client.request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": uri }, "position": { "line": 0, "character": 0 } }),
        );
        let said = hover.response_result.unwrap()["contents"]["value"].to_string();
        assert!(said.contains("Campaigns"), "{said}");
        assert!(said.contains("no-fetch"), "{said}");
    });
}

#[test]
fn a_cargo_manifest_is_judged_as_it_is_typed() {
    let dir = fixture();
    let root = root_of(&dir);
    let file = "crates/app/Cargo.toml";
    serve(&root, &ROOTS, |client| {
        let uri = Client::uri(&root, file);
        let fixed = crate_of("app", "kernel = { path = \"../kernel\" }\n");
        opened(client, &uri, &fixed);
        client.sync();
        assert!(client.at(&root, file).is_empty());

        let hover = client.request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": uri }, "position": { "line": 0, "character": 0 } }),
        );
        let said = hover.response_result.unwrap()["contents"]["value"].to_string();
        assert!(said.contains("As a Cargo.toml"), "{said}");

        // Half a line is no manifest: the last that read stands.
        let before = client.published();
        opened(client, &uri, &format!("{fixed}serde = "));
        client.sync();
        assert_eq!(client.published(), before);

        opened(client, &uri, &format!("{fixed}serde = \"1\"\n"));
        client.sync();
        assert_eq!(client.at(&root, file).len(), 1);

        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));

        // And from outside the editor.
        write(&root, file, &fixed);
        watched(client, &root, file, FileChangeType::CHANGED);
        client.sync();
        assert!(client.at(&root, file).is_empty());
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));

        // A crate that is new is judged without the walk taking its manifest in.
        write(
            &root,
            "crates/late/Cargo.toml",
            &crate_of("late", "rand = \"1\"\n"),
        );
        write(&root, "crates/late/src/lib.rs", "");
        watched(
            client,
            &root,
            "crates/late/Cargo.toml",
            FileChangeType::CREATED,
        );
        client.sync();
        assert_eq!(client.at(&root, "crates/late/Cargo.toml").len(), 1);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_build_writing_its_output_reads_nothing_again() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        assert!(!client.at(&root, "src/new.ts").is_empty());
        // Changed with no event of its own: seen only if the tree is read again.
        write(&root, "src/new.ts", "export const load = 1;\n");
        for file in [
            "target/debug/build/app/out/gen.rs",
            "target/package/app/Cargo.toml",
            "target/debug/app.d",
        ] {
            write(&root, file, "");
            watched(client, &root, file, FileChangeType::CREATED);
        }
        watched(client, &root, "target/debug", FileChangeType::CREATED);
        client.sync();
        assert!(!client.at(&root, "src/new.ts").is_empty());
        watched(client, &root, "src/new.ts", FileChangeType::CHANGED);
        client.sync();
        assert!(client.at(&root, "src/new.ts").is_empty());
    });
}

#[test]
fn an_edit_to_one_rust_file_moves_what_another_imports() {
    let dir = fixture();
    let root = root_of(&dir);
    // `kernel::bus` is the file `bus.rs`, until the kernel's root writes the module itself.
    write(
        &root,
        "architecture.yaml",
        &MANIFEST.replace("\"crates/kernel/**\"", "\"crates/kernel/src/lib.rs\""),
    );
    let app = "crates/app/src/lib.rs";
    write(&root, app, "use kernel::bus::Bus;\npub type One = Bus;\n");
    serve(&root, &ROOTS, |client| {
        let before = client.published();
        assert_eq!(before, expected(&root, &owned(&ROOTS)));
        assert_eq!(client.at(&root, app).len(), 1);

        let moved = "pub mod bus {\n    pub struct Bus;\n}\n";
        opened(
            client,
            &Client::uri(&root, "crates/kernel/src/lib.rs"),
            moved,
        );
        client.sync();
        assert!(client.at(&root, app).is_empty());
        let typed = client.published();
        write(&root, "crates/kernel/src/lib.rs", moved);
        assert_eq!(typed, expected(&root, &owned(&ROOTS)));
    });
}

/// A campaign over a command's report and one over a command's number, beside `no-fetch`.
#[cfg(unix)]
fn with_commands(root: &Path) {
    let campaigns = r#"campaigns:
  type-errors:
    why: The strict tsconfig cannot land.
    how: Fix the type.
    scope: ["src/**"]
    staleAfter: 30d
    objectives:
      tsc:
        intent: Nothing fails to check.
        holdout: match
        match: { report: { command: sh report.sh, format: tsc } }
        probes: { fires: [{ path: src/a.ts, report: [{ line: 1, code: TS1, message: m }] }] }
"#;
    write(
        root,
        "architecture.yaml",
        &MANIFEST.replace("campaigns:\n", campaigns),
    );
    write(
        root,
        "report.sh",
        "echo ran >> runs.log\ncat errors.txt\nexit 2\n",
    );
    write(root, "errors.txt", "src/fine.ts(1,14): error TS1: no.\n");
}

#[cfg(unix)]
fn runs(root: &Path) -> usize {
    std::fs::read_to_string(root.join("runs.log")).map_or(0, |text| text.lines().count())
}

/// Waits for what a thread of the server brings about.
fn until(client: &mut Client, what: &str, mut holds: impl FnMut(&Client) -> bool) {
    let start = Instant::now();
    while !holds(client) {
        assert!(start.elapsed() < Duration::from_secs(30), "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
        client.sync();
    }
}

#[cfg(unix)]
#[test]
fn a_command_runs_when_a_document_is_saved_and_never_when_it_is_typed_in() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    let code = "campaign/type-errors/tsc";
    serve(&root, &ROOTS, |client| {
        until(client, "the first report", |client| {
            !with_code(client.at(&root, "src/fine.ts"), code).is_empty()
        });
        assert_eq!(runs(&root), 1);
        let first = client.published();

        // Typing judges the other campaigns, and leaves this one's findings where they were.
        let uri = Client::uri(&root, "src/fine.ts");
        for line in 0..5 {
            opened(
                client,
                &uri,
                &format!("{}fetch({line});\n", "\n".repeat(line)),
            );
            client.sync();
        }
        let held = with_code(client.at(&root, "src/fine.ts"), code);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].range.start.line, 0);
        assert_eq!(
            with_code(client.at(&root, "src/fine.ts"), "campaign/no-fetch/fetches").len(),
            1
        );
        // Nor does a file changing on the disk: a command that writes one would run for ever.
        watched(client, &root, "src/old.ts", FileChangeType::CHANGED);
        client.sync();
        assert_eq!(runs(&root), 1);

        // Saved, the command is asked again, and its answer replaces the last.
        write(&root, "errors.txt", "src/old.ts(2,1): error TS1: no.\n");
        saved(client, &root, "src/fine.ts");
        until(client, "the second report", |client| {
            !with_code(client.at(&root, "src/old.ts"), code).is_empty()
        });
        assert!(with_code(client.at(&root, "src/fine.ts"), code).is_empty());
        assert_eq!(runs(&root), 2);

        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();
        let published = client.published();
        assert_ne!(published, first);
        assert_eq!(published, expected(&root, &owned(&ROOTS)));
    });
}

#[cfg(unix)]
#[test]
fn a_command_still_running_holds_nothing_up_and_the_manifest_says_it_is_awaited() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    write(
        &root,
        "report.sh",
        "echo ran >> runs.log\nwhile [ ! -f go ]; do sleep 0.01; done\ncat errors.txt\n",
    );
    let code = "campaign/type-errors/tsc";
    serve(&root, &ROOTS, |client| {
        let waiting = |client: &Client| {
            with_code(
                client.at(&root, "architecture.yaml"),
                "campaign/type-errors",
            )
            .iter()
            .any(|one| {
                one.severity == Some(DiagnosticSeverity::INFORMATION)
                    && one.message.contains("sh report.sh")
            })
        };
        assert!(waiting(client));
        // Everything else is judged meanwhile.
        assert!(!client.at(&root, "src/new.ts").is_empty());
        // Saved three times while it runs: run once more, not three times.
        for _ in 0..3 {
            saved(client, &root, "src/fine.ts");
            client.sync();
        }
        until(client, "the first run", |_| runs(&root) == 1);
        write(&root, "go", "");
        until(client, "the report", |client| {
            !with_code(client.at(&root, "src/fine.ts"), code).is_empty()
        });
        assert!(!waiting(client));
        assert_eq!(runs(&root), 2);
    });
}

#[cfg(unix)]
#[test]
fn a_server_told_to_run_no_command_runs_none_and_says_which_campaign_it_leaves() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    let options: Value = json!({ "roots": ROOTS, "commands": false });
    serve_with(&root, &options, |client| {
        saved(client, &root, "src/fine.ts");
        client.sync();
        let said = with_code(
            client.at(&root, "architecture.yaml"),
            "campaign/type-errors",
        )
        .iter()
        .map(|one| one.message.clone())
        .collect::<Vec<_>>();
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("commands: false"), "{said:?}");
        assert!(client.published().iter().any(|(_, key)| {
            key.strip_prefix(LEDGERED)
                .unwrap_or(key)
                .starts_with("campaign|campaign/no-fetch")
        }));
    });
    assert_eq!(runs(&root), 0);
}

#[cfg(unix)]
#[test]
fn a_report_file_is_read_again_when_it_is_written() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    let manifest = std::fs::read_to_string(root.join("architecture.yaml")).unwrap();
    write(
        &root,
        "architecture.yaml",
        &manifest.replace("command: sh report.sh", "file: errors.txt"),
    );
    let code = "campaign/type-errors/tsc";
    serve(&root, &ROOTS, |client| {
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
        assert_eq!(with_code(client.at(&root, "src/fine.ts"), code).len(), 1);
        write(&root, "errors.txt", "src/old.ts(2,1): error TS1: no.\n");
        watched(client, &root, "errors.txt", FileChangeType::CHANGED);
        client.sync();
        assert!(with_code(client.at(&root, "src/fine.ts"), code).is_empty());
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}
