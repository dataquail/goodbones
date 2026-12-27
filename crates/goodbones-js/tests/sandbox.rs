//! What a module may do, what it is refused, and what bounds it. Nothing here asserts on how long
//! a run took: a bound a test has to reach is made short, and one it must not reach is left long.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use goodbones_core::kernel::facts::{Binding, BindingKind, SourceFacts};
use goodbones_core::kernel::value::Value;
use goodbones_core::ports::ModuleReader;
use goodbones_core::ports::syntax_matcher::{
    Position, QueryFailed, QueryLimits, Range, SyntaxMatch, SyntaxRuleInvalid, SyntaxTree,
};
use goodbones_js::bounds::{Bounds, STACK_BYTES, STUCK_THREADS};
use goodbones_js::infrastructure::StopwatchLive;
use goodbones_js::ports::{Console, Stopwatch};
use goodbones_js::testing::{ConsoleFake, ModuleFilesFake};
use goodbones_js::{
    Answer, CallInput, Exported, FunctionId, JsEngine, JsError, JsOptions, Quarantine, Subject,
};
use indexmap::IndexMap;

/// Time passes when a module prints `TIME`, and at no other moment: one that is well never runs out
/// of it, however slow the machine.
struct Timer {
    now: Mutex<Instant>,
    console: Arc<ConsoleFake>,
}

impl Stopwatch for Timer {
    fn now(&self) -> Instant {
        *self.now.lock().unwrap()
    }
}

impl Console for Timer {
    fn print(&self, text: &str) {
        if text == "TIME" {
            *self.now.lock().unwrap() += Duration::from_secs(3600);
        }
        self.console.print(text);
    }
}

struct World {
    files: Arc<ModuleFilesFake>,
    console: Arc<ConsoleFake>,
    timer: Option<Arc<Timer>>,
    quarantine: Quarantine,
    bounds: Bounds,
    locale: Option<String>,
}

impl World {
    fn new(files: &[(&str, &str)]) -> Self {
        Self {
            files: Arc::new(ModuleFilesFake::new(files)),
            console: Arc::default(),
            timer: None,
            quarantine: Quarantine::new(),
            bounds: Bounds::default(),
            locale: None,
        }
    }

    /// Bounds a test can reach.
    fn hurried(mut self) -> Self {
        self.bounds.call_timeout = Duration::from_millis(500);
        self.bounds.abandon_grace = Duration::from_millis(500);
        self
    }

    /// The same, where a module says when its time has passed.
    fn timed(self) -> Self {
        let timer = Timer {
            now: Mutex::new(Instant::now()),
            console: Arc::<ConsoleFake>::clone(&self.console),
        };
        Self {
            timer: Some(Arc::new(timer)),
            ..self.hurried()
        }
    }

    fn engine(&self) -> JsEngine {
        let (console, stopwatch): (Arc<dyn Console>, Arc<dyn Stopwatch>) = match &self.timer {
            Some(timer) => (Arc::<Timer>::clone(timer), Arc::<Timer>::clone(timer)),
            None => (
                Arc::<ConsoleFake>::clone(&self.console),
                Arc::new(StopwatchLive),
            ),
        };
        JsEngine::new(JsOptions {
            repo_root: "/repo".to_owned(),
            files: Arc::<ModuleFilesFake>::clone(&self.files),
            console,
            stopwatch,
            locale: self.locale.clone(),
            bounds: self.bounds,
            quarantine: self.quarantine.clone(),
        })
    }
}

fn input(facts: &SourceFacts) -> CallInput<'_> {
    CallInput {
        file: "src/a.ts",
        text: "const a = 1;\n",
        facts,
        syntax: None,
    }
}

#[expect(
    clippy::panic_in_result_fn,
    reason = "an export that is no function is the test's mistake, not an error the engine answers"
)]
fn load(engine: &JsEngine, name: &str) -> Result<FunctionId, JsError> {
    let module = engine.import("/repo/m.mjs")?;
    match engine.function(module, name)? {
        Exported::Function(id) => Ok(id),
        other @ (Exported::Absent | Exported::NotAFunction(_)) => {
            panic!("{name} is {other:?}")
        }
    }
}

/// What `f` of a one-module repository answers.
fn answer(source: &str) -> Result<Answer, JsError> {
    run(&World::new(&[("/repo/m.mjs", source)]))
}

fn run(world: &World) -> Result<Answer, JsError> {
    let engine = world.engine();
    let function = load(&engine, "f")?;
    engine.call(function, "./m.mjs#f", &input(&SourceFacts::default()))
}

/// What an expression evaluates to, as `String(value)`.
fn said(expression: &str) -> String {
    let source = format!("export const f = () => [{{ subject: String({expression}) }}];");
    match answer(&source) {
        Ok(Answer::Subjects(found)) => found.first().unwrap().subject.clone(),
        other => panic!("{expression}: {other:?}"),
    }
}

fn refusal(source: &str) -> String {
    answer(source).unwrap_err().to_string()
}

#[track_caller]
fn has(text: &str, part: &str) {
    assert!(text.contains(part), "{part:?} is not in {text:?}");
}

// --- The bounds -------------------------------------------------------------------------------

#[test]
fn a_module_that_never_ends_is_stopped_and_the_error_names_it() {
    for body in [
        "for (;;) {}",
        "for (;;) { try { for (;;) {} } catch {} finally {} }",
        "return /^(a+)+$/.test('a'.repeat(40) + 'b');",
        "return Array.prototype.indexOf.call({ length: 2 ** 53 - 1 }, 1);",
    ] {
        let source = format!("export const f = () => {{ {body} }};");
        let error = run(&World::new(&[("/repo/m.mjs", &source)]).hurried()).unwrap_err();
        assert!(matches!(error, JsError::TimedOut { .. }), "{body}: {error}");
        has(&error.to_string(), "\"./m.mjs#f\"");
        has(&error.to_string(), "0.5 s");
    }
    let error = run(&World::new(&[("/repo/m.mjs", "for (;;) {}")]).hurried()).unwrap_err();
    has(&error.to_string(), "the module \"m.mjs\" ran past");
}

/// `join` over a sparse array loops in C and never looks at the interrupt: only leaving the
/// thread behind ends the wait.
const STUCK: &str = "export const f = () => new Array(2 ** 31).join('');";

