//! What the client may set in `initializationOptions`, read one by one: a mistake in one is said,
//! and takes nothing from the others. `commands` is the one that must not be lost, since it keeps
//! a repository that is not trusted from running anything: whatever is not plainly a yes is a no,
//! and so is a key nobody reads, which may be how somebody wrote it.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub roots: Option<Vec<String>>,
    pub config: Option<String>,
    /// Whether the commands a campaign names may be run.
    pub commands: bool,
    /// What could not be read, to be said to the user.
    pub mistakes: Vec<String>,
}

const KEYS: [&str; 3] = ["roots", "config", "commands"];

fn strings(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|one| one.as_str().map(ToOwned::to_owned))
        .collect()
}

impl Options {
    pub(crate) fn of(value: Option<&Value>) -> Self {
        let mut out = Self {
            roots: None,
            config: None,
            commands: true,
            mistakes: Vec::new(),
        };
        let fields = match value {
            None | Some(Value::Null) => return out,
            Some(Value::Object(fields)) => fields,
            Some(_) => {
                out.commands = false;
                out.mistakes.push(
                    "initializationOptions is not an object, so none of it is read, and no command a campaign names is run."
                        .to_owned(),
                );
                return out;
            }
        };
        for key in fields.keys() {
            if !KEYS.contains(&key.as_str()) {
                out.commands = false;
                let key = Value::from(key.as_str());
                out.mistakes.push(format!(
                    "{key} is not an option, so no command a campaign names is run. The options are `roots`, `config` and `commands`, at the top of initializationOptions."
                ));
            }
        }
        // An editor with nothing to say may say so with a null, except of `commands`.
        if let Some(value) = fields.get("roots").filter(|one| !one.is_null()) {
            out.roots = strings(value);
            if out.roots.is_none() {
                out.mistakes
                    .push("`roots` must be a list of strings; the default is used.".to_owned());
            }
        }
        if let Some(value) = fields.get("config").filter(|one| !one.is_null()) {
            out.config = value.as_str().map(ToOwned::to_owned);
            if out.config.is_none() {
                out.mistakes
                    .push("`config` must be a string; it is not used.".to_owned());
            }
        }
        if let Some(value) = fields.get("commands") {
            out.commands &= value.as_bool().unwrap_or(false);
            if !value.is_boolean() {
                out.mistakes.push(
                    "`commands` must be true or false; no command a campaign names is run."
                        .to_owned(),
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Options;

    #[test]
    fn each_option_is_read_whatever_is_wrong_with_the_others() {
        let options = Options::of(Some(
            &json!({ "roots": "src", "config": 7, "commands": false }),
        ));
        assert!(!options.commands);
        assert_eq!(options.mistakes.len(), 2);
        let options = Options::of(Some(&json!({ "roots": ["src"], "config": "a.yaml" })));
        assert_eq!(options.roots, Some(vec!["src".to_owned()]));
        assert_eq!(options.config.as_deref(), Some("a.yaml"));
        assert!(options.commands && options.mistakes.is_empty());
        assert!(
            !Options::of(Some(&json!({ "roots": ["a", 1], "commands": true })))
                .mistakes
                .is_empty()
        );
    }

    #[test]
    fn a_key_nobody_reads_runs_no_command_and_is_named() {
        for (value, key) in [
            (json!({ "command": false }), "\"command\""),
            (json!({ "Commands": false }), "\"Commands\""),
            (
                json!({ "goodbones": { "commands": false } }),
                "\"goodbones\"",
            ),
            (
                json!({ "initializationOptions": { "commands": false } }),
                "\"initializationOptions\"",
            ),
            (json!({ "root": ["src"], "commands": true }), "\"root\""),
        ] {
            let options = Options::of(Some(&value));
            assert!(!options.commands, "{value}");
            assert_eq!(options.mistakes.len(), 1, "{value}");
            assert!(options.mistakes[0].contains(key), "{:?}", options.mistakes);
        }
    }

    #[test]
    fn commands_that_are_not_plainly_allowed_are_not_run() {
        for value in [json!("false"), json!(0), json!(null), json!([])] {
            let options = Options::of(Some(&json!({ "commands": value })));
            assert!(!options.commands, "{value}");
            assert_eq!(options.mistakes.len(), 1, "{value}");
        }
        let options = Options::of(Some(&json!("commands: false")));
        assert!(!options.commands);
        assert_eq!(options.mistakes.len(), 1);
        for value in [None, Some(&json!(null)), Some(&json!({}))] {
            assert!(Options::of(value).commands);
        }
    }
}
