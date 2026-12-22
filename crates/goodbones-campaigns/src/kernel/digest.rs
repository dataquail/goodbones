//! A stable digest of a value (`domain/digest.ts`): FNV-1a over the UTF-16 code units of its
//! canonical JSON, keys sorted, so two values that say the same thing in another order hash
//! alike. It is how a phase's definition is compared with what a plan recorded; nothing security
//! rests on it.

use goodbones_core::kernel::ordering::compare_utf16;
use goodbones_core::kernel::value::{Object, Value};

/// FNV-1a over the text's UTF-16 code units, as eight lowercase hex digits.
pub fn fnv1a(text: &str) -> String {
    hash_of(text.encode_utf16())
}

/// [`fnv1a`] over units already in hand, which may hold a surrogate with no pair.
pub fn fnv1a_units(units: &[u16]) -> String {
    hash_of(units.iter().copied())
}

fn hash_of(units: impl Iterator<Item = u16>) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for unit in units {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{hash:08x}")
}

/// The value with every object's keys sorted by UTF-16 code units, rebuilt as a JavaScript
/// object would hold them (integer-like keys first): `Object.fromEntries` of the sorted keys.
pub fn canonical(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort_by(|left, right| compare_utf16(left, right));
            let mut out = Object::new();
            for key in keys {
                if let Some(item) = object.get(key) {
                    out.insert(key.clone(), canonical(item));
                }
            }
            Value::Object(out)
        }
        other @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => {
            other.clone()
        }
    }
}

/// `digest(value)`.
pub fn digest(value: &Value) -> String {
    fnv1a(&canonical(value).to_json_string())
}

/// `matchKeyOf`: a match's subject, its anchor and a hash of its text, so it survives the
/// declaration around it being edited and changes only when the match does.
pub fn match_key_of(anchor: Option<&str>, text: &str) -> String {
    format!("{}#{}", anchor.unwrap_or(""), fnv1a(text))
}

#[cfg(test)]
mod tests {
    use super::{digest, fnv1a};
    use goodbones_core::kernel::value::Value;

    #[test]
    fn hashes_as_the_typescript_digest_does() {
        // `digest({ b: 1, a: [true, "x"] })` and `contentHash("")` in the oracle.
        assert_eq!(fnv1a(""), "811c9dc5");
        let value = Value::from_serde(&serde_json::json!({ "b": 1, "a": [true, "x"] }));
        assert_eq!(digest(&value), "c25d016b");
    }
}