#[test]
fn a_builtin_no_interrupt_reaches_is_left_behind() {
    let error = run(&World::new(&[("/repo/m.mjs", STUCK)]).hurried()).unwrap_err();
    assert!(matches!(error, JsError::TimedOut { .. }), "{error}");
    has(
        &error.to_string(),
        "the function \"./m.mjs#f\" ran past the 0.5 s",
    );
}

/// A tree whose every query outlasts any bound a test sets.
struct Slow;

impl SyntaxTree for Slow {
    fn find_all(&self, _rule: &serde_json::Value) -> Result<Vec<SyntaxMatch>, SyntaxRuleInvalid> {
        std::thread::sleep(Duration::from_secs(30));
        Ok(vec![])
    }

    fn find_within(
        &self,
        rule: &serde_json::Value,
        _limits: &QueryLimits<'_>,
    ) -> Result<Vec<SyntaxMatch>, QueryFailed> {
        Ok(self.find_all(rule)?)
    }

    fn anchor_at(&self, _position: Position) -> Option<String> {
        None
    }

    fn shared(&self) -> Arc<dyn SyntaxTree + Send + Sync> {
        Arc::new(Self)
    }
}

#[test]
fn a_query_is_bounded_as_the_module_is() {
    let world = World::new(&[(
        "/repo/m.mjs",
        "console.log('run'); export const f = ({ syntax }) => { try { syntax.findAll({}); } catch {} return true; };",
    )])
    .hurried();
    let facts = SourceFacts::default();
    let asking = CallInput {
        syntax: Some(&Slow),
        ..input(&facts)
    };
    let engine = world.engine();
    let function = load(&engine, "f").unwrap();
    let error = engine.call(function, "./m.mjs#f", &asking).unwrap_err();
    assert!(matches!(error, JsError::TimedOut { .. }), "{error}");
    // The next load starts no second thread for it.
    assert_eq!(world.quarantine.held(), ["/repo/m.mjs"]);
    assert_eq!(world.console.printed(), ["run"]);
}

#[test]
fn a_rule_is_measured_before_the_matcher_sees_it() {
    for (rule, part) in [
        (
            "{ kind: 'x'.repeat(5000) }",
            "a pattern longer than the 4 KiB",
        ),
        (
            "{ all: new Array(40000).fill({}) }",
            "longer than the 64 KiB",
        ),
        ("{ kind: 'x'.repeat(1e8) }", "longer than the 64 KiB"),
        (
            "{ any: new Array(33).fill({ regex: 'x' }) }",
            "more than the 32 `regex`",
        ),
        (
            "(() => { let r = { kind: 'x' }; for (let i = 0; i < 70; i += 1) r = { not: r }; return r; })()",
            "past the 64 levels",
        ),
        (
            "(() => { let r = { kind: 'x' }; for (let i = 0; i < 5000; i += 1) r = { not: r }; return r; })()",
            "recursion limit",
        ),
    ] {
        let source = format!("export const f = ({{ syntax }}) => syntax.findAll({rule});");
        let engine = World::new(&[("/repo/m.mjs", &source)]).engine();
        let function = load(&engine, "f").unwrap();
        let facts = SourceFacts::default();
        let asking = CallInput {
            syntax: Some(&Tree),
            ..input(&facts)
        };
        let error = engine.call(function, "f", &asking).unwrap_err();
        has(&error.to_string(), part);
    }
}

#[test]
fn after_a_timeout_the_engine_runs_nothing_more() {
    let world = World::new(&[(
        "/repo/m.mjs",
        "export const f = () => { console.log('TIME'); for (;;) {} };\nexport const g = () => true;",
    )])
    .timed();
    let engine = world.engine();
    let (f, g) = (load(&engine, "f").unwrap(), load(&engine, "g").unwrap());
    let facts = SourceFacts::default();
    assert_eq!(
        engine.call(g, "g", &input(&facts)),
        Ok(Answer::Boolean(true))
    );
    let timed_out = engine.call(f, "f", &input(&facts)).unwrap_err();
    for _ in 0..50 {
        assert_eq!(engine.call(g, "g", &input(&facts)), Err(timed_out.clone()));
    }
}

/// Holds whoever prints until it is opened, and until their time has passed.
struct Gate {
    timer: Arc<Timer>,
    shut: Mutex<()>,
}

impl Console for Gate {
    fn print(&self, text: &str) {
        if let Ok(_open) = self.shut.try_lock() {
            return;
        }
        self.timer.print(text);
        drop(self.shut.lock());
    }
}

#[test]
fn only_so_many_stuck_threads_are_left_and_none_is_let_go_while_one_runs() {
    let world = World::new(&[]).timed();
    let timer = world.timer.clone().unwrap();
    let gate = Arc::new(Gate {
        timer: Arc::<Timer>::clone(&timer),
        shut: Mutex::default(),
    });
    let shut = gate.shut.lock().unwrap();
    let import = |version: usize| {
        let mut options = JsOptions::live("/repo", None).with_quarantine(&world.quarantine);
        options.files = Arc::<ModuleFilesFake>::clone(&world.files);
        options.bounds = world.bounds;
        options.console = Arc::<Gate>::clone(&gate);
        options.stopwatch = Arc::<Timer>::clone(&timer);
        // An edit lets the module run again, whatever became of the last version's thread.
        world
            .files
            .write("/repo/m.mjs", &format!("console.log('TIME'); // {version}"));
        JsEngine::new(options).import("/repo/m.mjs")
    };
    for version in 0..STUCK_THREADS {
        assert!(world.quarantine.has_room());
        assert!(matches!(import(version), Err(JsError::TimedOut { .. })));
        assert!(!world.quarantine.lift("/repo/m.mjs"));
    }
    let running = STUCK_THREADS;
    assert_eq!(import(100).unwrap_err(), JsError::Crowded { running });
    assert!(!world.quarantine.has_room());

    drop(shut);
    while !world.quarantine.has_room() {
        std::thread::sleep(Duration::from_millis(5));
    }
    import(100).unwrap();
}

