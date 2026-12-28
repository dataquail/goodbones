//! What the differential and ported tests share: a file system over a fixture directory, the
//! TypeScript pack as it describes itself (with a fake extractor answering from the facts a case
//! records), JSON normalization, and the rewriting of a corpus.
#![expect(
    dead_code,
    reason = "each test crate that includes this module uses only part of it"
)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::path::{Path, PathBuf};

use goodbones_core::kernel::errors::ScopeInvalid;
use goodbones_core::kernel::facts::{
    Binding, BindingKind, DeclarationKind, ExportSite, MemberSite, SourceFacts,
};
use goodbones_core::kernel::js_text::decode_text;
use goodbones_core::ports::{
    ExportFix, FactExtractor, FileSystem, Language, ModuleResolver, ReadError, ResolveScope,
    ResolvedTarget,
};
use goodbones_core::testing::{self, FactExtractorFake, brought_up_to_date};

/// Whether this run rewrites the recorded answers that differ. Asked before anything is compared, so
/// that a value it does not take is refused whatever the answers are.
pub(crate) fn updating() -> bool {
    testing::updating("UPDATE_CORPUS", |name| std::env::var_os(name)).unwrap()
}

/// Rewrites a case's `expected.json` to `actual`, keeping what it records of the case's inputs, and
/// answers the file.
pub(crate) fn rewrite(case: &Path, actual: &serde_json::Value, inputs: &[&str]) -> String {
    let at = case.join("expected.json");
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&at).unwrap()).unwrap();
    let mut actual = actual.clone();
    if let Some(answer) = actual.as_object_mut() {
        for key in inputs {
            if let Some(input) = recorded.get(key) {
                answer.insert((*key).to_owned(), input.clone());
            }
        }
    }
    let text = serde_json::to_string_pretty(&brought_up_to_date(&recorded, &actual)).unwrap();
    std::fs::write(&at, format!("{text}\n")).unwrap();
    at.display().to_string()
}

/// The disk, under one directory, through the port.
pub(crate) struct DirectoryFileSystem {
    pub root: PathBuf,
}

impl DirectoryFileSystem {
    fn at(&self, path: &str) -> PathBuf {
        if Path::new(path).is_absolute() {
            PathBuf::from(path)
        } else {
            self.root.join(path)
        }
    }
}

impl FileSystem for DirectoryFileSystem {
    fn exists(&self, path: &str) -> bool {
        self.at(path).exists()
    }

    fn is_file(&self, path: &str) -> bool {
        self.at(path).is_file()
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        std::fs::read(self.at(path))
            .map(|bytes| decode_text(&bytes))
            .map_err(|error| ReadError::of(&error))
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.at(dir)).map_or_default(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        });
        names.sort();
        names
    }
}

/// Answers from a table of specifier to path, as the TypeScript engine's resolver fake does.
struct TableResolver {
    table: Vec<(String, String)>,
}

impl ModuleResolver for TableResolver {
    fn resolve(
        &self,
        from_file: &str,
        specifier: &str,
    ) -> Result<ResolvedTarget, goodbones_core::kernel::errors::ImportUnresolved> {
        match self.table.iter().find(|(one, _)| one == specifier) {
            Some((_, path)) => Ok(ResolvedTarget {
                path: path.clone(),
                kind: goodbones_core::ports::DependencyKind::Local,
                package: None,
            }),
            None => Err(goodbones_core::kernel::errors::ImportUnresolved {
                from_file: from_file.to_owned(),
                specifier: specifier.to_owned(),
                detail: "not in the table".to_owned(),
            }),
        }
    }
}

/// A language described as a pack describes itself, reading facts from a table.
pub(crate) struct TableLanguage {
    pub id: String,
    pub extensions: Vec<String>,
    pub emitted: Vec<String>,
    pub markers: Vec<String>,
    pub roots: Vec<String>,
    pub fixes: Vec<ExportFix>,
    pub bindings: Vec<BindingKind>,
    pub declarations: Vec<DeclarationKind>,
    pub extractor: FactExtractorFake,
    /// What its resolver answers, specifier to path.
    pub resolves: Vec<(String, String)>,
    /// When set, every scope is refused with this detail.
    pub refuses_scopes: Option<String>,
}

