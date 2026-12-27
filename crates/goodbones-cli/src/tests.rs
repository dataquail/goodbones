//! `run` over a repository on disk, with the terminal and the writer faked.

use std::path::Path;

use goodbones_browse::testing::PageFake;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::author_fake::AuthorFake;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::git_fake::GitFake;
use goodbones_cargo::testing::CargoWorkspaceFake;
use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::ports::Language;
use goodbones_typescript::typescript_language;

use crate::domain::CliFailure;
use crate::host::Host;
use crate::infrastructure::{
    FileWriterFake, FileWriterLive, OpenerFake, TerminalFake, WorkspaceLive,
};
use crate::run::run;

pub(crate) fn write(root: &Path, file: &str, text: &str) {
    let at = root.join(file);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
}

fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "tsconfig.json",
        r#"{ "compilerOptions": { "module": "NodeNext" } }"#,
    );
    for one in ["a", "b"] {
        write(
            root,
            &format!("src/{one}/domain/x.ts"),
            "export const x = 1;\n",
        );
        write(
            root,
            &format!("src/{one}/app/y.ts"),
            "import { x } from \"../domain/x.js\";\nexport const y = x;\n",
        );
    }
    dir
}

/// Runs `argv` in `root` with a terminal answering `answers`, and answers what it printed.
pub(crate) fn invoke(
    root: &Path,
    argv: &[&str],
    answers: &[bool],
    fake_writer: bool,
) -> (Result<(), CliFailure>, TerminalFake, FileWriterFake) {
    invoke_by(root, None, argv, answers, fake_writer)
}

/// [`invoke`], by the manifest at `config`, as `ARCHITECTURE_CONFIG` names one.
pub(crate) fn invoke_by(
    root: &Path,
    config: Option<&str>,
    argv: &[&str],
    answers: &[bool],
    fake_writer: bool,
) -> (Result<(), CliFailure>, TerminalFake, FileWriterFake) {
    let repo_root = root.canonicalize().unwrap().to_string_lossy().into_owned();
    let file_system = FileSystemLive::new(&repo_root);
    let packs = crate::composition::packs(&file_system);
    let languages = packs.languages();
    let cargo = packs.cargo_workspace();
    let collation = Collation::root();
    let author = AuthorFake(Some("me@example.com".to_owned()));
    let workspace = WorkspaceLive::new(repo_root.clone(), &collation);
    let terminal = TerminalFake::answering(answers);
    let writer = FileWriterFake::default();
    let result = {
        let host = Host {
            repo_root,
            languages: &languages,
            file_system: &file_system,
            workspace: &workspace,
            cargo: &cargo,
            writer: if fake_writer {
                &writer
            } else {
                &FileWriterLive
            },
            terminal: &terminal,
            author: &author,
            git: &GitFake::default(),
            collation: &collation,
            config: config.map(str::to_owned),
            now: None,
            page: &PageFake::of(&[("index.html", "<html>")]),
            opener: &OpenerFake::default(),
            clock: 1_797_552_000_000.0,
        };
        let argv: Vec<String> = argv.iter().map(|one| (*one).to_owned()).collect();
        run(&host, &argv)
    };
    (result, terminal, writer)
}

#[test]
fn init_writes_a_starter_and_refuses_to_overwrite_it() {
    let dir = repository();
    let (result, terminal, _) = invoke(dir.path(), &["init"], &[], false);
    assert_eq!(result, Ok(()));
    assert!(
        terminal
            .stdout
            .borrow()
            .starts_with("wrote architecture.yaml.\n")
    );
    let (result, _, _) = invoke(dir.path(), &["init"], &[], false);
    assert_eq!(
        result.unwrap_err().message,
        "architecture.yaml already exists. `init` writes a starter manifest for a repository that has none, and does not overwrite one."
    );
}