#[test]
fn a_module_that_timed_out_is_not_run_again_until_a_file_it_came_from_changes() {
    let world = World::new(&[
        ("/repo/architecture.yaml", "one"),
        ("/repo/m.mjs", "import { stop } from './n.mjs';\nexport const f = () => { console.log('called'); if (stop) console.log('TIME'); while (stop) {} return true; };"),
        ("/repo/n.mjs", "export const stop = true;"),
        ("/repo/other.mjs", ""),
    ])
    .timed();
    let attempt = || {
        let engine = world.engine();
        engine.watch("/repo/architecture.yaml");
        let function = load(&engine, "f")?;
        engine.call(function, "./m.mjs#f", &input(&SourceFacts::default()))
    };
    // It is imported again with whatever else a policy names, and not called.
    let runs = || {
        let printed = world.console.printed();
        printed.iter().filter(|one| one.contains("called")).count()
    };

    let first = attempt().unwrap_err();
    assert_eq!(runs(), 1);
    // A host loads again on every edit; nothing the module came from changed.
    world.files.write("/repo/other.mjs", "// edited");
    for _ in 0..20 {
        assert_eq!(attempt().unwrap_err(), first);
    }
    assert_eq!(runs(), 1);
    world.files.write("/repo/architecture.yaml", "two");
    assert!(attempt().is_err());
    assert_eq!(runs(), 2);
    world
        .files
        .write("/repo/n.mjs", "export const stop = false;");
    assert_eq!(attempt(), Ok(Answer::Boolean(true)));
    assert_eq!(runs(), 3);
}

#[test]
fn a_module_held_since_a_call_is_imported_and_answers_what_a_load_probes() {
    let world = World::new(&[(
        "/repo/m.mjs",
        "export const f = ({ text }) => { if (text === 'spin') { console.log('TIME'); for (;;) {} } return true; };",
    )])
    .timed();
    let facts = SourceFacts::default();
    let spin = CallInput {
        text: "spin",
        ..input(&facts)
    };
    let engine = world.engine();
    let f = load(&engine, "f").unwrap();
    let error = engine.call(f, "f", &spin).unwrap_err();
    assert!(engine.has_failed());

    let engine = world.engine();
    let f = load(&engine, "f").unwrap();
    assert_eq!(
        engine.held(f),
        Some(("/repo/m.mjs".to_owned(), error.clone()))
    );
    assert_eq!(engine.call(f, "f", &input(&facts)), Err(error));
    assert!(!engine.has_failed());
    assert_eq!(
        engine.probe(f, "f", &input(&facts)),
        Ok(Answer::Boolean(true))
    );
}

#[test]
fn a_module_that_is_not_there_is_among_the_files_looked_at() {
    let world = World::new(&[("/repo/m.mjs", "import './gone.mjs';")]);
    let engine = world.engine();
    engine.import("/repo/m.mjs").unwrap_err();
    let gone = |files: Vec<(String, Option<_>)>| {
        files
            .into_iter()
            .any(|(file, stamp)| file == "/repo/gone.mjs" && stamp.is_none())
    };
    assert!(gone(engine.files()));
}

#[cfg(unix)]
#[test]
fn a_module_is_looked_at_by_every_name_it_is_reached_by() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let at = |name: &str| root.join(name).to_string_lossy().into_owned();
    std::fs::create_dir_all(root.join("shared/rules")).unwrap();
    std::fs::write(root.join("shared/rules/m.mjs"), "export const f = 1;").unwrap();
    std::os::unix::fs::symlink("shared", root.join("tools")).unwrap();
    std::os::unix::fs::symlink("tools/rules/m.mjs", root.join("m.mjs")).unwrap();
    let engine = JsEngine::new(JsOptions::live(&at(""), None));
    engine.import(&at("m.mjs")).unwrap();
    let files: Vec<String> = engine.files().into_iter().map(|(file, _)| file).collect();
    assert_eq!(
        files,
        [
            at("m.mjs"),
            at("tools/rules/m.mjs"),
            at("shared/rules/m.mjs")
        ]
    );
}

#[test]
fn recursion_is_an_error_and_not_the_end_of_the_process() {
    // Above 16 MiB `rquickjs` reads the limit as none.
    const { assert!(STACK_BYTES <= 1 << 24) };
    let error = answer("export const f = () => f() + 1;").unwrap_err();
    assert!(matches!(error, JsError::Stack { .. }), "{error}");
    has(&error.to_string(), "16 MiB");
    has(&error.to_string(), "./m.mjs#f");
    // Deeper than Node goes by default, and still caught by the module itself.
    let depth: u32 = said("(() => { let d = 0; const g = () => { d += 1; g(); }; try { g(); } catch {} return d; })()")
        .parse()
        .unwrap();
    assert!(depth > 11_000, "{depth}");
    for source in ["JSON.parse('['.repeat(5e6))", "new RegExp('('.repeat(1e6))"] {
        answer(&format!("export const f = () => {source};")).unwrap_err();
    }
}

#[test]
fn memory_is_bounded() {
    let mut world = World::new(&[(
        "/repo/m.mjs",
        "export const f = () => { const held = []; for (;;) held.push('x'.repeat(1e6) + held.length); };",
    )]);
    world.bounds.memory_bytes = 32 * 1024 * 1024;
    let error = run(&world).unwrap_err();
    assert!(matches!(error, JsError::Memory { .. }), "{error}");
    has(&error.to_string(), "32 MiB");
}

#[test]
fn an_answer_is_bounded_however_small_it_is_to_write() {
    let error = answer(
        "const subject = 'x'.repeat(1e6); export const f = () => new Array(1000).fill({ subject });",
    )
    .unwrap_err();
    has(&error.to_string(), "64 MiB");
    has(&error.to_string(), "./m.mjs#f");
}

// --- What a module reaches --------------------------------------------------------------------

#[test]
fn a_module_has_no_clock_no_chance_and_nothing_of_the_host() {
    for (body, part) in [
        ("Date.now()", "never from the clock"),
        ("new Date()", "never from the clock"),
        ("performance.now()", "never from the clock"),
        ("Math.random()", "answers the same every time"),
        ("process.exit(3)", "nothing of Node"),
        ("require('node:fs')", "ES modules only"),
        ("module.exports", "write it with `export`"),
        ("'a'.localeCompare('b', 'de')", "carries no `Intl`"),
        ("(1234).toLocaleString()", "carries no `Intl`"),
    ] {
        has(&refusal(&format!("export const f = () => {body};")), part);
    }
    for name in [
        "SharedArrayBuffer",
        "Atomics",
        "WeakRef",
        "FinalizationRegistry",
        "setTimeout",
        "fetch",
        "process",
        "std",
        "os",
    ] {
        assert_eq!(said(&format!("typeof {name}")), "undefined", "{name}");
    }
}

