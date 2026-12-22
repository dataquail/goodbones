//! The names a rule can speak about, read off the syntax: what `nameOf`, `keyOf`,
//! `calleeNameOf`, `patternNames` and `moduleNameOf` answer in
//! `packages/typescript/src/extractor.ts`, over oxc's Rust AST rather than its ESTree.

use oxc_ast::ast::{
    Argument, BindingPattern, CallExpression, ClassElement, Expression, MethodDefinitionKind,
    ModuleExportName, PropertyKey, TSSignature,
};

/// The name written at a key: an identifier, or a string literal (`"c-d": number`). A numeric
/// key, a private `#name` and a computed expression are not names a rule can speak about.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "oxc's syntax tree has dozens of kinds: only the ones that carry a fact are named"
)]
pub(crate) fn key_name(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(identifier) => Some(identifier.name.as_str().to_owned()),
        PropertyKey::StringLiteral(literal) => Some(literal.value.as_str().to_owned()),
        _ => None,
    }
}

/// The name written at a module export name: `import { "a-b" as ab }` is `a-b`.
pub(crate) fn export_name(name: &ModuleExportName<'_>) -> String {
    match name {
        ModuleExportName::IdentifierName(identifier) => identifier.name.as_str().to_owned(),
        ModuleExportName::IdentifierReference(identifier) => identifier.name.as_str().to_owned(),
        ModuleExportName::StringLiteral(literal) => literal.value.as_str().to_owned(),
    }
}

/// The key of a member shape that carries a name: a property or method signature in a type; a
/// property, method, accessor or auto-accessor in a class. A computed key is no name, and
/// neither is an index, call or construct signature, a static block, or a constructor.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "oxc's syntax tree has dozens of kinds: only the ones that carry a fact are named"
)]
pub(crate) fn signature_key<'b, 'a>(member: &'b TSSignature<'a>) -> Option<&'b PropertyKey<'a>> {
    match member {
        TSSignature::TSPropertySignature(signature) if !signature.computed => Some(&signature.key),
        TSSignature::TSMethodSignature(signature) if !signature.computed => Some(&signature.key),
        _ => None,
    }
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "oxc's syntax tree has dozens of kinds: only the ones that carry a fact are named"
)]
pub(crate) fn class_key<'b, 'a>(member: &'b ClassElement<'a>) -> Option<&'b PropertyKey<'a>> {
    match member {
        ClassElement::PropertyDefinition(property) if !property.computed => Some(&property.key),
        ClassElement::AccessorProperty(property) if !property.computed => Some(&property.key),
        ClassElement::MethodDefinition(method)
            if !method.computed && method.kind != MethodDefinitionKind::Constructor =>
        {
            Some(&method.key)
        }
        _ => None,
    }
}

/// The name a call is made by: `f()` and `x.f()` are both `f`. `x[f]()`, `x["f"]()` and a
/// private `x.#f()` are not.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "oxc's syntax tree has dozens of kinds: only the ones that carry a fact are named"
)]
pub(crate) fn callee_name(callee: &Expression<'_>) -> Option<String> {
    match callee {
        Expression::Identifier(identifier) => Some(identifier.name.as_str().to_owned()),
        Expression::StaticMemberExpression(member) => {
            Some(member.property.name.as_str().to_owned())
        }
        _ => None,
    }
}

/// `require("m")`: an identifier `require` called with a string literal first.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "oxc's syntax tree has dozens of kinds: only the ones that carry a fact are named"
)]
pub(crate) fn require_specifier(call: &CallExpression<'_>) -> Option<String> {
    match &call.callee {
        Expression::Identifier(identifier) if identifier.name.as_str() == "require" => {}
        _ => return None,
    }

    match call.arguments.first() {
        Some(Argument::StringLiteral(literal)) => Some(literal.value.as_str().to_owned()),
        _ => None,
    }
}

/// The identifiers a binding pattern introduces, in the order ESTree lists them: an object
/// pattern's properties then its rest, an array pattern's elements then its rest.
pub(crate) fn pattern_names(pattern: &BindingPattern<'_>, into: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => {
            into.push(identifier.name.as_str().to_owned());
        }
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                pattern_names(&property.value, into);
            }
            if let Some(rest) = &object.rest {
                pattern_names(&rest.argument, into);
            }
        }
        BindingPattern::ArrayPattern(array) => {
            for element in array.elements.iter().flatten() {
                pattern_names(element, into);
            }
            if let Some(rest) = &array.rest {
                pattern_names(&rest.argument, into);
            }
        }
        BindingPattern::AssignmentPattern(assignment) => pattern_names(&assignment.left, into),
    }
}
