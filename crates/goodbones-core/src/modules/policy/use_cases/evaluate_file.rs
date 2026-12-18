//! The per-file families over one file, in the order the TypeScript CLI's `collectFindings`
//! (`packages/cli/src/findings.ts`) runs them, so the CLI, the language server and the graph pass
//! share one loop and one order of violations.

use std::borrow::Borrow;

use serde::{Deserialize, Serialize};

use crate::kernel::facts::SourceFacts;
use crate::kernel::js_regex::JsRegex;
use crate::kernel::violation::Violation;
use crate::modules::policy::domain::evaluate::exports::evaluate_selected_bindings;
use crate::modules::policy::domain::evaluate::imports::evaluate_resolved_edge;
use crate::modules::policy::domain::evaluate::members::evaluate_member_site;
use crate::modules::policy::domain::evaluate::structure::evaluate_structure;
use crate::modules::policy::domain::evaluate::surface::evaluate_surface;
use crate::modules::policy::domain::exports::{CompiledExportRule, export_rules_selecting};
use crate::modules::policy::domain::imports::{CompiledImportRule, rules_selecting};
use crate::modules::policy::domain::members::{CompiledMemberRule, member_rules_selecting};
use crate::modules::policy::domain::structure::CompiledStructure;
use crate::modules::policy::domain::surface::{CompiledSurfaceRule, surface_rules_selecting};
use crate::modules::policy::load::LoadedPolicy;
use crate::ports::{FileSystem, ModuleResolver, ResolvedTarget};

/// The compiled rules of the per-file families.
#[derive(Debug, Clone, Copy)]
pub struct PerFileRules<'a> {
    pub imports: &'a [CompiledImportRule],
    pub exports: &'a [CompiledExportRule],
    pub members: &'a [CompiledMemberRule],
    pub surface: &'a [CompiledSurfaceRule],
    pub structure: &'a CompiledStructure,
}

impl<'a> PerFileRules<'a> {
    /// The per-file rules of a loaded policy.
    pub fn of(policy: &'a LoadedPolicy<'_>) -> Self {
        Self {
            imports: &policy.import_rules,
            exports: &policy.export_rules,
            members: &policy.member_rules,
            surface: &policy.surface_rules,
            structure: &policy.structure,
        }
    }
}

/// `resolve.unresolved` and `resolve.ignoreUnresolved`: whether an edge nobody can resolve is
/// reported, and the specifiers that are not.
#[derive(Debug, Clone, Copy)]
pub struct UnresolvedPolicy<'a> {
    /// `unresolved: off`.
    pub off: bool,
    pub ignore: &'a [JsRegex],
}

impl<'a> UnresolvedPolicy<'a> {
    /// What a loaded policy's `resolve` says.
    pub fn of(policy: &'a LoadedPolicy<'_>) -> Self {
        Self {
            off: policy.config.resolve.unresolved.as_deref() == Some("off"),
            ignore: &policy.ignore_unresolved,
        }
    }
}

/// An edge the resolver could not turn into a target. It is reported on its own, since every
/// import rule about it enforces nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnresolvedEdge {
    pub file: String,
    pub specifier: String,
    pub detail: String,
}

/// An edge resolved from a file under an import rule: what the slack report reads, and what the
/// graph is built over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedEdge {
    pub importer: String,
    pub target: ResolvedTarget,
}

/// What one file contributes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileFindings {
    pub violations: Vec<Violation>,
    pub unresolved: Vec<UnresolvedEdge>,
    pub edges: Vec<ObservedEdge>,
}

