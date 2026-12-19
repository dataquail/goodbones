//! The walker (`packages/core/src/infrastructure/walk.ts`): the source files under the roots a
//! host is given, and, for `infer`, the packages under and above them.

use std::collections::HashSet;
use std::path::Path;

use indexmap::IndexMap;

use crate::kernel::js_regex::JsRegex;
use crate::kernel::ordering::{Collation, compare_utf16};
use crate::kernel::paths;
use crate::ports::Language;

/// Folders no policy is written about and no linter visits: a package store, build output, the
/// VCS and a coverage report are never the architecture.
const SKIPPED: [&str; 7] = [
    "node_modules",
    "build",
    "dist",
    ".next",
    ".git",
    "storybook-static",
    "coverage",
];

/// A folder the walk could not read, in the words Node's `fs` throws with, since that is what
/// the TypeScript bin prints.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {description}, {syscall} '{path}'")]
pub struct WalkError {
    pub code: String,
    pub description: String,
    pub syscall: String,
    pub path: String,
}

impl WalkError {
    /// An I/O error of `syscall` on `path`, as Node words it.
    pub fn of(error: &std::io::Error, syscall: &str, path: &str) -> Self {
        let (code, description) = match error.kind() {
            std::io::ErrorKind::NotFound => ("ENOENT", "no such file or directory".to_owned()),
            std::io::ErrorKind::PermissionDenied => ("EACCES", "permission denied".to_owned()),
            std::io::ErrorKind::NotADirectory => ("ENOTDIR", "not a directory".to_owned()),
            _ => ("EIO", error.to_string()),
        };
        Self {
            code: code.to_owned(),
            description,
            syscall: syscall.to_owned(),
            path: path.to_owned(),
        }
    }
}

/// `path.extname`: from the last dot of the name, unless that dot leads it. Case kept.
fn extname(name: &str) -> &str {
    match name.rfind('.') {
        Some(0) | None => "",
        Some(at) => name.get(at..).unwrap_or(""),
    }
}

fn is_directory(absolute: &str) -> Result<bool, WalkError> {
    std::fs::metadata(absolute)
        .map(|metadata| metadata.is_dir())
        .map_err(|error| WalkError::of(&error, "stat", absolute))
}

fn entries(absolute: &str) -> Result<Vec<String>, WalkError> {
    let read =
        std::fs::read_dir(absolute).map_err(|error| WalkError::of(&error, "scandir", absolute))?;
    let mut names = Vec::new();
    for entry in read {
        let entry = entry.map_err(|error| WalkError::of(&error, "scandir", absolute))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    Ok(names)
}

fn join(absolute: &str, entry: &str) -> String {
    if absolute.ends_with('/') {
        format!("{absolute}{entry}")
    } else {
        format!("{absolute}/{entry}")
    }
}

fn root_of(repo_root: &Path) -> String {
    paths::normalize(&repo_root.to_string_lossy())
}

/// The source files under `roots`, repo-relative with forward slashes, sorted by UTF-16 code
/// units. The extension set is the union of the languages' and `widened` (a campaign's); a file
/// one of their `ignored_files` names is stepped over. A root naming a file is that file, whatever
/// its extension.
pub fn list_source_files(
    repo_root: &Path,
    roots: &[String],
    languages: &[&dyn Language],
    widened: &[String],
) -> Result<Vec<String>, WalkError> {
    let top = root_of(repo_root);
    let mut extensions: HashSet<&str> = HashSet::new();
    for language in languages {
        extensions.extend(language.extensions().iter().map(String::as_str));
    }
    extensions.extend(widened.iter().map(String::as_str));
    let ignored: Vec<&JsRegex> = languages
        .iter()
        .flat_map(|language| language.ignored_files())
        .collect();
    let is_source = |entry: &str| {
        extensions.contains(extname(entry)) && !ignored.iter().any(|pattern| pattern.test(entry))
    };

    let mut found = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    for root in roots {
        let absolute = paths::resolve(&top, root);
        if is_directory(&absolute)? {
            pending.push(absolute);
        } else {
            found.push(paths::relative(&top, &absolute));
        }
        while let Some(folder) = pending.pop() {
            for entry in entries(&folder)? {
                if SKIPPED.contains(&entry.as_str()) {
                    continue;
                }
                let child = join(&folder, &entry);
                if is_directory(&child)? {
                    pending.push(child);
                } else if is_source(&entry) {
                    found.push(paths::relative(&top, &child));
                }
            }
        }
    }
    found.sort_by(|left, right| compare_utf16(left, right));
    Ok(found)
}

/// A workspace project, for an `nx` perimeter: its name and its folder, repo-relative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceProject {
    pub name: String,
    pub root: String,
}