#[test]
fn only_a_relative_sibling_is_imported() {
    for name in [
        "left-pad",
        "node:fs",
        "fs",
        "std",
        "os",
        "/repo/n.mjs",
        "file:///repo/n.mjs",
        "#x",
        "http://x/y.mjs",
    ] {
        let error = refusal(&format!(
            "import {{ x }} from {name:?}; export const f = () => x;"
        ));
        has(&error, "imports only its relative siblings");
        has(&error, name);
    }
    has(
        &refusal("import './gone.mjs';"),
        "names no file inside the repository",
    );
    has(
        &refusal("export const f = () => import('node:fs'); await f();"),
        "relative siblings",
    );
    let world = World::new(&[
        (
            "/repo/m.mjs",
            "import { n } from './lib/n.js'; import data from './d.json' with { type: 'json' }; export const f = () => n + data.two;",
        ),
        (
            "/repo/lib/n.js",
            "import { one } from '../one.mjs'; export const n = one;",
        ),
        ("/repo/one.mjs", "export const one = 1;"),
        ("/repo/d.json", "{ \"two\": 2 }"),
    ]);
    assert_eq!(run(&world), Ok(Answer::Number(3.0)));
    for (file, part) in [
        ("./c.cjs", "CommonJS"),
        ("./t.ts", "strips no types"),
        ("./d.json", "type: \"json\""),
        ("./n.mjs?v=1", "name the file plainly"),
        ("./w.wasm", "not a `.mjs` or `.js` module"),
    ] {
        let world = World::new(&[
            (
                "/repo/m.mjs",
                &format!("import {file:?}; export const f = () => true;"),
            ),
            ("/repo/c.cjs", ""),
            ("/repo/t.ts", ""),
            ("/repo/d.json", "{}"),
            ("/repo/w.wasm", ""),
        ]);
        has(&run(&world).unwrap_err().to_string(), part);
    }
}

#[test]
fn no_path_leaves_the_repository() {
    let world = World::new(&[
        ("/repo/m.mjs", "import '../outside.mjs';"),
        ("/outside.mjs", "export const secret = 1;"),
        ("/repository/n.mjs", ""),
    ]);
    has(
        &run(&world).unwrap_err().to_string(),
        "names no file inside the repository",
    );
    for path in ["/outside.mjs", "/repository/n.mjs"] {
        let error = world.engine().import(path).unwrap_err();
        has(&error.to_string(), "names no file inside the repository");
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_is_followed_before_it_is_judged() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join("lib")).unwrap();
    let write = |at: &str, text: &str| std::fs::write(dir.path().join(at), text).unwrap();
    let link = |to: &str, at: &str| {
        std::os::unix::fs::symlink(dir.path().join(to), root.join(at)).unwrap();
    };
    write("secret.mjs", "export const f = () => true;");
    write(
        "repo/lib/real.mjs",
        "import { n } from './n.mjs'; export const f = () => n;",
    );
    write("repo/lib/n.mjs", "export const n = 7;");
    write(
        "repo/through.mjs",
        "import './escape.mjs'; export const f = () => true;",
    );
    write("repo/device.mjs", "import './zero.mjs';");
    write("repo/folder.mjs", "import './lib';");
    link("secret.mjs", "escape.mjs");
    link("repo/lib/real.mjs", "linked.mjs");
    std::os::unix::fs::symlink("/dev/zero", root.join("zero.mjs")).unwrap();

    let engine = JsEngine::new(JsOptions::live(&root.to_string_lossy(), None));
    let at = |name: &str| root.join(name).to_string_lossy().into_owned();
    for name in ["escape.mjs", "through.mjs", "device.mjs"] {
        let error = engine.import(&at(name)).unwrap_err().to_string();
        has(&error, "names no file inside the repository");
    }
    engine.import(&at("folder.mjs")).unwrap_err();
    // A link inside the repository is the file it names, siblings and all.
    let module = engine.import(&at("linked.mjs")).unwrap();
    let Exported::Function(function) = engine.function(module, "f").unwrap() else {
        panic!("no function");
    };
    let facts = SourceFacts::default();
    assert_eq!(
        engine.call(function, "f", &input(&facts)),
        Ok(Answer::Number(7.0))
    );
}

#[cfg(unix)]
#[test]
fn a_pipe_is_refused_before_it_is_opened() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = dir.path().join("pipe.mjs");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap();
    assert!(made.success());
    let engine = JsEngine::new(JsOptions::live(&dir.path().to_string_lossy(), None));
    let error = engine.import(&pipe.to_string_lossy()).unwrap_err();
    has(&error.to_string(), "not a regular file");
}

#[test]
fn the_console_prints_where_the_host_says() {
    let world = World::new(&[(
        "/repo/m.mjs",
        "console.log('top', 1, [2], { a: new Map([['k', 1]]) });\nexport const f = () => { console.error(undefined, null, 3n); console.debug(new Set([1])); return true; };",
    )]);
    assert_eq!(run(&world), Ok(Answer::Boolean(true)));
    assert_eq!(
        world.console.printed(),
        [
            "top 1 [2] {\"a\":{\"Map\":[[\"k\",1]]}}",
            "undefined null 3",
            "{\"Set\":[1]}",
        ]
    );
}

#[test]
fn strings_compare_in_the_host_s_locale() {
    let sorted = "['b', 'a', 'Z', 'é', 'z', 'aa'].sort((x, y) => x.localeCompare(y)).join(' ')";
    assert_eq!(said(sorted), "a aa b é z Z");
    let mut world = World::new(&[(
        "/repo/m.mjs",
        &format!("export const f = () => [{{ subject: {sorted} }}];"),
    )]);
    world.locale = Some("da-DK".to_owned());
    let Ok(Answer::Subjects(found)) = run(&world) else {
        panic!("no subjects");
    };
    assert_eq!(found.first().unwrap().subject, "a b é Z z aa");
}

// --- What a function is handed, and answers ---------------------------------------------------

struct Tree;

impl SyntaxTree for Tree {
    fn find_all(&self, rule: &serde_json::Value) -> Result<Vec<SyntaxMatch>, SyntaxRuleInvalid> {
        if rule.get("kind").is_none() {
            return Err(SyntaxRuleInvalid {
                detail: "no positive matcher".to_owned(),
            });
        }
        let at = |column| Position { line: 2, column };
        Ok(vec![SyntaxMatch {
            text: "héllo 👋".to_owned(),
            captures: IndexMap::from([("N".to_owned(), "1".to_owned())]),
            range: Range {
                start: at(1),
                end: at(9),
            },
            anchor: None,
        }])
    }

