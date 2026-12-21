//! Judging a file's whole surface against the `surface` rules that select it. Ported from the
//! evaluation half of `packages/core/src/core/surface.ts`.

use crate::kernel::facts::ExportSite;
use crate::kernel::violation::{Violation, ViolationKind};
use crate::modules::policy::domain::patterns::any_matches;
use crate::modules::policy::domain::surface::{CompiledSurfaceRule, Demand, governs};

/// A file's whole surface at once, because `count` is a statement about the file: it reports
/// once, with no subject. The other demands report per site, on the name.
pub fn evaluate_surface(
    selected: &[&CompiledSurfaceRule],
    file: &str,
    sites: &[ExportSite],
) -> Vec<Violation> {
    let mut violations = Vec::new();
    for rule in selected {
        let mut report = |subject: Option<&str>| {
            violations.push(Violation {
                kind: ViolationKind::Surface,
                rule_name: rule.name.clone(),
                message: rule.message.clone(),
                file: file.to_owned(),
                subject: subject.map(ToOwned::to_owned),
            });
        };
        let spoken: Vec<&ExportSite> = sites.iter().filter(|site| governs(rule, site)).collect();
        match &rule.demand {
            Demand::Forbid => spoken.iter().for_each(|site| report(Some(&site.name))),
            Demand::Allow(allow) => spoken
                .iter()
                .filter(|site| !any_matches(allow, &site.name))
                .for_each(|site| report(Some(&site.name))),
            Demand::Convention(convention) => spoken
                .iter()
                .filter(|site| !convention.test(&site.name))
                .for_each(|site| report(Some(&site.name))),
            Demand::Count { min, max } => {
                // A count of sites is exact in an f64 far past any file's surface.
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "the names spoken, counted against a manifest count, which is a JavaScript number; never near 2^53"
                )]
                let count = spoken.len() as f64;
                if count < *min || count > *max {
                    report(None);
                }
            }
        }
    }
    violations
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::kernel::facts::{BindingKind, DeclarationKind, SourceFacts};
    use crate::modules::manifest::domain::rules::SurfaceRule;
    use crate::modules::policy::domain::surface::{
        compile_surface_rule, compile_surface_rules, surface_rules_failing_their_probe,
        surface_rules_selecting,
    };
    use crate::testing::FactExtractorFake;

    const HANDLER: &str = "packages/server/src/modules/todos/commands/create-todo.handler.ts";
    const BARREL: &str = "packages/server/src/modules/todos/index.ts";

    fn compile(rules: &[Value]) -> Vec<CompiledSurfaceRule> {
        rules
            .iter()
            .map(|value| {
                compile_surface_rule(&serde_json::from_value(value.clone()).unwrap()).unwrap()
            })
            .collect()
    }

    fn with(base: &Value, patch: Value) -> Value {
        let mut value = base.clone();
        for (key, one) in patch.as_object().unwrap() {
            value[key] = one.clone();
        }
        value
    }

    fn site(name: &str) -> ExportSite {
        ExportSite {
            file: HANDLER.to_owned(),
            name: name.to_owned(),
            kind: match name {
                "default" => BindingKind::Default,
                "*" => BindingKind::Namespace,
                _ => BindingKind::Named,
            },
            declares: DeclarationKind::Variable,
            reexport: false,
        }
    }

    fn at_barrel(name: &str) -> ExportSite {
        ExportSite {
            file: BARREL.to_owned(),
            ..site(name)
        }
    }

    fn no_default() -> Value {
        json!({
            "name": "no-default-exports",
            "message": "A default export has no name to grep for.",
            "probe": { "from": HANDLER, "sites": [{ "name": "default", "kind": "default" }] },
            "from": "^packages/server/src/",
            "kinds": ["default"],
        })
    }

    fn one_handler() -> Value {
        json!({
            "name": "one-handler",
            "message": "A handler exports exactly one function.",
            "probe": { "from": HANDLER, "sites": [] },
            "from": "\\.handler\\.ts$",
            "declares": ["function", "variable"],
            "count": { "min": 1, "max": 1 },
        })
    }

    fn camel() -> Value {
        json!({
            "name": "camel-handlers",
            "message": "`{name}` is not camelCase.",
            "probe": { "from": HANDLER, "sites": [{ "name": "Create_Todo", "kind": "named" }] },
            "from": "\\.handler\\.ts$",
            "kinds": ["named"],
            "convention": "^[a-z][a-zA-Z0-9]*$",
        })
    }

    fn barrel_only_reexports() -> Value {
        json!({
            "name": "barrel-reexports",
            "message": "A barrel re-exports; `{name}` is declared here.",
            "probe": { "from": BARREL, "sites": [{ "name": "helper", "kind": "named", "reexport": false }] },
            "from": "/index\\.ts$",
            "reexport": false,
        })
    }

    fn public_names() -> Value {
        json!({
            "name": "public-names",
            "message": "`{name}` is not part of the module's public vocabulary.",
            "probe": { "from": BARREL, "sites": [{ "name": "zzStray", "kind": "named" }] },
            "from": "/index\\.ts$",
            "allow": ["^Todo", "^make"],
        })
    }

    fn names(rules: &[Value], file: &str, sites: &[ExportSite]) -> Vec<String> {
        let compiled = compile(rules);
        evaluate_surface(&surface_rules_selecting(&compiled, file), file, sites)
            .into_iter()
            .map(|one| format!("{}:{}", one.rule_name, one.subject.unwrap_or_default()))
            .collect()
    }

    #[test]
    fn forbid_reports_every_selected_site() {
        assert_eq!(
            names(
                &[no_default()],
                HANDLER,
                &[site("createTodo"), site("default")]
            ),
            ["no-default-exports:default"]
        );
    }

    #[test]
    fn count_reports_the_file_once() {
        assert_eq!(names(&[one_handler()], HANDLER, &[]), ["one-handler:"]);
        assert_eq!(
            names(&[one_handler()], HANDLER, &[site("a"), site("b")]),
            ["one-handler:"]
        );
        assert!(names(&[one_handler()], HANDLER, &[site("createTodo")]).is_empty());
        let deps = ExportSite {
            declares: DeclarationKind::Type,
            ..site("Deps")
        };
        assert!(names(&[one_handler()], HANDLER, &[site("createTodo"), deps]).is_empty());
        let fraction = with(&one_handler(), json!({ "count": { "min": 1.5 } }));
        assert_eq!(
            names(std::slice::from_ref(&fraction), HANDLER, &[site("a")]),
            ["one-handler:"]
        );
        assert!(names(&[fraction], HANDLER, &[site("a"), site("b")]).is_empty());
    }

    #[test]
    fn convention_reports_each_name_off_the_shape() {
        assert_eq!(
            names(
                &[camel()],
                HANDLER,
                &[site("createTodo"), site("Create_Todo")]
            ),
            ["camel-handlers:Create_Todo"]
        );
    }

    #[test]
    fn reexport_false_speaks_only_to_declarations() {
        let forwarded = ExportSite {
            reexport: true,
            declares: DeclarationKind::Other,
            ..at_barrel("Todo")
        };
        assert_eq!(
            names(
                &[barrel_only_reexports()],
                BARREL,
                &[at_barrel("helper"), forwarded]
            ),
            ["barrel-reexports:helper"]
        );
    }

    #[test]
    fn allow_reports_a_name_it_does_not_admit() {
        assert_eq!(
            names(
                &[public_names()],
                BARREL,
                &[
                    at_barrel("TodoId"),
                    at_barrel("makeTodos"),
                    at_barrel("internal")
                ]
            ),
            ["public-names:internal"]
        );
        assert!(names(&[one_handler()], BARREL, &[]).is_empty());
    }

    fn failing(rules: &[Value], extractor: &FactExtractorFake) -> Vec<String> {
        let compiled = compile(rules);
        surface_rules_failing_their_probe(&compiled, extractor)
            .into_iter()
            .map(|one| one.name.clone())
            .collect()
    }

    #[test]
    fn probes_without_a_source() {
        let none = FactExtractorFake::new();
        assert!(
            failing(
                &[
                    no_default(),
                    one_handler(),
                    camel(),
                    barrel_only_reexports(),
                    public_names()
                ],
                &none
            )
            .is_empty()
        );
        assert_eq!(
            failing(
                &[with(&no_default(), json!({ "kinds": ["namespace"] }))],
                &none
            ),
            ["no-default-exports"]
        );
        assert_eq!(
            failing(&[with(&public_names(), json!({ "allow": ["^zz"] }))], &none),
            ["public-names"]
        );
        assert_eq!(
            failing(
                &[with(
                    &one_handler(),
                    json!({ "count": { "min": 0, "max": 5 } })
                )],
                &none
            ),
            ["one-handler"]
        );
    }

    #[test]
    fn probes_with_a_source() {
        const DEFAULTED: &str = "export default function main() {}";
        let parser = FactExtractorFake::new().with(
            DEFAULTED,
            SourceFacts {
                export_sites: vec![ExportSite {
                    file: String::new(),
                    name: "default".to_owned(),
                    kind: BindingKind::Default,
                    declares: DeclarationKind::Function,
                    reexport: false,
                }],
                ..SourceFacts::default()
            },
        );
        let sourced = |source: &str| {
            with(
                &no_default(),
                json!({ "probe": { "from": HANDLER, "source": source } }),
            )
        };
        assert!(failing(&[sourced(DEFAULTED)], &parser).is_empty());
        assert_eq!(
            failing(&[sourced("const x = 1;")], &parser),
            ["no-default-exports"]
        );
    }

    #[test]
    fn refuses_an_uncompilable_convention() {
        let rule: SurfaceRule =
            serde_json::from_value(with(&camel(), json!({ "convention": "^[unclosed" }))).unwrap();
        assert_eq!(
            compile_surface_rules(&[rule]).unwrap_err().field,
            "convention"
        );
    }
}
