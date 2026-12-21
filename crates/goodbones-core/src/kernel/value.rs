//! A manifest as the readers hand it over, before decoding: JSON's values, with the property
//! order of a JavaScript object. An object's keys iterate as `Object.entries` gives them —
//! integer-like keys first, ascending, then the rest in insertion order — because every walk of
//! the manifest the TypeScript engine does (the tree, `children`, `defs`) visits them so, and the
//! lowered rules are emitted in that order.

use std::fmt::Write as _;

/// One value of a manifest.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Object),
}

/// A JavaScript object's own enumerable properties, in their iteration order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Object {
    entries: Vec<(String, Value)>,
}

/// Whether a key is an array index, which a JavaScript object iterates first, ascending.
fn index_of(key: &str) -> Option<u32> {
    if key == "0" {
        return Some(0);
    }
    let mut chars = key.chars();
    let first = chars.next()?;
    if !('1'..='9').contains(&first) || !key.chars().all(|one| one.is_ascii_digit()) {
        return None;
    }
    key.parse::<u64>()
        .ok()
        .filter(|value| *value < u64::from(u32::MAX))
        .and_then(|value| u32::try_from(value).ok())
}

impl Object {
    pub fn new() -> Self {
        Self::default()
    }

    /// `object[key] = value`: an existing key keeps its place.
    pub fn insert(&mut self, key: impl Into<String>, value: Value) {
        let key = key.into();
        if let Some(slot) = self.entries.iter_mut().find(|(one, _)| *one == key) {
            slot.1 = value;
            return;
        }
        match index_of(&key) {
            Some(index) => {
                let at = self
                    .entries
                    .iter()
                    .position(|(one, _)| index_of(one).is_none_or(|other| other > index))
                    .unwrap_or(self.entries.len());
                self.entries.insert(at, (key, value));
            }
            None => self.entries.push((key, value)),
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries
            .iter()
            .find(|(one, _)| one == key)
            .map(|(_, value)| value)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.iter().any(|(one, _)| one == key)
    }

    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let at = self.entries.iter().position(|(one, _)| one == key)?;
        Some(self.entries.remove(at).1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.entries.iter().map(|(key, value)| (key, value))
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.entries.iter().map(|(key, _)| key)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl FromIterator<(String, Value)> for Object {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(iter: I) -> Self {
        let mut object = Object::new();
        for (key, value) in iter {
            object.insert(key, value);
        }
        object
    }
}

impl IntoIterator for Object {
    type Item = (String, Value);
    type IntoIter = std::vec::IntoIter<(String, Value)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl Value {
    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(object) => Some(object),
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Array(items) => Some(items),
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Object(_) => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(text) => Some(text),
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::Array(_)
            | Value::Object(_) => None,
        }
    }

    /// `JSON.stringify(value)`, compact.
    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    fn write_json(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Value::Number(value) => {
                if value.is_finite() {
                    out.push_str(&js_number(*value));
                } else {
                    out.push_str("null");
                }
            }
            Value::String(text) => out.push_str(&json_quote(text)),
            Value::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write_json(out);
                }
                out.push(']');
            }
            Value::Object(object) => {
                out.push('{');
                for (index, (key, item)) in object.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&json_quote(key));
                    out.push(':');
                    item.write_json(out);
                }
                out.push('}');
            }
        }
    }

    /// As a `serde_json` value, for comparing with what the TypeScript engine printed. An
    /// integral number becomes an integer, as `JSON.parse` of the TypeScript output reads one.
    pub fn to_serde(&self) -> serde_json::Value {
        match self {
            Value::Null => serde_json::Value::Null,
            Value::Bool(value) => serde_json::Value::Bool(*value),
            Value::Number(value) => number_to_serde(*value),
            Value::String(text) => serde_json::Value::String(text.clone()),
            Value::Array(items) => {
                serde_json::Value::Array(items.iter().map(Value::to_serde).collect())
            }
            Value::Object(object) => serde_json::Value::Object(
                object
                    .iter()
                    .map(|(key, item)| (key.clone(), item.to_serde()))
                    .collect(),
            ),
        }
    }

    /// From a `serde_json` value, keys in JavaScript's order.
    pub fn from_serde(value: &serde_json::Value) -> Value {
        match value {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::Bool(one) => Value::Bool(*one),
            serde_json::Value::Number(number) => Value::Number(number.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(text) => Value::String(text.clone()),
            serde_json::Value::Array(items) => {
                Value::Array(items.iter().map(Value::from_serde).collect())
            }
            serde_json::Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), Value::from_serde(item)))
                    .collect(),
            ),
        }
    }
}