    fn find_within(
        &self,
        rule: &serde_json::Value,
        _limits: &QueryLimits<'_>,
    ) -> Result<Vec<SyntaxMatch>, QueryFailed> {
        Ok(self.find_all(rule)?)
    }

    fn anchor_at(&self, position: Position) -> Option<String> {
        (position.line == 1).then(|| format!("at{}", position.column))
    }

    fn shared(&self) -> Arc<dyn SyntaxTree + Send + Sync> {
        Arc::new(Self)
    }
}

#[test]
fn a_function_reads_the_facts_and_the_tree_as_the_typescript_types_say() {
    let source = r"
      export const f = ({ file, text, facts, syntax }) => {
        const [match] = syntax.findAll({ kind: 'x' });
        let thrown;
        try { syntax.findAll({}); } catch (error) { thrown = `${error instanceof Error} ${error.message}`; }
        return [
          file, text, facts.specifiers.join(), facts.bindings instanceof Map,
          JSON.stringify(facts.bindings.get('./b')), 'limits' in facts,
          match.text, match.text.length, match.captures.get('N'), JSON.stringify(match.range), match.anchor,
          syntax.anchorAt({ line: 1, column: 4 }), syntax.anchorAt({ line: 0, column: 0 }),
          syntax.anchorAt({}), thrown,
        ].map((one) => ({ subject: String(one) }));
      };
      let kept;
      export const keep = (input) => { kept ??= input; return kept === input || kept.syntax.findAll({ kind: 'x' }).length > 0; };
    ";
    let engine = World::new(&[("/repo/m.mjs", source)]).engine();
    let binding = Binding {
        symbol: "B".to_owned(),
        kind: BindingKind::Named,
        local: None,
        path: None,
        glob: false,
        declares: false,
    };
    let facts = SourceFacts {
        specifiers: vec!["./b".to_owned()],
        bindings: IndexMap::from([("./b".to_owned(), vec![binding])]),
        ..SourceFacts::default()
    };
    let input = CallInput {
        file: "src/å.ts",
        text: "a\0b",
        facts: &facts,
        syntax: Some(&Tree),
    };
    let function = load(&engine, "f").unwrap();
    let Ok(Answer::Subjects(found)) = engine.call(function, "f", &input) else {
        panic!("no subjects");
    };
    let found: Vec<&str> = found.iter().map(|one| one.subject.as_str()).collect();
    assert_eq!(
        found,
        [
            "src/å.ts",
            "a\0b",
            "./b",
            "true",
            "[{\"symbol\":\"B\",\"kind\":\"named\"}]",
            "false",
            "héllo 👋",
            "8",
            "1",
            "{\"start\":{\"line\":2,\"column\":1},\"end\":{\"line\":2,\"column\":9}}",
            "null",
            "at4",
            "null",
            "null",
            "true no positive matcher",
        ]
    );
    // The tree belongs to the call it was handed to.
    let keep = load(&engine, "keep").unwrap();
    assert_eq!(engine.call(keep, "keep", &input), Ok(Answer::Boolean(true)));
    let error = engine.call(keep, "keep", &input).unwrap_err();
    has(&error.to_string(), "only until it returns");
}

#[test]
fn an_answer_is_read_as_what_it_is() {
    let at = |line, column| Position { line, column };
    for (written, read) in [
        ("true", Answer::Boolean(true)),
        ("7.5", Answer::Number(7.5)),
        ("[]", Answer::Subjects(vec![])),
        (
            "[{ subject: 'a\\ud83d' }, { subject: 's', range: { start: { line: 1, column: 2 }, end: { line: 3 } } }]",
            Answer::Subjects(vec![
                Subject {
                    subject: "a\u{fffd}".to_owned(),
                    range: None,
                },
                Subject {
                    subject: "s".to_owned(),
                    range: Some(Range {
                        start: at(1, 2),
                        end: at(3, 0),
                    }),
                },
            ]),
        ),
        ("undefined", Answer::Other("undefined".to_owned())),
        ("'x'", Answer::Other("a string".to_owned())),
        (
            "Promise.resolve(true)",
            Answer::Other("a Promise".to_owned()),
        ),
        (
            "['a']",
            Answer::Other("a list whose entry 0 is a string, not `{ subject }`".to_owned()),
        ),
        (
            "[{ subject: 'a' }, { subject: 7 }]",
            Answer::Other(
                "a list whose entry 1 has a `subject` that is a number, not a string".to_owned(),
            ),
        ),
        (
            "[{}]",
            Answer::Other(
                "a list whose entry 0 has a `subject` that is undefined, not a string".to_owned(),
            ),
        ),
    ] {
        assert_eq!(
            answer(&format!("export const f = () => ({written});")),
            Ok(read),
            "{written}"
        );
    }
    let nan = answer("export const f = () => NaN;").unwrap();
    assert!(matches!(nan, Answer::Number(one) if one.is_nan()));
}

#[test]
fn what_a_module_throws_is_said_as_it_said_it() {
    assert_eq!(
        refusal("export const f = () => { throw new TypeError('boom'); };"),
        "TypeError: boom"
    );
    assert_eq!(
        refusal("export const f = () => { throw 'plain'; };"),
        "plain"
    );
    assert_eq!(refusal("throw new Error('boom');"), "Error: boom");
    has(&refusal("export const f = ("), "SyntaxError");
    has(&refusal("await new Promise(() => {});"), "never happens");
    let engine = World::new(&[("/repo/m.mjs", "export const n = 3;")]).engine();
    let module = engine.import("/repo/m.mjs").unwrap();
    assert_eq!(
        engine.function(module, "n"),
        Ok(Exported::NotAFunction("number".to_owned()))
    );
    assert_eq!(engine.function(module, "gone"), Ok(Exported::Absent));
}