#[test]
fn infer_asks_and_a_declined_group_is_not_asked_again() {
    let dir = repository();
    let (result, terminal, writer) = invoke(dir.path(), &["infer", "--write"], &[false], true);
    assert_eq!(result, Ok(()));
    let questions = terminal.questions.borrow();
    assert_eq!(questions.len(), 1, "{questions:?}");
    assert!(questions[0].contains("src/: a, b each have"));
    let written = writer.written.borrow();
    assert_eq!(written.len(), 1);
    assert!(written[0].1.contains("inferred on 2026-12-18"));
    assert!(written[0].1.contains("\n  src/:\n"));
    assert!(
        terminal.stderr.borrow()[0].starts_with("wrote architecture.yaml. 4 files under src: ")
    );
    assert_eq!(terminal.stdout.borrow().as_str(), "");
}

#[test]
fn infer_asks_apart_whether_to_tighten_what_one_may_reach_in_another() {
    let dir = tempfile::tempdir().unwrap();
    for (at, text) in [
        ("tsconfig.json", "{}"),
        (
            "src/modules/auth/index.ts",
            "import { login } from \"./commands/login.handler.ts\";\nexport { login };\n",
        ),
        (
            "src/modules/auth/commands/login.handler.ts",
            "export const login = 1;\n",
        ),
        (
            "src/modules/billing/index.ts",
            "import { charge } from \"./commands/charge.handler.ts\";\nexport { charge };\n",
        ),
        (
            "src/modules/billing/commands/charge.handler.ts",
            "import { login } from \"../../auth/index.ts\";\nexport const charge = login;\n",
        ),
    ] {
        write(dir.path(), at, text);
    }
    for (tighten, holds, lacks) in [
        (true, "src/modules/*/index.ts", "src/modules/*/**"),
        (false, "src/modules/*/**", "src/modules/*/index.ts"),
    ] {
        let (result, terminal, writer) =
            invoke(dir.path(), &["infer", "--write"], &[true, tighten], true);
        assert_eq!(result, Ok(()));
        let questions = terminal.questions.borrow();
        assert_eq!(questions.len(), 2, "{questions:?}");
        assert!(questions[0].contains("auth, billing"));
        assert!(questions[0].contains("as one node, src/modules/{module}/?"));
        assert!(questions[1].contains("src/modules/*/index.ts"));
        let written = writer.written.borrow();
        assert!(written[0].1.contains("\"{module}/\":"), "{}", written[0].1);
        assert!(written[0].1.contains(holds), "{}", written[0].1);
        assert!(!written[0].1.contains(lacks), "{}", written[0].1);
    }
    // No to the first, and the second is not asked.
    let (result, terminal, writer) = invoke(dir.path(), &["infer", "--write"], &[false], true);
    assert_eq!(result, Ok(()));
    assert_eq!(terminal.questions.borrow().len(), 1);
    let written = writer.written.borrow();
    assert!(!written[0].1.contains("{module}"), "{}", written[0].1);
}

#[test]
fn an_inferred_manifest_checks_clean() {
    let dir = repository();
    let (result, _, _) = invoke(dir.path(), &["infer", "--yes", "--write"], &[], false);
    assert_eq!(result, Ok(()));
    let (result, terminal, _) = invoke(dir.path(), &["check", "src"], &[], false);
    assert_eq!(result, Ok(()));
    assert!(
        terminal
            .stdout
            .borrow()
            .ends_with("\n4 files, 0 violations\n")
    );
}

/// A baseline that is there and cannot be read is taken for empty, and said on stderr; an absent
/// one says nothing. As the TypeScript bin says it.
#[test]
fn a_baseline_that_cannot_be_read_is_said_and_taken_for_empty() {
    let dir = repository();
    let root = dir.path();
    write(
        root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }] }\nbaseline: .architecture-baseline.json\ntree: {}\n",
    );
    let (result, terminal, _) = invoke(root, &["check", "src", "--json"], &[], false);
    assert_eq!(result, Ok(()));
    assert!(terminal.stderr.borrow().is_empty());

    write(root, ".architecture-baseline.json", "{");
    let (result, terminal, _) = invoke(root, &["check", "src", "--json"], &[], false);
    assert_eq!(result, Ok(()));
    assert_eq!(
        terminal.stderr.borrow().as_slice(),
        [
            "warning: the baseline .architecture-baseline.json cannot be read, so it carries nothing and every violation reports: it is not JSON"
        ]
    );

    let (result, terminal, _) = invoke(root, &["baseline", "src"], &[], false);
    assert_eq!(result, Ok(()));
    assert_eq!(
        terminal.stderr.borrow().as_slice(),
        [
            "warning: the baseline .architecture-baseline.json cannot be read, so it is written anew from the tree: it is not JSON"
        ]
    );
    let (_, terminal, _) = invoke(root, &["conformance", "src", "--json"], &[], false);
    assert!(terminal.stderr.borrow().is_empty());
}