impl TableLanguage {
    /// The TypeScript pack, as `typescriptLanguage()` describes itself.
    pub(crate) fn typescript(extractor: FactExtractorFake) -> Self {
        Self {
            id: "typescript".to_owned(),
            extensions: [
                ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".svelte",
            ]
            .map(ToOwned::to_owned)
            .to_vec(),
            emitted: [".js", ".jsx", ".mjs", ".cjs", ".d.ts", ".d.mts", ".d.cts"]
                .map(ToOwned::to_owned)
                .to_vec(),
            markers: vec!["package.json".to_owned()],
            roots: vec!["src".to_owned()],
            fixes: vec![ExportFix::SubpathNamespaceImport],
            bindings: BindingKind::ALL.to_vec(),
            declarations: DeclarationKind::ALL.to_vec(),
            extractor,
            resolves: Vec::new(),
            refuses_scopes: None,
        }
    }
}

impl Language for TableLanguage {
    fn id(&self) -> &str {
        &self.id
    }
    fn extensions(&self) -> &[String] {
        &self.extensions
    }
    fn emitted_endings(&self) -> &[String] {
        &self.emitted
    }
    fn package_markers(&self) -> &[String] {
        &self.markers
    }
    fn source_roots(&self) -> &[String] {
        &self.roots
    }
    fn extractor(&self) -> &dyn FactExtractor {
        &self.extractor
    }
    fn fixes(&self) -> &[ExportFix] {
        &self.fixes
    }
    fn binding_kinds(&self) -> &[BindingKind] {
        &self.bindings
    }
    fn declaration_kinds(&self) -> &[DeclarationKind] {
        &self.declarations
    }
    fn make_resolver(
        &self,
        _repo_root: &str,
        scope: &ResolveScope,
    ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid> {
        if let Some(detail) = &self.refuses_scopes {
            return Err(ScopeInvalid {
                files: scope.files.source().to_owned(),
                language: scope.language.clone(),
                detail: detail.clone(),
            });
        }
        Ok(Box::new(TableResolver {
            table: self.resolves.clone(),
        }))
    }
}

/// Facts as the dump script prints them: bindings as `[specifier, bindings]` pairs.
pub(crate) fn facts_from_json(value: &serde_json::Value) -> SourceFacts {
    let mut facts = SourceFacts::default();
    for one in value["specifiers"].as_array().into_iter().flatten() {
        facts.specifiers.push(one.as_str().unwrap().to_owned());
    }
    for pair in value["bindings"].as_array().into_iter().flatten() {
        let specifier = pair[0].as_str().unwrap().to_owned();
        let bindings: Vec<Binding> = serde_json::from_value(pair[1].clone()).unwrap();
        facts.bindings.insert(specifier, bindings);
    }
    facts.member_sites =
        serde_json::from_value::<Vec<MemberSite>>(value["memberSites"].clone()).unwrap();
    facts.export_sites =
        serde_json::from_value::<Vec<ExportSite>>(value["exportSites"].clone()).unwrap();
    facts
}

/// Integral floats as integers, so values written by either engine compare.
pub(crate) fn normalize(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Number(number) => match number.as_f64() {
            Some(float) if number.is_f64() => goodbones_core::kernel::value::number_to_serde(float),
            _ => serde_json::Value::Number(number),
        },
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(normalize).collect())
        }
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(key, item)| (key, normalize(item)))
                .collect(),
        ),
        other @ (serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::String(_)) => other,
    }
}

/// The first place two JSON values differ, as a path and both sides.
pub(crate) fn first_difference(
    path: &str,
    a: &serde_json::Value,
    b: &serde_json::Value,
) -> Option<String> {
    use serde_json::Value;
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for key in x.keys().chain(y.keys()) {
                let left = x.get(key).unwrap_or(&Value::Null);
                let right = y.get(key).unwrap_or(&Value::Null);
                if !x.contains_key(key) || !y.contains_key(key) {
                    return Some(format!("{path}.{key}: rust {left} | ts {right}"));
                }
                if let Some(found) = first_difference(&format!("{path}.{key}"), left, right) {
                    return Some(found);
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) => {
            for (index, (left, right)) in x.iter().zip(y).enumerate() {
                if let Some(found) = first_difference(&format!("{path}[{index}]"), left, right) {
                    return Some(found);
                }
            }
            (x.len() != y.len())
                .then(|| format!("{path}: rust {} items | ts {} items", x.len(), y.len()))
        }
        _ => (a != b).then(|| format!("{path}: rust {a} | ts {b}")),
    }
}