/// A number as `JSON.parse` would read the text JavaScript writes for it.
pub fn number_to_serde(value: f64) -> serde_json::Value {
    if !value.is_finite() {
        return serde_json::Value::Null;
    }
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "exact: the value is whole and its magnitude below 2^53, checked just above"
        )]
        let integer = value as i64;
        return serde_json::Value::from(integer);
    }
    serde_json::Number::from_f64(value)
        .map(serde_json::Value::Number)
        .unwrap_or(serde_json::Value::Null)
}

/// `JSON.stringify` of a string.
pub fn json_quote(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

/// The shortest digits that read back as `value`, and the position of the decimal point relative
/// to them (ECMA-262 Number::toString's `s` and `n`). They are `serde_json`'s: of two equally near
/// it takes the even one, as V8 does, where the standard library's formatter takes the upper.
fn shortest_digits(value: f64) -> (String, i64) {
    let text = serde_json::Number::from_f64(value).map_or_else(String::new, |one| one.to_string());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let all = format!("{whole}{fraction}");
    let digits = all.trim_start_matches('0');
    let place = |length: usize| i64::try_from(length).unwrap_or(0);
    let n = exponent.parse().unwrap_or(0) + place(whole.len()) - place(all.len() - digits.len());
    (digits.trim_end_matches('0').to_owned(), n)
}

/// `String(number)`: JavaScript's Number::toString, shortest round-trip digits.
pub fn js_number(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    let negative = value < 0.0;
    let (digits, n) = shortest_digits(value.abs());
    let k = i64::try_from(digits.len()).unwrap_or(0);
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        let split = usize::try_from(n).unwrap_or(0);
        let (whole, fraction) = digits.split_at(split.min(digits.len()));
        out.push_str(whole);
        out.push('.');
        out.push_str(fraction);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let mut chars = digits.chars();
        if let Some(first) = chars.next() {
            out.push(first);
        }
        let rest: String = chars.collect();
        if !rest.is_empty() {
            out.push('.');
            out.push_str(&rest);
        }
        let shown = n - 1;
        let _ = write!(out, "e{}{}", if shown < 0 { '-' } else { '+' }, shown.abs());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Object, Value, js_number};

    #[test]
    fn keys_iterate_as_a_javascript_object_does() {
        let mut object = Object::new();
        for key in ["b", "10", "a", "2", "01", "0"] {
            object.insert(key, Value::Null);
        }
        object.insert("b", Value::Bool(true));
        let keys: Vec<&str> = object.keys().map(String::as_str).collect();
        assert_eq!(keys, ["0", "2", "10", "b", "a", "01"]);
        assert_eq!(object.get("b"), Some(&Value::Bool(true)));
    }

    #[test]
    fn numbers_print_as_javascript_prints_them() {
        for (value, shown) in [
            (1.0, "1"),
            (-0.0, "0"),
            (5.5, "5.5"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (123_456_789_012_345_680_000.0, "123456789012345680000"),
            (0.000_001, "0.000001"),
            (1e-7, "1e-7"),
            (-0.5, "-0.5"),
            (1.5e300, "1.5e+300"),
            // Halfway between two shortest forms, the even digit.
            (9_326_906_569_651.0 + 0.3125, "9326906569651.312"),
            (677_459_252_575_653.0 + 0.25, "677459252575653.2"),
            (677_459_252_575_653.0 + 0.75, "677459252575653.8"),
            (f64::NAN, "NaN"),
            (f64::INFINITY, "Infinity"),
        ] {
            assert_eq!(js_number(value), shown);
        }
    }

    #[test]
    fn stringifies_as_json_does() {
        let value = Value::Array(vec![
            Value::Number(1.0),
            Value::String("a\"".to_owned()),
            Value::Null,
            Value::Object([("a".to_owned(), Value::Bool(true))].into_iter().collect()),
        ]);
        assert_eq!(value.to_json_string(), r#"[1,"a\"",null,{"a":true}]"#);
    }
}
