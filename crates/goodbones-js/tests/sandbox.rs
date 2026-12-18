//! What a module may do, what it is refused, and what bounds it. Nothing here asserts on how long
//! a run took: a bound a test has to reach is made short, and one it must not reach is left long.
#![forbid(unsafe_code)]
// An integration test is all helpers, which clippy's test exemptions do not reach.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use goodbones_core::kernel::facts::{Binding, BindingKind, SourceFacts};
use goodbones_core::kernel::value::Value;
use goodbones_core::ports::ModuleReader;
use goodbones_core::ports::syntax_matcher::{
    Position, Range, SyntaxMatch, SyntaxRuleInvalid, SyntaxTree,
};
use goodbones_js::bounds::{Bounds, STACK_BYTES};
use goodbones_js::testing::{ConsoleFake, ModuleFilesFake};
use goodbones_js::{
    Answer, CallInput, Exported, FunctionId, JsEngine, JsError, JsOptions, Quarantine, Subject,
};
use indexmap::IndexMap;

struct World {
    files: Arc<ModuleFilesFake>,
    console: Arc<ConsoleFake>,
    quarantine: Quarantine,
    bounds: Bounds,
    locale: Option<String>,
}

impl World {
    fn new(files: &[(&str, &str)]) -> Self {
        Self {
            files: Arc::new(ModuleFilesFake::new(files)),
            console: Arc::default(),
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

    fn engine(&self) -> JsEngine {
        JsEngine::new(JsOptions {
            repo_root: "/repo".to_owned(),
            files: self.files.clone(),
            console: self.console.clone(),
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

fn load(engine: &JsEngine, name: &str) -> Result<FunctionId, JsError> {
    let module = engine.import("/repo/m.mjs")?;
    match engine.function(module, name)? {
        Exported::Function(id) => Ok(id),
        other => panic!("{name} is {other:?}"),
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

struct Slow;

impl SyntaxTree for Slow {
    fn find_all(&self, _rule: &serde_json::Value) -> Result<Vec<SyntaxMatch>, SyntaxRuleInvalid> {
        std::thread::sleep(Duration::from_millis(50));
        Ok(vec![])
    }

    fn anchor_at(&self, _position: Position) -> Option<String> {
        None
    }
}

#[test]
fn the_engine_s_own_answers_are_not_the_module_s_time_up_to_a_point() {
    let source = "export const f = () => true;
        export const some = ({ syntax }) => { for (let i = 0; i < 20; i += 1) syntax.findAll({}); return true; };
        export const endless = ({ syntax }) => { for (;;) syntax.findAll({}); };";
    let mut world = World::new(&[("/repo/m.mjs", source)]).hurried();
    let facts = SourceFacts::default();
    let asking = CallInput {
        syntax: Some(&Slow),
        ..input(&facts)
    };
    // A second of answers, over a bound of half of one.
    let engine = world.engine();
    let some = load(&engine, "some").unwrap();
    assert_eq!(
        engine.call(some, "some", &asking),
        Ok(Answer::Boolean(true))
    );
    world.bounds.answer_timeout = Duration::from_millis(200);
    let engine = world.engine();
    let endless = load(&engine, "endless").unwrap();
    let error = engine.call(endless, "endless", &asking).unwrap_err();
    assert!(matches!(error, JsError::TimedOut { .. }), "{error}");
}

#[test]
fn after_a_timeout_the_engine_runs_nothing_more() {
    let world = World::new(&[(
        "/repo/m.mjs",
        "export const f = () => { for (;;) {} };\nexport const g = () => true;",
    )])
    .hurried();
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

#[test]
fn a_module_that_timed_out_is_not_run_again_until_a_file_it_came_from_changes() {
    let world = World::new(&[
        ("/repo/architecture.yaml", "one"),
        ("/repo/m.mjs", "import { stop } from './n.mjs';\nexport const f = () => { while (stop) {} return true; };"),
        ("/repo/n.mjs", "console.log('run'); export const stop = true;"),
        ("/repo/other.mjs", ""),
    ])
    .hurried();
    let attempt = || {
        let engine = world.engine();
        engine.watch("/repo/architecture.yaml");
        let function = load(&engine, "f")?;
        engine.call(function, "./m.mjs#f", &input(&SourceFacts::default()))
    };
    let runs = || world.console.printed().len();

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
    world.files.write(
        "/repo/n.mjs",
        "console.log('run'); export const stop = false;",
    );
    assert_eq!(attempt(), Ok(Answer::Boolean(true)));
    assert_eq!(runs(), 3);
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
        "Cannot find module '/repo/gone.mjs'",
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
        "outside the repository",
    );
    for path in ["/outside.mjs", "/repository/n.mjs"] {
        let error = world.engine().import(path).unwrap_err();
        has(&error.to_string(), "outside the repository");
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
        has(&error, "outside the repository");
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

    fn anchor_at(&self, position: Position) -> Option<String> {
        (position.line == 1).then(|| format!("at{}", position.column))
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
        (
            "[{ subject: 'a', range: {} }]",
            Answer::Other(
                "a list whose entry 0 has a `range` without a line at both ends".to_owned(),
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