/// The `name` a JSON file states, when it is a non-empty string.
fn name_in(folder: &str, file: &str) -> Option<String> {
    let text = std::fs::read_to_string(join(folder, file)).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&text).ok()?;
    match parsed.get("name") {
        Some(serde_json::Value::String(name)) if !name.is_empty() => Some(name.clone()),
        _ => None,
    }
}

/// The workspace's projects (`listWorkspaceProjects`): every folder under the roots holding a
/// `project.json`, named by it, or by the `package.json` beside it, or by the folder. Read from
/// the files, so no process is spawned. Sorted by `localeCompare` of the root, in the host's
/// collation.
pub fn list_workspace_projects(
    repo_root: &Path,
    roots: &[String],
    collation: &Collation,
) -> Result<Vec<WorkspaceProject>, WalkError> {
    let top = root_of(repo_root);
    let mut found = Vec::new();
    for root in roots {
        let absolute = paths::resolve(&top, root);
        if !is_directory(&absolute)? {
            continue;
        }
        let mut pending = vec![absolute];
        while let Some(folder) = pending.pop() {
            if Path::new(&join(&folder, "project.json")).exists() {
                found.push(WorkspaceProject {
                    name: name_in(&folder, "project.json")
                        .or_else(|| name_in(&folder, "package.json"))
                        .unwrap_or_else(|| paths::basename(&folder)),
                    root: paths::relative(&top, &folder),
                });
            }
            let mut children = Vec::new();
            for entry in entries(&folder)? {
                if SKIPPED.contains(&entry.as_str()) {
                    continue;
                }
                let child = join(&folder, &entry);
                if is_directory(&child)? {
                    children.push(child);
                }
            }
            // Depth first, in the order read, as the recursion it mirrors.
            children.reverse();
            pending.extend(children);
        }
    }
    found.sort_by(|left, right| collation.compare(&left.root, &right.root));
    Ok(found)
}

/// A package `infer` found: a folder holding one of the languages' marker files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageRoot {
    /// Repo-relative with forward slashes; `""` is the repository itself.
    pub root: String,
    /// The package's source folder, repo-relative, when one of the languages' `source_roots`
    /// exists under it; `None` when its source sits at the root.
    pub source: Option<String>,
}

