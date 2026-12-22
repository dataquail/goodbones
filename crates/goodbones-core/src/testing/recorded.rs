//! What a corpus holds of an answer, brought up to date with what the engine says now.

use serde_json::{Map, Value};

/// `recorded` with each part that differs replaced by `actual`'s, and the rest as it was written,
/// so that a corpus rewritten under `UPDATE_CORPUS=1` shows what changed and nothing else.
#[must_use]
pub fn brought_up_to_date(recorded: &Value, actual: &Value) -> Value {
    match (recorded, actual) {
        (Value::Object(old), Value::Object(new)) => {
            let kept = old.keys().filter(|key| new.contains_key(*key));
            let added = new.keys().filter(|key| !old.contains_key(*key));
            kept.chain(added)
                .filter_map(|key| {
                    let value = new.get(key)?;
                    let part = old
                        .get(key)
                        .map_or_else(|| value.clone(), |was| brought_up_to_date(was, value));
                    Some((key.clone(), part))
                })
                .collect::<Map<_, _>>()
                .into()
        }
        (Value::Array(old), Value::Array(new)) if old.len() == new.len() => old
            .iter()
            .zip(new)
            .map(|(was, value)| brought_up_to_date(was, value))
            .collect(),
        _ => actual.clone(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::brought_up_to_date;

    #[test]
    fn what_did_not_change_keeps_its_place() {
        let recorded = json!({ "b": 1, "gone": 2, "a": { "y": 1, "x": [1, 2] } });
        let actual = json!({ "a": { "x": [1, 3], "y": 1 }, "b": 1, "new": 4 });

        assert_eq!(
            brought_up_to_date(&recorded, &actual).to_string(),
            r#"{"b":1,"a":{"y":1,"x":[1,3]},"new":4}"#
        );
    }
}
