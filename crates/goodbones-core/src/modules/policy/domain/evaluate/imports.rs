//! Judging an import edge against the `imports` rules that select its importer. Ported from
//! the evaluation half of `packages/core/src/core/imports.ts`.

use crate::kernel::errors::ImportUnresolved;
use crate::kernel::facts::Pulled;
use crate::kernel::violation::{Violation, ViolationKind};
use crate::modules::policy::domain::imports::{CompiledImportRule, refused_of, rules_selecting};
use crate::ports::{ModuleResolver, ResolvedTarget};

/// A rule whose `from` side selects a file, with what that match captured.
pub type SelectedImportRule<'a> = (&'a CompiledImportRule, Vec<Option<String>>);

/// The judgement over a target the host has already resolved, for a host that resolves each edge
/// once and wants the target for something else too: each violation once, and how often the file
/// writes it.
pub fn counted_of_resolved_edge(
    selected: &[SelectedImportRule<'_>],
    importer: &str,
    target: &ResolvedTarget,
    pulled: Pulled<'_>,
) -> Vec<(Violation, usize)> {
    let of = |(rule, captures): &SelectedImportRule<'_>| {
        refused_of(rule, captures, target, pulled)
            .into_iter()
            .map(|one| {
                let violation = Violation {
                    kind: ViolationKind::Import,
                    rule_name: rule.name.clone(),
                    message: match one.why {
                        None => rule.message.clone(),
                        Some(why) => format!("{} {why}", rule.message),
                    },
                    file: importer.to_owned(),
                    subject: Some(one.subject),
                };
                (violation, one.times)
            })
            .collect::<Vec<_>>()
    };
    selected.iter().flat_map(of).collect()
}

