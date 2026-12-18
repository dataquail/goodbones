//! What a `fn` module may ask of the live matcher: a query cannot be interrupted and recurses, so
//! it runs on the module's own thread, and the costliest rule let through stays inside its stack.
#![forbid(unsafe_code)]
// An integration test is all helpers, which clippy's test exemptions do not reach.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::ports::syntax_matcher::SyntaxMatcher as _;
use goodbones_js::testing::{ConsoleFake, ModuleFilesFake};
use goodbones_js::{Answer, CallInput, Exported, JsEngine, JsError, JsOptions};

/// What `f` answers for a TypeScript file.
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
