//! A schema interpreter that refuses what the TypeScript engine's Effect codec refuses, with the
//! same issues in the same order and the same messages (`Expected string, got 5`, `Missing key`,
//! `Unexpected key with value 1`, `Expected "a" | "b", got "c"`), so a decode error reads as the
//! TypeScript one does. A value it accepts is then deserialized into the typed manifest.
//!
//! The order is Effect's with `errors: "all"` and `onExcessProperty: "error"`: in a struct, every
//! unexpected key first, in the order written, then each declared field in declaration order. A
//! union reports against the members whose type the value has, or, when none has it, lists what
//! was expected.

use crate::kernel::js_regex::JsRegex;
use crate::kernel::manifest_path::{ManifestPath, Segment};
use crate::kernel::value::{Value, js_number, json_quote};

/// One field of a struct.
pub struct Field {
    pub name: &'static str,
    pub schema: Schema,
    pub optional: bool,
}

/// The shapes the manifest is written in.
pub enum Schema {
    String,
    Boolean,
    /// `Schema.Finite`: a number that is neither infinite nor `NaN`.
    Finite,
    /// Anything at all.
    Unknown,
    /// One of a closed set of strings.
    Literals(&'static [&'static str]),
    Array(Box<Schema>),
    /// String keys to values of one schema.
    Record(Box<Schema>),
    Struct(Vec<Field>),
    Union(Vec<Schema>),
    /// A schema built on demand, for the recursive tree node.
    Lazy(fn() -> Schema),
    /// `Schema.Literal(true)`.
    True,
    /// String keys that must pass a schema of their own, to values of another. A key that fails is
    /// reported as Effect reports it, `Unexpected key with value …`, and its value is not checked.
    KeyedRecord(Box<Schema>, Box<Schema>),
    /// A schema with a check that runs once the value has passed it: `.check(…)`.
    Refine(Box<Schema>, Refinement),
}

/// A check on a value that already has its schema's shape.
pub enum Refinement {
    /// `Schema.isPattern(/…/u)`: the source as Effect prints it.
    Pattern(&'static str),
    /// `Schema.isMinLength(n)`.
    MinLength(usize),
    /// `Schema.isGreaterThanOrEqualTo(n)`.
    GreaterThanOrEqualTo(f64),
    /// `Schema.makeFilter(…)`: each issue's path below the value, and its message.
    Filter(fn(&Value) -> Vec<(ManifestPath, String)>),
}

/// One refusal: where, and the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub path: ManifestPath,
    pub message: String,
}

pub fn required(name: &'static str, schema: Schema) -> Field {
    Field {
        name,
        schema,
        optional: false,
    }
}

pub fn optional(name: &'static str, schema: Schema) -> Field {
    Field {
        name,
        schema,
        optional: true,
    }
}

