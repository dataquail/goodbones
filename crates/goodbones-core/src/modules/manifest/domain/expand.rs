//! Reuse inside a manifest, in the manifest's own schema rather than the format's. A top-level
//! `defs` map names fragments; `{ use: "<name>" }` anywhere in the rest of the document is
//! replaced by a deep copy of the fragment, and keys written beside `use` override it shallowly.
//! This runs on the raw value before decoding, so the schema never learns a reference existed.

use std::collections::BTreeSet;

use crate::kernel::manifest_path::{ManifestPath, Segment};
use crate::kernel::value::{Object, Value, json_quote};

/// Where expansion failed, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandIssue {
    pub path: ManifestPath,
    pub detail: String,
}

/// One `use` that was expanded: `at` is where the fragment landed, `reference` where the `use`
/// was written, and `overrides` the keys written beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Substitution {
    pub at: ManifestPath,
    pub reference: ManifestPath,
    pub name: String,
    pub overrides: BTreeSet<String>,
}

/// The document with every `use` replaced, and the record of each.
#[derive(Debug, Clone, PartialEq)]
pub struct ExpandedManifest {
    pub value: Value,
    pub substitutions: Vec<Substitution>,
}

/// One reference a path passed through, outermost first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Via {
    pub at: ManifestPath,
    pub name: String,
}

/// Where a path in the expanded document was written in the original one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub path: ManifestPath,
    pub via: Vec<Via>,
}

fn is_reference(value: &Value) -> Option<(&str, &Object)> {
    match value {
        Value::Object(object) => match object.get("use") {
            Some(Value::String(name)) => Some((name.as_str(), object)),
            Some(
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::Array(_)
                | Value::Object(_),
            )
            | None => None,
        },
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
            None
        }
    }
}

fn with(path: &[Segment], segment: Segment) -> ManifestPath {
    let mut out = path.to_vec();
    out.push(segment);
    out
}

struct Walk<'d> {
    fragments: &'d Object,
    substitutions: Vec<Substitution>,
}

impl Walk<'_> {
    fn walk(
        &mut self,
        value: &Value,
        at: &[Segment],
        origin: &[Segment],
        stack: &[String],
    ) -> Result<Value, ExpandIssue> {
        if let Some((name, reference)) = is_reference(value) {
            let overrides: Vec<(&String, &Value)> =
                reference.iter().filter(|(key, _)| *key != "use").collect();
            let Some(fragment) = self.fragments.get(name) else {
                let defined: Vec<&str> = self.fragments.keys().map(String::as_str).collect();
                return Err(ExpandIssue {
                    path: origin.to_vec(),
                    detail: format!(
                        "`use: {}` names no entry in `defs`{}",
                        json_quote(name),
                        if defined.is_empty() {
                            " — the manifest defines none.".to_owned()
                        } else {
                            format!(" (defined: {}).", defined.join(", "))
                        }
                    ),
                });
            };
            if stack.iter().any(|one| one == name) {
                let mut chain: Vec<&str> = stack.iter().map(String::as_str).collect();
                chain.push(name);
                return Err(ExpandIssue {
                    path: origin.to_vec(),
                    detail: format!("`defs` contains a cycle: {}.", chain.join(" → ")),
                });
            }
            self.substitutions.push(Substitution {
                at: at.to_vec(),
                reference: origin.to_vec(),
                name: name.to_owned(),
                overrides: overrides.iter().map(|(key, _)| (*key).clone()).collect(),
            });
            let mut inner = stack.to_vec();
            inner.push(name.to_owned());
            let fragment_path = [Segment::from("defs"), Segment::from(name)];
            let expanded = self.walk(fragment, at, &fragment_path, &inner)?;
            if overrides.is_empty() {
                return Ok(expanded);
            }
            let Value::Object(mut merged) = expanded else {
                let keys: Vec<&str> = overrides.iter().map(|(key, _)| key.as_str()).collect();
                return Err(ExpandIssue {
                    path: origin.to_vec(),
                    detail: format!(
                        "`use: {}` is written with overrides ({}), but `defs.{name}` is not an object, so there is nothing to override.",
                        json_quote(name),
                        keys.join(", ")
                    ),
                });
            };
            for (key, override_value) in overrides {
                let key_segment = Segment::from(key.as_str());
                let expanded = self.walk(
                    override_value,
                    &with(at, key_segment.clone()),
                    &with(origin, key_segment),
                    stack,
                )?;
                merged.insert(key.clone(), expanded);
            }
            return Ok(Value::Object(merged));
        }
        match value {
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (index, item) in items.iter().enumerate() {
                    out.push(self.walk(
                        item,
                        &with(at, Segment::Index(index)),
                        &with(origin, Segment::Index(index)),
                        stack,
                    )?);
                }
                Ok(Value::Array(out))
            }
            Value::Object(object) => {
                let mut out = Object::new();
                for (key, item) in object.iter() {
                    let segment = Segment::from(key.as_str());
                    let expanded = self.walk(
                        item,
                        &with(at, segment.clone()),
                        &with(origin, segment),
                        stack,
                    )?;
                    out.insert(key.clone(), expanded);
                }
                Ok(Value::Object(out))
            }
            other @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => {
                Ok(other.clone())
            }
        }
    }
}