const CAMPAIGN: &str = r#"
resolve: { scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }] }
tree: {}
campaigns:
  no-throw:
    why: w
    how: h
    scope: ["src/**"]
    staleAfter: 30d
    objectives:
      throws:
        intent: Nothing throws. At all.
        holdout: match
        match: { syntax: { pattern: throw $X } }
        probes: { fires: [{ path: src/a.ts, source: "throw 1;" }] }
"#;

#[test]
fn a_campaign_is_checked_measured_and_explained() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "tsconfig.json", "{}");
    write(root, "architecture.yaml", CAMPAIGN);
    write(root, "src/a.ts", "export function f() {\n  throw 1;\n}\n");

    let (result, terminal, _) = invoke(root, &["check", "src"], &[], false);
    let text = terminal.stdout.take();
    assert!(result.unwrap_err().message.contains("no-throw"), "{text}");
    assert!(
        text.contains("  goodbones objectives clear no-throw"),
        "{text}"
    );

    let (result, terminal, _) = invoke(root, &["conformance", "src"], &[], false);
    assert_eq!(result, Ok(()));
    let text = terminal.stdout.take();
    assert!(text.contains("campaigns: 1 campaign\n"), "{text}");

    let (result, terminal, _) = invoke(root, &["explain", "src/a.ts", "src"], &[], false);
    assert_eq!(result, Ok(()));
    let text = terminal.stdout.take();
    assert!(
        text.contains("Nothing throws. (match; fires here)"),
        "{text}"
    );

    let (result, terminal, _) = invoke(root, &["objectives", "clear", "src"], &[], false);
    assert_eq!(result, Ok(()));
    assert_eq!(
        terminal.stdout.take(),
        "no-throw/throws: 1 sector entered (scope); 1 holdout left.\n"
    );
    let (result, _, _) = invoke(root, &["check", "src"], &[], false);
    assert_eq!(result, Ok(()));
}

#[test]
fn a_syntax_term_over_rust_names_the_missing_grammar() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "Cargo.toml", "[package]\nname = \"a\"\n");
    write(root, "src/lib.rs", "");
    let manifest = CAMPAIGN
        .replace(
            "language: typescript, options: { tsconfig: tsconfig.json }",
            "language: rust",
        )
        .replace("src/a.ts", "src/lib.rs");
    write(root, "architecture.yaml", &manifest);
    let (result, _, _) = invoke(root, &["check", "src"], &[], false);
    let message = result.unwrap_err().message;
    assert!(
        message.contains("campaign/no-throw/throws (src/lib.rs: no rust grammar is compiled in)"),
        "{message}"
    );
    assert!(!message.contains("install"), "{message}");
}

#[test]
fn the_flags_are_refused_as_the_typescript_bin_refuses_them() {
    let dir = repository();
    let (result, _, _) = invoke(dir.path(), &["conformance", "--against"], &[], false);
    assert_eq!(
        result.unwrap_err().message,
        "--against needs a manifest path"
    );
    let (result, _, _) = invoke(dir.path(), &["check", "--against", "x.yaml"], &[], false);
    assert_eq!(
        result.unwrap_err().message,
        "--against is a `conformance` flag; check does not take it"
    );
    let (result, _, _) = invoke(dir.path(), &["check"], &[], false);
    assert!(
        result
            .unwrap_err()
            .message
            .contains("no architecture manifest found")
    );
}