/// Evaluates one file. `facts` is asked at most once, and only when a rule of a family that
/// reads facts selects the file, so a host's cache decides whether the file is parsed.
///
/// The order is the oracle's: structure, then the surface, then each member site, then per
/// specifier the import (resolved only when an import rule selects the file) and the bindings.
/// An unresolved specifier is reported only when an import rule selects the file, and an `exports`
/// rule skips it silently, as the TypeScript engine does.
pub fn evaluate_file_use_case<F, S>(
    rules: PerFileRules<'_>,
    unresolved: UnresolvedPolicy<'_>,
    file_system: &dyn FileSystem,
    resolver: &dyn ModuleResolver,
    file: &str,
    facts: F,
) -> FileFindings
where
    F: FnOnce() -> S,
    S: Borrow<SourceFacts>,
{
    let mut findings = FileFindings {
        violations: evaluate_structure(rules.structure, file_system, file),
        ..FileFindings::default()
    };

    let imports = rules_selecting(rules.imports, file);
    let exports = export_rules_selecting(rules.exports, file);
    let members = member_rules_selecting(rules.members, file);
    let surface = surface_rules_selecting(rules.surface, file);
    if imports.is_empty() && exports.is_empty() && members.is_empty() && surface.is_empty() {
        return findings;
    }

    let held = facts();
    let facts: &SourceFacts = held.borrow();

    findings
        .violations
        .extend(evaluate_surface(&surface, file, &facts.export_sites));
    for site in &facts.member_sites {
        findings
            .violations
            .extend(evaluate_member_site(&members, site));
    }

    for specifier in &facts.specifiers {
        if !imports.is_empty() {
            match resolver.resolve(file, specifier) {
                Err(failure) => {
                    if !unresolved.off
                        && !unresolved
                            .ignore
                            .iter()
                            .any(|pattern| pattern.test(specifier))
                    {
                        findings.unresolved.push(UnresolvedEdge {
                            file: file.to_owned(),
                            specifier: specifier.clone(),
                            detail: failure.detail,
                        });
                    }
                    continue;
                }
                Ok(target) => {
                    findings
                        .violations
                        .extend(evaluate_resolved_edge(&imports, file, &target));
                    findings.edges.push(ObservedEdge {
                        importer: file.to_owned(),
                        target,
                    });
                }
            }
        }
        let bound = facts.bindings.get(specifier).map_or(&[][..], Vec::as_slice);
        if let Ok(exported) = evaluate_selected_bindings(&exports, resolver, file, specifier, bound)
        {
            findings
                .violations
                .extend(exported.into_iter().map(|one| one.violation));
        }
    }

    findings
}

#[cfg(test)]
mod tests {
    use indexmap::IndexMap;
    use serde_json::json;

    use super::*;
    use crate::kernel::facts::{
        Binding, BindingKind, DeclarationKind, ExportSite, MemberSite, MemberSubject,
    };
    use crate::modules::manifest::domain::rules::{
        ExportRule, ImportRule, MemberRule, StructureConfig, SurfaceRule,
    };
    use crate::modules::policy::domain::exports::compile_export_rules;
    use crate::modules::policy::domain::imports::compile_import_rules;
    use crate::modules::policy::domain::members::compile_member_rules;
    use crate::modules::policy::domain::structure::compile_structure;
    use crate::modules::policy::domain::surface::compile_surface_rules;
    use crate::testing::{FileSystemFake, ModuleResolverFake};

    const FILE: &str = "src/domain/a.ts";

    struct Compiled {
        imports: Vec<CompiledImportRule>,
        exports: Vec<CompiledExportRule>,
        members: Vec<CompiledMemberRule>,
        surface: Vec<CompiledSurfaceRule>,
        structure: CompiledStructure,
    }

