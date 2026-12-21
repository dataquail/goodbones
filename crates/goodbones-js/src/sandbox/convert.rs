//! A module manifest's value as the plain data a YAML reader would have given.

use goodbones_core::kernel::value::{Object as Plain, Value as Data};
use rquickjs::{Function, Object, Value};

use crate::bounds::{VALUE_BYTES, VALUE_DEPTH};

/// What one place in a value is counted as, beside its text.
const PLACE_BYTES: usize = 64;

/// What is left of a value's allowance.
pub(crate) struct Budget(usize);

impl Budget {
    pub(super) fn new(bytes: usize) -> Self {
        Self(bytes)
    }

    /// Whether one more place holding `text` bytes fits.
    pub(super) fn take(&mut self, text: usize) -> bool {
        match self.0.checked_sub(text.saturating_add(PLACE_BYTES)) {
            Some(left) => {
                self.0 = left;
                true
            }
            None => false,
        }
    }
}

struct Conversion<'c, 'js> {
    kind_of: Function<'js>,
    well_formed: Function<'js>,
    budget: Budget,
    /// Holds a function written in a `fn` term, and answers its name.
    lift: &'c mut dyn FnMut(Function<'js>) -> String,
}

/// The value, or the sentence that says which part of it is not plain data.
pub(crate) fn plain_data<'js>(
    prelude: &Object<'js>,
    value: Value<'js>,
    lift: &mut dyn FnMut(Function<'js>) -> String,
) -> rquickjs::Result<Result<Data, String>> {
    let mut conversion = Conversion {
        kind_of: prelude.get("kindOf")?,
        well_formed: prelude.get("wellFormed")?,
        budget: Budget::new(VALUE_BYTES),
        lift,
    };
    conversion.convert(value, "", 0)
}

fn refusal(path: &str, what: &str) -> String {
    let at = if path.is_empty() {
        "the manifest"
    } else {
        path
    };
    format!("a module manifest is plain data, as YAML would hold it, and {at} is {what}.")
}

fn key_path(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

impl<'js> Conversion<'_, 'js> {
    fn text(&mut self, value: &Value<'js>) -> rquickjs::Result<String> {
        self.well_formed.call((value.clone(),))
    }

    fn convert(
        &mut self,
        value: Value<'js>,
        path: &str,
        depth: usize,
    ) -> rquickjs::Result<Result<Data, String>> {
        if depth > VALUE_DEPTH {
            let at = path.chars().take(60).collect::<String>();
            return Ok(Err(format!(
                "the manifest nests past the {VALUE_DEPTH} levels it may, or holds itself (under {at}…)."
            )));
        }
        let kind: String = self.kind_of.call((value.clone(),))?;
        let text = if kind == "string" {
            self.text(&value)?
        } else {
            String::new()
        };
        if !self.budget.take(text.len()) {
            return Ok(Err(format!(
                "the manifest holds more than the {} MiB it may.",
                VALUE_BYTES / (1024 * 1024)
            )));
        }
        Ok(Ok(match kind.as_str() {
            "null" => Data::Null,
            "boolean" => Data::Bool(value.as_bool().unwrap_or(false)),
            "number" => Data::Number(value.as_number().unwrap_or(f64::NAN)),
            "string" => Data::String(text),
            "array" => {
                // Read as an object: a `Proxy` over an array is an array to everyone but `QuickJS`.
                let items = value.into_object().ok_or(rquickjs::Error::Unknown)?;
                let length: f64 = items.get("length")?;
                let mut out = Vec::new();
                for index in (0u32..).take_while(|index| f64::from(*index) < length) {
                    let item =
                        self.convert(items.get(index)?, &format!("{path}[{index}]"), depth + 1)?;
                    match item {
                        Ok(item) => out.push(item),
                        Err(refused) => return Ok(Err(refused)),
                    }
                }
                Data::Array(out)
            }
            "object" => {
                let object = value.into_object().ok_or(rquickjs::Error::Unknown)?;
                let keys = object
                    .keys::<Value<'js>>()
                    .collect::<rquickjs::Result<Vec<_>>>()?;
                let only = keys.len() == 1;
                let mut out = Plain::new();
                for key in keys {
                    let held: Value<'js> = object.get(key.clone())?;
                    let key = self.text(&key)?;
                    if !self.budget.take(key.len()) {
                        return Ok(Err(format!(
                            "the manifest holds more than the {} MiB it may.",
                            VALUE_BYTES / (1024 * 1024)
                        )));
                    }
                    // `{ fn: (input) => … }`: the one place a function may be written.
                    if only
                        && key == "fn"
                        && let Some(function) = held.as_function()
                    {
                        let name = (self.lift)(function.clone());
                        out.insert(key, Data::String(name));
                        continue;
                    }
                    match self.convert(held, &key_path(path, &key), depth + 1)? {
                        Ok(value) => out.insert(key, value),
                        Err(refused) => return Ok(Err(refused)),
                    }
                }
                Data::Object(out)
            }
            "undefined" => {
                return Ok(Err(refusal(path, "`undefined`: leave the key out instead")));
            }
            "function" => {
                return Ok(Err(refusal(
                    path,
                    "a function, which only a campaign's `{ fn: … }` term may be",
                )));
            }
            other => return Ok(Err(refusal(path, &format!("a {other}")))),
        }))
    }
}
