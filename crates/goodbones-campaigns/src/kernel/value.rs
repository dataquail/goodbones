//! Building and reading the manifest's values, as the lowering does with JavaScript objects.

use goodbones_core::kernel::value::{Object, Value};

/// An object of these entries, in this order (an absent one, `None`, is left out, as a spread
/// of `{}` leaves it).
pub fn object(entries: Vec<(&str, Option<Value>)>) -> Value {
    let mut out = Object::new();
    for (key, value) in entries {
        if let Some(value) = value {
            out.insert(key, value);
        }
    }
    Value::Object(out)
}

pub fn string(text: &str) -> Value {
    Value::String(text.to_owned())
}

pub fn strings(items: &[String]) -> Value {
    Value::Array(items.iter().map(|one| string(one)).collect())
}

/// The field of an object, if the value is one and has it.
pub fn field<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    value.as_object().and_then(|object| object.get(key))
}

/// Whether the object carries the key (`key in value`).
pub fn has(value: &Value, key: &str) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.contains_key(key))
}

pub fn text_of<'v>(value: &'v Value, key: &str) -> Option<&'v str> {
    field(value, key).and_then(Value::as_str)
}

pub fn number_of(value: &Value, key: &str) -> Option<f64> {
    match field(value, key) {
        Some(Value::Number(number)) => Some(*number),
        Some(
            Value::Null | Value::Bool(_) | Value::String(_) | Value::Array(_) | Value::Object(_),
        )
        | None => None,
    }
}

pub fn bool_of(value: &Value, key: &str) -> Option<bool> {
    match field(value, key) {
        Some(Value::Bool(one)) => Some(*one),
        Some(
            Value::Null | Value::Number(_) | Value::String(_) | Value::Array(_) | Value::Object(_),
        )
        | None => None,
    }
}

/// `globsOf`: one glob or a list, as a list.
pub fn globs_of(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(one)) => vec![one.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|one| one.as_str().map(ToOwned::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// A list of strings, or `None` when absent.
pub fn string_list(value: &Value, key: &str) -> Option<Vec<String>> {
    field(value, key).map(|one| globs_of(Some(one)))
}