/// The same, for a host that does not count them.
pub fn evaluate_resolved_edge(
    selected: &[SelectedImportRule<'_>],
    importer: &str,
    target: &ResolvedTarget,
    pulled: Pulled<'_>,
) -> Vec<Violation> {
    let counted = counted_of_resolved_edge(selected, importer, target, pulled);
    counted.into_iter().map(|(one, _)| one).collect()
}

/// Resolves the edge, only when a rule selects the importer, and judges it. An edge that does not
/// resolve is the caller's to report, never a silent pass.
pub fn evaluate_selected_edge(
    selected: &[SelectedImportRule<'_>],
    resolver: &dyn ModuleResolver,
    importer: &str,
    specifier: &str,
    pulled: Pulled<'_>,
) -> Result<Vec<Violation>, ImportUnresolved> {
    if selected.is_empty() {
        return Ok(Vec::new());
    }
    let target = resolver.resolve(importer, specifier)?;
    Ok(evaluate_resolved_edge(selected, importer, &target, pulled))
}

pub fn evaluate_import_edge(
    rules: &[CompiledImportRule],
    resolver: &dyn ModuleResolver,
    importer: &str,
    specifier: &str,
    pulled: Pulled<'_>,
) -> Result<Vec<Violation>, ImportUnresolved> {
    evaluate_selected_edge(
        &rules_selecting(rules, importer),
        resolver,
        importer,
        specifier,
        pulled,
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::kernel::facts::Binding;
    use crate::modules::manifest::domain::rules::ImportRule;
    use crate::modules::policy::domain::imports::{
        compile_import_rule, compile_import_rules, names_subject, probe_target_of,
        rules_failing_their_probe,
    };
    use crate::ports::DependencyKind;
    use crate::testing::ModuleResolverFake;

    /// Rules as the TypeScript tests write them.
    fn compile(rules: &[Value]) -> Vec<CompiledImportRule> {
        rules
            .iter()
            .map(|value| {
                let rule: ImportRule = serde_json::from_value(value.clone()).unwrap();
                compile_import_rule(&rule).unwrap()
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

    /// An import that one place writes, and that says no name.
    const ONCE: Pulled<'_> = Pulled {
        bindings: &[],
        times: 1,
        bare: 1,
        reads_paths: true,
    };

    fn violations_of(
        rules: &[Value],
        targets: &ModuleResolverFake,
        importer: &str,
        specifier: &str,
    ) -> Vec<String> {
        evaluate_import_edge(&compile(rules), targets, importer, specifier, ONCE)
            .unwrap()
            .into_iter()
            .map(|one| one.rule_name)
            .collect()
    }

    fn failing(rules: &[Value]) -> Vec<String> {
        let compiled = compile(rules);
        rules_failing_their_probe(&compiled)
            .into_iter()
            .map(|one| one.name.clone())
            .collect()
    }

    const ROOT: &str = "packages/server/src/modules/todos/domain/todo/todo.root.ts";

    fn isolation() -> Value {
        json!({
            "name": "domain-isolation",
            "message": "domain/ may only reach the contracts tier.",
            "probe": { "from": ROOT, "to": "packages/database/src/index.ts" },
            "from": "^packages/server/src/modules/[^/]+/domain/",
            "to": "^packages/",
            "toNot": ["^packages/server/src/modules/[^/]+/domain/", "^packages/contracts/src/"],
        })
    }

    fn database() -> ModuleResolverFake {
        ModuleResolverFake::new().path("@org/database", "packages/database/src/index.ts")
    }

    #[test]
    fn reports_an_edge_outside_the_allowlist() {
        assert_eq!(
            violations_of(&[isolation()], &database(), ROOT, "@org/database"),
            ["domain-isolation"]
        );
    }

    #[test]
    fn allows_an_edge_to_not_exempts() {
        let targets = ModuleResolverFake::new()
            .path("@org/contracts/Policy", "packages/contracts/src/Policy.ts");
        assert!(violations_of(&[isolation()], &targets, ROOT, "@org/contracts/Policy").is_empty());
    }

    #[test]
    fn ignores_a_file_from_does_not_select() {
        let other = "packages/server/src/modules/todos/commands/create-todo.handler.ts";
        assert!(violations_of(&[isolation()], &database(), other, "@org/database").is_empty());
    }

    #[test]
    fn exempts_a_file_from_not_matches() {
        let rule = with(&isolation(), json!({ "fromNot": "\\.test\\.ts$" }));
        let test = "packages/server/src/modules/todos/domain/todo/todo.root.test.ts";
        assert!(violations_of(&[rule], &database(), test, "@org/database").is_empty());
    }

    fn barrel_only() -> Value {
        json!({
            "name": "module-barrel-only-cross-module",
            "message": "Cross-module imports go through the other module's barrel.",
            "probe": {
                "from": "packages/server/src/modules/todos/commands/create-todo.handler.ts",
                "to": "packages/server/src/modules/organization/domain/organization/organization.root.ts",
            },
            "from": "^packages/server/src/modules/([^/]+)/",
            "to": "^packages/server/src/modules/[^/]+/",
            "toNot": [
                "^packages/server/src/modules/$1/",
                "^packages/server/src/modules/[^/]+/index\\.ts$"
            ],
        })
    }

    #[test]
    fn backreferences_admit_the_importers_own_module_only() {
        let targets = || {
            ModuleResolverFake::new()
                .path("own", "packages/server/src/modules/todos/domain/todo/todo.root.ts")
                .path(
                    "foreign",
                    "packages/server/src/modules/organization/domain/organization/organization.root.ts",
                )
                .path("foreign-barrel", "packages/server/src/modules/organization/index.ts")
        };
        let from = "packages/server/src/modules/todos/commands/create-todo.handler.ts";
        assert!(violations_of(&[barrel_only()], &targets(), from, "own").is_empty());
        assert_eq!(
            violations_of(&[barrel_only()], &targets(), from, "foreign"),
            ["module-barrel-only-cross-module"]
        );
        assert!(violations_of(&[barrel_only()], &targets(), from, "foreign-barrel").is_empty());
    }

    #[test]
    fn splices_a_capture_with_metacharacters_as_a_literal() {
        let targets = || {
            ModuleResolverFake::new()
                .path(
                    "own",
                    "packages/server/src/modules/my.module/domain/a.root.ts",
                )
                .path(
                    "lookalike",
                    "packages/server/src/modules/myXmodule/domain/a.root.ts",
                )
        };
        let from = "packages/server/src/modules/my.module/commands/x.handler.ts";
        assert!(violations_of(&[barrel_only()], &targets(), from, "own").is_empty());
        assert_eq!(
            violations_of(&[barrel_only()], &targets(), from, "lookalike"),
            ["module-barrel-only-cross-module"]
        );
    }

    #[test]
    fn does_not_fail_on_a_capture_that_would_be_an_invalid_pattern() {
        let targets = ModuleResolverFake::new()
            .path("own", "packages/server/src/modules/a(b/domain/a.root.ts");
        let from = "packages/server/src/modules/a(b/commands/x.handler.ts";
        assert!(violations_of(&[barrel_only()], &targets, from, "own").is_empty());
    }

    fn external_only() -> Value {
        json!({
            "name": "domain-no-external-beyond-effect",
            "message": "domain/ may only depend on effect.",
            "probe": { "from": ROOT, "to": { "external": "lodash" } },
            "from": "^packages/server/src/modules/[^/]+/domain/",
            "dependencyKind": "external",
            "externals": ["effect"],
        })
    }

    fn npm_targets() -> ModuleResolverFake {
        ModuleResolverFake::new()
            .path(
                "effect",
                "node_modules/.pnpm/effect@4.0.5/node_modules/effect/dist/Schema.js",
            )
            .path(
                "lodash",
                "node_modules/.pnpm/lodash@4.17.21/node_modules/lodash/index.js",
            )
            .path("local", "packages/server/src/platform/ids/user-id.ts")
    }

    #[test]
    fn judges_externals_by_package_and_kind() {
        assert!(violations_of(&[external_only()], &npm_targets(), ROOT, "effect").is_empty());
        assert_eq!(
            violations_of(&[external_only()], &npm_targets(), ROOT, "lodash"),
            ["domain-no-external-beyond-effect"]
        );
        assert!(violations_of(&[external_only()], &npm_targets(), ROOT, "local").is_empty());
    }

    #[test]
    fn judges_an_external_wherever_the_resolver_found_it() {
        let external = |path: &str, package: &str| ResolvedTarget {
            path: path.to_owned(),
            kind: DependencyKind::External,
            package: Some(package.to_owned()),
        };
        let vendored = || {
            ModuleResolverFake::new()
                .target(
                    "effect",
                    external("vendor/effect-4.0.0/Schema.js", "effect"),
                )
                .target(
                    "lodash",
                    external("vendor/lodash-4.17.21/index.js", "lodash"),
                )
        };
        assert!(violations_of(&[external_only()], &vendored(), ROOT, "effect").is_empty());
        assert_eq!(
            violations_of(&[external_only()], &vendored(), ROOT, "lodash"),
            ["domain-no-external-beyond-effect"]
        );
    }

    #[test]
    fn admits_a_named_external_from_an_allowlist() {
        let rules = [json!({
            "name": "domain/imports",
            "message": "domain/ reaches itself and effect.",
            "probe": { "from": ROOT, "to": "packages/zzprobe/nowhere.ts" },
            "from": "^packages/server/src/modules/[^/]+/domain/",
            "toNot": ["^packages/server/src/modules/[^/]+/domain/"],
            "externals": ["effect"],
        })];
        assert!(violations_of(&rules, &npm_targets(), ROOT, "effect").is_empty());
        assert_eq!(
            violations_of(&rules, &npm_targets(), ROOT, "lodash"),
            ["domain/imports"]
        );
        assert_eq!(
            violations_of(&rules, &npm_targets(), ROOT, "local"),
            ["domain/imports"]
        );
    }

    #[test]
    fn propagates_an_unresolved_import() {
        let outcome = evaluate_import_edge(
            &compile(&[isolation()]),
            &ModuleResolverFake::new(),
            ROOT,
            "@org/nowhere",
            ONCE,
        );
        assert_eq!(outcome.unwrap_err().specifier, "@org/nowhere");
    }

    #[test]
    fn refuses_uncompilable_patterns_by_field() {
        let broken = "^packages/(unclosed";
        for (field, patch) in [
            ("from", json!({ "from": broken })),
            ("fromNot", json!({ "fromNot": [broken] })),
            ("toNot", json!({ "toNot": ["^packages/$1/(oops"] })),
        ] {
            let rule: ImportRule = serde_json::from_value(with(&isolation(), patch)).unwrap();
            assert_eq!(compile_import_rules(&[rule]).unwrap_err().field, field);
        }
    }

    #[test]
    fn passes_a_rule_that_reports_its_own_probe() {
        assert!(failing(&[isolation()]).is_empty());
    }

    #[test]
    fn catches_rules_that_no_longer_report_their_probe() {
        for patch in [
            json!({ "from": "^packages/server/src/platform/" }),
            json!({ "toNot": ["^packages/"] }),
            json!({ "externals": ["effect"], "probe": { "from": ROOT, "to": { "external": "effect" } } }),
            json!({ "dependencyKind": "external", "probe": { "from": ROOT, "to": "packages/database/src/index.ts" } }),
        ] {
            assert_eq!(failing(&[with(&isolation(), patch)]), ["domain-isolation"]);
        }
    }

    #[test]
    fn reads_a_builtin_probes_kind_from_its_form() {
        let builtin = json!({
            "name": "no-builtins-in-domain",
            "message": "domain/ stays free of node builtins.",
            "probe": { "from": ROOT, "to": { "builtin": "node:crypto" } },
            "from": "^packages/server/src/modules/[^/]+/domain/",
            "dependencyKind": "builtin",
        });
        assert!(failing(&[builtin]).is_empty());
    }

    #[test]
    fn reads_a_probe_targets_kind_from_its_form() {
        let target = |value: Value| probe_target_of(&serde_json::from_value(value).unwrap());
        assert_eq!(
            target(json!("packages/server/src/server.ts")),
            ResolvedTarget {
                path: "packages/server/src/server.ts".to_owned(),
                kind: DependencyKind::Local,
                package: None
            }
        );
        assert_eq!(
            target(json!({ "external": "@scope/name" })),
            ResolvedTarget {
                path: "@scope/name".to_owned(),
                kind: DependencyKind::External,
                package: Some("@scope/name".to_owned())
            }
        );
        assert_eq!(
            target(json!({ "builtin": "node:crypto" })),
            ResolvedTarget {
                path: "node:crypto".to_owned(),
                kind: DependencyKind::Builtin,
                package: None
            }
        );
    }

    /// What a rule about `std` says of an import that pulls these, and how often.
    fn of_std(patch: Value, pulled: &[&str], reads_paths: bool) -> Vec<(String, usize)> {
        let base = json!({
            "name": "io",
            "message": "m",
            "probe": { "from": "a.rs", "to": { "builtin": "std" }, "symbol": "fs" },
            "from": "",
            "builtin": "std",
        });
        let rules = compile(&[with(&base, patch)]);
        let bindings: Vec<Binding> = pulled.iter().map(|one| Binding::at(one)).collect();
        let target = ResolvedTarget {
            path: "std".to_owned(),
            kind: DependencyKind::Builtin,
            package: None,
        };
        let pulled = Pulled {
            bindings: &bindings,
            times: bindings.len().max(1),
            bare: usize::from(bindings.is_empty()),
            reads_paths,
        };
        counted_of_resolved_edge(&rules_selecting(&rules, "a.rs"), "a.rs", &target, pulled)
            .into_iter()
            .map(|(one, times)| (one.subject.unwrap(), times))
            .collect()
    }

    fn said(all: &[(&str, usize)]) -> Vec<(String, usize)> {
        let owned = all.iter().map(|(one, times)| ((*one).to_owned(), *times));
        owned.collect()
    }

    #[test]
    fn a_rule_over_symbols_reports_each_name_once_and_counts_it() {
        let rule = json!({ "symbols": ["^fs(?:::.*)?$"] });
        assert_eq!(
            of_std(rule.clone(), &["fs::read", "io", "fs::read", "fs"], true),
            said(&[("std#fs::read", 2), ("std#fs", 1)])
        );
        // The uses below it are read, each by itself.
        assert!(of_std(rule.clone(), &["*"], true).is_empty());
        // Nothing says which names of it are used.
        assert_eq!(of_std(rule.clone(), &["*"], false), said(&[("std#*", 1)]));
        assert_eq!(of_std(rule, &[], true), said(&[("std#", 1)]));
    }

    #[test]
    fn a_rule_over_symbols_not_reports_all_that_is_not_wholly_one() {
        let rule = json!({ "symbolsNot": ["^fs$"] });
        assert_eq!(
            of_std(rule.clone(), &["fs", "fs::read", "*", r"\*"], true),
            said(&[("std#fs::read", 1), ("std#*", 1), (r"std#\*", 1)])
        );
        assert_eq!(of_std(rule, &[], true), said(&[("std#", 1)]));
    }

    #[test]
    fn a_glob_import_that_may_bring_in_a_name_says_so() {
        let rules = compile(&[json!({
            "name": "clock",
            "message": "No clock.",
            "probe": { "from": "a.rs", "to": { "builtin": "std" }, "symbol": "time::now" },
            "from": "",
            "builtin": "std",
            "symbols": ["^time::now(?:::.*)?$"],
            "symbolGlobs": [{ "symbol": "time::now", "globs": r"^(?:\\\*|time::\\\*)$" }],
        })]);
        let target = probe_target_of(&rules[0].probe.to);
        let messages: Vec<_> = [r"time::\*", "time::now", "time"]
            .iter()
            .flat_map(|path| {
                let pulled = Pulled {
                    bindings: &[Binding::at(path)],
                    ..ONCE
                };
                let pulled = Pulled { bare: 0, ..pulled };
                evaluate_resolved_edge(&rules_selecting(&rules, "a.rs"), "a.rs", &target, pulled)
            })
            .map(|one| one.message)
            .collect();
        assert_eq!(
            messages,
            [
                "No clock. The glob import may bring in what `time::now` refuses: import what you \
                 use by name.",
                "No clock."
            ]
        );
    }

    #[test]
    fn a_rule_about_a_package_names_it_wherever_it_is_installed() {
        let rules = compile(&[json!({
            "name": "no-lodash",
            "message": "m",
            "probe": { "from": "a.ts", "to": { "external": "lodash" } },
            "from": "",
            "external": "lodash",
        })]);
        assert!(rules_failing_their_probe(&rules).is_empty());
        let subjects = |path: &str, package: &str| {
            let target = ResolvedTarget {
                path: path.to_owned(),
                kind: DependencyKind::External,
                package: Some(package.to_owned()),
            };
            let selected = rules_selecting(&rules, "a.ts");
            let found = evaluate_resolved_edge(&selected, "a.ts", &target, ONCE);
            let found = found.into_iter().filter_map(|one| one.subject);
            found.collect::<Vec<_>>()
        };
        let store = "node_modules/.pnpm/lodash@4.0.0/node_modules/lodash/fp.js";
        assert_eq!(subjects(store, "lodash"), ["lodash"]);
        assert_eq!(subjects("node_modules/lodash/fp.js", "lodash"), ["lodash"]);
        assert!(subjects("node_modules/lodash.get/index.js", "lodash.get").is_empty());
        // A file of the repository is no package, whatever its path.
        assert!(violations_of_local(&rules, "lodash").is_empty());
    }

    fn violations_of_local(rules: &[CompiledImportRule], path: &str) -> Vec<Violation> {
        let target = ResolvedTarget {
            path: path.to_owned(),
            kind: DependencyKind::Local,
            package: None,
        };
        evaluate_resolved_edge(&rules_selecting(rules, "a.ts"), "a.ts", &target, ONCE)
    }

    #[test]
    fn a_finding_is_known_again_by_its_subject() {
        let rules = compile(&[json!({
            "name": "io",
            "message": "m",
            "probe": { "from": "a.rs", "to": { "builtin": "std" }, "symbol": "fs" },
            "from": "",
            "builtin": "std",
            "symbols": ["^fs(?:::.*)?$"],
        })]);
        let is_it = |subject: &str| names_subject(&rules[0], &[], subject);
        for subject in ["std#fs::read", "std#", "std#*"] {
            assert!(is_it(subject), "{subject}");
        }
        for subject in ["std", "core#fs::read", "std#io::Read"] {
            assert!(!is_it(subject), "{subject}");
        }
    }
}
