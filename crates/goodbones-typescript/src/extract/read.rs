//! The walk: every edge and member site in one program, in source order, each with the span it
//! was read at. It answers as `readProgram`'s `Visitor` in `packages/typescript/src/extractor.ts`
//! does: a handler runs on entering its node, before the node's children are walked.

use goodbones_core::kernel::facts::{BindingKind, DeclarationKind, MemberSubject};
use oxc_ast::ast::{
    CallExpression, Class, ClassType, ExportAllDeclaration, ExportFromDeclaration, Expression,
    ImportDeclaration, ImportDeclarationSpecifier, ImportExpression, Program,
    TSImportEqualsDeclaration, TSInterfaceDeclaration, TSModuleReference, TSSignature, TSType,
    TSTypeAliasDeclaration,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use super::exports::export_sites_of;
use super::names::{
    callee_name, class_key, export_name, key_name, require_specifier, signature_key,
};

/// The syntactic form an edge was written in. Only an `import` declaration can be rewritten by
/// an `exports` fix; the rest are reported and left as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeForm {
    Import,
    Export,
    ImportEquals,
    ImportExpression,
    Require,
}

/// One binding, with the span it was declared at. `local` is empty for a form that binds no
/// name (`import("m")`, `require("m")`, `export * from "m"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadBinding {
    pub symbol: String,
    pub kind: BindingKind,
    pub local: String,
    pub span: Span,
}

/// One place in the source that names a module. The same specifier written twice is two edges
/// here and one in `SourceFacts::specifiers`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadEdge {
    pub specifier: String,
    pub form: EdgeForm,
    pub span: Span,
    pub bindings: Vec<ReadBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadMemberSite {
    pub subject: MemberSubject,
    pub name: String,
    pub in_: Option<String>,
    pub declares: Option<DeclarationKind>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadExportSite {
    pub name: String,
    pub kind: BindingKind,
    pub declares: DeclarationKind,
    pub reexport: bool,
    pub span: Span,
}

/// Every fact in one program, with the span each came from: what a host that reports at a
/// position needs (the language server), and what the core, which is position-free, never sees.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadFacts {
    pub edges: Vec<ReadEdge>,
    pub member_sites: Vec<ReadMemberSite>,
    pub export_sites: Vec<ReadExportSite>,
}

/// Reads every fact out of one program.
pub fn read_program(program: &Program<'_>) -> ReadFacts {
    let mut reader = Reader::default();
    reader.visit_program(program);

    ReadFacts {
        edges: reader.edges,
        member_sites: reader.member_sites,
        export_sites: export_sites_of(&program.body),
    }
}

/// The whole module, as one binding: `export *`, `import x = require()`, `import()` and
/// `require()` carry every export of the module at once, as `import * as ns` does.
fn whole_module(span: Span, local: String) -> Vec<ReadBinding> {
    vec![ReadBinding {
        symbol: "*".to_owned(),
        kind: BindingKind::Namespace,
        local,
        span,
    }]
}

fn binding_of(specifier: &ImportDeclarationSpecifier<'_>) -> ReadBinding {
    match specifier {
        ImportDeclarationSpecifier::ImportSpecifier(named) => ReadBinding {
            symbol: export_name(&named.imported),
            kind: BindingKind::Named,
            local: named.local.name.as_str().to_owned(),
            span: named.span,
        },
        ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => ReadBinding {
            symbol: "default".to_owned(),
            kind: BindingKind::Default,
            local: default.local.name.as_str().to_owned(),
            span: default.span,
        },
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => ReadBinding {
            symbol: "*".to_owned(),
            kind: BindingKind::Namespace,
            local: namespace.local.name.as_str().to_owned(),
            span: namespace.span,
        },
    }
}

/// The type literals written in a type, through intersections and unions. A reference is not
/// followed. Parentheses are not kept as nodes, but are read through as the oracle does.
fn literal_members<'b, 'a>(node: &'b TSType<'a>, into: &mut Vec<&'b TSSignature<'a>>) {
    match node {
        TSType::TSTypeLiteral(literal) => into.extend(literal.members.iter()),
        TSType::TSIntersectionType(intersection) => {
            for one in &intersection.types {
                literal_members(one, into);
            }
        }
        TSType::TSUnionType(union) => {
            for one in &union.types {
                literal_members(one, into);
            }
        }
        TSType::TSParenthesizedType(parenthesized) => {
            literal_members(&parenthesized.type_annotation, into);
        }
        _ => {}
    }
}

