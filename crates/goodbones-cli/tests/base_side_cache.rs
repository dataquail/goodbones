//! The base trees kept between runs: a warm cache answers as a cold one does, whatever the
//! repository around it has become since.
#![forbid(unsafe_code)]
// An integration test is all helpers, which clippy's test exemptions do not reach.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

struct Repo {
    _dir: tempfile::TempDir,
    at: PathBuf,
}

fn run(program: &str, dir: &Path, args: &[&str], env: &[(&str, &str)]) -> (Option<i32>, String) {
    let done = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", "/nonexistent")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("ARCHITECTURE_NOW", "2026-09-01T00:00:00Z")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let said = String::from_utf8(done.stdout).unwrap() + &String::from_utf8(done.stderr).unwrap();
    (done.status.code(), said)
}

impl Repo {
    /// A repository of `files` under `repo/`, committed once, with a `node_modules` to keep in.
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().canonicalize().unwrap().join("repo");
        let repo = Self { _dir: dir, at };
        repo.write("tsconfig.json", "{}");
        repo.write(".gitignore", "node_modules\n");
        repo.write("node_modules/.keep", "");
        for (file, text) in files {
            repo.write(file, text);
        }
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "start"]);
        repo
    }

    fn write(&self, file: &str, text: &str) {
        let at = self.at.join(file);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let who = ["-c", "user.name=me", "-c", "user.email=me@example.com"];
        let (status, said) = run("git", &self.at, &[&who, args].concat(), &[]);
        assert_eq!(status, Some(0), "{said}");
    }

    fn cache(&self) -> PathBuf {
        self.at.join("node_modules/.cache/goodbones")
    }

    fn kept(&self) -> usize {
        std::fs::read_dir(self.cache()).map_or(0, Iterator::count)
    }

    fn nudge(&self, env: &[(&str, &str)]) -> (Option<i32>, String) {
        let args = ["campaigns", "status", "--changed", "--base", "main", "src"];
        run(env!("CARGO_BIN_EXE_architecture"), &self.at, &args, env)
    }

    /// The nudge over what is kept, held to what it says over nothing.
    fn warm_as_cold(&self, env: &[(&str, &str)]) -> Option<i32> {
        let warm = self.nudge(env);
        let _ = std::fs::remove_dir_all(self.cache());
        assert_eq!(warm, self.nudge(env));
        warm.0
    }
}

/// One campaign on `throw`, holding out whichever files `file` names.
fn manifest(file: &str) -> String {
    format!(
        r#"resolve: {{ scopes: [{{ files: "", language: typescript, options: {{ tsconfig: tsconfig.json }} }}], unresolved: off }}
tree: {{ src/: {{ layout: open, children: {{}} }} }}
campaigns:
  c:
    why: w
    how: h
    scope: ["src/**"]
    onTouch: ratchet
    objectives:
      throws:
        holdout: file
        match: {{ all: [{{ path: {{ file: "{file}" }} }}, {{ content: {{ regex: throw }} }}] }}
        probes: {{ fires: [{{ path: src/a.ts, source: "throw 1;" }}] }}
"#
    )
}

#[test]
fn a_base_tree_is_kept_and_read_back() {
    let repo = Repo::new(&[
        ("architecture.yaml", &manifest("^src/")),
        ("src/a.ts", "throw 1;\n"),
    ]);
    repo.write("src/b.ts", "throw 1;\n");
    let cold = repo.nudge(&[]);
    assert_eq!((cold.0, repo.kept()), (Some(1), 1));
    assert_eq!(repo.nudge(&[]), cold);
    assert_eq!(repo.kept(), 1);
}

#[test]
fn a_manifest_outside_the_base_tree_is_read_again() {
    let files = [
        ("architecture.yaml", ""),
        ("src/a.ts", "throw 1;\n"),
        ("src/b.ts", "throw 1;\n"),
    ];
    let wide = manifest("^src/");
    let narrow = manifest("^src/a");

    // The live one, named by its absolute path.
    let repo = Repo::new(&files);
    repo.write("architecture.yaml", &narrow);
    let named = repo
        .at
        .join("architecture.yaml")
        .to_string_lossy()
        .into_owned();
    let env = [("ARCHITECTURE_CONFIG", named.as_str())];
    repo.write("src/b.ts", "throw 2;\n");
    repo.write("src/c.ts", "throw 1;\n");
    assert_eq!(repo.nudge(&env).0, Some(0));
    assert_eq!(repo.kept(), 0);
    repo.write("architecture.yaml", &wide);
    assert_eq!(repo.warm_as_cold(&env), Some(1));

    // One the base tree includes, by a link to a file beside the repository.
    let repo = Repo::new(&files);
    let beside = repo.at.parent().unwrap().join("policy.yaml");
    std::fs::write(&beside, &wide).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&beside, repo.at.join("policy.yaml")).unwrap();
        repo.write("architecture.yaml", "include: policy.yaml\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "link"]);
        repo.write("src/c.ts", "throw 1;\n");
        assert_eq!(repo.nudge(&[]).0, Some(1));
        assert_eq!(repo.kept(), 0);
        std::fs::write(&beside, &narrow).unwrap();
        assert_eq!(repo.warm_as_cold(&[]), Some(0));
    }
}

