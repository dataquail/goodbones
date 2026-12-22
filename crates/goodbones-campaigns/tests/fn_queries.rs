//! What a `fn` module may ask of the live matcher: a query cannot be interrupted and recurses, so
//! it runs on the module's own thread, and the costliest rule let through stays inside its stack.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::sync::Arc;
use std::time::Duration;

use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::ports::syntax_matcher::SyntaxMatcher as _;
use goodbones_js::bounds::SUBJECT_DEPTH;
use goodbones_js::testing::{ConsoleFake, ModuleFilesFake};
use goodbones_js::{Answer, CallInput, Exported, JsEngine, JsError, JsOptions};

/// What `f` answers for a TypeScript file.
#[expect(
    clippy::panic_in_result_fn,
    reason = "an `f` that is no function, or text that does not parse, is the test's mistake, not an error the engine answers"
)]
fn ask(module: &str, text: &str, timeout: Duration) -> Result<Answer, JsError> {
    let mut options = JsOptions::live("/repo", None);
    options.files = Arc::new(ModuleFilesFake::new(&[("/repo/m.mjs", module)]));
    options.console = Arc::new(ConsoleFake::default());
    options.bounds.call_timeout = timeout;
    let engine = JsEngine::new(options);
    let module = engine.import("/repo/m.mjs")?;
    let Exported::Function(function) = engine.function(module, "f")? else {
        panic!("f is no function");
    };
    let tree = AstGrepMatcher::typescript()
        .parse("src/a.ts", text)
        .unwrap();
    engine.call(
        function,
        "./m.mjs#f",
        &CallInput {
            file: "src/a.ts",
            text,
            facts: &SourceFacts::default(),
            syntax: Some(tree.as_ref()),
        },
    )
}

#[test]
fn a_costly_query_ends_at_the_deadline() {
    let module = "const nest = (n) => n === 0 ? { kind: 'nothing_like_it' } : { any: [{ has: { ...any(n), stopBy: 'end' } }, { inside: { ...any(n), stopBy: 'end' } }] };
      const any = (n) => nest(n - 1);
      export const f = ({ syntax }) => { syntax.findAll({ ...nest(7).any ? { any: [{ kind: 'identifier' }], all: [nest(6)] } : {} }); return true; };";
    let module = module.replace("nothing_like_it", "class_body");
    let text = "const a = (b: string) => [b, { c: b }];\n".repeat(400);
    let error = ask(&module, &text, Duration::from_secs(1)).unwrap_err();
    assert!(matches!(error, JsError::TimedOut { .. }), "{error}");
}

/// The longest pattern let through, at each shape that nests on the fewest bytes, under the
/// deepest rule, asked from the bottom of the module's own stack: an overflow here would end the
/// test process.
#[test]
fn the_deepest_rule_let_through_does_not_overflow() {
    let module = r"
      const size = 4096;
      const fill = (open, close, middle) => {
        const times = Math.floor((size - middle.length) / (open.length + close.length));
        return open.repeat(times) + middle + close.repeat(times);
      };
      const shapes = [
        fill('(', ')', 'x'), fill('[', ']', 'x'), fill('{', '}', ''), fill('!', '', 'x'),
        fill('- ', '', 'x'), fill('', '+x', 'x'), fill('', '.x', 'x'), fill('', '()', 'x'),
        fill('', '[0]', 'x'), fill('x=>', '', 'x'), fill('x=', '', 'x'), fill('', '!', 'x'),
        fill('if(x)', '', ';'), fill('`${', '}`', 'x'), fill('<T>', '', 'x'), fill('(', '', 'x'),
        fill('[', '', ''), fill('{', '', ''), fill('new ', '', 'x'), fill('x?', ':x', 'x'),
        fill('await ', '', 'x'), fill('a:', '', ';'), fill('$A,', '', 'x'),
      ];
      const wrap = (rule, levels) => {
        let out = rule;
        for (let at = 0; at < levels; at += 1) out = { not: out };
        return out;
      };
      const deep = (then) => {
        // To where the module's own stack ends, and then back far enough to ask.
        const down = () => {
          let held;
          try { held = down(); } catch { return 40; }
          if (held === 0) return 0;
          if (held > 1) return held - 1;
          then();
          return 0;
        };
        down();
      };
      export const f = ({ syntax, text }) => {
        let asked = 0;
        for (const pattern of [...shapes, text.slice(0, size)]) {
          for (const levels of [60]) {
            deep(() => {
              try { syntax.findAll(wrap({ pattern }, levels)); } catch {}
              asked += 1;
            });
          }
        }
        return asked;
      };
    ";
    // A source nested past any pattern, so that a match recurses as deep as the pattern goes.
    let text = format!("{}x{};\n", "(".repeat(2_100), ")".repeat(2_100));
    let answer = ask(module, &text, Duration::from_secs(240));
    assert_eq!(answer, Ok(Answer::Number(24.0)));
}

const LONG: Duration = Duration::from_secs(240);

/// A module that asks one rule and hides whatever happens.
fn hides(rule: &str) -> String {
    format!(
        "export const f = ({{ syntax }}) => {{ try {{ return syntax.findAll({rule}).length; }} catch {{ return true; }} }};"
    )
}

