//! A manifest split across files. `{ include: "<path>" }` standing anywhere — a node under
//! `tree`, a whole section, one entry of a list — is replaced by the value of the file it names,
//! read by the same parser and resolved relative to the file that wrote the reference. This runs
//! on the raw value before anything else looks at it. An included file is YAML or JSON only; a
//! file's top-level `defs` joins the manifest's under one namespace, and its `$schema` is dropped.
//! A list item naming a file that holds a list is spliced in.

use std::rc::Rc;

use crate::kernel::errors::{ConfigInvalid, LoadError};
use crate::kernel::manifest_path::{ManifestLocator, ManifestPath, Segment, render_manifest_path};
use crate::kernel::paths;
use crate::kernel::value::{Object, Value, json_quote};

/// One file, as the reader parsed it.
pub struct SourceDocument {
    pub value: Value,
    pub locate: Option<ManifestLocator>,
}

/// How the expansion reads the files an `include` names.
pub trait IncludeReader {
    fn exists(&self, file: &str) -> bool;
    /// Fails with `ConfigInvalid` naming the file when it does not parse.
    fn read(&self, file: &str) -> Result<SourceDocument, LoadError>;
}

/// The manifest with every `include` replaced.
pub struct IncludedManifest {
    pub value: Value,
    /// Answers for every file: a position inside an included file carries that file's path,
    /// relative to the root manifest's directory.
    pub locate: Option<ManifestLocator>,
    /// Every file that took part, root first.
    pub files: Vec<String>,
}

const INCLUDABLE: [&str; 3] = [".yaml", ".yml", ".json"];

/// Everything under `at` was written in the file whose locator this is, starting at `origin`.
#[derive(Clone)]
struct Mount {
    at: ManifestPath,
    origin: ManifestPath,
    label: Option<String>,
    locate: Option<ManifestLocator>,
}

#[derive(Clone)]
struct Source {
    file: String,
    label: Option<String>,
    locate: Option<ManifestLocator>,
    stack: Vec<String>,
}

struct Opened {
    value: Value,
    source: Source,
}

fn is_include(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|one| one.contains_key("include"))
}

fn is_prefix(prefix: &[Segment], whole: &[Segment]) -> bool {
    prefix.len() <= whole.len() && prefix.iter().zip(whole).all(|(a, b)| a == b)
}

fn make_locator(mounts: Vec<Mount>) -> Option<ManifestLocator> {
    if !mounts.iter().any(|mount| mount.locate.is_some()) {
        return None;
    }
    Some(Rc::new(move |path: &[Segment]| {
        // The innermost mount: the longest `at`, and the last pushed among equals, as a stable
        // sort and `.at(-1)` pick it.
        let mut innermost: Option<&Mount> = None;
        for mount in mounts.iter().filter(|mount| is_prefix(&mount.at, path)) {
            if innermost.is_none_or(|best| mount.at.len() >= best.at.len()) {
                innermost = Some(mount);
            }
        }
        let innermost = innermost?;
        let mut asked = innermost.origin.clone();
        asked.extend(path.iter().skip(innermost.at.len()).cloned());
        let mut found = innermost.locate.as_ref()?(&asked)?;
        if let Some(label) = &innermost.label {
            found.file = Some(label.clone());
        }
        Some(found)
    }))
}

struct Expansion<'r> {
    reader: &'r dyn IncludeReader,
    root_path: String,
    root_directory: String,
    files: Vec<String>,
    mounts: Vec<Mount>,
    hoisted: Object,
    defined_in: Vec<(String, String)>,
}

