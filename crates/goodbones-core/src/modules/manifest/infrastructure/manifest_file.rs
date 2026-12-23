//! The manifest, as the files on disk state it, before any decoding. A data file — YAML, or
//! JSON, which YAML 1.2 contains — is read here; a JavaScript module is read by the host's
//! [`ModuleReader`], and refused by a host that has none. Either way, an `include` names a data
//! file.

use std::cell::RefCell;

use crate::kernel::errors::{ConfigInvalid, LoadError};
use crate::kernel::manifest_path::ManifestLocator;
use crate::kernel::paths;
use crate::kernel::value::{Value, json_quote};
use crate::modules::manifest::domain::file_names::MANIFEST_FILENAMES;
use crate::modules::manifest::infrastructure::manifest_include::{
    IncludeReader, SourceDocument, expand_includes,
};
use crate::modules::manifest::infrastructure::yaml::{YamlError, parse_yaml};
use crate::ports::{FileSystem, ModuleReader};

/// The manifest as read: one value, a locator over every file it came from, and those files.
pub struct ManifestFile {
    pub config_path: String,
    pub manifest: Value,
    pub locate: Option<ManifestLocator>,
    pub files: Vec<String>,
    /// The functions a module manifest wrote inline, which the value names and does not hold.
    pub inline_functions: usize,
}

/// Why a manifest was not read, and every file the read got to: the root, and each `include` it
/// met, the one that is broken or is not there among them. A host that watches the manifest
/// learns here which file's repair to wait for.
#[derive(Debug)]
pub struct ManifestUnread {
    pub error: LoadError,
    pub files: Vec<String>,
}

/// The one manifest in `repo_root`, by name.
pub fn find_manifest_file(fs: &dyn FileSystem, repo_root: &str) -> Result<String, ConfigInvalid> {
    let present: Vec<&str> = MANIFEST_FILENAMES
        .iter()
        .copied()
        .filter(|name| fs.exists(&paths::resolve(repo_root, name)))
        .collect();
    match present.as_slice() {
        [] => Err(ConfigInvalid {
            config_path: repo_root.to_owned(),
            detail: format!(
                "no architecture manifest found. Looked for {} in this directory; `goodbones init` writes a starter architecture.yaml.",
                MANIFEST_FILENAMES.join(", ")
            ),
        }),
        [found] => Ok(paths::resolve(repo_root, found)),
        several => Err(ConfigInvalid {
            config_path: repo_root.to_owned(),
            detail: format!(
                "more than one architecture manifest is present ({}), and only one can be the policy. Delete the others, or name one with ARCHITECTURE_CONFIG.",
                several.join(", ")
            ),
        }),
    }
}

fn is_data_manifest(config_path: &str) -> bool {
    [".yaml", ".yml", ".json"].contains(&paths::extension(config_path).as_str())
}

fn is_module_manifest(config_path: &str) -> bool {
    [".mjs", ".js", ".cjs"].contains(&paths::extension(config_path).as_str())
}

/// Reads one of the manifest's data files through the port.
pub fn parse_data_file(
    fs: &dyn FileSystem,
    config_path: &str,
) -> Result<SourceDocument, LoadError> {
    parse_data_file_as(fs, config_path, "the manifest")
}

/// Reads one data file through the port. `what` is the file as its refusal names it.
pub fn parse_data_file_as(
    fs: &dyn FileSystem,
    config_path: &str,
    what: &str,
) -> Result<SourceDocument, LoadError> {
    let text = fs.read_text(config_path).map_err(|error| {
        LoadError::Config(ConfigInvalid {
            config_path: config_path.to_owned(),
            detail: error.node_message(config_path),
        })
    })?;
    match parse_yaml(&text) {
        Ok(document) => Ok(SourceDocument {
            value: document.value,
            locate: Some(document.locate),
        }),
        Err(YamlError::Compose(message)) => Err(LoadError::Thrown(message)),
        Err(YamlError::Parse(problems)) => {
            let file = paths::basename(config_path);
            let lines: Vec<String> = problems
                .iter()
                .map(|one| {
                    format!(
                        "  {file}:{}:{}  {}: {}",
                        one.line, one.column, one.code, one.message
                    )
                })
                .collect();
            Err(LoadError::Config(ConfigInvalid {
                config_path: config_path.to_owned(),
                detail: format!("{what} does not parse:\n{}", lines.join("\n")),
            }))
        }
    }
}

struct Reader<'f> {
    fs: &'f dyn FileSystem,
    /// Each file an `include` named, asked for before it is read.
    asked: RefCell<Vec<String>>,
}

impl IncludeReader for Reader<'_> {
    fn exists(&self, file: &str) -> bool {
        self.asked.borrow_mut().push(file.to_owned());
        self.fs.exists(file)
    }

    fn read(&self, file: &str) -> Result<SourceDocument, LoadError> {
        parse_data_file(self.fs, file)
    }
}

