//! The disk as the resolver reads it, with each path it asked for, there or not: the files it
//! read (the `tsconfig`s, whatever they extend, and the `package.json`s), and those it only
//! looked for, which are the names it tries for each import.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use unrs_resolver::{FileMetadata, FileSystem, ResolveError, ResolveOptions, ResolverGeneric};

use super::planted::Planted;

type Paths = Arc<Mutex<BTreeSet<PathBuf>>>;

/// What was asked for so far, shared by the resolvers of one pack.
#[derive(Debug, Clone, Default)]
pub(crate) struct Reads {
    read: Paths,
    sought: Paths,
    /// Those read that the resolver cannot take in.
    refused: Paths,
    /// What is planted over the disk they are of.
    planted: Planted,
}

fn note(all: &Paths, path: &Path) {
    let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
    if !all.contains(path) {
        all.insert(path.to_owned());
    }
}

fn listed(all: &Paths) -> Vec<String> {
    let all = all.lock().unwrap_or_else(PoisonError::into_inner);
    all.iter()
        .map(|one| one.to_string_lossy().into_owned())
        .collect()
}

/// Whether the resolver takes a `package.json` in. A name that starts with `#` is looked up in the
/// nearest one, so it answers with that file's error, or that nothing there has the name.
fn resolves_with(planted: &Planted, manifest: &Path) -> bool {
    let asked = manifest.parent().map(|folder| {
        let options = ResolveOptions::default();
        let resolver = ResolverGeneric::new_with_file_system(planted.clone(), options);
        resolver.resolve(folder, "#goodbones")
    });
    !matches!(asked, Some(Err(ResolveError::Json(_))))
}

impl Reads {
    /// Of the disk with files planted over it.
    pub(crate) fn over(planted: Planted) -> Self {
        Self {
            planted,
            ..Self::default()
        }
    }

    /// These, but for what was refused, which starts empty.
    pub(super) fn with_own_refused(&self) -> Self {
        Self {
            refused: Paths::default(),
            ..self.clone()
        }
    }

    pub(crate) fn files(&self) -> Vec<String> {
        listed(&self.read)
    }

    pub(crate) fn sought(&self) -> Vec<String> {
        listed(&self.sought)
    }

    /// Those refused that are there still, each once, by the path no link leads through: a package
    /// that is linked is read by both of its own.
    pub(super) fn refused(&self) -> BTreeSet<PathBuf> {
        let all = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        let real = |path: &PathBuf| self.planted.canonicalize(path).ok();
        all.iter().filter_map(real).collect()
    }

    /// A file the resolver said it could not parse.
    pub(super) fn refuse(&self, path: &Path) {
        note(&self.refused, path);
    }

    /// Whether a `package.json` parses is asked as it is read: the resolver goes on without one
    /// that does not, and may then answer with another file, or that there is none. Where
    /// `serde_json` refuses one, the resolver has the last word, since its own parser takes more.
    fn judge(&self, path: &Path, read: Result<&[u8], &io::Error>) {
        let parses = |bytes: &[u8]| {
            let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            serde_json::from_slice::<serde_json::Value>(text).is_ok()
                || resolves_with(&self.planted, path)
        };
        let is_manifest = path.file_name().is_some_and(|name| name == "package.json");
        if is_manifest && read.is_ok_and(|bytes| !parses(bytes)) {
            self.refuse(path);
        } else {
            let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
            refused.remove(path);
        }
    }
}

pub(super) struct ReadFiles(pub(super) Reads);

impl FileSystem for ReadFiles {
    fn new() -> Self {
        Self(Reads::default())
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        note(&self.0.read, path);
        let read = self.0.planted.read(path);
        self.0.judge(path, read.as_deref());
        read
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        note(&self.0.read, path);
        let read = self.0.planted.read_to_string(path);
        self.0.judge(path, read.as_deref().map(str::as_bytes));
        read
    }

    fn metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        note(&self.0.sought, path);
        self.0.planted.metadata(path)
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        self.0.planted.symlink_metadata(path)
    }

    fn read_link(&self, path: &Path) -> Result<PathBuf, ResolveError> {
        self.0.planted.read_link(path)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.0.planted.canonicalize(path)
    }
}