impl Expansion<'_> {
    fn label_of(&self, file: &str) -> String {
        paths::relative(&self.root_directory, file)
    }

    fn name_of(&self, source: &Source) -> String {
        source
            .label
            .clone()
            .unwrap_or_else(|| paths::basename(&self.root_path))
    }

    fn refuse(&self, source: &Source, origin: &[Segment], detail: &str) -> LoadError {
        let at = source
            .locate
            .as_ref()
            .and_then(|locate| locate(origin))
            .map(|position| {
                format!(
                    "{}:{}:{}  ",
                    self.name_of(source),
                    position.line,
                    position.column
                )
            })
            .unwrap_or_default();
        LoadError::Config(ConfigInvalid {
            config_path: self.root_path.clone(),
            detail: format!(
                "the manifest does not include:\n  {at}{}: {detail}",
                render_manifest_path(origin)
            ),
        })
    }

    fn open(
        &mut self,
        reference: &Object,
        origin: &[Segment],
        source: &Source,
    ) -> Result<Opened, LoadError> {
        let Some(Value::String(specifier)) = reference.get("include") else {
            return Err(self.refuse(source, origin, "`include` names a file, as a string."));
        };
        let shown = format!("`include: {}`", json_quote(specifier));
        let beside: Vec<&String> = reference.keys().filter(|key| *key != "include").collect();
        if !beside.is_empty() {
            let named: Vec<String> = beside.iter().map(|key| format!("`{key}`")).collect();
            return Err(self.refuse(
                source,
                origin,
                &format!(
                    "{shown} stands alone: an included file is replaced whole, so there is nothing for {} to override. To override a fragment, put it under `defs` and `use` it.",
                    named.join(", ")
                ),
            ));
        }
        let target = paths::resolve(&paths::dirname(&source.file), specifier);
        if !INCLUDABLE.contains(&paths::extension(&target).as_str()) {
            return Err(self.refuse(
                source,
                origin,
                &format!(
                    "{shown} names a file that is not YAML or JSON. Only a data file can be included: a module would make the manifest readable by one runtime only."
                ),
            ));
        }
        if source.stack.contains(&target) {
            let chain: Vec<String> = source
                .stack
                .iter()
                .chain(std::iter::once(&target))
                .map(|one| self.label_of(one))
                .collect();
            return Err(self.refuse(
                source,
                origin,
                &format!(
                    "{shown} includes a file that is already being included: {}.",
                    chain.join(" → ")
                ),
            ));
        }
        if !self.reader.exists(&target) {
            return Err(self.refuse(
                source,
                origin,
                &format!(
                    "{shown} names a file that does not exist (looked for {}, relative to {}).",
                    self.label_of(&target),
                    self.name_of(source)
                ),
            ));
        }
        let document = self.reader.read(&target)?;
        self.files.push(target.clone());
        let mut stack = source.stack.clone();
        stack.push(target.clone());
        Ok(Opened {
            value: document.value,
            source: Source {
                label: Some(self.label_of(&target)),
                file: target,
                locate: document.locate,
                stack,
            },
        })
    }

    fn place(&mut self, opened: Opened, at: &ManifestPath) -> Result<Value, LoadError> {
        let Opened { value, source } = opened;
        self.mounts.push(Mount {
            at: at.clone(),
            origin: Vec::new(),
            label: source.label.clone(),
            locate: source.locate.clone(),
        });
        let under_defs = matches!(at.first(), Some(Segment::Key(key)) if key == "defs");
        let Value::Object(mut body) = value else {
            return self.walk(&value, at, &[], &source);
        };
        if under_defs {
            return self.walk(&Value::Object(body), at, &[], &source);
        }
        body.remove("$schema");
        if let Some(defs) = body.remove("defs") {
            let Value::Object(defs) = defs else {
                return Err(self.refuse(
                    &source,
                    &[Segment::from("defs")],
                    "`defs` must be a map of named fragments.",
                ));
            };
            for (name, fragment) in defs.iter() {
                let path = vec![Segment::from("defs"), Segment::from(name.as_str())];
                if let Some((_, already)) = self.defined_in.iter().find(|(one, _)| one == name) {
                    let detail = format!(
                        "`defs.{name}` is already defined in {already}. Every file's `defs` share one namespace; rename one of them."
                    );
                    return Err(self.refuse(&source, &path, &detail));
                }
                let where_from = self.name_of(&source);
                self.defined_in.push((name.clone(), where_from));
                self.mounts.push(Mount {
                    at: path.clone(),
                    origin: path.clone(),
                    label: source.label.clone(),
                    locate: source.locate.clone(),
                });
                let walked = self.walk(fragment, &path, &path, &source)?;
                self.hoisted.insert(name.clone(), walked);
            }
        }
        self.walk(&Value::Object(body), at, &[], &source)
    }

    fn append(
        &mut self,
        items: &mut Vec<Value>,
        list: &[Value],
        at: &ManifestPath,
        origin: &[Segment],
        source: &Source,
        spliced: bool,
    ) -> Result<(), LoadError> {
        for (index, item) in list.iter().enumerate() {
            let mut item_origin = origin.to_vec();
            item_origin.push(Segment::Index(index));
            let mut slot = at.clone();
            slot.push(Segment::Index(items.len()));
            if let Value::Object(reference) = item
                && is_include(item)
            {
                let opened = self.open(reference, &item_origin, source)?;
                if let Value::Array(spliced_items) = &opened.value {
                    let spliced_items = spliced_items.clone();
                    self.append(items, &spliced_items, at, &[], &opened.source, true)?;
                } else {
                    let placed = self.place(opened, &slot)?;
                    items.push(placed);
                }
                continue;
            }
            if spliced || items.len() != index {
                self.mounts.push(Mount {
                    at: slot.clone(),
                    origin: item_origin.clone(),
                    label: source.label.clone(),
                    locate: source.locate.clone(),
                });
            }
            let walked = self.walk(item, &slot, &item_origin, source)?;
            items.push(walked);
        }
        Ok(())
    }

    fn walk(
        &mut self,
        value: &Value,
        at: &ManifestPath,
        origin: &[Segment],
        source: &Source,
    ) -> Result<Value, LoadError> {
        match value {
            Value::Object(reference) if is_include(value) => {
                let opened = self.open(reference, origin, source)?;
                self.place(opened, at)
            }
            Value::Array(list) => {
                let mut items = Vec::new();
                self.append(&mut items, list, at, origin, source, false)?;
                Ok(Value::Array(items))
            }
            Value::Object(object) => {
                let mut entries = Object::new();
                for (key, item) in object.iter() {
                    let mut item_at = at.clone();
                    item_at.push(Segment::from(key.as_str()));
                    let mut item_origin = origin.to_vec();
                    item_origin.push(Segment::from(key.as_str()));
                    let walked = self.walk(item, &item_at, &item_origin, source)?;
                    entries.insert(key.clone(), walked);
                }
                Ok(Value::Object(entries))
            }
            other @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => {
                Ok(other.clone())
            }
        }
    }
}