/// Reads the manifest at `config_path` and every file it includes.
pub fn read_manifest_file(
    fs: &dyn FileSystem,
    modules: Option<&dyn ModuleReader>,
    config_path: &str,
) -> Result<ManifestFile, LoadError> {
    read_manifest_files(fs, modules, config_path).map_err(|unread| unread.error)
}

/// [`read_manifest_file`], with the files it got to when it is refused.
pub fn read_manifest_files(
    fs: &dyn FileSystem,
    modules: Option<&dyn ModuleReader>,
    config_path: &str,
) -> Result<ManifestFile, ManifestUnread> {
    let reader = Reader {
        fs,
        asked: RefCell::new(vec![config_path.to_owned()]),
    };
    read_through(&reader, modules, config_path).map_err(|error| ManifestUnread {
        error,
        files: reader.asked.take(),
    })
}

fn read_through(
    reader: &Reader<'_>,
    modules: Option<&dyn ModuleReader>,
    config_path: &str,
) -> Result<ManifestFile, LoadError> {
    let refused = |detail: String| {
        LoadError::Config(ConfigInvalid {
            config_path: config_path.to_owned(),
            detail,
        })
    };
    let mut inline_functions = 0;
    let root = if is_data_manifest(config_path) {
        parse_data_file(reader.fs, config_path)?
    } else if is_module_manifest(config_path) {
        let Some(modules) = modules else {
            return Err(refused(format!(
                "{} is a JavaScript manifest, and this host runs no JavaScript. Write the manifest as architecture.yaml (`goodbones migrate` converts one).",
                json_quote(&paths::basename(config_path))
            )));
        };
        let read = modules.read_module(config_path).map_err(refused)?;
        inline_functions = read.inline_functions;
        SourceDocument {
            value: read.value,
            locate: None,
        }
    } else {
        return Err(refused(format!(
            "a manifest is a .yaml, .yml or .json file, or a .mjs/.js module — not {}.",
            json_quote(&paths::basename(config_path))
        )));
    };
    let assembled = expand_includes(config_path, root, reader)?;
    Ok(ManifestFile {
        config_path: config_path.to_owned(),
        manifest: assembled.value,
        locate: assembled.locate,
        files: assembled.files,
        inline_functions,
    })
}

#[cfg(test)]
mod tests {
    use super::{parse_data_file, read_manifest_files};
    use crate::kernel::errors::LoadError;
    use crate::kernel::js_text::decode_text;
    use crate::testing::FileSystemFake;

    fn refusal(fs: &FileSystemFake, path: &str) -> String {
        match parse_data_file(fs, path) {
            Err(LoadError::Config(invalid)) => invalid.detail,
            Err(other) => format!("{other:?}"),
            Ok(_) => "loads".to_owned(),
        }
    }

    /// Each failure is worded as Node words it, not all of them as a missing file.
    #[test]
    fn names_why_the_file_could_not_be_read() {
        let fs = FileSystemFake::new(["/repo/locked.yaml", "/repo/folder.yaml/inside.yaml"], &[]);
        assert_eq!(
            refusal(&fs, "/repo/absent.yaml"),
            "Error: ENOENT: no such file or directory, open '/repo/absent.yaml'"
        );
        assert_eq!(
            refusal(&fs, "/repo/locked.yaml"),
            "Error: EACCES: permission denied, open '/repo/locked.yaml'"
        );
        assert_eq!(
            refusal(&fs, "/repo/folder.yaml"),
            "Error: EISDIR: illegal operation on a directory, read"
        );
    }

    /// The file to repair is named, whether it is broken or not there yet.
    #[test]
    fn a_refused_read_names_every_file_it_got_to() {
        let root = "tree:\n  a/: { include: a/part.yaml }\n  b/: { include: b/part.yaml }\n";
        let files = |entries: &[(&str, &str)]| {
            let fs = FileSystemFake::new(Vec::<String>::new(), entries);
            let unread = read_manifest_files(&fs, None, "/repo/architecture.yaml").err();
            unread.unwrap().files
        };
        let reached = [
            "/repo/architecture.yaml",
            "/repo/a/part.yaml",
            "/repo/b/part.yaml",
        ];
        let good = ("/repo/a/part.yaml", "layout: open\n");
        assert_eq!(files(&[("/repo/architecture.yaml", root), good]), reached);
        assert_eq!(
            files(&[
                ("/repo/architecture.yaml", root),
                good,
                ("/repo/b/part.yaml", "a: [\n"),
            ]),
            reached
        );
        assert_eq!(
            files(&[("/repo/architecture.yaml", "a: [\n")]),
            ["/repo/architecture.yaml"]
        );
    }

    /// Bytes that are not UTF-8 read as U+FFFD, one per maximal invalid subpart, as Node reads them.
    #[test]
    fn decodes_as_node_does() {
        assert_eq!(
            decode_text(b"caf\xe9 \xff\xfe x"),
            "caf\u{fffd} \u{fffd}\u{fffd} x"
        );
        assert_eq!(decode_text(b"\xe2\x82 \xf0\x9f\x98"), "\u{fffd} \u{fffd}");
    }
}
