//! `campaigns status --changed --base`, run after run: each answers as the first run over the same
//! repository would, whatever the one before it found.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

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
    /// A repository of `files` under `repo/`, committed once, with a `node_modules`.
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

    fn nudge(&self, env: &[(&str, &str)]) -> (Option<i32>, String) {
        let args = ["campaigns", "status", "--changed", "--base", "main", "src"];
        run(env!("CARGO_BIN_EXE_architecture"), &self.at, &args, env)
    }

    /// The nudge after an earlier run, held to what a first run says: the TypeScript engine's
    /// cache folder would be here, and none is.
    fn again(&self, env: &[(&str, &str)]) -> Option<i32> {
        let after = self.nudge(env);
        assert!(!self.at.join("node_modules/.cache").exists());
        assert_eq!(after, self.nudge(env));
        after.0
    }

    /// A tool under `node_modules`, which the base tree is linked to.
    #[cfg(unix)]
    fn tool(&self, script: &str) {
        use std::os::unix::fs::PermissionsExt as _;

        let name = "node_modules/.bin/count-them";
        self.write(name, &format!("#!/bin/sh\n{script}\n"));
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.at.join(name), runs).unwrap();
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
fn a_second_run_says_what_the_first_did() {
    let repo = Repo::new(&[
        ("architecture.yaml", &manifest("^src/")),
        ("src/a.ts", "throw 1;\n"),
    ]);
    repo.write("src/b.ts", "throw 1;\n");
    let cold = repo.nudge(&[]);
    assert_eq!(cold.0, Some(1));
    assert_eq!(repo.nudge(&[]), cold);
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
    repo.write("architecture.yaml", &wide);
    assert_eq!(repo.again(&env), Some(1));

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
        std::fs::write(&beside, &narrow).unwrap();
        assert_eq!(repo.again(&[]), Some(0));
    }
}

/// One campaign on `src`, asking one objective.
fn asking(objective: &str) -> String {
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
      found: {objective}
"#
    )
}

/// One error for each line of a.ts, as `tsc` prints them.
#[cfg(unix)]
const ERRORS: &str = "n=0\nwhile read -r line; do n=$((n+1)); echo \"src/a.ts($n,1): error TS$n: $line\"; done < src/a.ts";

#[cfg(unix)]
fn report(command: &str) -> String {
    asking(&format!(
        r#"{{ holdout: match, match: {{ report: {{ command: "{command}", format: tsc }} }}, probes: {{ fires: [{{ path: src/a.ts, source: "x", report: [{{ line: 1, code: "TS1", message: "m" }}] }}] }} }}"#
    ))
}

#[cfg(unix)]
fn measure(command: &str) -> String {
    asking(&format!(
        r#"{{ measure: {{ command: "{command}" }}, direction: down }}"#
    ))
}

/// A repository whose a.ts grows from one line to two.
#[cfg(unix)]
fn grown(policy: &str) -> Repo {
    let repo = Repo::new(&[("architecture.yaml", policy), ("src/a.ts", "x\n")]);
    repo.write("src/a.ts", "x\ny\n");
    repo
}

#[cfg(unix)]
#[test]
fn a_tool_that_was_missing_is_asked_again() {
    let bin = "node_modules/.bin/count-them";
    let errors = format!("{ERRORS}\nexit 2");
    for (policy, tool) in [
        (measure(bin), "grep -c '' src/a.ts"),
        (report(bin), errors.as_str()),
    ] {
        let repo = grown(&policy);
        let missing = repo.nudge(&[]);
        assert!(!missing.1.contains("Invalid"), "{}", missing.1);
        repo.tool(tool);
        assert_eq!(repo.again(&[]), Some(1), "two, and there was one");
    }
}