#[test]
fn a_typescript_manifest_never_walks_the_rust_packs_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "tsconfig.json", "{}");
    write(root, "src/index.ts", "export const a = 1;\n");
    write(root, "src/native.rs", "pub fn a() {}\n");
    write(
        root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }] }\ntree: { src/: { message: closed, children: { index.ts: {} } } }\n",
    );
    let (result, terminal, _) = invoke(root, &["check", "src"], &[], false);
    assert_eq!(result, Ok(()), "{}", terminal.stdout.borrow());
    assert!(
        terminal
            .stdout
            .borrow()
            .ends_with("\n1 files, 0 violations\n")
    );
}

#[test]
fn a_typescript_manifest_names_the_rust_files_its_rules_are_stated_over() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "tsconfig.json", "{}");
    write(root, "src/index.ts", "export const a = 1;\n");
    write(root, "src/native.rs", "pub fn a() {}\n");
    write(
        root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }] }\ntree: { src/: { layout: open, imports: { message: m, allow: [\"src/**\"] }, children: {} } }\n",
    );
    let (result, terminal, _) = invoke(root, &["check", "src"], &[], false);
    let failure = result.unwrap_err().message;
    assert_eq!(failure, "files under a rule that no pack reads");
    let said = terminal.stdout.borrow();
    assert!(said.contains("\n1 files, 0 violations\n"), "{said}");
    assert!(
        said.contains(
            "  src/native.rs: under src/imports, and the resolve scope that covers it is for typescript"
        ),
        "{said}"
    );
}

#[test]
fn a_rust_manifest_walks_the_rust_packs_files_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "Cargo.toml", "[package]\nname = \"a\"\n");
    write(root, "src/lib.rs", "");
    write(root, "src/index.ts", "export const a = 1;\n");
    write(
        root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }] }\ntree: { src/: { message: closed, children: { lib.rs: {} } } }\n",
    );
    let (result, terminal, _) = invoke(root, &["check", "src"], &[], false);
    assert_eq!(result, Ok(()), "{}", terminal.stdout.borrow());
}

#[test]
fn infer_with_no_manifest_reads_typescript_packages_alone() {
    let infer = |cargo: bool| {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "tsconfig.json", "{}");
        write(root, "packages/a/package.json", "{}");
        write(root, "packages/a/src/x.ts", "export const x = 1;\n");
        write(root, "packages/b/y.ts", "export const y = 1;\n");
        if cargo {
            write(root, "packages/b/Cargo.toml", "[package]\nname = \"b\"\n");
            write(root, "packages/b/src/lib.rs", "");
            // A folder of Rust alone is no root of a TypeScript repository.
            write(root, "crates/c/src/lib.rs", "");
        }
        let (result, terminal, _) = invoke(root, &["infer", "--exhaustive"], &[], false);
        assert_eq!(result, Ok(()));
        terminal.stdout.take()
    };
    assert_eq!(infer(true), infer(false));
}

#[cfg(unix)]
#[test]
fn infer_fails_on_a_folder_it_cannot_walk_as_the_typescript_bin_does() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "tsconfig.json", "{}");
    write(root, "app/a.ts", "export const a = 1;\n");
    std::fs::create_dir_all(root.join("lib")).unwrap();
    std::os::unix::fs::symlink("nowhere.ts", root.join("lib/broken.ts")).unwrap();
    // A dangling link at the top is no folder, and no failure.
    std::os::unix::fs::symlink("nowhere", root.join("top")).unwrap();
    let (result, _, writer) = invoke(root, &["infer", "--exhaustive", "--write"], &[], true);
    let message = result.unwrap_err().message;
    assert!(
        message.starts_with("Error: ENOENT: no such file or directory, stat '")
            && message.ends_with("/lib/broken.ts'"),
        "{message}"
    );
    assert!(writer.written.borrow().is_empty());
}