    impl Compiled {
        fn rules(&self) -> PerFileRules<'_> {
            PerFileRules {
                imports: &self.imports,
                exports: &self.exports,
                members: &self.members,
                surface: &self.surface,
                structure: &self.structure,
            }
        }
    }

    fn compiled() -> Compiled {
        let imports: Vec<ImportRule> = serde_json::from_value(json!([{
            "name": "domain/imports",
            "message": "domain reaches itself.",
            "probe": { "from": "src/domain/zz.ts", "to": "src/zz.ts" },
            "from": "^src/domain/",
            "toNot": ["^src/domain/"],
        }]))
        .unwrap();
        let exports: Vec<ExportRule> = serde_json::from_value(json!([{
            "name": "no-make",
            "message": "No factories.",
            "probe": { "from": "src/domain/zz.ts", "to": "src/infra/x.ts", "symbol": "make" },
            "from": "^src/",
            "to": "^src/infra/",
            "symbols": ["make"],
        }]))
        .unwrap();
        let members: Vec<MemberRule> = serde_json::from_value(json!([{
            "name": "no-fs",
            "message": "`{name}` touches the disk.",
            "probe": { "from": "src/domain/zz.ts", "name": "readFileSync" },
            "from": "^src/domain/",
            "subject": "calls",
            "match": "Sync$",
        }]))
        .unwrap();
        let surface: Vec<SurfaceRule> = serde_json::from_value(json!([{
            "name": "no-default",
            "message": "No default.",
            "probe": { "from": "src/domain/zz.ts", "sites": [{ "name": "default", "kind": "default" }] },
            "from": "^src/",
            "kinds": ["default"],
        }]))
        .unwrap();
        let structure: StructureConfig = serde_json::from_value(json!({
            "roots": [],
            "folders": [],
            "parity": [{
                "name": "tests",
                "message": "A test beside it.",
                "probe": { "path": "src/domain/zz.ts" },
                "file": "^src/domain/[^/]+\\.ts$",
                "requires": ["{base}.test.ts"],
            }],
            "naming": [],
        }))
        .unwrap();
        Compiled {
            imports: compile_import_rules(&imports).unwrap(),
            exports: compile_export_rules(&exports).unwrap(),
            members: compile_member_rules(&members).unwrap(),
            surface: compile_surface_rules(&surface).unwrap(),
            structure: compile_structure(&structure).unwrap(),
        }
    }

    fn named(symbol: &str) -> Binding {
        Binding {
            symbol: symbol.to_owned(),
            kind: BindingKind::Named,
            local: Some(symbol.to_owned()),
        }
    }

    fn facts() -> SourceFacts {
        SourceFacts {
            specifiers: vec![
                "../infra/x.js".to_owned(),
                "missing".to_owned(),
                "./b.js".to_owned(),
            ],
            bindings: IndexMap::from([
                (
                    "../infra/x.js".to_owned(),
                    vec![named("make"), named("Tag")],
                ),
                ("missing".to_owned(), vec![named("make")]),
            ]),
            member_sites: vec![MemberSite {
                file: FILE.to_owned(),
                subject: MemberSubject::Calls,
                name: "readFileSync".to_owned(),
                in_: None,
                declares: None,
            }],
            export_sites: vec![ExportSite {
                file: FILE.to_owned(),
                name: "default".to_owned(),
                kind: BindingKind::Default,
                declares: DeclarationKind::Function,
                reexport: false,
            }],
            limits: Vec::new(),
        }
    }

    fn resolver() -> ModuleResolverFake {
        ModuleResolverFake::new()
            .path("../infra/x.js", "src/infra/x.ts")
            .path("./b.js", "src/domain/b.ts")
    }

    #[test]
    fn evaluates_every_family_in_the_oracles_order() {
        let compiled = compiled();
        let findings = evaluate_file_use_case(
            compiled.rules(),
            UnresolvedPolicy {
                off: false,
                ignore: &[],
            },
            &FileSystemFake::new(Vec::<String>::new(), &[]),
            &resolver(),
            FILE,
            facts,
        );
        let fingerprints: Vec<String> = findings
            .violations
            .iter()
            .map(Violation::fingerprint)
            .collect();
        assert_eq!(
            fingerprints,
            [
                "structure|tests|src/domain/a.ts|src/domain/a.test.ts",
                "surface|no-default|src/domain/a.ts|default",
                "member|no-fs|src/domain/a.ts|readFileSync",
                "import|domain/imports|src/domain/a.ts|src/infra/x.ts",
                "export|no-make|src/domain/a.ts|src/infra/x.ts#make",
            ]
        );
        assert_eq!(
            findings.unresolved,
            [UnresolvedEdge {
                file: FILE.to_owned(),
                specifier: "missing".to_owned(),
                detail: "not staged in the fake".to_owned(),
            }]
        );
        assert_eq!(
            findings
                .edges
                .iter()
                .map(|one| one.target.path.as_str())
                .collect::<Vec<_>>(),
            ["src/infra/x.ts", "src/domain/b.ts"]
        );
    }

    #[test]
    fn honours_unresolved_off_and_ignore_unresolved() {
        let compiled = compiled();
        let run = |policy: UnresolvedPolicy<'_>| {
            evaluate_file_use_case(
                compiled.rules(),
                policy,
                &FileSystemFake::new(Vec::<String>::new(), &[]),
                &resolver(),
                FILE,
                facts,
            )
            .unresolved
        };
        assert!(
            run(UnresolvedPolicy {
                off: true,
                ignore: &[]
            })
            .is_empty()
        );
        let ignore = [JsRegex::new("^miss").unwrap()];
        assert!(
            run(UnresolvedPolicy {
                off: false,
                ignore: &ignore
            })
            .is_empty()
        );
    }

    #[test]
    fn does_not_ask_for_facts_when_no_rule_reads_them() {
        let compiled = compiled();
        let findings = evaluate_file_use_case(
            compiled.rules(),
            UnresolvedPolicy {
                off: false,
                ignore: &[],
            },
            &FileSystemFake::new(Vec::<String>::new(), &[]),
            &resolver(),
            "elsewhere/a.ts",
            || -> SourceFacts { panic!("facts asked for a file no rule selects") },
        );
        assert_eq!(findings, FileFindings::default());
    }

    #[test]
    fn reports_no_unresolved_edge_where_no_import_rule_selects() {
        let mut compiled = compiled();
        compiled.imports.clear();
        let findings = evaluate_file_use_case(
            compiled.rules(),
            UnresolvedPolicy {
                off: false,
                ignore: &[],
            },
            &FileSystemFake::new(["src/domain/a.test.ts"], &[]),
            &resolver(),
            FILE,
            facts,
        );
        assert!(findings.unresolved.is_empty());
        assert!(findings.edges.is_empty());
        assert_eq!(findings.violations.len(), 3);
    }
}