/// The nudge with the tool missing, and then with it there.
#[cfg(unix)]
fn without_and_with_the_tool(objective: &str, tool: &str) -> (Option<i32>, Option<i32>) {
    use std::os::unix::fs::PermissionsExt as _;

    let policy = format!(
        r#"resolve: {{ scopes: [{{ files: "", language: typescript, options: {{ tsconfig: tsconfig.json }} }}], unresolved: off }}
tree: {{ src/: {{ layout: open, children: {{}} }} }}
campaigns:
  c:
    why: w
    how: h
    scope: ["src/**"]
    onTouch: ratchet
    objectives:
      found: {objective}
"#
    );
    let repo = Repo::new(&[("architecture.yaml", &policy), ("src/a.ts", "x\n")]);
    repo.write("src/a.ts", "x\ny\n");
    let missing = repo.nudge(&[]);
    assert!(!missing.1.contains("Invalid"), "{}", missing.1);
    assert_eq!(repo.kept(), 0, "{missing:?}");

    let at = repo.at.join("node_modules/.bin/count-them");
    repo.write("node_modules/.bin/count-them", tool);
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    let there = repo.warm_as_cold(&[]);
    assert_eq!(repo.kept(), 1);
    (missing.0, there)
}

#[cfg(unix)]
#[test]
fn a_tool_that_was_missing_is_asked_again() {
    let command = r#"{ measure: { command: "node_modules/.bin/count-them" }, direction: down }"#;
    let (_, there) = without_and_with_the_tool(command, "#!/bin/sh\ngrep -c '' src/a.ts\n");
    assert_eq!(there, Some(1), "two lines, and there was one");

    let report = r#"{ holdout: match, match: { report: { command: "node_modules/.bin/count-them", format: tsc } }, probes: { fires: [{ path: src/a.ts, source: "x", report: [{ line: 1, code: "TS1", message: "m" }] }] } }"#;
    // One error for each line the file has.
    let tool = "#!/bin/sh\nn=0\nwhile read -r line; do n=$((n+1)); echo \"src/a.ts($n,1): error TS$n: $line\"; done < src/a.ts\nexit 2\n";
    let (_, there) = without_and_with_the_tool(report, tool);
    assert_eq!(there, Some(1), "two errors, and there was one");
}

const TERMS: &str = "export const all = ({ text }) => text.includes('throw');\n";

#[test]
fn a_base_tree_runs_the_modules_it_holds() {
    let by_fn = manifest("^src/").replace("content: { regex: throw }", "fn: ./terms.mjs#all");
    let repo = Repo::new(&[
        ("architecture.yaml", &by_fn),
        (
            "terms.mjs",
            "export const all = ({ file }) => file.endsWith('/a.ts');\n",
        ),
        ("src/a.ts", "throw 1;\n"),
        ("src/b.ts", "throw 1;\n"),
    ]);
    // There only a.ts was held out, and here both are.
    repo.write("terms.mjs", TERMS);
    repo.write("src/b.ts", "throw 2;\n");
    let cold = repo.nudge(&[]);
    assert_eq!((cold.0, repo.kept()), (Some(1), 1), "{}", cold.1);
    assert_eq!(repo.nudge(&[]), cold);

    // The manifest named by its absolute path is the live one, and asks the module beside it.
    let named = repo
        .at
        .join("architecture.yaml")
        .to_string_lossy()
        .into_owned();
    let (status, said) = repo.nudge(&[("ARCHITECTURE_CONFIG", &named)]);
    assert_eq!((status, repo.kept()), (Some(0), 1), "{said}");
}

#[test]
fn a_base_tree_whose_module_hit_a_bound_is_not_kept() {
    let by_fn = manifest("^src/").replace("content: { regex: throw }", "fn: ./terms.mjs#all");
    // It answers its probe, and recurses without end over the tree.
    let endless = "const on = () => 1 + on();\nexport const all = ({ file, text }) => text === 'throw 1;' || on() > 0;\n";
    let repo = Repo::new(&[
        ("architecture.yaml", &by_fn),
        ("terms.mjs", endless),
        ("src/a.ts", "throw 1;\n"),
    ]);
    repo.write("terms.mjs", TERMS);
    let (status, said) = repo.nudge(&[]);
    assert_eq!((status, repo.kept()), (Some(1), 0), "{said}");
    assert!(said.contains("recursed past"), "{said}");
}