#[test]
fn infer_writes_nothing_when_standard_input_ends_under_a_question() {
    let dir = repository();
    let root = dir.path().canonicalize().unwrap();
    let typescript = typescript_language();
    let languages: [&dyn Language; 1] = [&typescript];
    let cargo = CargoWorkspaceFake::default();
    let collation = Collation::root();
    let author = AuthorFake(Some("me@example.com".to_owned()));
    let repo_root = root.to_string_lossy().into_owned();
    let file_system = FileSystemLive::new(&repo_root);
    let workspace = WorkspaceLive::new(repo_root.clone(), &collation);
    let terminal = TerminalFake::closing_after(&[]);
    let writer = FileWriterFake::default();
    let host = Host {
        repo_root,
        languages: &languages,
        file_system: &file_system,
        workspace: &workspace,
        cargo: &cargo,
        writer: &writer,
        terminal: &terminal,
        author: &author,
        git: &GitFake::default(),
        collation: &collation,
        config: None,
        now: None,
        page: &PageFake::missing(),
        opener: &OpenerFake::default(),
        clock: 0.0,
    };
    let failure = run(&host, &["infer".to_owned(), "--write".to_owned()]).unwrap_err();
    assert_eq!(failure.code, 13);
    assert_eq!(terminal.questions.borrow().len(), 1);
    assert!(writer.written.borrow().is_empty());
    assert_eq!(terminal.stdout.borrow().as_str(), "");
}

#[test]
fn the_notice_off_a_terminal_stands_when_infer_then_fails() {
    let dir = repository();
    let repo_root = dir
        .path()
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let typescript = typescript_language();
    let languages: [&dyn Language; 1] = [&typescript];
    let cargo = CargoWorkspaceFake::default();
    let collation = Collation::root();
    let author = AuthorFake(Some("me@example.com".to_owned()));
    let file_system = FileSystemLive::new(&repo_root);
    let workspace = WorkspaceLive::new(repo_root.clone(), &collation);
    let terminal = TerminalFake::default();
    let writer = FileWriterFake::failing("EACCES: permission denied, open 'architecture.yaml'");
    let host = Host {
        repo_root,
        languages: &languages,
        file_system: &file_system,
        workspace: &workspace,
        cargo: &cargo,
        writer: &writer,
        terminal: &terminal,
        author: &author,
        git: &GitFake::default(),
        collation: &collation,
        config: None,
        now: None,
        page: &PageFake::missing(),
        opener: &OpenerFake::default(),
        clock: 0.0,
    };
    let failure = run(&host, &["infer".to_owned(), "--write".to_owned()]).unwrap_err();
    assert_eq!(
        failure.message,
        "EACCES: permission denied, open 'architecture.yaml'"
    );
    assert_eq!(
        terminal.stderr.borrow().as_slice(),
        [crate::use_cases::infer::NOT_A_TERMINAL]
    );
}

#[test]
fn a_ceiling_and_a_required_text_are_checked_explained_and_measured() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "tsconfig.json", "{}");
    write(
        root,
        "architecture.yaml",
        r#"
resolve: { scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }] }
baseline: baseline.json
tree:
  src/:
    layout: open
    lines: [{ id: short, message: Split it., max: 1 }, { message: m, max: 1, files: "gone/*.ts" }]
    requires: [{ id: says-why, message: Say why., files: "*.ts", paths: ["{dir}/{base}.md"], content: { regex: ^because } }]
"#,
    );
    write(root, "src/a.ts", "//\n//\n");
    write(root, "src/a.md", "no\n");
    let printed = |argv: &[&str]| {
        let (result, terminal, _) = invoke(root, argv, &[], false);
        (result.is_ok(), terminal.stdout.take())
    };

    let (is_ok, text) = printed(&["check", "src"]);
    assert!(!is_ok);
    for line in [
        "[short] Split it. (2 lines, and the most is 1)",
        "[says-why] Say why. (src/a.ts asks it for /^because/)",
    ] {
        assert!(text.contains(line), "{text}");
    }
    let (_, text) = printed(&["explain", "src/a.ts", "src"]);
    for line in [
        "    src/a.md, with /^because/ in it  [says-why] Say why.\n",
        "  has at most:\n    1 line  [short] Split it.\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
    let (_, text) = printed(&["conformance", "src"]);
    assert!(
        text.contains("vacant: 1 lines entry selects no file\n  src/lines-1\n"),
        "{text}"
    );

    // A baseline holds the file as it grows, and not once it is moved.
    let (is_ok, _) = printed(&["baseline", "src"]);
    assert!(is_ok);
    write(root, "src/a.ts", "//\n//\n//\n");
    assert!(printed(&["check", "src"]).0);
}