/// Replaces every `include` in the root manifest, recursively.
pub fn expand_includes(
    root_path: &str,
    root: SourceDocument,
    reader: &dyn IncludeReader,
) -> Result<IncludedManifest, LoadError> {
    let mut expansion = Expansion {
        reader,
        root_path: root_path.to_owned(),
        root_directory: paths::dirname(root_path),
        files: vec![root_path.to_owned()],
        mounts: vec![Mount {
            at: Vec::new(),
            origin: Vec::new(),
            label: None,
            locate: root.locate.clone(),
        }],
        hoisted: Object::new(),
        defined_in: Vec::new(),
    };
    let root_source = Source {
        file: paths::normalize(root_path),
        label: None,
        locate: root.locate.clone(),
        stack: vec![paths::normalize(root_path)],
    };
    let value = expansion.walk(&root.value, &Vec::new(), &[], &root_source)?;
    if expansion.files.len() == 1 {
        return Ok(IncludedManifest {
            value,
            locate: root.locate,
            files: expansion.files,
        });
    }
    let files = expansion.files.clone();
    if expansion.hoisted.is_empty() {
        return Ok(IncludedManifest {
            value,
            locate: make_locator(expansion.mounts),
            files,
        });
    }
    let Value::Object(mut whole) = value else {
        return Ok(IncludedManifest {
            value,
            locate: make_locator(expansion.mounts),
            files,
        });
    };
    let own = match whole.get("defs") {
        None => Object::new(),
        Some(Value::Object(own)) => own.clone(),
        Some(_) => {
            return Err(expansion.refuse(
                &root_source,
                &[Segment::from("defs")],
                "`defs` must be a map of named fragments.",
            ));
        }
    };
    for name in expansion.hoisted.keys() {
        if own.contains_key(name) {
            let elsewhere = expansion
                .defined_in
                .iter()
                .find(|(one, _)| one == name)
                .map_or_else(|| "an included file".to_owned(), |(_, file)| file.clone());
            let detail = format!(
                "`defs.{name}` is also defined in {elsewhere}. Every file's `defs` share one namespace; rename one of them."
            );
            return Err(expansion.refuse(
                &root_source,
                &[Segment::from("defs"), Segment::from(name.as_str())],
                &detail,
            ));
        }
    }
    let mut defs = own;
    for (name, fragment) in expansion.hoisted.iter() {
        defs.insert(name.clone(), fragment.clone());
    }
    whole.insert("defs", Value::Object(defs));
    Ok(IncludedManifest {
        value: Value::Object(whole),
        locate: make_locator(expansion.mounts),
        files,
    })
}