/// A chain of members `levels` deep, as the matcher's grammar nests it.
fn chain(levels: usize) -> String {
    format!("x{}", ".x".repeat(levels))
}

fn brackets(levels: usize) -> String {
    format!("{}x{}", "[".repeat(levels), "]".repeat(levels))
}

/// Each of these recurses over the file inside the matcher, and overflowed the stack.
const RECURSES: [&str; 6] = [
    "{ pattern: 'f($A, $A)' }",
    "{ all: [{ pattern: 'f($A, $_B)' }, { pattern: 'f($_B, $A)' }] }",
    "{ pattern: 'f($$$A, 1, $$$A)' }",
    "{ has: { nthChild: { position: 9, ofRule: { pattern: '$A' } } } }",
    "{ has: { kind: 'class_body', stopBy: { kind: 'class_body' } } }",
    "{ any: [{ has: { field: 'name', has: { kind: 'class_body', stopBy: { kind: 'class_body' } } } }, { kind: 'class_body' }] }",
];

#[test]
fn a_rule_that_recurses_over_the_file_is_refused_on_one_too_deep() {
    for text in [
        format!("f({0}, {0});\n", chain(200_000)),
        // What oxc rejects at its first token, so no parser before this one overflows.
        format!(") f({0}, {0});\n", brackets(70_000)),
    ] {
        for rule in RECURSES {
            let error = ask(&hides(rule), &text, LONG).unwrap_err();
            assert!(matches!(error, JsError::Query { .. }), "{rule}: {error}");
            let said = error.to_string();
            assert!(said.contains("\"src/a.ts\" nests "), "{said}");
            assert!(
                said.contains(&format!("past the {SUBJECT_DEPTH} a rule")),
                "{said}"
            );
        }
    }
}

#[test]
fn a_rule_that_does_not_recurse_answers_for_a_file_however_deep() {
    let text = format!("f({0}, {0});\n", chain(50_000));
    for (rule, count) in [
        ("{ pattern: 'f($A, $B)' }", 1.0),
        ("{ pattern: 'f($_A, $_A)' }", 1.0),
        ("{ kind: 'call_expression' }", 1.0),
        ("{ kind: 'class_body' }", 0.0),
    ] {
        assert_eq!(
            ask(&hides(rule), &text, LONG),
            Ok(Answer::Number(count)),
            "{rule}"
        );
    }
}

/// The deepest file a recursing rule may read, under the deepest rule and the bottom of the
/// module's own stack.
#[test]
fn the_deepest_file_let_through_does_not_overflow() {
    let module = r"
      const wrap = (rule, levels) => {
        let out = rule;
        for (let at = 0; at < levels; at += 1) out = { not: out };
        return out;
      };
      const deep = (then) => {
        const down = () => {
          let held;
          try { held = down(); } catch { return 40; }
          if (held === 0) return 0;
          if (held > 1) return held - 1;
          then();
          return 0;
        };
        down();
      };
      const parens = (inner) => '('.repeat(2000) + inner + ')'.repeat(2000);
      const stops = { kind: 'class_body', stopBy: { kind: 'class_body' } };
      export const f = ({ syntax }) => {
        let asked = 0;
        for (const rule of [
          wrap({ pattern: 'f($A, $A)' }, 58),
          // Asked of the root alone: asked of every node, it costs the square of the depth.
          { all: [{ kind: 'program' }, wrap({ has: stops }, 56)] },
          { pattern: parens('g($A, $A)') },
        ]) deep(() => { asked += syntax.findAll(rule).length >= 0 ? 1 : 0; });
        return asked;
      };
    ";
    let deep = chain(SUBJECT_DEPTH - 10);
    let half = chain(SUBJECT_DEPTH - 2_100);
    for text in [
        format!("f({deep}, {deep});\n"),
        format!("f({0}, {0});\n", brackets(SUBJECT_DEPTH - 10)),
        format!(
            "{}g({half}, {half}){};\n",
            "(".repeat(2_000),
            ")".repeat(2_000)
        ),
    ] {
        assert_eq!(ask(module, &text, LONG), Ok(Answer::Number(3.0)));
    }
}

#[test]
fn what_a_query_finds_is_counted_before_it_is_copied() {
    // A megabyte, of which every level around it holds its own copy.
    let nested = format!(
        "{}'{}'{};\n",
        "[".repeat(2_000),
        "x".repeat(1_000_000),
        "]".repeat(2_000)
    );
    // One node of many children, and a rule that lists them under two thousand names.
    let wide = format!("[{}];\n", "1,".repeat(200_000));
    for (rule, text) in [
        ("{ kind: 'array' }", &nested),
        ("{ pattern: '[$A]' }", &nested),
        (
            "{ all: Array.from({ length: 2000 }, (_, at) => ({ pattern: `[$$$A${at}]` })) }",
            &wide,
        ),
    ] {
        let error = ask(&hides(rule), text, LONG).unwrap_err();
        assert!(matches!(error, JsError::Query { .. }), "{rule}: {error}");
        assert!(
            error
                .to_string()
                .contains("\"src/a.ts\" is larger than the 128 MiB"),
            "{error}"
        );
    }
    assert_eq!(
        ask(&hides("{ pattern: '[$$$A]' }"), &wide, LONG),
        Ok(Answer::Number(1.0))
    );
}