#[test]
fn each_engine_reads_the_module_and_its_siblings_as_they_are_now() {
    let world = World::new(&[
        (
            "/repo/m.mjs",
            "import { n } from './n.mjs'; export const f = () => n;",
        ),
        ("/repo/n.mjs", "export const n = 1;"),
    ]);
    assert_eq!(run(&world), Ok(Answer::Number(1.0)));
    world.files.write("/repo/n.mjs", "export const n = 2;");
    assert_eq!(run(&world), Ok(Answer::Number(2.0)));
    world
        .files
        .write("/repo/m.mjs", "export const f = () => 3;");
    assert_eq!(run(&world), Ok(Answer::Number(3.0)));
}

// --- Manifests ----------------------------------------------------------------------------------

fn manifest(source: &str) -> Result<(String, usize), String> {
    let engine = World::new(&[("/repo/architecture.config.mjs", source)]).engine();
    engine
        .read_module("/repo/architecture.config.mjs")
        .map(|read| (read.value.to_json_string(), read.inline_functions))
}

#[test]
fn a_manifest_is_its_default_export_as_plain_data() {
    for (source, json) in [
        (
            "export default { b: 1.5, a: [null, true, 'x'], 2: {}, 1: 0.1 };",
            "{\"1\":0.1,\"2\":{},\"b\":1.5,\"a\":[null,true,\"x\"]}",
        ),
        (
            "export const tree = {}; export const defs = 1;",
            "{\"defs\":1,\"tree\":{}}",
        ),
        ("export default await Promise.resolve([1]);", "[1]"),
        (
            "export default Object.assign(Object.create(null), { a: 1 });",
            "{\"a\":1}",
        ),
    ] {
        assert_eq!(manifest(source), Ok((json.to_owned(), 0)), "{source}");
    }
    let inline =
        "export default { a: { fn: () => true }, b: [{ fn: './x.mjs#f' }, { fn: () => 1 }] };";
    assert_eq!(
        manifest(inline),
        Ok((
            "{\"a\":{\"fn\":\"<manifest>#fn1\"},\"b\":[{\"fn\":\"./x.mjs#f\"},{\"fn\":\"<manifest>#fn2\"}]}".to_owned(),
            2
        ))
    );
}

#[test]
fn a_function_a_manifest_wrote_inline_is_called_by_its_name() {
    let world = World::new(&[(
        "/repo/architecture.config.mjs",
        "export default { fn: ({ file }) => file === 'src/a.ts' };",
    )]);
    let engine = world.engine();
    let read = engine.read_module("/repo/architecture.config.mjs").unwrap();
    assert_eq!(
        read.value.as_object().unwrap().get("fn"),
        Some(&Value::String("<manifest>#fn1".to_owned()))
    );
    let function = engine.inline_function("<manifest>#fn1").unwrap();
    let facts = SourceFacts::default();
    assert_eq!(
        engine.call(function, "<manifest>#fn1", &input(&facts)),
        Ok(Answer::Boolean(true))
    );
}

#[test]
fn what_is_not_plain_data_is_refused_by_its_path() {
    for (source, part) in [
        (
            "export default { a: { b: undefined } };",
            "a.b is `undefined`",
        ),
        ("export default { a: [() => 1] };", "a[0] is a function"),
        (
            "export default { a: { fn: () => 1, b: 1 } };",
            "a.fn is a function",
        ),
        ("export default { a: /x/ };", "a is a RegExp"),
        ("export default new Map();", "the manifest is a Map"),
        ("export default { a: 1n };", "a is a bigint"),
        ("export default Promise.resolve({});", "is a Promise"),
        ("const a = {}; a.a = a; export default a;", "holds itself"),
        (
            "let a = [1]; for (let i = 0; i < 60; i += 1) a = [a, a]; export default a;",
            "64 MiB",
        ),
    ] {
        has(&manifest(source).unwrap_err(), part);
    }
}

#[test]
fn a_policy_that_names_no_module_starts_nothing() {
    let began = Instant::now();
    for _ in 0..1000 {
        drop(World::new(&[]).engine());
    }
    assert!(began.elapsed() < Duration::from_secs(5));
}

// --- The review of #207 -------------------------------------------------------------------------

#[test]
fn what_a_module_queues_as_it_loads_runs_before_it_is_read() {
    let late = "const m = { a: 1 }; let p = Promise.resolve(); for (let i = 0; i < 50; i += 1) p = p.then(() => {}); p.then(() => { m.late = true; }); export default m;";
    assert_eq!(
        manifest(late),
        Ok(("{\"a\":1,\"late\":true}".to_owned(), 0))
    );
    let world = World::new(&[(
        "/repo/m.mjs",
        "const again = () => Promise.resolve().then(again); again(); export const f = () => true;",
    )])
    .hurried();
    let error = run(&world).unwrap_err();
    assert!(matches!(error, JsError::TimedOut { .. }), "{error}");
}

#[test]
fn a_promise_rejected_and_never_handled_fails_the_load() {
    for source in [
        "Promise.reject(new Error('boom')); export const f = () => true;",
        "(async () => { await null; throw new Error('boom'); })(); export const f = () => true;",
        "import('./gone.mjs').then(() => {}, () => { throw new Error('boom'); }); export const f = () => true;",
        "export const f = () => { Promise.reject(new Error('boom')); return true; };",
        "export const f = () => { Promise.resolve().then(() => { throw new Error('boom'); }); return true; };",
    ] {
        let error = refusal(source);
        has(&error, "Error: boom");
        has(&error, "never handled");
    }
    has(
        &manifest("Promise.reject(new Error('boom')); export default {};").unwrap_err(),
        "Error: boom",
    );
    for rejects in [
        "Promise.reject(new Error('boom'))",
        "Promise.resolve().then(() => { throw new Error('boom'); })",
    ] {
        let source = format!("export default {{ get a() {{ {rejects}; return 1; }} }};");
        has(&manifest(&source).unwrap_err(), "never handled");
    }
    for source in [
        "const p = Promise.reject(1); p.catch(() => {}); export const f = () => true;",
        "const p = Promise.reject(1); Promise.resolve().then(() => p.catch(() => {})); export const f = () => true;",
        "try { await import('./gone.mjs'); } catch {} export const f = () => true;",
        "await Promise.allSettled([Promise.reject(1)]); export const f = () => true;",
    ] {
        assert_eq!(answer(source), Ok(Answer::Boolean(true)), "{source}");
    }
}