#[cfg(unix)]
#[test]
fn a_tool_whose_failure_the_command_hides_is_asked_again() {
    let hidden = "node_modules/.bin/count-them 2>/dev/null";
    for policy in [
        measure(&format!("{{ {hidden} || true; }} | grep -c '' || true")),
        measure(&format!("{hidden} | grep -c ''")),
        report(&format!("{hidden} || true")),
        report(&format!("{hidden} | cat")),
    ] {
        // It is not there, and the command says there is nothing to find.
        let repo = grown(&policy);
        let missing = repo.nudge(&[]);
        assert_eq!(missing.0, Some(0), "{}", missing.1);
        repo.tool(ERRORS);
        assert_eq!(repo.again(&[]), Some(1), "two, and there was one");

        // It is another one, which said more than there is.
        let repo = grown(&policy);
        repo.tool(&format!(
            "{ERRORS}\necho 'src/a.ts(8,1): error TS8: no.'\necho 'src/a.ts(9,1): error TS9: no.'"
        ));
        repo.write("src/a.ts", "x\n");
        assert_eq!(repo.nudge(&[]).0, Some(0));
        repo.write("src/a.ts", "x\ny\n");
        repo.tool(ERRORS);
        assert_eq!(repo.again(&[]), Some(1), "two, and there was one");
    }
}

#[test]
fn a_package_the_base_tree_is_linked_to_is_resolved_again() {
    let policy = asking(
        r#"{ holdout: file, match: { imports: { resolves: { external: dep } } }, probes: { fires: [{ path: src/a.ts, source: "import 'dep';", edges: { dep: { external: dep } } }] } }"#,
    );
    let repo = Repo::new(&[
        ("architecture.yaml", &policy),
        ("src/a.ts", "import 'dep';\n"),
        ("src/b.ts", "import 'dep';\n"),
    ]);
    repo.write("src/a.ts", "import 'dep';\nexport const a = 1;\n");
    // Nothing is found while the package is not installed.
    let missing = repo.nudge(&[]);
    assert_eq!(missing.0, Some(0), "{}", missing.1);
    repo.write(
        "node_modules/dep/package.json",
        r#"{ "name": "dep", "main": "index.js" }"#,
    );
    repo.write("node_modules/dep/index.js", "");
    // Both files are found now, and were at the base too.
    assert_eq!(repo.again(&[]), Some(0));
}

#[cfg(unix)]
#[test]
fn a_run_evaluates_the_base_tree_once() {
    let repo = grown(&measure("node_modules/.bin/count-them"));
    let asked = repo.at.join("node_modules/asked");
    repo.tool(&format!("echo >> '{}'\necho 1", asked.display()));
    for run in 1..=2 {
        assert_eq!(repo.nudge(&[]).0, Some(0));
        let times = std::fs::read_to_string(&asked).unwrap().lines().count();
        assert_eq!(times, 2 * run, "once here and once over the base tree");
    }
}

/// git, held up between its last two writes of an archive: after the marker that ends one, where
/// macOS's `tar` stops reading, and before the last of the padding (#238).
#[cfg(unix)]
const SLOW: &str = r#"#!/bin/sh
case " $* " in
  *" archive "*) ;;
  *) exec "$REAL_GIT" "$@" ;;
esac
held=$(mktemp)
trap 'rm -f "$held"' EXIT
"$REAL_GIT" "$@" > "$held" || exit $?
size=$(($(wc -c < "$held")))
[ "$size" -eq 0 ] && exit 0
head -c $((size - 512)) "$held" && sleep 0.3 && tail -c 512 "$held"
"#;

/// The nudge with these programs first on the `PATH`, and what it leaves in its temporary folder.
#[cfg(unix)]
fn nudge_with(programs: &[(&str, &str)]) -> ((Option<i32>, String), usize) {
    use std::os::unix::fs::PermissionsExt as _;

    let repo = Repo::new(&[
        ("architecture.yaml", &manifest("^src/")),
        ("src/a.ts", "throw 1;\n"),
    ]);
    repo.write("src/a.ts", "throw 2;\n");
    let beside = repo.at.parent().unwrap();
    let (bin, scratch) = (beside.join("bin"), beside.join("tmp"));
    std::fs::create_dir(&bin).unwrap();
    std::fs::create_dir(&scratch).unwrap();
    for (name, script) in programs {
        std::fs::write(bin.join(name), script).unwrap();
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(bin.join(name), runs).unwrap();
    }
    let path = std::env::var("PATH").unwrap();
    let git = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .unwrap();
    let env = [
        ("PATH", format!("{}:{path}", bin.display())),
        ("REAL_GIT", git.to_string_lossy().into_owned()),
        ("TMPDIR", scratch.to_string_lossy().into_owned()),
        // What GNU tar would read as options of its own.
        ("TAR_OPTIONS", "--strip-components=1".to_owned()),
    ];
    let said = repo.nudge(&env.each_ref().map(|(name, value)| (*name, value.as_str())));
    (said, std::fs::read_dir(&scratch).unwrap().count())
}