#[derive(Default)]
struct Reader {
    edges: Vec<ReadEdge>,
    member_sites: Vec<ReadMemberSite>,
}

impl Reader {
    fn edge(&mut self, span: Span, specifier: &str, form: EdgeForm, bindings: Vec<ReadBinding>) {
        self.edges.push(ReadEdge {
            specifier: specifier.to_owned(),
            form,
            span,
            bindings,
        });
    }

    fn signatures(
        &mut self,
        declaration: &str,
        declares: DeclarationKind,
        members: &[&TSSignature<'_>],
    ) {
        for member in members {
            if let Some(key) = signature_key(member) {
                self.declared(declaration, declares, key_name(key), key.span());
            }
        }
    }

    fn declared(
        &mut self,
        declaration: &str,
        declares: DeclarationKind,
        name: Option<String>,
        span: Span,
    ) {
        if let Some(name) = name {
            self.member_sites.push(ReadMemberSite {
                subject: MemberSubject::Members,
                name,
                in_: Some(declaration.to_owned()),
                declares: Some(declares),
                span,
            });
        }
    }
}

impl<'a> Visit<'a> for Reader {
    // A side-effect import carries no bindings but is still an edge.
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        let bindings = it.specifiers.iter().flatten().map(binding_of).collect();
        self.edge(
            it.span,
            it.source.value.as_str(),
            EdgeForm::Import,
            bindings,
        );
        walk::walk_import_declaration(self, it);
    }

    // `export { a as b } from "m"`: `local` is the name in the source module.
    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        let bindings = it
            .specifiers
            .iter()
            .map(|specifier| {
                let symbol = export_name(&specifier.local);
                ReadBinding {
                    symbol: symbol.clone(),
                    kind: BindingKind::Named,
                    local: symbol,
                    span: specifier.span,
                }
            })
            .collect();
        self.edge(
            it.span,
            it.source.value.as_str(),
            EdgeForm::Export,
            bindings,
        );
        walk::walk_export_from_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        let local = it.exported.as_ref().map(export_name).unwrap_or_default();
        self.edge(
            it.span,
            it.source.value.as_str(),
            EdgeForm::Export,
            whole_module(it.span, local),
        );
        walk::walk_export_all_declaration(self, it);
    }

    fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
        if let TSModuleReference::ExternalModuleReference(reference) = &it.module_reference {
            self.edge(
                it.span,
                reference.expression.value.as_str(),
                EdgeForm::ImportEquals,
                whole_module(it.span, it.id.name.as_str().to_owned()),
            );
        }
        walk::walk_ts_import_equals_declaration(self, it);
    }

    // A computed `import(expr)` is not a fact a static policy can speak about.
    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        if let Expression::StringLiteral(source) = &it.source {
            self.edge(
                it.span,
                source.value.as_str(),
                EdgeForm::ImportExpression,
                whole_module(it.span, String::new()),
            );
        }
        walk::walk_import_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Some(required) = require_specifier(it) {
            self.edge(
                it.span,
                &required,
                EdgeForm::Require,
                whole_module(it.span, String::new()),
            );
        }

        if let Some(name) = callee_name(&it.callee) {
            self.member_sites.push(ReadMemberSite {
                subject: MemberSubject::Calls,
                name,
                in_: None,
                declares: None,
                span: it.span,
            });
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
        let mut members = Vec::new();
        literal_members(&it.type_annotation, &mut members);
        self.signatures(it.id.name.as_str(), DeclarationKind::Type, &members);
        walk::walk_ts_type_alias_declaration(self, it);
    }

    fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
        let members: Vec<&TSSignature<'a>> = it.body.body.iter().collect();
        self.signatures(it.id.name.as_str(), DeclarationKind::Interface, &members);
        walk::walk_ts_interface_declaration(self, it);
    }

    // A named class declaration only: an anonymous default class has no name for `in`, and a
    // class expression is a value.
    fn visit_class(&mut self, it: &Class<'a>) {
        if let (ClassType::ClassDeclaration, Some(id)) = (it.r#type, &it.id) {
            let name = id.name.as_str();
            for member in &it.body.body {
                if let Some(key) = class_key(member) {
                    self.declared(name, DeclarationKind::Class, key_name(key), key.span());
                }
            }
        }
        walk::walk_class(self, it);
    }
}
