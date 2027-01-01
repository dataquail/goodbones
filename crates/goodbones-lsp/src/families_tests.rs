//! The campaigns and cargo families in the server, and the Rust pack under it: held to `check`
//! as `tests.rs` holds the rest, and to when they are judged. A command a campaign names appends
//! a line to a log here, so that how often it ran can be read.

use std::path::Path;
use std::time::{Duration, Instant};

use lsp_types::{Diagnostic, DiagnosticSeverity, FileChangeType, NumberOrString};
use serde_json::{Value, json};

use crate::tests::{
    Client, LEDGERED, errors_at, expected, opened, owned, root_of, serve, serve_as, serve_with,
    watched, write,
};

pub(crate) const ROOTS: [&str; 2] = ["src", "crates"];

pub(crate) const MANIFEST: &str = r#"resolve:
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

pub(crate) const LEDGER: &str = ".ledgers/no-fetch/fetches.json";

pub(crate) fn fixture() -> tempfile::TempDir {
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

pub(crate) fn with_code<'d>(diagnostics: &'d [Diagnostic], code: &str) -> Vec<&'d Diagnostic> {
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

pub(crate) fn saved(client: &Client, root: &Path, file: &str) {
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

        // The command is over the roots of the settings, as `check` prints it over its own.
        let said = with_code(client.at(&root, "architecture.yaml"), "campaign/no-fetch");
        let command = "goodbones objectives concede no-fetch/fetches --reason \"<why>\" src crates";
        assert!(
            said.iter().any(|one| one.message.contains(command)),
            "{said:?}"
        );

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

        // One that is there and cannot be read is no more "no ledger yet" than a broken one.
        std::fs::remove_file(root.join(LEDGER)).unwrap();
        std::fs::create_dir(root.join(LEDGER)).unwrap();
        watched(client, &root, LEDGER, FileChangeType::CHANGED);
        client.sync();
        let said = errors_at(client, &root, "architecture.yaml");
        assert_eq!(said.len(), 1);
        assert!(said[0].message.contains("cannot be read"), "{said:?}");
        assert!(said[0].message.contains(LEDGER), "{said:?}");

        // The whole folder going is one event, beside one that already asks for a reload.
        std::fs::remove_dir_all(root.join(".ledgers")).unwrap();
        watched(client, &root, "src/new.ts", FileChangeType::CREATED);
        watched(client, &root, ".ledgers", FileChangeType::DELETED);
        client.sync();
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_file_that_does_not_parse_holds_its_campaign_and_calls_no_holdout_cleared() {
    let dir = fixture();
    let root = root_of(&dir);
    write(
        &root,
        LEDGER,
        &ledger(&["src/new.ts#load#b1cbe110", "src/old.ts##328acefb"]),
    );
    let broken = "export const a = ;\nfetch(a);\n";
    let whole = std::fs::read_to_string(root.join("src/old.ts")).unwrap();
    serve(&root, &ROOTS, |client| {
        let on_manifest = |client: &Client| {
            with_code(client.at(&root, "architecture.yaml"), "campaign/no-fetch")
                .iter()
                .map(|one| (one.severity, one.message.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(on_manifest(client), []);

        // Typed into a document read before, it keeps the facts it had, and holds nothing.
        let uri = Client::uri(&root, "src/old.ts");
        opened(client, &uri, broken);
        client.sync();
        assert_eq!(on_manifest(client), []);

        // Saved so and closed, it is what the disk says, and the campaign is held as `check`
        // holds it.
        write(&root, "src/old.ts", broken);
        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();
        let said = on_manifest(client);
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0].0, Some(DiagnosticSeverity::ERROR));
        assert!(said[0].1.contains("no-fetch is held"), "{said:?}");

        write(&root, "src/old.ts", &whole);
        watched(client, &root, "src/old.ts", FileChangeType::CHANGED);
        client.sync();
        assert_eq!(on_manifest(client), []);
    });
}

#[test]
fn a_script_typed_into_a_component_holds_no_campaign_until_it_is_saved() {
    let dir = fixture();
    let root = root_of(&dir);
    let whole = "<script>\nexport const load = () => fetch(2);\n</script>\n";
    // Its tag never ends, before a script that does.
    let typed = format!("<script module>\nexport const b = 1;\n{whole}");
    write(&root, "src/card.svelte", whole);
    serve(&root, &ROOTS, |client| {
        let held = |client: &Client| {
            let on_manifest = client.at(&root, "architecture.yaml");
            with_code(on_manifest, "campaign/no-fetch")
                .iter()
                .filter(|one| one.message.contains("is held"))
                .count()
        };
        assert_eq!(held(client), 0);
        let uri = Client::uri(&root, "src/card.svelte");
        opened(client, &uri, whole);
        client.sync();
        opened(client, &uri, &typed);
        client.sync();
        assert_eq!(held(client), 0);

        write(&root, "src/card.svelte", &typed);
        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();
        assert_eq!(held(client), 1);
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
pub(crate) fn until(client: &mut Client, what: &str, mut holds: impl FnMut(&Client) -> bool) {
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
        until(client, "the one more run", |_| runs(&root) == 2);
        std::thread::sleep(Duration::from_millis(100));
        client.sync();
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

#[cfg(unix)]
const TSC: &str = "campaign/type-errors/tsc";

/// Replaces the manifest on the disk, and says so.
#[cfg(unix)]
fn rewrite(client: &mut Client, root: &Path, from: &str, to: &str) {
    let manifest = std::fs::read_to_string(root.join("architecture.yaml")).unwrap();
    assert!(manifest.contains(from), "{from}");
    write(root, "architecture.yaml", &manifest.replace(from, to));
    watched(client, root, "architecture.yaml", FileChangeType::CHANGED);
    client.sync();
}

/// The report's script, waiting for a file named `go` before it answers.
#[cfg(unix)]
const GATED: &str =
    "echo ran >> runs.log\nwhile [ ! -f go ]; do sleep 0.01; done\ncat errors.txt\n";

#[cfg(unix)]
fn reported(client: &Client, root: &Path) -> bool {
    !with_code(client.at(root, "src/fine.ts"), TSC).is_empty()
}

#[cfg(unix)]
#[test]
fn a_mistake_in_another_option_does_not_let_commands_run() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    // `packages` is walked then, so that there is a walk to make.
    std::fs::create_dir(root.join("packages")).unwrap();
    for options in [
        json!({ "roots": "src", "commands": false }),
        json!({ "roots": ["src"], "commands": "false" }),
        json!("commands: false"),
    ] {
        serve_with(&root, &options, |client| {
            saved(client, &root, "src/fine.ts");
            client.sync();
            assert_eq!(client.shown.len(), 1, "{options}: {:?}", client.shown);
        });
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(runs(&root), 0);
}

#[cfg(unix)]
#[test]
fn a_rust_edit_typed_while_a_command_runs_does_not_run_it_again() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    write(&root, "report.sh", GATED);
    serve(&root, &ROOTS, |client| {
        let kernel = Client::uri(&root, "crates/kernel/src/lib.rs");
        for text in ["pub mod bus {\n    pub struct Bus;\n}\n", "pub mod bus;\n"] {
            opened(client, &kernel, text);
            client.sync();
        }
        write(&root, "go", "");
        until(client, "the report", |client| reported(client, &root));
        std::thread::sleep(Duration::from_millis(100));
        client.sync();
        assert_eq!(runs(&root), 1);
    });
}

#[cfg(unix)]
#[test]
fn a_save_while_the_policy_does_not_load_is_not_forgotten() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    serve(&root, &ROOTS, |client| {
        until(client, "the first report", |client| reported(client, &root));
        rewrite(client, &root, "tree:\n", "tree: 7\ntrees:\n");
        assert!(!reported(client, &root));
        write(&root, "errors.txt", "src/old.ts(2,1): error TS1: no.\n");
        saved(client, &root, "src/fine.ts");
        client.sync();
        assert_eq!(runs(&root), 1);
        rewrite(client, &root, "tree: 7\ntrees:\n", "tree:\n");
        until(client, "the second report", |client| {
            !with_code(client.at(&root, "src/old.ts"), TSC).is_empty()
        });
        assert_eq!(runs(&root), 2);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[cfg(unix)]
#[test]
fn a_command_changed_and_changed_back_has_its_answer() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    write(&root, "other.sh", "echo other >> other.log\nsleep 600\n");
    serve(&root, &ROOTS, |client| {
        until(client, "the first report", |client| reported(client, &root));
        rewrite(
            client,
            &root,
            "command: sh report.sh",
            "command: sh other.sh",
        );
        until(client, "the other", |_| root.join("other.log").exists());
        rewrite(
            client,
            &root,
            "command: sh other.sh",
            "command: sh report.sh",
        );
        assert!(reported(client, &root));
        assert!(!said_to_wait(client, &root));
        assert_eq!(runs(&root), 1);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[cfg(unix)]
fn said_to_wait(client: &Client, root: &Path) -> bool {
    with_code(client.at(root, "architecture.yaml"), "campaign/type-errors")
        .iter()
        .any(|one| one.message.contains("is judged once"))
}

#[cfg(unix)]
#[test]
fn saving_without_pause_does_not_starve_the_report() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    write(
        &root,
        "report.sh",
        "echo ran >> runs.log\nsleep 0.05\ncat errors.txt\n",
    );
    serve(&root, &ROOTS, |client| {
        let start = Instant::now();
        while !reported(client, &root) {
            assert!(start.elapsed() < Duration::from_secs(30), "starved");
            saved(client, &root, "src/fine.ts");
            client.sync();
        }
    });
}

#[cfg(unix)]
#[test]
fn a_command_that_never_ends_is_killed_once_the_manifest_does_not_name_it() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    write(
        &root,
        "hangs.sh",
        "sleep 600 & echo $! > pid.tmp; mv pid.tmp pid; wait\n",
    );
    rewrite_quietly(&root, "command: sh report.sh", "command: sh hangs.sh");
    serve(&root, &ROOTS, |client| {
        until(client, "it starts", |_| root.join("pid").exists());
        assert!(alive(&root));
        assert!(said_to_wait(client, &root));
        rewrite(
            client,
            &root,
            "command: sh hangs.sh",
            "command: sh report.sh",
        );
        until(client, "the one named now", |client| {
            reported(client, &root)
        });
        until(client, "the other is gone", |_| !alive(&root));
    });
}

#[cfg(unix)]
fn rewrite_quietly(root: &Path, from: &str, to: &str) {
    let manifest = std::fs::read_to_string(root.join("architecture.yaml")).unwrap();
    assert!(manifest.contains(from), "{from}");
    write(root, "architecture.yaml", &manifest.replace(from, to));
}

/// Whether the process whose number `pid` holds is still there.
#[cfg(unix)]
fn alive(root: &Path) -> bool {
    let pid = std::fs::read_to_string(root.join("pid")).unwrap();
    let out = std::process::Command::new("ps")
        .args(["-o", "state=", "-p", pid.trim()])
        .output()
        .unwrap();
    !out.stdout.is_empty() && !out.stdout.starts_with(b"Z")
}

#[cfg(unix)]
#[test]
fn a_policy_loaded_by_an_evaluation_is_the_one_run_and_watched_for() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        assert!(!client.registered.contains_key("goodbones-campaign-files"));
        // On the disk with its event still to come, when an edit loads the policy again.
        with_commands(&root);
        rewrite_quietly(
            &root,
            "match: { report: { command: sh report.sh, format: tsc } }",
            "match: { any: [{ report: { command: sh report.sh, format: tsc } }, { report: { file: more.txt, format: tsc } }] }",
        );
        write(&root, "more.txt", "");
        opened(
            client,
            &Client::uri(&root, "crates/kernel/src/lib.rs"),
            "pub mod bus {\n    pub struct Bus;\n}\n",
        );
        client.sync();
        assert!(client.registered.contains_key("goodbones-campaign-files"));
        until(client, "the report", |client| reported(client, &root));
        assert_eq!(runs(&root), 1);
    });
}

#[cfg(unix)]
#[test]
fn what_a_campaign_no_longer_asks_goes_while_its_command_still_runs() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    serve(&root, &ROOTS, |client| {
        until(client, "the first report", |client| reported(client, &root));
        // The next run answers only once it is let.
        write(&root, "report.sh", GATED);
        saved(client, &root, "src/fine.ts");
        until(client, "the second run", |_| runs(&root) == 2);
        assert!(reported(client, &root));

        // The same command, for another objective: the first one's findings are nobody's.
        rewrite(client, &root, "      tsc:\n", "      checks:\n");
        assert!(!reported(client, &root));
        rewrite(client, &root, "      checks:\n", "      tsc:\n");
        // The campaign gone, all it held goes, and its command with it.
        rewrite(client, &root, "  type-errors:\n", "  other-errors:\n");
        assert!(
            with_code(
                client.at(&root, "architecture.yaml"),
                "campaign/type-errors"
            )
            .is_empty()
        );
        write(&root, "go", "");
    });
}

#[cfg(unix)]
#[test]
fn a_ledger_is_held_to_the_answers_there_are_without_waiting_for_a_command() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    serve(&root, &ROOTS, |client| {
        until(client, "the first report", |client| reported(client, &root));
        let severity = |client: &Client| {
            with_code(client.at(&root, "src/fine.ts"), TSC)
                .first()
                .and_then(|one| one.severity)
        };
        assert_eq!(severity(client), Some(DiagnosticSeverity::ERROR));
        let entry = client
            .published()
            .into_iter()
            .find_map(|(_, key)| Some(key.split_once("src/fine.ts|")?.1.to_owned()))
            .unwrap();
        // Run again for the ledger, and never to answer.
        write(&root, "report.sh", GATED);
        let held = ledger(&[&format!("src/fine.ts#{entry}")])
            .replace("no-fetch", "type-errors")
            .replace("\"fetches\"", "\"tsc\"");
        write(&root, ".ledgers/type-errors/tsc.json", &held);
        watched(
            client,
            &root,
            ".ledgers/type-errors/tsc.json",
            FileChangeType::CREATED,
        );
        client.sync();
        assert_eq!(severity(client), Some(DiagnosticSeverity::INFORMATION));
    });
}

#[cfg(unix)]
#[test]
fn a_campaign_over_a_report_file_follows_the_sources_on_the_disk() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    rewrite_quietly(&root, "command: sh report.sh", "file: errors.txt");
    serve(&root, &ROOTS, |client| {
        let before = client.published();
        // The diagnostic is now in another declaration, which is what it is ledgered by.
        write(&root, "src/fine.ts", "export function other() {}\n");
        watched(client, &root, "src/fine.ts", FileChangeType::CHANGED);
        client.sync();
        assert_ne!(client.published(), before);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_crate_folder_that_goes_takes_its_findings_along() {
    let dir = fixture();
    let root = root_of(&dir);
    // The crates are outside what is walked: only the workspace's index knows of them.
    write(
        &root,
        "architecture.yaml",
        &MANIFEST.replace("    - { files: \"^crates/\", language: rust }\n", ""),
    );
    serve(&root, &["src"], |client| {
        assert!(!client.at(&root, "crates/app/Cargo.toml").is_empty());
        std::fs::remove_dir_all(root.join("crates/app")).unwrap();
        watched(client, &root, "crates/app", FileChangeType::DELETED);
        client.sync();
        assert!(client.at(&root, "crates/app/Cargo.toml").is_empty());
        assert_eq!(client.published(), expected(&root, &owned(&["src"])));
    });
}

#[test]
fn a_crate_in_a_folder_named_as_an_output_is_followed_on_the_disk() {
    let dir = fixture();
    let root = root_of(&dir);
    let names = ["target", "build", "coverage", "dist"];
    for name in names {
        write(
            &root,
            &format!("crates/{name}/Cargo.toml"),
            &crate_of(name, ""),
        );
        write(&root, &format!("crates/{name}/src/lib.rs"), "");
    }
    serve(&root, &ROOTS, |client| {
        for name in names {
            let file = format!("crates/{name}/Cargo.toml");
            assert!(client.at(&root, &file).is_empty(), "{name}");
            write(&root, &file, &crate_of(name, "rand = \"1\"\n"));
            watched(client, &root, &file, FileChangeType::CHANGED);
            client.sync();
            assert_eq!(client.at(&root, &file).len(), 1, "{name}");
        }
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));

        // Gone and moved back in, each as one event.
        let away = root.join("away");
        for name in names {
            let folder = format!("crates/{name}");
            std::fs::rename(root.join(&folder), &away).unwrap();
            watched(client, &root, &folder, FileChangeType::DELETED);
            client.sync();
            let file = format!("{folder}/Cargo.toml");
            assert!(client.at(&root, &file).is_empty(), "{name}");
            std::fs::rename(&away, root.join(&folder)).unwrap();
            watched(client, &root, &folder, FileChangeType::CREATED);
            client.sync();
            assert_eq!(client.at(&root, &file).len(), 1, "{name}");
        }
    });
}

#[test]
fn a_half_typed_rust_file_keeps_its_findings_when_another_moves_the_workspace() {
    let dir = fixture();
    let root = root_of(&dir);
    let app = "crates/app/src/lib.rs";
    write(&root, app, "use kernel::Bus;\npub type One = Bus;\n");
    serve(&root, &ROOTS, |client| {
        assert!(client.at(&root, app).is_empty());
        let uri = Client::uri(&root, app);
        // Never saved so: the disk's text says nothing of it.
        opened(client, &uri, "use other::Thing;\npub type One = Thing;\n");
        client.sync();
        assert_eq!(client.at(&root, app).len(), 1);
        opened(client, &uri, "use other::Thing;\npub type One = \n");
        client.sync();
        assert_eq!(client.at(&root, app).len(), 1);
        for text in ["pub mod bus {\n    pub struct Bus;\n}\n", "pub mod bus;\n"] {
            opened(
                client,
                &Client::uri(&root, "crates/kernel/src/lib.rs"),
                text,
            );
            client.sync();
            assert_eq!(client.at(&root, app).len(), 1);
        }
        // Nor does a manifest that changes forget it.
        write(&root, "architecture.yaml", &format!("{MANIFEST}# more\n"));
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        client.sync();
        assert_eq!(client.at(&root, app).len(), 1);
    });
}

#[cfg(unix)]
#[test]
fn a_report_file_is_watched_by_a_pattern_that_matches_its_whole_path() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    rewrite_quietly(&root, "command: sh report.sh", "file: out/errors.txt");
    let options = json!({ "roots": ROOTS });
    let patterns = |client: &Client| {
        client.registered["goodbones-campaign-files"]["watchers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| one["globPattern"].clone())
            .collect::<Vec<Value>>()
    };
    serve_with(&root, &options, |client| {
        assert_eq!(patterns(client), [json!("**/out/errors.txt")]);
    });
    let able = json!({ "dynamicRegistration": true, "relativePatternSupport": true });
    serve_as(&root, &options, &able, |client| {
        let base = Client::uri(&root, "out");
        assert_eq!(
            patterns(client),
            [json!({ "baseUri": base, "pattern": "errors.txt" })]
        );
    });
}

#[test]
fn a_rust_workspace_no_scope_names_any_more_reads_no_file() {
    let dir = fixture();
    let root = root_of(&dir);
    // A second workspace takes `app`'s source for its own crate, which knows no `other`.
    write(
        &root,
        "alt/Cargo.toml",
        "[package]\nname = \"alt\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\npath = \"../crates/app/src/lib.rs\"\n",
    );
    let scope =
        "    - { files: \"^alt/\", language: rust, options: { manifest: alt/Cargo.toml } }\n";
    let before = MANIFEST.replace("  scopes:\n", &format!("  scopes:\n{scope}"));
    write(&root, "architecture.yaml", &before);
    serve(&root, &ROOTS, |client| {
        let with_both = client.published();
        assert_eq!(with_both, expected(&root, &owned(&ROOTS)));
        write(&root, "architecture.yaml", MANIFEST);
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        client.sync();
        assert_ne!(client.published(), with_both);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[cfg(unix)]
#[test]
fn an_option_nobody_reads_runs_no_command_and_is_named() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    for (options, key) in [
        (json!({ "roots": ROOTS, "command": false }), "command"),
        (json!({ "roots": ROOTS, "Commands": false }), "Commands"),
        (
            json!({ "roots": ROOTS, "goodbones": { "commands": false } }),
            "goodbones",
        ),
    ] {
        serve_with(&root, &options, |client| {
            saved(client, &root, "src/fine.ts");
            client.sync();
            assert_eq!(client.shown.len(), 1, "{options}");
            assert!(client.shown[0].contains(&format!("\"{key}\"")));
        });
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(runs(&root), 0);
}

/// Waits until the command has run `count` times, and then long enough for one more to show.
#[cfg(unix)]
fn runs_settle_at(client: &mut Client, root: &Path, count: usize) {
    until(client, "the run", |_| runs(root) >= count);
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(10));
        client.sync();
    }
    assert_eq!(runs(root), count);
}

#[cfg(unix)]
#[test]
fn a_ledger_saved_and_then_heard_of_runs_a_command_once() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    serve(&root, &ROOTS, |client| {
        runs_settle_at(client, &root, 1);
        write(
            &root,
            LEDGER,
            &ledger(&["src/new.ts#load#b1cbe110", "src/old.ts##328acefb"]),
        );
        saved(client, &root, LEDGER);
        runs_settle_at(client, &root, 2);
        watched(client, &root, LEDGER, FileChangeType::CHANGED);
        runs_settle_at(client, &root, 2);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[cfg(unix)]
#[test]
fn a_command_that_writes_among_the_ledgers_does_not_start_itself() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    let other = ".ledgers/last-run.json";
    write(
        &root,
        "report.sh",
        "echo ran >> runs.log\ndate +%s%N > .ledgers/last-run.json\ncat errors.txt\n",
    );
    serve(&root, &ROOTS, |client| {
        runs_settle_at(client, &root, 1);
        for _ in 0..3 {
            watched(client, &root, other, FileChangeType::CHANGED);
            runs_settle_at(client, &root, 1);
        }
        // One that writes a ledger anew each time it runs is run once for that.
        write(
            &root,
            "report.sh",
            "echo ran >> runs.log\nwc -l runs.log > .ledgers/type-errors/note.json\ncat errors.txt\n",
        );
        std::fs::create_dir_all(root.join(".ledgers/type-errors")).unwrap();
        saved(client, &root, "report.sh");
        runs_settle_at(client, &root, 3);
        watched(
            client,
            &root,
            ".ledgers/type-errors/note.json",
            FileChangeType::CHANGED,
        );
        runs_settle_at(client, &root, 3);
    });
}

#[cfg(unix)]
#[test]
fn a_ledger_that_moves_while_the_manifest_does_not_parse_is_not_forgotten() {
    let dir = fixture();
    let root = root_of(&dir);
    with_commands(&root);
    serve(&root, &ROOTS, |client| {
        runs_settle_at(client, &root, 1);
        rewrite(client, &root, "tree:\n", "tree: [\n");
        assert!(!reported(client, &root));
        write(
            &root,
            LEDGER,
            &ledger(&["src/new.ts#load#b1cbe110", "src/old.ts##328acefb"]),
        );
        watched(client, &root, LEDGER, FileChangeType::CHANGED);
        client.sync();
        assert_eq!(runs(&root), 1);
        rewrite(client, &root, "tree: [\n", "tree:\n");
        runs_settle_at(client, &root, 2);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[cfg(unix)]
#[test]
fn a_report_file_is_followed_outside_the_repository_and_in_a_folder_replaced_whole() {
    for report in ["../out/errors.txt", "build/errors.txt"] {
        let dir = tempfile::tempdir().unwrap();
        let root = root_of(&dir).join("repository");
        std::fs::rename(root_of(&fixture()), &root).unwrap();
        with_commands(&root);
        rewrite_quietly(&root, "command: sh report.sh", &format!("file: {report}"));
        let at = |line: &str| write(&root, report, line);
        at("src/fine.ts(1,14): error TS1: no.\n");
        serve(&root, &ROOTS, |client| {
            assert!(reported(client, &root), "{report}");
            at("src/old.ts(2,1): error TS1: no.\n");
            // The outside one is heard of itself, and the build as the one folder it is.
            let heard = report.strip_suffix("/errors.txt").unwrap();
            let heard = if heard == "build" { heard } else { report };
            watched(client, &root, heard, FileChangeType::CHANGED);
            client.sync();
            assert!(!reported(client, &root), "{report}");
            assert_eq!(with_code(client.at(&root, "src/old.ts"), TSC).len(), 1);
        });
    }
}
