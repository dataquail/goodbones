//! The per-file families over one file (`evaluate_file` in the domain), for a host that asks
//! about one file at a time: the language server, `explain`.

use std::borrow::Borrow;

use crate::kernel::facts::SourceFacts;
pub use crate::modules::policy::domain::edges::{ObservedEdge, UnresolvedEdge};
use crate::modules::policy::domain::evaluate::file::evaluate_file;
pub use crate::modules::policy::domain::evaluate::file::{
    FileFindings, PerFileRules, UnresolvedPolicy,
};
use crate::modules::policy::domain::evaluate::structure::Texts;
use crate::modules::policy::load::LoadedPolicy;
use crate::ports::{FileSystem, ModuleResolver};

impl<'a> PerFileRules<'a> {
    /// The per-file rules of a loaded policy.
    pub fn of(policy: &'a LoadedPolicy<'_>) -> Self {
        policy.per_file_rules()
    }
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

/// Evaluates one file. `facts` is asked at most once, and only when a rule of a family that
/// reads facts selects the file, so a host's cache decides whether the file is parsed.
pub fn evaluate_file_use_case<F, S>(
    rules: PerFileRules<'_>,
    unresolved: UnresolvedPolicy<'_>,
    file_system: &dyn FileSystem,
    resolver: &dyn ModuleResolver,
    file: &str,
    texts: &Texts<'_>,
    facts: F,
) -> FileFindings
where
    F: FnOnce() -> S,
    S: Borrow<SourceFacts>,
{
    evaluate_file(rules, unresolved, file_system, resolver, file, texts, facts)
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use indexmap::IndexMap;
    use serde_json::json;

    use super::*;
    use crate::kernel::facts::{
        Binding, BindingKind, DeclarationKind, ExportSite, MemberSite, MemberSubject,
    };
    use crate::kernel::js_regex::JsRegex;
    use crate::kernel::violation::Violation;
    use crate::modules::manifest::domain::rules::{
        ExportRule, ImportRule, MemberRule, StructureConfig, SurfaceRule,
    };
    use crate::modules::policy::domain::evaluate::structure::Read;
    use crate::modules::policy::domain::exports::CompiledExportRule;
    use crate::modules::policy::domain::exports::compile_export_rules;
    use crate::modules::policy::domain::imports::CompiledImportRule;
    use crate::modules::policy::domain::imports::compile_import_rules;
    use crate::modules::policy::domain::members::CompiledMemberRule;
    use crate::modules::policy::domain::members::compile_member_rules;
    use crate::modules::policy::domain::structure::CompiledStructure;
    use crate::modules::policy::domain::structure::compile_structure;
    use crate::modules::policy::domain::surface::CompiledSurfaceRule;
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
            path: None,
            glob: false,
            declares: false,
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
                kind: None,
            }],
            export_sites: vec![ExportSite {
                file: FILE.to_owned(),
                name: "default".to_owned(),
                kind: BindingKind::Default,
                declares: DeclarationKind::Function,
                reexport: false,
            }],
            ..SourceFacts::default()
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
            &Texts::new(&|_| Rc::default(), &|_| Read::default()),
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
                &Texts::new(&|_| Rc::default(), &|_| Read::default()),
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
            &Texts::new(&|_| Rc::default(), &|_| Read::default()),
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
            &Texts::new(&|_| Rc::default(), &|_| Read::default()),
            facts,
        );
        assert!(findings.unresolved.is_empty());
        assert!(findings.edges.is_empty());
        assert_eq!(findings.violations.len(), 3);
    }
}
