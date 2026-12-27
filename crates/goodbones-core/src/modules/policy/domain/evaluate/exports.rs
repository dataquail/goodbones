//! Judging the names an edge pulls across against the `exports` rules that select its importer.
//! Ported from the evaluation half of `packages/core/src/core/exports.ts`.

use crate::kernel::errors::ImportUnresolved;
use crate::kernel::facts::Binding;
use crate::kernel::violation::{Violation, ViolationKind};
use crate::modules::policy::domain::exports::{CompiledExportRule, covers, export_rules_selecting};
use crate::modules::policy::domain::patterns::target_allowed;
use crate::ports::ModuleResolver;

pub type SelectedExportRule<'a> = (&'a CompiledExportRule, Vec<Option<String>>);

/// A violation, with the rule and the bindings it is about, for a host that offers the fix.
#[derive(Debug, Clone)]
pub struct ExportViolation<'a> {
    pub violation: Violation,
    pub rule: &'a CompiledExportRule,
    pub bindings: Vec<Binding>,
}

/// Resolves the edge, only when a rule selects the importer and the edge binds a name, and judges
/// its bindings. A rule carrying a fix reports once for the whole declaration, which the fix
/// rewrites as a unit; one without reports once per symbol. The subject is `target#a,b`.
pub fn evaluate_selected_bindings<'a>(
    selected: &[SelectedExportRule<'a>],
    resolver: &dyn ModuleResolver,
    importer: &str,
    specifier: &str,
    bindings: &[Binding],
) -> Result<Vec<ExportViolation<'a>>, ImportUnresolved> {
    if selected.is_empty() || bindings.is_empty() {
        return Ok(Vec::new());
    }
    let target = resolver.resolve(importer, specifier)?;
    let mut violations = Vec::new();
    for (rule, captures) in selected {
        if !target_allowed(&rule.to, &rule.to_not, captures, &target.path) {
            continue;
        }
        let offending: Vec<Binding> = bindings
            .iter()
            .filter(|binding| covers(rule, binding))
            .cloned()
            .collect();
        if offending.is_empty() {
            continue;
        }
        let groups = if rule.fix.is_none() {
            offending.into_iter().map(|binding| vec![binding]).collect()
        } else {
            vec![offending]
        };
        for group in groups {
            let symbols: Vec<&str> = group
                .iter()
                .map(|binding| binding.symbol.as_str())
                .collect();
            violations.push(ExportViolation {
                violation: Violation {
                    kind: ViolationKind::Export,
                    rule_name: rule.name.clone(),
                    message: rule.message.clone(),
                    file: importer.to_owned(),
                    subject: Some(format!("{}#{}", target.path, symbols.join(","))),
                },
                rule,
                bindings: group,
            });
        }
    }
    Ok(violations)
}

pub fn evaluate_binding_edge<'a>(
    rules: &'a [CompiledExportRule],
    resolver: &dyn ModuleResolver,
    importer: &str,
    specifier: &str,
    bindings: &[Binding],
) -> Result<Vec<ExportViolation<'a>>, ImportUnresolved> {
    evaluate_selected_bindings(
        &export_rules_selecting(rules, importer),
        resolver,
        importer,
        specifier,
        bindings,
    )
}

#[cfg(test)]
mod tests {
    use indexmap::IndexMap;
    use serde_json::{Value, json};

    use super::*;
    use crate::kernel::facts::{BindingKind, SourceFacts};
    use crate::modules::manifest::domain::rules::ExportRule;
    use crate::modules::policy::domain::exports::{
        compile_export_rule, compile_export_rules, export_rules_failing_their_probe,
    };
    use crate::testing::{FactExtractorFake, ModuleResolverFake};

    const CQRS_BARREL: &str = "node_modules/.pnpm/@effect-server-utils+cqrs/node_modules/@effect-server-utils/cqrs/dist/esm/index.js";
    const EFFECT_BARREL: &str = "node_modules/.pnpm/effect@4.0.5/node_modules/effect/dist/index.js";
    const EFFECT_MODULE: &str =
        "node_modules/.pnpm/effect@4.0.5/node_modules/effect/dist/Effect.js";
    const HANDLER: &str = "packages/server/src/modules/todos/commands/create-todo.handler.ts";

    fn resolver() -> ModuleResolverFake {
        ModuleResolverFake::new()
            .path("@effect-server-utils/cqrs", CQRS_BARREL)
            .path("effect", EFFECT_BARREL)
            .path("effect/Effect", EFFECT_MODULE)
    }