/// The packages under (and above) `roots`: every folder holding a marker, the walk roots' own
/// ancestors up to the repository included. Sorted by `localeCompare` of the root, in the
/// host's collation.
pub fn list_package_roots(
    repo_root: &Path,
    roots: &[String],
    languages: &[&dyn Language],
    collation: &Collation,
) -> Result<Vec<PackageRoot>, WalkError> {
    let markers: Vec<&String> = languages
        .iter()
        .flat_map(|language| language.package_markers())
        .collect();
    let source_roots: Vec<&String> = languages
        .iter()
        .flat_map(|language| language.source_roots())
        .collect();
    if markers.is_empty() {
        return Ok(Vec::new());
    }
    let top = root_of(repo_root);
    let directory = |absolute: &str| is_directory(absolute).unwrap_or(false);
    let mut found: IndexMap<String, PackageRoot> = IndexMap::new();

    let consider = |found: &mut IndexMap<String, PackageRoot>, absolute: &str| {
        let key = paths::relative(&top, absolute);
        if found.contains_key(&key) {
            return;
        }
        if !markers
            .iter()
            .any(|marker| Path::new(&join(absolute, marker)).exists())
        {
            return;
        }
        let source = source_roots
            .iter()
            .find(|name| directory(&join(absolute, name)))
            .map(|name| paths::relative(&top, &join(absolute, name)));
        found.insert(key.clone(), PackageRoot { root: key, source });
    };

    for root in roots {
        let mut absolute = paths::resolve(&top, root);
        if !directory(&absolute) {
            absolute = paths::dirname(&absolute);
        }
        let mut pending = vec![absolute.clone()];
        while let Some(folder) = pending.pop() {
            consider(&mut found, &folder);
            let mut children = Vec::new();
            for entry in entries(&folder)? {
                if SKIPPED.contains(&entry.as_str()) {
                    continue;
                }
                let child = join(&folder, &entry);
                if directory(&child) {
                    children.push(child);
                }
            }
            // Depth first, in directory order, as the recursion visits them.
            pending.extend(children.into_iter().rev());
        }

        // The ancestors, up to the repository: a package is as often above the walk root as
        // inside it.
        let mut above = absolute;
        while above.starts_with(&top) {
            consider(&mut found, &above);
            if above == top {
                break;
            }
            let parent = paths::dirname(&above);
            if parent == above {
                break;
            }
            above = parent;
        }
    }

    let mut list: Vec<PackageRoot> = found.into_values().collect();
    list.sort_by(|left, right| collation.compare(&left.root, &right.root));
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::{PackageRoot, list_package_roots, list_source_files};
    use crate::kernel::errors::ScopeInvalid;
    use crate::kernel::facts::{BindingKind, DeclarationKind};
    use crate::kernel::js_regex::JsRegex;
    use crate::kernel::ordering::Collation;
    use crate::ports::{ExportFix, FactExtractor, Language, ModuleResolver, ResolveScope};
    use crate::testing::FactExtractorFake;

    struct Pack {
        extensions: Vec<String>,
        ignored: Vec<JsRegex>,
        markers: Vec<String>,
        sources: Vec<String>,
        extractor: FactExtractorFake,
    }

    fn pack() -> Pack {
        Pack {
            extensions: vec![".ts".into(), ".tsx".into()],
            ignored: vec![JsRegex::new(r"\.d\.[cm]?ts$").unwrap()],
            markers: vec!["package.json".into()],
            sources: vec!["src".into()],
            extractor: FactExtractorFake::default(),
        }
    }

    impl Language for Pack {
        fn id(&self) -> &str {
            "typescript"
        }
        fn extensions(&self) -> &[String] {
            &self.extensions
        }
        fn ignored_files(&self) -> &[JsRegex] {
            &self.ignored
        }
        fn package_markers(&self) -> &[String] {
            &self.markers
        }
        fn source_roots(&self) -> &[String] {
            &self.sources
        }
        fn extractor(&self) -> &dyn FactExtractor {
            &self.extractor
        }
        fn fixes(&self) -> &[ExportFix] {
            &[]
        }
        fn binding_kinds(&self) -> &[BindingKind] {
            &BindingKind::ALL
        }
        fn declaration_kinds(&self) -> &[DeclarationKind] {
            &DeclarationKind::ALL
        }
        fn make_resolver(
            &self,
            _repo_root: &str,
            _scope: &ResolveScope,
        ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid> {
            Err(ScopeInvalid {
                files: String::new(),
                language: String::new(),
                detail: String::new(),
            })
        }
    }

    fn write(root: &std::path::Path, files: &[&str]) {
        for file in files {
            let at = root.join(file);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, "").unwrap();
        }
    }

    #[test]
    fn it_lists_the_source_files_skipping_what_is_never_the_architecture() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                "src/b.ts",
                "src/a/Z.tsx",
                "src/a/_y.ts",
                "src/types.d.ts",
                "src/readme.md",
                "src/.ts",
                "src/node_modules/x.ts",
                "src/build/x.ts",
                "src/C.TS",
                "lib/c.ts",
                "notes.md",
            ],
        );
        let pack = pack();
        let languages: [&dyn Language; 1] = [&pack];
        let files = list_source_files(
            dir.path(),
            &["src".into(), "notes.md".into()],
            &languages,
            &[],
        )
        .unwrap();
        assert_eq!(
            files,
            ["notes.md", "src/a/Z.tsx", "src/a/_y.ts", "src/b.ts"]
        );
        let widened =
            list_source_files(dir.path(), &["src/".into()], &languages, &[".md".into()]).unwrap();
        assert!(widened.contains(&"src/readme.md".to_owned()));
    }

    #[test]
    fn a_missing_root_fails_as_nodes_stat_does() {
        let dir = tempfile::tempdir().unwrap();
        let pack = pack();
        let languages: [&dyn Language; 1] = [&pack];
        let error =
            list_source_files(dir.path(), &["nowhere".into()], &languages, &[]).unwrap_err();
        assert_eq!(error.code, "ENOENT");
        assert!(
            error
                .to_string()
                .starts_with("ENOENT: no such file or directory, stat '")
        );
        assert!(error.to_string().ends_with("/nowhere'"));
    }

    #[test]
    fn it_finds_packages_under_and_above_the_roots() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                "package.json",
                "packages/b/package.json",
                "packages/b/src/x.ts",
                "packages/a/package.json",
                "packages/a/lib.ts",
                "packages/node_modules/z/package.json",
            ],
        );
        let pack = pack();
        let languages: [&dyn Language; 1] = [&pack];
        let roots = list_package_roots(
            dir.path(),
            &["packages".into()],
            &languages,
            &Collation::root(),
        )
        .unwrap();
        assert_eq!(
            roots,
            [
                PackageRoot {
                    root: String::new(),
                    source: None
                },
                PackageRoot {
                    root: "packages/a".into(),
                    source: None
                },
                PackageRoot {
                    root: "packages/b".into(),
                    source: Some("packages/b/src".into())
                },
            ]
        );
    }
}
