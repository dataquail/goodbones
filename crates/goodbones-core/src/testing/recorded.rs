//! What a corpus holds of an answer, brought up to date with what the engine says now, and when it
//! may be.

use std::ffi::OsString;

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

/// Whether this run rewrites what is recorded: `variable` is `1`. Unset or empty, it does not. Any
/// other value is an error, and so is `1` where `CI` is set, since a run that rewrites checks
/// nothing. `read` is the environment, which the caller names.
///
/// # Errors
///
/// When the variable's value is not one it takes, or it is set in CI.
pub fn updating(variable: &str, read: impl Fn(&str) -> Option<OsString>) -> Result<bool, String> {
    let set = |name: &str| read(name).filter(|value| !value.is_empty());
    match set(variable) {
        None => Ok(false),
        Some(value) if value != "1" => Err(format!(
            "{variable} is {}: it takes 1, or is unset",
            value.display()
        )),
        Some(_) if set("CI").is_some() => Err(format!(
            "{variable} is set where CI is: what is recorded is rewritten by hand, and its diff read"
        )),
        Some(_) => Ok(true),
    }
}

/// What a run that rewrote `files` fails with: it never also passes, so the next run, without
/// `variable`, is the one that checks.
#[must_use]
pub fn rewrote(variable: &str, files: &[String]) -> String {
    format!(
        "rewrote {}:\n{}\nread the diff, then run again without {variable}",
        files.len(),
        files.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use serde_json::json;

    use super::{brought_up_to_date, updating};

    #[test]
    fn only_a_one_outside_ci_rewrites() {
        let run = |update: Option<&str>, ci: Option<&str>| {
            updating("UPDATE", |name| {
                let value = if name == "CI" { ci } else { update };
                value.map(OsString::from)
            })
        };

        assert_eq!(run(None, None), Ok(false));
        assert_eq!(run(Some(""), Some("true")), Ok(false));
        assert_eq!(run(Some("1"), None), Ok(true));
        assert_eq!(run(Some("1"), Some("")), Ok(true));
        for refused in ["0", "true", "11"] {
            assert!(run(Some(refused), None).unwrap_err().contains(refused));
        }
        assert!(run(Some("1"), Some("true")).unwrap_err().contains("CI"));
    }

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