#[test]
fn a_module_that_replaces_the_builtins_changes_nothing_the_engine_reads() {
    let hostile = r"
      const wrong = () => { throw new Error('replaced'); };
      for (const kind of [Array, String, Map, Set, RegExp, Function, Object, Number, Promise]) {
        for (const name of Object.getOwnPropertyNames(kind.prototype)) {
          if (name === 'constructor' || name === '__proto__' || name === 'then') continue;
          try { Object.defineProperty(kind.prototype, name, { value: wrong }); } catch {}
        }
      }
      for (const name of ['0', '1', 'value', 'get', 'set', 'line']) {
        Object.defineProperty(Object.prototype, name, { __proto__: null, configurable: true, get: wrong, set: wrong });
      }
      Array.prototype[Symbol.iterator] = wrong;
      Map.prototype[Symbol.iterator] = wrong;
      JSON.parse = wrong; JSON.stringify = wrong;
      Object.defineProperty = wrong; Object.getPrototypeOf = wrong; Array.isArray = wrong;
      globalThis.Map = wrong; globalThis.String = wrong; globalThis.Error = wrong;
      export const f = () => true;
    ";
    let victim = "import data from './d.json' with { type: 'json' };
      export const g = ({ syntax, facts }) => { console.log('a', 1); return [{ subject: data.key, range: { start: { line: 1, column: 2 }, end: { line: 1, column: 3 } } }, { subject: syntax.findAll({ kind: 'x' })[0].text }, { subject: typeof facts.bindings }]; };";
    let world = World::new(&[
        ("/repo/m.mjs", hostile),
        ("/repo/victim.mjs", victim),
        ("/repo/d.json", "{ \"key\": \"k\" }"),
    ]);
    let engine = world.engine();
    engine.import("/repo/m.mjs").unwrap();
    let module = engine.import("/repo/victim.mjs").unwrap();
    let Exported::Function(function) = engine.function(module, "g").unwrap() else {
        panic!("no function");
    };
    let binding = Binding {
        symbol: "B".to_owned(),
        kind: BindingKind::Named,
        local: None,
        path: None,
        glob: false,
        declares: false,
    };
    let facts = SourceFacts {
        bindings: IndexMap::from([("./b".to_owned(), vec![binding])]),
        ..SourceFacts::default()
    };
    let asking = CallInput {
        syntax: Some(&Tree),
        ..input(&facts)
    };
    let found = match engine.call(function, "g", &asking) {
        Ok(Answer::Subjects(found)) => found,
        other => panic!("{other:?}"),
    };
    let subjects: Vec<&str> = found.iter().map(|one| one.subject.as_str()).collect();
    assert_eq!(subjects, ["k", "héllo 👋", "object"]);
    assert!(found.first().unwrap().range.is_some());
    assert_eq!(world.console.printed(), ["a 1"]);
}

#[test]
fn modules_of_one_load_share_a_realm_as_in_node() {
    let world = World::new(&[
        (
            "/repo/one.mjs",
            "Array.prototype.shout = function () { return 'ours'; };",
        ),
        (
            "/repo/m.mjs",
            "export const f = () => [{ subject: [].shout() }];",
        ),
    ]);
    let engine = world.engine();
    engine.import("/repo/one.mjs").unwrap();
    let function = load(&engine, "f").unwrap();
    let facts = SourceFacts::default();
    let found = engine.call(function, "f", &input(&facts));
    assert_eq!(
        found,
        Ok(Answer::Subjects(vec![Subject {
            subject: "ours".to_owned(),
            range: None
        }]))
    );
}

#[cfg(unix)]
#[test]
fn a_module_cannot_learn_what_lies_outside_the_repository() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(dir.path().join("there.mjs"), "").unwrap();
    for (link, to) in [("a.mjs", "there.mjs"), ("b.mjs", "gone.mjs")] {
        std::os::unix::fs::symlink(dir.path().join(to), root.join(link)).unwrap();
    }
    std::fs::write(
        root.join("m.mjs"),
        "const said = async (one) => { try { await import(one); return 'loaded'; } catch (error) { return error.message.replaceAll(one.slice(one.lastIndexOf('/') + 1), '_'); } };
        const all = [await said('../there.mjs'), await said('../gone.mjs'), await said('./a.mjs'), await said('./b.mjs')];
        export const f = () => all.map((subject) => ({ subject }));",
    )
    .unwrap();
    let engine = JsEngine::new(JsOptions::live(&root.to_string_lossy(), None));
    let module = engine
        .import(&root.join("m.mjs").to_string_lossy())
        .unwrap();
    let Exported::Function(function) = engine.function(module, "f").unwrap() else {
        panic!("no function");
    };
    let facts = SourceFacts::default();
    let Ok(Answer::Subjects(found)) = engine.call(function, "f", &input(&facts)) else {
        panic!("no subjects");
    };
    let said: Vec<&str> = found.iter().map(|one| one.subject.as_str()).collect();
    let [there, gone, linked, dangling] = said.as_slice() else {
        panic!("{said:?}");
    };
    assert_eq!(there, gone);
    assert_eq!(linked, dangling);
    assert!(!linked.contains("there"), "{linked}");
}

#[test]
fn a_proxy_over_a_list_or_an_object_is_what_it_stands_for() {
    assert_eq!(
        manifest("export default { a: new Proxy([1, { b: 2 }], {}), c: new Proxy({ d: 3 }, {}) };"),
        Ok(("{\"a\":[1,{\"b\":2}],\"c\":{\"d\":3}}".to_owned(), 0))
    );
    has(
        &manifest(
            "export default new Proxy([], { get: (_, key) => (key === 'length' ? 2 ** 40 : 1) });",
        )
        .unwrap_err(),
        "64 MiB",
    );
}

#[test]
fn the_input_is_the_plain_object_it_is_in_node() {
    let source = "let kept; let first;
      export const f = (input) => {
        if (kept === undefined) { kept = input; return true; }
        first = kept.facts.specifiers[0];
        input.facts = { specifiers: ['mine'] };
        return [{ subject: first }, { subject: input.facts.specifiers[0] }, { subject: Object.keys({ ...input }).join() }];
      };";
    let engine = World::new(&[("/repo/m.mjs", source)]).engine();
    let function = load(&engine, "f").unwrap();
    let of = |name: &str| SourceFacts {
        specifiers: vec![name.to_owned()],
        ..SourceFacts::default()
    };
    assert_eq!(
        engine.call(function, "f", &input(&of("./first"))),
        Ok(Answer::Boolean(true))
    );
    let Ok(Answer::Subjects(found)) = engine.call(function, "f", &input(&of("./second"))) else {
        panic!("no subjects");
    };
    let found: Vec<&str> = found.iter().map(|one| one.subject.as_str()).collect();
    assert_eq!(found, ["./first", "mine", "file,text,facts,syntax"]);
}

