//! The report source on this host (`infrastructure/report-source-live.ts`): runs a `report`
//! term's commands from the repository root through the shell, or reads the files it names, and
//! parses the output once, cached per spec for the life of the process. A non-zero exit is not a
//! failure — `tsc` exits 2 when there are errors, which is the case the term exists for. A
//! command that cannot be spawned, or a file that is not there, is, and that failure is cached
//! as the report would have been.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use goodbones_core::ports::{ReadError, decode_text};
use indexmap::IndexMap;

use super::shell::{PrintLimits, Printed, printed_by};
use crate::modules::detectors::domain::report::{
    Diagnostic, index_by_file, parse_report, unique_diagnostics,
};
use crate::ports::{ReportSource, ReportSpec, ReportUnavailable};

type Indexed = IndexMap<String, Vec<Diagnostic>>;

/// One command named as a string and the same one as a list of one are the same report.
fn key_of(spec: &ReportSpec) -> String {
    serde_json::json!([
        if spec.file.is_none() {
            "command"
        } else {
            "file"
        },
        spec.sources(),
        spec.format,
        spec.pattern,
    ])
    .to_string()
}

/// The oracle's `MAX_BUFFER`: a command that prints more is killed, and its report unavailable.
const MAX_BUFFER: usize = 256 * 1024 * 1024;

pub struct ReportSourceLive {
    repo_root: String,
    max_buffer: usize,
    cache: Mutex<IndexMap<String, Result<Indexed, ReportUnavailable>>>,
    faltered: AtomicBool,
}

impl ReportSourceLive {
    pub fn new(repo_root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            max_buffer: MAX_BUFFER,
            cache: Mutex::new(IndexMap::new()),
            faltered: AtomicBool::new(false),
        }
    }

    /// Whether a report was not had, or may not be what its tool says of this tree: a command that
    /// could not be run, one that failed and named nothing, or a file kept outside the tree. It is
    /// read all the same, and is not an answer to keep.
    pub fn faltered(&self) -> bool {
        self.faltered.load(Ordering::Relaxed)
    }

    fn falter(&self) {
        self.faltered.store(true, Ordering::Relaxed);
    }

    fn file_text(&self, file: &str) -> Result<String, ReportUnavailable> {
        let at = Path::new(&self.repo_root).join(file);
        let root = Path::new(&self.repo_root).canonicalize().ok();
        let real = at.canonicalize().ok();
        if !real
            .zip(root)
            .is_some_and(|(real, root)| real.starts_with(root))
        {
            self.falter();
        }
        std::fs::read(&at)
            .map(|bytes| decode_text(&bytes))
            .map_err(|error| ReportUnavailable::File {
                file: file.to_owned(),
                detail: ReadError::of(&error).node_message(&at.to_string_lossy()),
            })
    }

    fn printed(&self, command: &str) -> Result<Printed, ReportUnavailable> {
        let limits = PrintLimits {
            stdout: self.max_buffer,
            stderr: None,
        };
        printed_by(&self.repo_root, command, limits)
            .inspect_err(|_| self.falter())
            .map_err(|error| ReportUnavailable::Command {
                command: command.to_owned(),
                detail: error.to_string(),
            })
    }

    fn answer(&self, spec: &ReportSpec) -> Result<Indexed, ReportUnavailable> {
        let mut texts = Vec::new();
        for source in spec.sources() {
            texts.push(if spec.file.is_none() {
                let printed = self.printed(source)?;
                if printed.not_run() {
                    self.falter();
                }
                (decode_text(&printed.stdout), !printed.status.success())
            } else {
                (self.file_text(source)?, false)
            });
        }
        let mut diagnostics = Vec::new();
        for (text, failed) in texts {
            let found = parse_report(
                &spec.format,
                &text,
                &self.repo_root,
                spec.pattern.as_deref(),
            )
            .map_err(ReportUnavailable::Unparsable)?;
            if failed && found.is_empty() {
                self.falter();
            }
            diagnostics.extend(found);
        }
        Ok(index_by_file(unique_diagnostics(diagnostics)))
    }
}

impl ReportSource for ReportSourceLive {
    fn diagnostics_of(
        &self,
        spec: &ReportSpec,
        file: &str,
    ) -> Result<Vec<Diagnostic>, ReportUnavailable> {
        let key = key_of(spec);
        let cached = self
            .cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(&key).cloned());
        let found = match cached {
            Some(found) => found,
            None => {
                let found = self.answer(spec);
                if let Ok(mut cache) = self.cache.lock() {
                    cache.insert(key, found.clone());
                }
                found
            }
        };
        found.map(|indexed| indexed.get(file).cloned().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::ReportSourceLive;
    use crate::ports::{ReportSource, ReportSpec, ReportUnavailable};

    #[test]
    fn runs_a_command_once_and_reads_a_missing_file_as_unavailable() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let at = root.path().to_string_lossy().into_owned();
        let source = ReportSourceLive::new(&at);
        let spec = ReportSpec {
            command: Some(vec![
                "printf 'src/a.ts(2,3): error TS1: no.\\n'; exit 2".to_owned(),
            ]),
            file: None,
            format: "tsc".to_owned(),
            pattern: None,
        };
        let found = source
            .diagnostics_of(&spec, "src/a.ts")
            .expect("the command runs");
        assert_eq!(found.len(), 1);
        let missing = ReportSpec {
            command: None,
            file: Some(vec!["report.txt".to_owned()]),
            ..spec
        };
        assert!(matches!(
            source.diagnostics_of(&missing, "src/a.ts"),
            Err(ReportUnavailable::File { .. })
        ));
    }

    #[test]
    fn a_report_that_was_not_had_is_told_from_one_that_found_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("tree");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("in.txt"), "").unwrap();
        std::fs::write(dir.path().join("out.txt"), "").unwrap();
        let faltered = |command: Option<&str>, file: Option<&str>| {
            let source = ReportSourceLive::new(&root.to_string_lossy());
            let one = |text: Option<&str>| text.map(|text| vec![text.to_owned()]);
            let spec = ReportSpec {
                command: one(command),
                file: one(file),
                format: "tsc".to_owned(),
                pattern: None,
            };
            let _ = source.diagnostics_of(&spec, "src/a.ts");
            source.faltered()
        };
        let error = "printf 'src/a.ts(2,3): error TS1: no.\\n'";
        assert!(!faltered(Some("true"), None));
        // `tsc` exits 2 where there are errors.
        assert!(!faltered(Some(&format!("{error}; exit 2")), None));
        assert!(faltered(Some("no-such-command-at-all"), None));
        assert!(faltered(
            Some(&format!("{error}; no-such-command-at-all")),
            None
        ));
        assert!(faltered(Some("exit 1"), None));
        assert!(!faltered(None, Some("in.txt")));
        assert!(faltered(None, Some("../out.txt")));
        assert!(faltered(None, Some("gone.txt")));
    }

    #[test]
    fn a_command_that_prints_without_end_is_unavailable() {
        let source = ReportSourceLive {
            max_buffer: 1 << 20,
            ..ReportSourceLive::new("/")
        };
        let spec = ReportSpec {
            command: Some(vec!["yes".to_owned()]),
            file: None,
            format: "tsc".to_owned(),
            pattern: None,
        };
        let Err(ReportUnavailable::Command { detail, .. }) = source.diagnostics_of(&spec, "a.ts")
        else {
            panic!("the command is killed");
        };
        assert_eq!(detail, "stdout exceeded 1048576 bytes");
    }
}