/// Expands every `use`; drops `defs` and `$schema`.
pub fn expand_manifest(input: &Value) -> Result<ExpandedManifest, ExpandIssue> {
    let Value::Object(object) = input else {
        return Ok(ExpandedManifest {
            value: input.clone(),
            substitutions: Vec::new(),
        });
    };
    let mut rest = object.clone();
    rest.remove("$schema");
    let fragments = match rest.remove("defs") {
        None => Object::new(),
        Some(Value::Object(defs)) => defs,
        Some(_) => {
            return Err(ExpandIssue {
                path: vec![Segment::from("defs")],
                detail: "`defs` must be a map of named fragments.".to_owned(),
            });
        }
    };
    let mut walk = Walk {
        fragments: &fragments,
        substitutions: Vec::new(),
    };
    let value = walk.walk(&Value::Object(rest), &[], &[], &[])?;
    Ok(ExpandedManifest {
        value,
        substitutions: walk.substitutions,
    })
}

fn is_prefix(prefix: &[Segment], path: &[Segment]) -> bool {
    prefix.len() <= path.len() && prefix.iter().zip(path).all(|(a, b)| a == b)
}

/// Maps a path in the expanded document back to where it was written.
pub fn origin_of(substitutions: &[Substitution], path: &[Segment]) -> Origin {
    let mut crossed: Vec<&Substitution> = substitutions
        .iter()
        .filter(|one| is_prefix(&one.at, path))
        .collect();
    crossed.sort_by_key(|one| one.at.len());
    let Some((innermost, outer)) = crossed.split_last() else {
        return Origin {
            path: path.to_vec(),
            via: Vec::new(),
        };
    };
    let mut via: Vec<Via> = outer
        .iter()
        .map(|one| Via {
            at: one.reference.clone(),
            name: one.name.clone(),
        })
        .collect();
    let rest: Vec<Segment> = path.iter().skip(innermost.at.len()).cloned().collect();
    if let Some(Segment::Key(first)) = rest.first()
        && innermost.overrides.contains(first)
    {
        let mut written = innermost.reference.clone();
        written.extend(rest);
        return Origin { path: written, via };
    }
    let mut written = vec![
        Segment::from("defs"),
        Segment::from(innermost.name.as_str()),
    ];
    written.extend(rest);
    via.push(Via {
        at: innermost.reference.clone(),
        name: innermost.name.clone(),
    });
    Origin { path: written, via }
}

/// The fragment a path in the expanded document was written in, when it was.
pub fn fragment_of(substitutions: &[Substitution], path: &[Segment]) -> Option<String> {
    origin_of(substitutions, path)
        .via
        .last()
        .map(|one| one.name.clone())
}

#[cfg(test)]
mod tests {
    use super::expand_manifest;
    use crate::kernel::value::{Object, Value};

    #[test]
    fn defs_and_the_schema_key_are_not_the_decoders_to_see() {
        let of = |keys: &[&str]| {
            let mut out = Object::new();
            for key in keys {
                out.insert(*key, Value::Object(Object::new()));
            }
            Value::Object(out)
        };
        let expanded = expand_manifest(&of(&["$schema", "defs", "tree"])).unwrap();
        assert_eq!(expanded.value, of(&["tree"]));
    }
}
