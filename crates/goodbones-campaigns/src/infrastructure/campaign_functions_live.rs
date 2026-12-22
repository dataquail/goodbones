//! The functions the manifest's `fn` terms name (`infrastructure/campaign-functions.ts`), run in
//! the embedded JavaScript engine. A host loads them once it has read the manifest and before
//! the manifest is decoded, as the TypeScript one does: the whole value is walked, so a term in
//! a `defs` fragment nothing uses is loaded too.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use goodbones_core::kernel::errors::{ConfigInvalid, LoadError};
use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::{Value, json_quote};
use goodbones_js::{Answer, CallInput, Exported, FunctionId, JsEngine, JsError};

use crate::ports::{
    CampaignFunctions, FunctionAnswer, FunctionFailed, FunctionInput, FunctionSubject,
};

pub struct CampaignFunctionsLive {
    engine: Rc<JsEngine>,
    loaded: RefCell<HashMap<String, FunctionId>>,
}

/// `/^(.+)#([A-Za-z_$][\w$]*)$/`: a module and its export.
fn reference_of(reference: &str) -> Option<(&str, &str)> {
    let (module, export) = reference.rsplit_once('#')?;
    let starts = export.starts_with(|one: char| one.is_ascii_alphabetic() || "_$".contains(one));
    let reads = export
        .chars()
        .all(|one| one.is_ascii_alphanumeric() || "_$".contains(one));
    let is_line = !module.contains(['\n', '\r', '\u{2028}', '\u{2029}']);
    (starts && reads && is_line && !module.is_empty()).then_some((module, export))
}

/// What each `fn` term of a manifest names, in the order written: a term is an object whose one
/// key is `fn`.
pub fn functions_named_in(manifest: &Value) -> Vec<&str> {
    match manifest {
        Value::Array(items) => items.iter().flat_map(functions_named_in).collect(),
        Value::Object(object) => match object.get("fn").filter(|_| object.len() == 1) {
            Some(Value::String(reference)) => vec![reference],
            Some(_) => Vec::new(),
            None => object
                .iter()
                .flat_map(|(_, one)| functions_named_in(one))
                .collect(),
        },
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => Vec::new(),
    }
}

impl CampaignFunctionsLive {
    pub fn new(engine: Rc<JsEngine>) -> Self {
        Self {
            engine,
            loaded: RefCell::default(),
        }
    }

    /// Loads every function the manifest names, modules resolved relative to it. `files` are all
    /// those it was read from.
    pub fn load(
        &self,
        config_path: &str,
        files: &[String],
        manifest: &Value,
    ) -> Result<(), LoadError> {
        self.load_named(config_path, files, functions_named_in(manifest))
    }

    /// The same, of functions read off the manifest already.
    pub fn load_named<'r>(
        &self,
        config_path: &str,
        files: &[String],
        references: impl IntoIterator<Item = &'r str>,
    ) -> Result<(), LoadError> {
        // A module that ran out of time may run again once the manifest changes, a file it
        // includes as much as its own.
        for file in files {
            self.engine.watch(file);
        }
        references
            .into_iter()
            .try_for_each(|reference| self.import(config_path, reference))
            .map_err(|detail| {
                LoadError::Config(ConfigInvalid {
                    config_path: config_path.to_owned(),
                    detail,
                })
            })
    }

    /// The functions loaded so far, by the name their terms give them.
    pub fn names(&self) -> Vec<String> {
        self.loaded.borrow().keys().cloned().collect()
    }

    /// The functions whose module is in quarantine: each one's name, its module, and why.
    pub fn held(&self) -> Vec<(String, String, String)> {
        let loaded = self.loaded.borrow();
        loaded
            .iter()
            .filter_map(|(name, id)| {
                let (entry, error) = self.engine.held(*id)?;
                Some((name.clone(), entry, error.to_string()))
            })
            .collect()
    }

    /// [`CampaignFunctions::call`], of a module in quarantine since a call too.
    pub fn probe(
        &self,
        name: &str,
        input: &FunctionInput<'_>,
    ) -> Option<Result<FunctionAnswer, FunctionFailed>> {
        self.put(name, input, JsEngine::probe)
    }

    fn put(
        &self,
        name: &str,
        input: &FunctionInput<'_>,
        ask: impl Fn(&JsEngine, FunctionId, &str, &CallInput<'_>) -> Result<Answer, JsError>,
    ) -> Option<Result<FunctionAnswer, FunctionFailed>> {
        let id = self.loaded.borrow().get(name).copied()?;
        let asked = CallInput {
            file: input.file,
            text: input.text,
            facts: input.facts,
            syntax: input.syntax,
        };
        Some(match ask(&self.engine, id, name, &asked) {
            Ok(Answer::Boolean(verdict)) => Ok(FunctionAnswer::Verdict(verdict)),
            Ok(Answer::Number(number)) => Ok(FunctionAnswer::Number(number)),
            Ok(Answer::Subjects(found)) => Ok(FunctionAnswer::Subjects(
                found
                    .into_iter()
                    .map(|one| FunctionSubject {
                        subject: one.subject,
                        range: one.range,
                    })
                    .collect(),
            )),
            Ok(Answer::Other(described)) => Ok(FunctionAnswer::Other(described)),
            Err(error) => Err(FunctionFailed(error.to_string())),
        })
    }

    fn import(&self, config_path: &str, reference: &str) -> Result<(), String> {
        if self.holds(reference) {
            return Ok(());
        }
        let quoted = json_quote(reference);
        // Written inline in a module manifest, whose reader named it.
        let id = if let Some(id) = self.engine.inline_function(reference) {
            id
        } else {
            let (module, export) = reference_of(reference).ok_or_else(|| {
                format!(
                    "the `fn` term {quoted} is not `module#export`: name the module (relative to the manifest) and the export, joined by `#`."
                )
            })?;
            let at = paths::resolve(&paths::dirname(config_path), module);
            let found = self
                .engine
                .import(&at)
                .and_then(|module| self.engine.function(module, export))
                .map_err(|error| {
                    format!("the `fn` term {quoted} names a module that does not load: {error}")
                })?;
            let kind = match found {
                Exported::Function(id) => Ok(id),
                Exported::Absent => Err("absent".to_owned()),
                Exported::NotAFunction(kind) => Err(kind),
            };
            kind.map_err(|kind| {
                format!("the `fn` term {quoted} names an export that is not a function ({kind}).")
            })?
        };
        self.loaded.borrow_mut().insert(reference.to_owned(), id);
        Ok(())
    }
}

impl CampaignFunctions for CampaignFunctionsLive {
    fn holds(&self, name: &str) -> bool {
        self.loaded.borrow().contains_key(name)
    }

    fn call(
        &self,
        name: &str,
        input: &FunctionInput<'_>,
    ) -> Option<Result<FunctionAnswer, FunctionFailed>> {
        self.put(name, input, JsEngine::call)
    }
}

#[cfg(test)]
mod tests {
    use super::reference_of;

    #[test]
    fn a_reference_is_a_module_and_an_export() {
        for (written, read) in [
            ("./m.mjs#f", Some(("./m.mjs", "f"))),
            ("a#b/m.mjs#$f_1", Some(("a#b/m.mjs", "$f_1"))),
            ("./m.mjs", None),
            ("#f", None),
            ("./m.mjs#", None),
            ("./m.mjs#1f", None),
            ("./m.mjs#f-g", None),
            ("a\nb#f", None),
        ] {
            assert_eq!(reference_of(written), read, "{written:?}");
        }
    }
}