#[test]
fn a_json_sibling_may_start_with_a_byte_order_mark() {
    let world = World::new(&[
        (
            "/repo/m.mjs",
            "import data from './d.json' with { type: 'json' }; export const f = () => data.n;",
        ),
        ("/repo/d.json", "\u{feff}{ \"n\": 4, \"__proto__\": 1 }"),
    ]);
    assert_eq!(run(&world), Ok(Answer::Number(4.0)));
    world.files.write("/repo/d.json", "{ n: 4 }");
    has(&run(&world).unwrap_err().to_string(), "SyntaxError");
}

#[test]
fn the_rest_of_the_console_is_there() {
    let world = World::new(&[(
        "/repo/m.mjs",
        "console.group('g'); console.log('in'); console.group(); console.dir({ a: 1 }); console.groupEnd(); console.groupEnd(); console.groupEnd();
        console.count(); console.count(); console.countReset(); console.count(); console.count('x');
        console.assert(true, 'no'); console.assert(false, 'yes'); console.trace('t'); console.table([1]);
        for (const name of ['time', 'timeLog', 'timeEnd', 'timeStamp', 'profile', 'profileEnd', 'clear']) console[name]('n');
        export const f = () => true;",
    )]);
    assert_eq!(run(&world), Ok(Answer::Boolean(true)));
    assert_eq!(
        world.console.printed(),
        [
            "g",
            "  in",
            "    {\"a\":1}",
            "default: 1",
            "default: 2",
            "default: 1",
            "x: 1",
            "Assertion failed: yes",
            "Trace: t",
            "[1]",
        ]
    );
}

#[test]
fn what_a_module_prints_is_escaped_and_cut() {
    let world = World::new(&[(
        "/repo/m.mjs",
        "console.log('a\\u001b[2Jb\\r\\n\\tc\\u0085\\u0007'); for (let i = 0; i < 200; i += 1) console.log('x'.repeat(10000)); export const f = () => true;",
    )]);
    assert_eq!(run(&world), Ok(Answer::Boolean(true)));
    let printed = world.console.printed();
    assert_eq!(printed.first().unwrap(), "a\\x1b[2Jb\\x0d\n\tc\\x85\\x07");
    let total: usize = printed.iter().map(String::len).sum();
    assert!(total < (1 << 20) + 200, "{total}");
    has(printed.last().unwrap(), "cut here, at the 1 MiB");
    assert_eq!(
        printed
            .iter()
            .filter(|one| one.contains("cut here"))
            .count(),
        1
    );

    assert_eq!(
        refusal("throw new Error('\\u001b]0;title\\u0007');"),
        "Error: \\x1b]0;title\\x07"
    );
    let named = "class K {} Object.defineProperty(K, 'name', { value: '\\u001b[31m' }); export const f = () => new K();";
    assert_eq!(answer(named), Ok(Answer::Other("a \\x1b[31m".to_owned())));
    has(
        &manifest("export default { '\\u001b[31m': undefined };").unwrap_err(),
        "\\x1b[31m is `undefined`",
    );
}

#[test]
fn a_thrown_null_is_not_called_a_lack_of_memory() {
    let error = answer("export const f = () => { throw null; };").unwrap_err();
    assert!(
        matches!(&error, JsError::Threw(said) if said.starts_with("null")),
        "{error}"
    );
}

#[test]
fn an_error_that_loops_as_it_is_read_stops_the_engine() {
    let world = World::new(&[(
        "/repo/m.mjs",
        "export const f = () => { const error = new Error(); Object.defineProperty(error, 'message', { get() { for (;;) {} } }); throw error; };",
    )])
    .hurried();
    let error = run(&world).unwrap_err();
    assert!(matches!(error, JsError::TimedOut { .. }), "{error}");
    assert_eq!(world.quarantine.held(), ["/repo/m.mjs"]);
}

#[test]
fn a_module_that_exports_then_is_what_it_resolves_with() {
    for (source, json) in [
        (
            "export const then = (done) => done({ default: { a: 1 } }); export default { a: 2 };",
            "{\"a\":1}",
        ),
        ("export const then = (done) => done({ a: 1 });", "{\"a\":1}"),
        ("export const then = (done) => done(7);", "7"),
        (
            "export const then = 1; export const a = 2;",
            "{\"a\":2,\"then\":1}",
        ),
    ] {
        assert_eq!(manifest(source), Ok((json.to_owned(), 0)), "{source}");
    }
    let given = "const g = () => false; export const then = (done) => done({ f: g }); export const f = () => true;";
    assert_eq!(answer(given), Ok(Answer::Boolean(false)));
    let world = World::new(&[(
        "/repo/m.mjs",
        "export const then = (done) => done([]); export const f = () => true;",
    )]);
    let engine = world.engine();
    let module = engine.import("/repo/m.mjs").unwrap();
    assert_eq!(engine.function(module, "f"), Ok(Exported::Absent));
    has(
        &refusal(
            "export const then = (_, fail) => fail(new Error('boom')); export const f = () => true;",
        ),
        "Error: boom",
    );
    has(
        &refusal("export const then = () => {}; export const f = () => true;"),
        "never happens",
    );
}

#[test]
fn a_rule_past_a_bound_fails_the_run_though_the_module_hides_it() {
    for rule in ["{ kind: 'x'.repeat(5000) }", "{ kind: 'x'.repeat(100000) }"] {
        let source = format!(
            "export const f = ({{ syntax }}) => {{ try {{ syntax.findAll({rule}); }} catch {{}} return true; }}; export const g = () => true;"
        );
        let engine = World::new(&[("/repo/m.mjs", &source)]).engine();
        let (f, g) = (load(&engine, "f").unwrap(), load(&engine, "g").unwrap());
        let facts = SourceFacts::default();
        let asking = CallInput {
            syntax: Some(&Tree),
            ..input(&facts)
        };
        let error = engine.call(f, "f", &asking).unwrap_err();
        assert!(matches!(error, JsError::Query { .. }), "{error}");
        // It is this call's, and not the next one's.
        assert_eq!(engine.call(g, "g", &asking), Ok(Answer::Boolean(true)));
    }
}