    fn compile(rules: &[Value]) -> Vec<CompiledExportRule> {
        rules
            .iter()
            .map(|value| {
                compile_export_rule(&serde_json::from_value(value.clone()).unwrap()).unwrap()
            })
            .collect()
    }

    fn with(base: &Value, patch: Value) -> Value {
        let mut value = base.clone();
        let Value::Object(patch) = patch else {
            panic!("a patch is an object");
        };
        for (key, one) in patch {
            value[&key] = one;
        }
        value
    }

    fn named(symbols: &[&str]) -> Vec<Binding> {
        symbols
            .iter()
            .map(|symbol| Binding {
                symbol: (*symbol).to_owned(),
                kind: BindingKind::Named,
                local: None,
                path: None,
                glob: false,
                declares: false,
            })
            .collect()
    }

    fn violations_of(
        rules: &[Value],
        importer: &str,
        specifier: &str,
        bindings: &[Binding],
    ) -> Vec<String> {
        let compiled = compile(rules);
        evaluate_binding_edge(&compiled, &resolver(), importer, specifier, bindings)
            .unwrap()
            .into_iter()
            .map(|one| one.violation.rule_name)
            .collect()
    }

    fn failing(rules: &[Value], extractor: &FactExtractorFake) -> Vec<String> {
        let compiled = compile(rules);
        export_rules_failing_their_probe(&compiled, extractor)
            .into_iter()
            .map(|one| one.name.clone())
            .collect()
    }

    fn bus_factories() -> Value {
        json!({
            "name": "bus-factories-at-composition-roots",
            "message": "Only a composition root may build a bus.",
            "probe": {
                "from": "packages/server/src/modules/todos/commands/probe.handler.ts",
                "to": CQRS_BARREL,
                "symbol": "makeCommandBus",
            },
            "from": "^packages/server/src/",
            "fromNot": ["^packages/server/src/cqrs-runtime\\.ts$", "\\.test\\.ts$"],
            "to": "/node_modules/@effect-server-utils/(cqrs|unit-of-work)/",
            "symbols": ["makeCommandBus", "makeQueryBus"],
        })
    }

    const RULE: &str = "bus-factories-at-composition-roots";

    #[test]
    fn reports_a_restricted_symbol_and_allows_the_rest() {
        let cqrs = "@effect-server-utils/cqrs";
        assert_eq!(
            violations_of(
                &[bus_factories()],
                HANDLER,
                cqrs,
                &named(&["makeCommandBus"])
            ),
            [RULE]
        );
        assert!(
            violations_of(&[bus_factories()], HANDLER, cqrs, &named(&["CommandBus"])).is_empty()
        );
        assert_eq!(
            violations_of(
                &[bus_factories()],
                HANDLER,
                cqrs,
                &named(&["makeCommandBus", "makeQueryBus", "CommandBus"])
            ),
            [RULE, RULE]
        );
        assert!(
            violations_of(
                &[bus_factories()],
                "packages/server/src/cqrs-runtime.ts",
                cqrs,
                &named(&["makeCommandBus"])
            )
            .is_empty()
        );
    }

    #[test]
    fn writes_the_target_and_symbols_as_the_subject() {
        let compiled = compile(&[bus_factories()]);
        let found = evaluate_binding_edge(
            &compiled,
            &resolver(),
            HANDLER,
            "@effect-server-utils/cqrs",
            &named(&["makeCommandBus"]),
        )
        .unwrap();
        assert_eq!(
            found[0].violation.subject.as_deref(),
            Some(format!("{CQRS_BARREL}#makeCommandBus").as_str())
        );
    }

    fn barrel_ban() -> Value {
        json!({
            "name": "no-effect-namespace-imports",
            "message": "Import the module by its own subpath instead.",
            "probe": { "from": "packages/server/src/probe.ts", "to": EFFECT_BARREL, "symbol": "Effect" },
            "from": "^packages/",
            "to": "/node_modules/effect/dist/index\\.js$",
            "fix": "subpath-namespace-import",
        })
    }

    #[test]
    fn with_no_symbols_bans_the_binding_form() {
        let ban = "no-effect-namespace-imports";
        assert_eq!(
            violations_of(&[barrel_ban()], HANDLER, "effect", &named(&["Layer"])),
            [ban]
        );
        let compiled = compile(&[barrel_ban()]);
        let grouped = evaluate_binding_edge(
            &compiled,
            &resolver(),
            HANDLER,
            "effect",
            &named(&["Effect", "Layer"]),
        )
        .unwrap();
        assert_eq!(grouped.len(), 1);
        assert_eq!(
            grouped[0].violation.subject.as_deref(),
            Some(format!("{EFFECT_BARREL}#Effect,Layer").as_str())
        );
        assert_eq!(grouped[0].bindings.len(), 2);
        assert!(
            violations_of(
                &[barrel_ban()],
                HANDLER,
                "effect/Effect",
                &named(&["Effect"])
            )
            .is_empty()
        );
        let namespace = [Binding {
            symbol: "*".to_owned(),
            kind: BindingKind::Namespace,
            local: None,
            path: None,
            glob: false,
            declares: false,
        }];
        assert!(violations_of(&[barrel_ban()], HANDLER, "effect", &namespace).is_empty());
    }

