//! A file's surface: what its top-level statements export, in source order, as `exportSitesOf`
//! in `packages/typescript/src/extractor.ts` reads it. An `export` inside a namespace body is
//! that namespace's, not the module's, so only the program body is read. `export =` is a
//! CommonJS surface and is stepped over.

use std::collections::{HashMap, HashSet};

use goodbones_core::kernel::facts::{BindingKind, DeclarationKind};
use oxc_ast::ast::{
    Declaration, ExportDefaultDeclaration, ExportDefaultDeclarationKind,
    ImportDeclarationSpecifier, Statement,
};
use oxc_span::{GetSpan as _, Span};

use super::facts::ReadExportSite;
use super::names::{export_name, pattern_names};

/// The names a program declares at its top level, with what it declares them as.
pub(crate) type Names = HashMap<String, DeclarationKind>;

/// The names a declaration introduces, with what it declares them as. A destructuring pattern
/// introduces names too; they read as `variable` like the rest.
fn declared_names(declaration: &Declaration<'_>) -> Vec<(String, DeclarationKind)> {
    let named = |name: Option<&str>, declares| {
        name.map(|name| (name.to_owned(), declares))
            .into_iter()
            .collect()
    };

    match declaration {
        Declaration::VariableDeclaration(variables) => {
            let mut names = Vec::new();
            for one in &variables.declarations {
                pattern_names(&one.id, &mut names);
            }
            names
                .into_iter()
                .map(|name| (name, DeclarationKind::Variable))
                .collect()
        }
        Declaration::FunctionDeclaration(function) => named(
            function.id.as_ref().map(|id| id.name.as_str()),
            DeclarationKind::Function,
        ),
        Declaration::ClassDeclaration(class) => named(
            class.id.as_ref().map(|id| id.name.as_str()),
            DeclarationKind::Class,
        ),
        Declaration::TSTypeAliasDeclaration(alias) => {
            named(Some(alias.id.name.as_str()), DeclarationKind::Type)
        }
        Declaration::TSInterfaceDeclaration(interface) => {
            named(Some(interface.id.name.as_str()), DeclarationKind::Interface)
        }
        Declaration::TSEnumDeclaration(enumeration) => {
            named(Some(enumeration.id.name.as_str()), DeclarationKind::Enum)
        }
        // The oracle reads the ESTree `TSModuleDeclaration`'s id: `declare module "m"` names
        // `m` (its string literal is read as a name), `namespace A.B` names `A`, and
        // `declare global` names `global`.
        Declaration::TSExternalModuleDeclaration(module) => {
            named(Some(module.id.value.as_str()), DeclarationKind::Other)
        }
        Declaration::TSNamespaceDeclaration(namespace) => {
            named(Some(namespace.id.name.as_str()), DeclarationKind::Other)
        }
        Declaration::TSGlobalDeclaration(_) => named(Some("global"), DeclarationKind::Other),
        Declaration::TSImportEqualsDeclaration(_) => Vec::new(),
    }
}

/// What a statement declares into the module's scope, when it is a declaration.
fn statement_declaration<'b, 'a>(statement: &'b Statement<'a>) -> Option<&'b Declaration<'a>> {
    statement.as_declaration()
}

/// What `export default …` declares into the module's scope: a function, class or interface,
/// named or not, rather than an expression.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "oxc's syntax tree has dozens of kinds: only the ones that carry a fact are named"
)]
fn default_declared_names(node: &ExportDefaultDeclaration<'_>) -> Vec<(String, DeclarationKind)> {
    let named = |name: Option<&str>, declares| -> Vec<(String, DeclarationKind)> {
        name.map(|name| (name.to_owned(), declares))
            .into_iter()
            .collect()
    };

    match &node.declaration {
        ExportDefaultDeclarationKind::FunctionDeclaration(function) => named(
            function.id.as_ref().map(|id| id.name.as_str()),
            DeclarationKind::Function,
        ),
        ExportDefaultDeclarationKind::ClassDeclaration(class) => named(
            class.id.as_ref().map(|id| id.name.as_str()),
            DeclarationKind::Class,
        ),
        ExportDefaultDeclarationKind::TSInterfaceDeclaration(interface) => {
            named(Some(interface.id.name.as_str()), DeclarationKind::Interface)
        }
        _ => Vec::new(),
    }
}