#[cfg(unix)]
#[test]
fn a_base_tree_is_read_whole_however_slowly_git_writes_it() {
    let ((status, said), left) = nudge_with(&[("git", SLOW)]);
    assert_eq!((status, left), (Some(0), 0), "{said}");
}

#[cfg(unix)]
#[test]
fn a_base_tree_that_git_or_tar_cannot_give_whole_fails_the_run() {
    // Each does its work first, so only what it exits with says that it failed.
    let git = r#"#!/bin/sh
"$REAL_GIT" "$@" || exit $?
case " $* " in *" archive "*) exit 3 ;; esac
"#;
    let tar = "#!/bin/sh\nPATH=${PATH#*:}\ntar \"$@\"\nexit 3\n";
    for (program, script, named) in [("git", git, "` failed"), ("tar", tar, ", tar -x` failed")] {
        let ((status, said), left) = nudge_with(&[(program, script)]);
        assert_eq!((status, left), (Some(1), 0), "{said}");
        assert!(said.contains("could not evaluate the base tree at main: `git archive "));
        assert!(said.contains(named), "{said}");
        assert_eq!(said.contains("tar -x"), program == "tar", "{said}");
    }
}

#[cfg(unix)]
#[test]
fn tar_is_given_none_of_the_options_its_environment_holds() {
    let tar =
        "#!/bin/sh\n[ -z \"${TAR_OPTIONS+set}\" ] || exit 2\nPATH=${PATH#*:}\nexec tar \"$@\"\n";
    let ((status, said), left) = nudge_with(&[("tar", tar)]);
    assert_eq!((status, left), (Some(0), 0), "{said}");
}

/// git reads it whatever it is asked: the hunks would widen, and lines nobody touched be near.
#[test]
fn git_is_given_none_of_the_diff_options_its_environment_holds() {
    let by_line = manifest("^src/")
        .replace("holdout: file", "holdout: match")
        .replace(
            r#"{ all: [{ path: { file: "^src/" } }, { content: { regex: throw } }] }"#,
            "{ syntax: { pattern: throw $X } }",
        );
    assert!(by_line.contains("pattern"), "{by_line}");
    let text = |changed: &str| format!("throw 1;\n\n\n\n{changed}\nthrow 2;\nthrow 3;\n");
    let repo = Repo::new(&[
        ("architecture.yaml", &by_line),
        ("src/a.ts", &text("const a = 1;")),
    ]);
    repo.write("src/a.ts", &text("const a = 2;"));
    let plain = repo.nudge(&[]);
    assert_eq!(plain.0, Some(0), "{}", plain.1);
    let lines: Vec<&str> = plain.1.split("src/a.ts#:").skip(1).collect();
    let nearest: Vec<_> = lines.iter().map(|one| one.get(..1)).collect();
    assert_eq!(nearest, [Some("6"), Some("7"), Some("1")], "{}", plain.1);
    assert_eq!(repo.nudge(&[("GIT_DIFF_OPTS", "-u9")]), plain);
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
    assert_eq!(cold.0, Some(1), "{}", cold.1);
    assert_eq!(repo.nudge(&[]), cold);

    // The manifest named by its absolute path is the live one, and asks the module beside it.
    let named = repo
        .at
        .join("architecture.yaml")
        .to_string_lossy()
        .into_owned();
    let (status, said) = repo.nudge(&[("ARCHITECTURE_CONFIG", &named)]);
    assert_eq!(status, Some(0), "{said}");
}

#[test]
fn a_base_tree_whose_module_hits_a_bound_fails_the_run() {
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
    assert_eq!(status, Some(1), "{said}");
    assert!(said.contains("recursed past"), "{said}");
}