/// How Effect prints the value it rejected.
pub fn format_value(value: &Value) -> String {
    match value {
        Value::String(text) => json_quote(text),
        Value::Number(number) => js_number(*number),
        other @ (Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_)) => {
            other.to_json_string()
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    String,
    Number,
    Boolean,
    Null,
    Array,
    Object,
}

fn flatten_union(members: &[Schema]) -> Vec<&Schema> {
    let mut out = Vec::new();
    for member in members {
        match member {
            Schema::Union(inner) => out.extend(flatten_union(inner)),
            other @ (Schema::String
            | Schema::Boolean
            | Schema::Finite
            | Schema::Unknown
            | Schema::Literals(_)
            | Schema::Array(_)
            | Schema::Record(_)
            | Schema::Struct(_)
            | Schema::Lazy(_)
            | Schema::True
            | Schema::KeyedRecord(..)
            | Schema::Refine(..)) => out.push(other),
        }
    }
    out
}

fn class_of(value: &Value) -> Class {
    match value {
        Value::Null => Class::Null,
        Value::Bool(_) => Class::Boolean,
        Value::Number(_) => Class::Number,
        Value::String(_) => Class::String,
        Value::Array(_) => Class::Array,
        Value::Object(_) => Class::Object,
    }
}

impl Schema {
    fn resolved(&self) -> Option<Schema> {
        match self {
            Schema::Lazy(build) => Some(build()),
            Schema::String
            | Schema::Boolean
            | Schema::Finite
            | Schema::Unknown
            | Schema::Literals(_)
            | Schema::Array(_)
            | Schema::Record(_)
            | Schema::Struct(_)
            | Schema::Union(_)
            | Schema::True
            | Schema::KeyedRecord(..)
            | Schema::Refine(..) => None,
        }
    }

    /// The type a member of a union expects, or `None` for one that takes anything.
    fn class(&self) -> Option<Class> {
        match self {
            Schema::String | Schema::Literals(_) => Some(Class::String),
            Schema::Boolean => Some(Class::Boolean),
            Schema::Finite => Some(Class::Number),
            Schema::Unknown => None,
            Schema::Array(_) => Some(Class::Array),
            Schema::Record(_) | Schema::Struct(_) => Some(Class::Object),
            Schema::Union(_) => None,
            Schema::Lazy(build) => build().class(),
            Schema::True => Some(Class::Boolean),
            Schema::KeyedRecord(..) => Some(Class::Object),
            Schema::Refine(inner, _) => inner.class(),
        }
    }

    /// How a union member is named in `Expected … | …`.
    fn expected(&self, into: &mut Vec<String>) {
        let mut push = |one: String| {
            if !into.contains(&one) {
                into.push(one);
            }
        };
        match self {
            Schema::String => push("string".to_owned()),
            Schema::Boolean => push("boolean".to_owned()),
            Schema::Finite => push("number".to_owned()),
            Schema::Unknown => push("unknown".to_owned()),
            Schema::Literals(literals) => {
                for literal in *literals {
                    push(json_quote(literal));
                }
            }
            Schema::Array(_) => push("array".to_owned()),
            Schema::Record(_) | Schema::Struct(_) => push("object".to_owned()),
            Schema::Union(members) => {
                for member in members {
                    member.expected(into);
                }
            }
            Schema::Lazy(build) => build().expected(into),
            Schema::True => push("true".to_owned()),
            Schema::KeyedRecord(..) => push("object".to_owned()),
            Schema::Refine(inner, _) => inner.expected(into),
        }
    }
}

fn issue(path: &[Segment], message: String) -> Issue {
    Issue {
        path: path.to_vec(),
        message,
    }
}

fn mismatch(path: &[Segment], expected: &str, value: &Value) -> Issue {
    issue(
        path,
        format!("Expected {expected}, got {}", format_value(value)),
    )
}

fn with(path: &[Segment], segment: Segment) -> ManifestPath {
    let mut out = path.to_vec();
    out.push(segment);
    out
}

fn refine(refinement: &Refinement, value: &Value, path: &[Segment], issues: &mut Vec<Issue>) {
    match refinement {
        Refinement::Pattern(source) => {
            let holds = match (value, JsRegex::new(source)) {
                (Value::String(text), Ok(pattern)) => pattern.test(text),
                _ => false,
            };
            if !holds {
                issues.push(mismatch(
                    path,
                    &format!("a string matching the RegExp {source}"),
                    value,
                ));
            }
        }
        Refinement::MinLength(least) => {
            let length = match value {
                Value::Array(items) => items.len(),
                Value::String(text) => text.encode_utf16().count(),
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => 0,
            };
            if length < *least {
                issues.push(mismatch(
                    path,
                    &format!("a value with a length of at least {least}"),
                    value,
                ));
            }
        }
        Refinement::GreaterThanOrEqualTo(floor) => {
            if matches!(value, Value::Number(number) if number < floor) {
                issues.push(mismatch(
                    path,
                    &format!("a value greater than or equal to {}", js_number(*floor)),
                    value,
                ));
            }
        }
        Refinement::Filter(filter) => {
            for (below, message) in filter(value) {
                let mut at = path.to_vec();
                at.extend(below);
                issues.push(issue(&at, message));
            }
        }
    }
}

/// Effect's union leaves out a struct member whose literal field the value does not carry, or
/// carries with another value: `{ lines: true }` is no candidate for `{ lines: false }`.
fn excluded_by_sentinel(member: &Schema, value: &Value) -> bool {
    let built;
    let member = match member {
        Schema::Lazy(build) => {
            built = build();
            &built
        }
        other @ (Schema::String
        | Schema::Boolean
        | Schema::Finite
        | Schema::Unknown
        | Schema::Literals(_)
        | Schema::Array(_)
        | Schema::Record(_)
        | Schema::Struct(_)
        | Schema::Union(_)
        | Schema::True
        | Schema::KeyedRecord(..)
        | Schema::Refine(..)) => other,
    };
    let (Schema::Struct(fields), Value::Object(object)) = (member, value) else {
        return false;
    };
    fields.iter().filter(|field| !field.optional).any(|field| {
        let found = object.get(field.name);
        match &field.schema {
            Schema::True => !matches!(found, Some(Value::Bool(true))),
            Schema::Literals([only]) => !matches!(found, Some(Value::String(text)) if text == only),
            Schema::String
            | Schema::Boolean
            | Schema::Finite
            | Schema::Unknown
            | Schema::Literals(_)
            | Schema::Array(_)
            | Schema::Record(_)
            | Schema::Struct(_)
            | Schema::Union(_)
            | Schema::Lazy(_)
            | Schema::KeyedRecord(..)
            | Schema::Refine(..) => false,
        }
    })
}

/// Every issue `value` has against `schema`, in Effect's order.
pub fn check(schema: &Schema, value: &Value, path: &[Segment], issues: &mut Vec<Issue>) {
    if let Some(built) = schema.resolved() {
        check(&built, value, path, issues);
        return;
    }
    match schema {
        Schema::Lazy(_) | Schema::Unknown => {}
        Schema::String => {
            if !matches!(value, Value::String(_)) {
                issues.push(mismatch(path, "string", value));
            }
        }
        Schema::Boolean => {
            if !matches!(value, Value::Bool(_)) {
                issues.push(mismatch(path, "boolean", value));
            }
        }
        Schema::Finite => match value {
            Value::Number(number) if number.is_finite() => {}
            Value::Number(_) => issues.push(mismatch(path, "a finite number", value)),
            Value::Null
            | Value::Bool(_)
            | Value::String(_)
            | Value::Array(_)
            | Value::Object(_) => issues.push(mismatch(path, "number", value)),
        },
        Schema::Literals(literals) => {
            let found = matches!(value, Value::String(text) if literals.contains(&text.as_str()));
            if !found {
                let mut expected = Vec::new();
                schema.expected(&mut expected);
                issues.push(mismatch(path, &expected.join(" | "), value));
            }
        }
        Schema::Array(item) => match value {
            Value::Array(items) => {
                for (index, one) in items.iter().enumerate() {
                    check(item, one, &with(path, Segment::Index(index)), issues);
                }
            }
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Object(_) => issues.push(mismatch(path, "array", value)),
        },
        Schema::Record(item) => match value {
            Value::Object(object) => {
                for (key, one) in object.iter() {
                    check(item, one, &with(path, Segment::from(key.as_str())), issues);
                }
            }
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => issues.push(mismatch(path, "object", value)),
        },
        Schema::Struct(fields) => match value {
            Value::Object(object) => {
                for (key, one) in object.iter() {
                    if !fields.iter().any(|field| field.name == key) {
                        issues.push(issue(
                            &with(path, Segment::from(key.as_str())),
                            format!("Unexpected key with value {}", format_value(one)),
                        ));
                    }
                }
                for field in fields {
                    let at = with(path, Segment::from(field.name));
                    match object.get(field.name) {
                        Some(one) => check(&field.schema, one, &at, issues),
                        None if field.optional => {}
                        None => issues.push(issue(&at, "Missing key".to_owned())),
                    }
                }
            }
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => issues.push(mismatch(path, "object", value)),
        },
        Schema::True => {
            if !matches!(value, Value::Bool(true)) {
                issues.push(mismatch(path, "true", value));
            }
        }
        Schema::KeyedRecord(key_schema, item) => match value {
            Value::Object(object) => {
                for (key, one) in object.iter() {
                    let at = with(path, Segment::from(key.as_str()));
                    let mut own = Vec::new();
                    check(key_schema, &Value::String(key.clone()), &at, &mut own);
                    if own.is_empty() {
                        check(item, one, &at, issues);
                    } else {
                        issues.push(issue(
                            &at,
                            format!("Unexpected key with value {}", format_value(one)),
                        ));
                    }
                }
            }
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => issues.push(mismatch(path, "object", value)),
        },
        Schema::Refine(inner, refinement) => {
            let before = issues.len();
            check(inner, value, path, issues);
            if issues.len() == before {
                refine(refinement, value, path, issues);
            }
        }
        Schema::Union(members) => {
            let class = class_of(value);
            // Effect flattens a union nested in a union into its members.
            let flattened = flatten_union(members);
            let candidates: Vec<&Schema> = flattened
                .into_iter()
                .filter(|member| member.class().is_none_or(|one| one == class))
                .filter(|member| !excluded_by_sentinel(member, value))
                .collect();
            if candidates.is_empty() {
                let mut expected = Vec::new();
                schema.expected(&mut expected);
                issues.push(mismatch(path, &expected.join(" | "), value));
                return;
            }
            let mut collected: Vec<Vec<Issue>> = Vec::new();
            for candidate in &candidates {
                let mut own = Vec::new();
                check(candidate, value, path, &mut own);
                if own.is_empty() {
                    return;
                }
                collected.push(own);
            }
            // A value of the right type that matches none of the literals is reported against
            // the literals together; otherwise each candidate's own issues, in order.
            if candidates
                .iter()
                .all(|one| matches!(one, Schema::Literals(_)))
            {
                let mut expected = Vec::new();
                for candidate in &candidates {
                    candidate.expected(&mut expected);
                }
                issues.push(mismatch(path, &expected.join(" | "), value));
                return;
            }
            for own in collected {
                issues.extend(own);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Schema, check, format_value, optional, required};
    use crate::kernel::value::Value;

    #[test]
    fn formats_a_rejected_value_as_effect_does() {
        assert_eq!(format_value(&Value::Number(1e21)), "1e+21");
        assert_eq!(format_value(&Value::Number(f64::NAN)), "NaN");
        assert_eq!(format_value(&Value::String("x".to_owned())), "\"x\"");
    }

    #[test]
    fn reports_excess_keys_first_then_fields_in_order() {
        let schema = Schema::Struct(vec![
            required("resolve", Schema::Struct(vec![])),
            optional("baseline", Schema::String),
            required("tree", Schema::Record(Box::new(Schema::Unknown))),
        ]);
        let value = Value::from_serde(&serde_json::json!({
            "resolve": 5, "tree": 5, "bogus": 1, "baseline": 1
        }));
        let mut issues = Vec::new();
        check(&schema, &value, &[], &mut issues);
        let shown: Vec<String> = issues
            .iter()
            .map(|one| format!("{:?}: {}", one.path, one.message))
            .collect();
        assert_eq!(
            shown,
            [
                "[Key(\"bogus\")]: Unexpected key with value 1",
                "[Key(\"resolve\")]: Expected object, got 5",
                "[Key(\"baseline\")]: Expected string, got 1",
                "[Key(\"tree\")]: Expected object, got 5",
            ]
        );
    }

    #[test]
    fn names_every_member_of_a_union_nested_in_a_union() {
        use super::Schema;
        let globs = Schema::Union(vec![
            Schema::String,
            Schema::Array(Box::new(Schema::String)),
        ]);
        let scope = Schema::Union(vec![
            globs,
            Schema::Struct(vec![required("path", Schema::String)]),
        ]);
        let mut issues = Vec::new();
        check(&scope, &Value::Number(5.0), &[], &mut issues);
        let messages: Vec<&str> = issues.iter().map(|one| one.message.as_str()).collect();
        assert_eq!(messages, vec!["Expected string | array | object, got 5"]);
    }

    #[test]
    fn refines_and_leaves_out_members_whose_literal_the_value_does_not_carry() {
        use super::{Refinement, Schema};
        let measure = Schema::Union(vec![
            Schema::Struct(vec![required("lines", Schema::True)]),
            Schema::Struct(vec![required("command", Schema::String)]),
        ]);
        let ids = Schema::KeyedRecord(
            Box::new(Schema::Refine(
                Box::new(Schema::String),
                Refinement::Pattern("^[a-z]+$"),
            )),
            Box::new(Schema::Refine(
                Box::new(Schema::Finite),
                Refinement::GreaterThanOrEqualTo(0.0),
            )),
        );
        let schema = Schema::Struct(vec![
            required("measure", measure),
            required("ids", ids),
            required(
                "sources",
                Schema::Refine(
                    Box::new(Schema::Array(Box::new(Schema::String))),
                    Refinement::MinLength(1),
                ),
            ),
        ]);
        let value = Value::from_serde(&serde_json::json!({
            "measure": { "lines": false }, "ids": { "Bad": 1, "ok": -1 }, "sources": []
        }));
        let mut issues = Vec::new();
        check(&schema, &value, &[], &mut issues);
        let shown: Vec<String> = issues.iter().map(|one| one.message.clone()).collect();
        assert_eq!(
            shown,
            [
                "Unexpected key with value false",
                "Missing key",
                "Unexpected key with value 1",
                "Expected a value greater than or equal to 0, got -1",
                "Expected a value with a length of at least 1, got []",
            ]
        );
    }
}
