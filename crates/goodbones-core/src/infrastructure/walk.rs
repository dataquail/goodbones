//! The walker (`packages/core/src/infrastructure/walk.ts`): the source files under the roots a
//! host is given, and, for `infer`, the packages under and above them.

#![expect(clippy::disallowed_methods, reason = "the walker reads the disk")]

use std::path::{Path, PathBuf};

use indexmap::IndexMap;

use crate::infrastructure::git_ignores::GitIgnores;
use crate::kernel::ordering::{Collation, compare_utf16};
use crate::kernel::paths;
use crate::kernel::walked::{Link, PackageRoot, WalkError, WorkspaceProject, is_never_walked};
use crate::ports::Language;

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

/// What the walk does with an entry, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taking {
    Always,
    /// Unless a `.gitignore` names it, or a folder it is in.
    UnlessIgnored,
    Never,
}

/// Which entries the walk takes: those of the languages' extensions, and of `widened` (a
/// campaign's). What a language says a tool may write is git's to leave out, unless `widened`
/// names it.
struct SourceFilter<'l> {
    languages: Vec<&'l dyn Language>,
    widened: &'l [String],
    /// Whether git may leave out a file of any ending, and not only of one a tool may write.
    any_ignored: bool,
}

impl<'l> SourceFilter<'l> {
    fn of(languages: &[&'l dyn Language], widened: &'l [String]) -> Self {
        Self {
            languages: languages.to_vec(),
            widened,
            any_ignored: false,
        }
    }

    /// For packs a manifest does not reach. It says nothing of their language, so what git ignores
    /// is taken for generated whatever its ending, and one checkout answers as another.
    fn unreached(languages: &[&'l dyn Language]) -> Self {
        Self {
            languages: languages.to_vec(),
            widened: &[],
            any_ignored: true,
        }
    }

    fn taking(&self, entry: &str) -> Taking {
        let extension = extname(entry);
        let is_one = |list: &[String]| list.iter().any(|one| one == extension);
        let emitted = |language: &&dyn Language| {
            let mut endings = language.emitted_endings().iter();
            endings.any(|one| entry.ends_with(one.as_str()))
        };
        // `.ts` widens the walk to no `.d.ts`: only an ending that is the extension is named.
        let is_named = is_one(self.widened)
            && !self
                .languages
                .iter()
                .any(|one| emitted(one) && !is_one(one.emitted_endings()));
        let mut reading = self
            .languages
            .iter()
            .filter(|one| is_one(one.extensions()))
            .peekable();
        if is_named {
            Taking::Always
        } else if reading.peek().is_none() {
            Taking::Never
        } else if self.any_ignored || reading.all(emitted) {
            Taking::UnlessIgnored
        } else {
            Taking::Always
        }
    }

    fn takes(&self, entry: &str, absolute: &str, ignores: &GitIgnores) -> bool {
        match self.taking(entry) {
            Taking::Always => true,
            Taking::UnlessIgnored => !ignores.leave_out(absolute),
            Taking::Never => false,
        }
    }
}

/// The source files under `roots`, repo-relative with forward slashes, sorted by UTF-16 code
/// units. The extension set is the union of the languages' and `widened` (a campaign's); a file
/// of an ending a tool may write is stepped over where a `.gitignore` names it, unless `widened`
/// names the ending. A root naming a file is that file, whatever its extension.
pub fn list_source_files(
    repo_root: &Path,
    roots: &[String],
    languages: &[&dyn Language],
    widened: &[String],
) -> Result<Vec<String>, WalkError> {
    list_taken(repo_root, roots, &SourceFilter::of(languages, widened))
}

/// The files of packs a manifest does not reach, as [`list_source_files`] lists sources, less all
/// that a `.gitignore` names.
pub fn list_unreached_files(
    repo_root: &Path,
    roots: &[String],
    languages: &[&dyn Language],
) -> Result<Vec<String>, WalkError> {
    list_taken(repo_root, roots, &SourceFilter::unreached(languages))
}

/// The links [`list_source_files`] goes through under `roots`, and each root that is reached
/// through one, but for those that lead out of the repository.
pub fn list_links(repo_root: &Path, roots: &[String]) -> Result<Vec<Link>, WalkError> {
    let top = root_of(repo_root);
    let real_top = std::fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let mut out = Vec::new();
    let mut note = |absolute: &str| {
        let real = std::fs::canonicalize(absolute).ok();
        let inside = real.and_then(|one| one.strip_prefix(&real_top).ok().map(Path::to_path_buf));
        let at = paths::relative(&top, absolute);
        if let Some(real) = inside.map(|one| one.to_string_lossy().into_owned())
            && real != at
        {
            out.push((at, real));
        }
    };
    for root in roots {
        let absolute = paths::resolve(&top, root);
        note(&absolute);
        let mut pending = Vec::new();
        if is_directory(&absolute)? {
            pending.push(absolute);
        }
        while let Some(folder) = pending.pop() {
            for entry in entries(&folder)? {
                if is_never_walked(&entry) {
                    continue;
                }
                let child = join(&folder, &entry);
                if std::fs::symlink_metadata(&child).is_ok_and(|one| one.is_symlink()) {
                    note(&child);
                }
                if is_directory(&child)? {
                    pending.push(child);
                }
            }
        }
    }
    Ok(out)
}

fn list_taken(
    repo_root: &Path,
    roots: &[String],
    filter: &SourceFilter<'_>,
) -> Result<Vec<String>, WalkError> {
    let top = root_of(repo_root);

    let mut found = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    for root in roots {
        let absolute = paths::resolve(&top, root);
        let ignores = GitIgnores::of(&top, &absolute);
        if is_directory(&absolute)? {
            pending.push(absolute);
        } else {
            found.push(paths::relative(&top, &absolute));
        }
        while let Some(folder) = pending.pop() {
            for entry in entries(&folder)? {
                if is_never_walked(&entry) {
                    continue;
                }
                let child = join(&folder, &entry);
                if is_directory(&child)? {
                    pending.push(child);
                } else if filter.takes(&entry, &child, &ignores) {
                    found.push(paths::relative(&top, &child));
                }
            }
        }
    }
    found.sort_by(|left, right| compare_utf16(left, right));
    Ok(found)
}

/// What could be walked, and what could not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadableFiles {
    pub files: Vec<String>,
    pub errors: Vec<WalkError>,
}

/// [`list_source_files`] for a host that goes on past what it cannot read (the language server,
/// which shows each error and keeps the rest of the tree). Every entry the strict walk would
/// fail on is an error here. A link back to a folder it is under, which the strict walk follows
/// until the system refuses the path, is one error, and is not followed.
pub fn list_readable_source_files(
    repo_root: &Path,
    roots: &[String],
    languages: &[&dyn Language],
    widened: &[String],
) -> ReadableFiles {
    list_readable(repo_root, roots, &SourceFilter::of(languages, widened))
}

/// [`list_unreached_files`] for a host that goes on past what it cannot read.
pub fn list_readable_unreached_files(
    repo_root: &Path,
    roots: &[String],
    languages: &[&dyn Language],
) -> ReadableFiles {
    list_readable(repo_root, roots, &SourceFilter::unreached(languages))
}

fn list_readable(repo_root: &Path, roots: &[String], filter: &SourceFilter<'_>) -> ReadableFiles {
    let top = root_of(repo_root);

    let mut out = ReadableFiles::default();
    // Each folder with the real paths of the folders it was reached through.
    let mut pending: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for root in roots {
        let absolute = paths::resolve(&top, root);
        let ignores = GitIgnores::of(&top, &absolute);
        match is_directory(&absolute) {
            Ok(true) => pending.push((absolute, Vec::new())),
            Ok(false) => out.files.push(paths::relative(&top, &absolute)),
            Err(error) => out.errors.push(error),
        }
        while let Some((folder, mut through)) = pending.pop() {
            let real = std::fs::canonicalize(&folder).unwrap_or_else(|_| PathBuf::from(&folder));
            if through.contains(&real) {
                out.errors.push(WalkError {
                    code: "ELOOP".to_owned(),
                    description: "too many symbolic links encountered".to_owned(),
                    syscall: "stat".to_owned(),
                    path: folder,
                });
                continue;
            }
            through.push(real);
            let names = match entries(&folder) {
                Ok(names) => names,
                Err(error) => {
                    out.errors.push(error);
                    continue;
                }
            };
            for entry in names {
                if is_never_walked(&entry) {
                    continue;
                }
                let child = join(&folder, &entry);
                match is_directory(&child) {
                    Ok(true) => pending.push((child, through.clone())),
                    Ok(false) if filter.takes(&entry, &child, &ignores) => {
                        out.files.push(paths::relative(&top, &child));
                    }
                    Ok(false) => {}
                    Err(error) => out.errors.push(error),
                }
            }
        }
    }
    out.files.sort_by(|left, right| compare_utf16(left, right));
    out.errors.sort_by(|left, right| left.path.cmp(&right.path));
    out
}

/// Whether the walk over `roots` takes in `file` (repo-relative, or absolute), by its path alone:
/// what a host that hears of one file asks instead of walking again. The
/// `.gitignore` files are read when it is one they may name.
pub fn walks_source_file(
    repo_root: &Path,
    roots: &[String],
    languages: &[&dyn Language],
    widened: &[String],
    file: &str,
) -> bool {
    walks_taken(
        repo_root,
        roots,
        &SourceFilter::of(languages, widened),
        file,
    )
}

/// [`walks_source_file`], of the walk that is [`list_unreached_files`].
pub fn walks_unreached_file(
    repo_root: &Path,
    roots: &[String],
    languages: &[&dyn Language],
    file: &str,
) -> bool {
    walks_taken(repo_root, roots, &SourceFilter::unreached(languages), file)
}

fn walks_taken(repo_root: &Path, roots: &[String], filter: &SourceFilter<'_>, file: &str) -> bool {
    let top = root_of(repo_root);
    let absolute = paths::resolve(&top, file);
    roots.iter().any(|root| {
        let root = paths::resolve(&top, root);
        if absolute == root {
            return true;
        }
        absolute
            .strip_prefix(&join(&root, ""))
            .is_some_and(|under| {
                !is_never_walked(under)
                    && under.rsplit('/').next().is_some_and(|one| {
                        filter.takes(one, &absolute, &GitIgnores::of(&top, &root))
                    })
            })
    })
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
                if is_never_walked(&entry) {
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
                if is_never_walked(&entry) {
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
    use super::{
        list_package_roots, list_readable_source_files, list_source_files, list_workspace_projects,
        walks_source_file,
    };
    use crate::kernel::errors::ScopeInvalid;
    use crate::kernel::facts::{BindingKind, DeclarationKind};
    use crate::kernel::ordering::Collation;
    use crate::kernel::walked::PackageRoot;
    use crate::ports::{ExportFix, FactExtractor, Language, ModuleResolver, ResolveScope};
    use crate::testing::FactExtractorFake;

    struct Pack {
        extensions: Vec<String>,
        emitted: Vec<String>,
        markers: Vec<String>,
        sources: Vec<String>,
        extractor: FactExtractorFake,
    }

    fn pack() -> Pack {
        Pack {
            extensions: vec![".ts".into(), ".tsx".into(), ".js".into()],
            emitted: vec![".js".into(), ".d.ts".into()],
            markers: vec!["package.json".into()],
            sources: vec!["src".into()],
            extractor: FactExtractorFake::default(),
        }
    }

    impl Language for Pack {
        fn id(&self) -> &'static str {
            "typescript"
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
            [
                "notes.md",
                "src/a/Z.tsx",
                "src/a/_y.ts",
                "src/b.ts",
                "src/types.d.ts"
            ]
        );
        let widened =
            list_source_files(dir.path(), &["src/".into()], &languages, &[".md".into()]).unwrap();
        assert!(widened.contains(&"src/readme.md".to_owned()));
    }

    #[test]
    fn git_leaves_out_what_a_tool_wrote_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            "src/a.js",
            "src/a.ts",
            "src/kept.d.ts",
            "src/out/b.d.ts",
            "src/out/b.js",
            "src/out/b.ts",
            "src/stray.js",
            "src/types.d.ts",
        ];
        write(dir.path(), &files);
        // Every file but two, a source file of a language among them.
        let ignored = "/src/**\n!/src/stray.js\n!/src/kept.d.ts\n";
        std::fs::write(dir.path().join(".gitignore"), ignored).unwrap();
        let pack = pack();
        let languages: [&dyn Language; 1] = [&pack];
        let roots = ["src".to_owned()];
        let over = |widened: &[&str]| {
            let widened: Vec<String> = widened.iter().map(|one| (*one).to_owned()).collect();
            let walked = list_source_files(dir.path(), &roots, &languages, &widened).unwrap();
            let readable = list_readable_source_files(dir.path(), &roots, &languages, &widened);
            assert_eq!(readable.files, walked);
            let by_path: Vec<&str> = files
                .into_iter()
                .filter(|file| walks_source_file(dir.path(), &roots, &languages, &widened, file))
                .collect();
            assert_eq!(by_path, walked);
            walked
        };
        let governed = ["src/a.ts", "src/kept.d.ts", "src/out/b.ts", "src/stray.js"];
        assert_eq!(over(&[]), governed);
        // A campaign that names an extension sees every file of it, and no more of the others.
        assert_eq!(over(&[".ts"]), governed);
        assert_eq!(
            over(&[".js"]),
            [
                "src/a.js",
                "src/a.ts",
                "src/kept.d.ts",
                "src/out/b.js",
                "src/out/b.ts",
                "src/stray.js"
            ]
        );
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

    #[cfg(unix)]
    #[test]
    fn a_readable_walk_keeps_what_it_can_read_and_names_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &["src/a.ts", "src/deep/b.ts"]);
        std::os::unix::fs::symlink("/nowhere/x", dir.path().join("src/dangling")).unwrap();
        // Two links back up: followed, they would double at every level.
        for name in ["one", "two"] {
            std::os::unix::fs::symlink(dir.path().join("src"), dir.path().join("src").join(name))
                .unwrap();
        }
        let pack = pack();
        let languages: [&dyn Language; 1] = [&pack];
        let roots = ["src".to_owned(), "apps".to_owned()];
        assert!(list_source_files(dir.path(), &roots, &languages, &[]).is_err());
        let walked = list_readable_source_files(dir.path(), &roots, &languages, &[]);
        assert_eq!(walked.files, ["src/a.ts", "src/deep/b.ts"]);
        let errors: Vec<(&str, &str)> = walked
            .errors
            .iter()
            .map(|one| (one.code.as_str(), one.path.rsplit('/').next().unwrap()))
            .collect();
        assert_eq!(
            errors,
            [
                ("ENOENT", "apps"),
                ("ENOENT", "dangling"),
                ("ELOOP", "one"),
                ("ELOOP", "two")
            ]
        );
    }

    #[test]
    fn a_file_is_walked_by_its_path_as_the_walk_takes_it() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            "src/a.ts",
            "src/types.d.ts",
            "src/.next/x.ts",
            "src/dist/x.ts",
            "src/readme.md",
            "lib/a.ts",
            "srcs/a.ts",
            "notes.md",
        ];
        write(dir.path(), &files);
        let pack = pack();
        let languages: [&dyn Language; 1] = [&pack];
        for roots in [
            vec!["./src".to_owned(), "notes.md".to_owned()],
            vec![".".to_owned()],
        ] {
            let walked = list_source_files(dir.path(), &roots, &languages, &[]).unwrap();
            let by_path: Vec<&str> = files
                .iter()
                .copied()
                .filter(|file| walks_source_file(dir.path(), &roots, &languages, &[], file))
                .collect();
            let mut sorted = by_path.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, walked, "{roots:?}");
        }
    }

    #[test]
    fn it_finds_projects_outside_the_folders_no_walk_enters() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                "libs/one/project.json",
                "libs/node_modules/dep/project.json",
            ],
        );
        let projects =
            list_workspace_projects(dir.path(), &["libs".into()], &Collation::root()).unwrap();
        let roots: Vec<&str> = projects.iter().map(|one| one.root.as_str()).collect();
        assert_eq!(roots, ["libs/one"]);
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