/// What `export default …` declares: a function, class or interface by its shape; an
/// identifier by the declaration it names in this file; any other expression as one.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "oxc's syntax tree has dozens of kinds: only the ones that carry a fact are named"
)]
fn default_declares(
    node: &ExportDefaultDeclaration<'_>,
    declared: impl Fn(&str) -> Option<DeclarationKind>,
) -> DeclarationKind {
    match &node.declaration {
        ExportDefaultDeclarationKind::FunctionDeclaration(_) => DeclarationKind::Function,
        ExportDefaultDeclarationKind::ClassDeclaration(_) => DeclarationKind::Class,
        ExportDefaultDeclarationKind::TSInterfaceDeclaration(_) => DeclarationKind::Interface,
        ExportDefaultDeclarationKind::Identifier(identifier) => {
            declared(identifier.name.as_str()).unwrap_or(DeclarationKind::Expression)
        }
        _ => DeclarationKind::Expression,
    }
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "oxc's syntax tree has dozens of kinds: only the ones that carry a fact are named"
)]
fn top_level_names(statement: &Statement<'_>) -> Vec<(String, DeclarationKind)> {
    match statement {
        Statement::ExportDeclaration(export) => declared_names(&export.declaration),
        Statement::ExportNamedDeclaration(_) | Statement::ExportFromDeclaration(_) => Vec::new(),
        Statement::ExportDefaultDeclaration(default) => default_declared_names(default),
        other => statement_declaration(other).map_or_default(declared_names),
    }
}

pub(crate) fn names_of(body: &[Statement<'_>]) -> Names {
    body.iter().flat_map(top_level_names).collect()
}

/// The names a program's imports bind, which no declaration elsewhere explains.
fn imported_names<'b>(body: &'b [Statement<'_>]) -> HashSet<&'b str> {
    let mut names = HashSet::new();

    for statement in body {
        if let Statement::ImportDeclaration(import) = statement {
            names.extend(import.specifiers.iter().flatten().map(|one| match one {
                ImportDeclarationSpecifier::ImportSpecifier(named) => named.local.name.as_str(),
                ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
                    default.local.name.as_str()
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => {
                    namespace.local.name.as_str()
                }
            }));
        } else if let Some(Declaration::TSImportEqualsDeclaration(import)) =
            statement_declaration(statement)
        {
            names.insert(import.id.name.as_str());
        }
    }
    names
}

/// What a program exports. `around` is what is in its scope from outside of it: the names the other
/// script blocks of a Svelte component declare.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "oxc's syntax tree has dozens of kinds: only the ones that carry a fact are named"
)]
pub(crate) fn export_sites_of(body: &[Statement<'_>], around: &Names) -> Vec<ReadExportSite> {
    let own = names_of(body);
    let imported = imported_names(body);
    let declared = |name: &str| {
        own.get(name)
            .or_else(|| around.get(name).filter(|_| !imported.contains(name)))
            .copied()
    };

    let mut sites = Vec::new();
    let mut site = |span: Span, name: String, kind, declares, reexport| {
        sites.push(ReadExportSite {
            name,
            kind,
            declares,
            reexport,
            span,
        });
    };

    for statement in body {
        match statement {
            Statement::ExportDeclaration(export) => {
                for (name, declares) in declared_names(&export.declaration) {
                    site(
                        export.declaration.span(),
                        name,
                        BindingKind::Named,
                        declares,
                        false,
                    );
                }
            }
            Statement::ExportNamedDeclaration(export) => {
                for specifier in &export.specifiers {
                    let name = export_name(&specifier.exported);
                    let local = export_name(&specifier.local);
                    let declares = declared(&local).unwrap_or(DeclarationKind::Other);
                    let kind = kind_of(&name);
                    site(specifier.span, name, kind, declares, false);
                }
            }
            Statement::ExportFromDeclaration(export) => {
                for specifier in &export.specifiers {
                    let name = export_name(&specifier.exported);
                    let kind = kind_of(&name);
                    site(specifier.span, name, kind, DeclarationKind::Other, true);
                }
            }
            Statement::ExportDefaultDeclaration(default) => site(
                default.span,
                "default".to_owned(),
                BindingKind::Default,
                default_declares(default, declared),
                false,
            ),
            Statement::ExportAllDeclaration(all) => site(
                all.span,
                all.exported
                    .as_ref()
                    .map_or_else(|| "*".to_owned(), export_name),
                BindingKind::Namespace,
                DeclarationKind::Other,
                true,
            ),
            _ => {}
        }
    }

    sites
}

fn kind_of(name: &str) -> BindingKind {
    if name == "default" {
        BindingKind::Default
    } else {
        BindingKind::Named
    }
}