    #[test]
    fn propagates_an_unresolved_specifier() {
        let compiled = compile(&[bus_factories()]);
        let outcome = evaluate_binding_edge(
            &compiled,
            &resolver(),
            HANDLER,
            "@org/nowhere",
            &named(&["makeCommandBus"]),
        );
        assert!(outcome.is_err());
    }

    #[test]
    fn honours_to_not() {
        let compiled = compile(&[with(&bus_factories(), json!({ "toNot": "/cqrs/dist/" }))]);
        let found = evaluate_binding_edge(
            &compiled,
            &resolver(),
            HANDLER,
            "@effect-server-utils/cqrs",
            &named(&["makeCommandBus"]),
        )
        .unwrap();
        assert!(found.is_empty());
    }

    #[test]
    fn matches_a_target_when_from_captured_nothing() {
        let no_capture = with(
            &bus_factories(),
            json!({ "to": "/node_modules/@effect-server-utils/cqrs/" }),
        );
        assert_eq!(
            violations_of(
                &[no_capture],
                HANDLER,
                "@effect-server-utils/cqrs",
                &named(&["makeCommandBus"])
            ),
            [RULE]
        );
    }

    #[test]
    fn refuses_uncompilable_patterns_by_field() {
        let broken = "^packages/(unclosed";
        for (field, patch) in [
            ("from", json!({ "from": broken })),
            ("fromNot", json!({ "fromNot": [broken] })),
            ("to", json!({ "to": broken })),
            ("toNot", json!({ "toNot": [broken] })),
        ] {
            let rule: ExportRule = serde_json::from_value(with(&bus_factories(), patch)).unwrap();
            assert_eq!(compile_export_rules(&[rule]).unwrap_err().field, field);
        }
    }

    #[test]
    fn probes_without_a_source() {
        let none = FactExtractorFake::new();
        assert!(failing(&[bus_factories()], &none).is_empty());
        for patch in [
            json!({ "symbols": ["makeQueryBus"] }),
            json!({ "to": "/node_modules/never-matches/" }),
            json!({ "kinds": ["namespace"] }),
            json!({ "probe": {
                "from": "packages/web/features/todos/todos.view.tsx",
                "to": CQRS_BARREL,
                "symbol": "makeCommandBus",
            } }),
        ] {
            assert_eq!(failing(&[with(&bus_factories(), patch)], &none), [RULE]);
        }
    }

    #[test]
    fn probes_with_a_source() {
        const NAMED: &str = r#"import { makeCommandBus } from "@effect-server-utils/cqrs";"#;
        const DEFAULT: &str = r#"import makeCommandBus from "@effect-server-utils/cqrs";"#;
        let facts = |bindings: Vec<Binding>| SourceFacts {
            specifiers: vec!["@effect-server-utils/cqrs".to_owned()],
            bindings: IndexMap::from([("@effect-server-utils/cqrs".to_owned(), bindings)]),
            ..SourceFacts::default()
        };
        let parser = FactExtractorFake::new()
            .with(NAMED, facts(named(&["makeCommandBus"])))
            .with(
                DEFAULT,
                facts(vec![Binding {
                    symbol: "default".to_owned(),
                    kind: BindingKind::Default,
                    local: None,
                    path: None,
                    glob: false,
                    declares: false,
                }]),
            );
        let sourced = |source: &str, symbol: &str| {
            let mut rule = bus_factories();
            rule["probe"]["source"] = json!(source);
            rule["probe"]["symbol"] = json!(symbol);
            rule
        };
        assert!(failing(&[sourced(NAMED, "makeCommandBus")], &parser).is_empty());
        assert_eq!(failing(&[sourced(DEFAULT, "default")], &parser), [RULE]);
        let mut formless = sourced(DEFAULT, "default");
        formless.as_object_mut().unwrap().remove("symbols");
        formless["kinds"] = json!(["default"]);
        assert!(failing(&[formless], &parser).is_empty());
        assert_eq!(
            failing(
                &[sourced("not a form the parser reads", "makeCommandBus")],
                &parser
            ),
            [RULE]
        );
    }
}
