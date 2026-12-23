//! The report source on this host (`infrastructure/report-source-live.ts`): runs a `report`
//! term's commands from the repository root through the shell, or reads the files it names, and
//! parses the output once, cached per spec for the life of the process. A non-zero exit is not a
//! failure — `tsc` exits 2 when there are errors, which is the case the term exists for. A
//! command that cannot be spawned, or a file that is not there, is, and that failure is cached
//! as the report would have been.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;

use goodbones_core::kernel::js_text::decode_text;
use goodbones_core::ports::ReadError;
use indexmap::IndexMap;

use super::shell::{PrintLimits, printed_by};
use crate::modules::detectors::domain::report::{
    Diagnostic, index_by_file, parse_report, unique_diagnostics,
};
use crate::ports::{ReportSource, ReportSpec, ReportUnavailable};

/// A report, by the file each diagnostic is on.
pub type Indexed = IndexMap<String, Vec<Diagnostic>>;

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

/// What a report command may print.
pub const LIMITS: PrintLimits = PrintLimits {
    stdout: MAX_BUFFER,
    stderr: None,
};

/// The report a term's commands or files add up to, each one's text in the order it names them.
pub fn report_of(
    spec: &ReportSpec,
    texts: &[impl AsRef<str>],
    repo_root: &str,
) -> Result<Indexed, ReportUnavailable> {
    let mut diagnostics = Vec::new();
    for text in texts {
        diagnostics.extend(
            parse_report(
                &spec.format,
                text.as_ref(),
                repo_root,
                spec.pattern.as_deref(),
            )
            .map_err(ReportUnavailable::Unparsable)?,
        );
    }
    Ok(index_by_file(unique_diagnostics(diagnostics)))
}

pub struct ReportSourceLive {
    repo_root: String,
    max_buffer: usize,
    cache: Mutex<IndexMap<String, Result<Indexed, ReportUnavailable>>>,
    files: Mutex<BTreeSet<String>>,
}

impl ReportSourceLive {
    pub fn new(repo_root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            max_buffer: MAX_BUFFER,
            cache: Mutex::new(IndexMap::new()),
            files: Mutex::default(),
        }
    }

    /// The files read so far for the terms that name one, as they name it, there or not.
    pub fn files(&self) -> BTreeSet<String> {
        self.files.lock().map_or_default(|files| files.clone())
    }

    fn file_text(&self, file: &str) -> Result<String, ReportUnavailable> {
        if let Ok(mut files) = self.files.lock() {
            files.insert(file.to_owned());
        }
        let at = Path::new(&self.repo_root).join(file);
        std::fs::read(&at)
            .map(|bytes| decode_text(&bytes))
            .map_err(|error| ReportUnavailable::File {
                file: file.to_owned(),
                detail: ReadError::of(&error).node_message(&at.to_string_lossy()),
            })
    }

    fn command_text(&self, command: &str) -> Result<String, ReportUnavailable> {
        let limits = PrintLimits {
            stdout: self.max_buffer,
            ..LIMITS
        };
        printed_by(&self.repo_root, command, limits)
            .map(|bytes| decode_text(&bytes))
            .map_err(|error| ReportUnavailable::Command {
                command: command.to_owned(),
                detail: error.to_string(),
            })
    }

    fn answer(&self, spec: &ReportSpec) -> Result<Indexed, ReportUnavailable> {
        let mut texts = Vec::new();
        for source in spec.sources() {
            texts.push(if spec.file.is_none() {
                self.command_text(source)?
            } else {
                self.file_text(source)?
            });
        }
        report_of(spec, &texts, &self.repo_root)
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
        let found = if let Some(found) = cached {
            found
        } else {
            let found = self.answer(spec);
            if let Ok(mut cache) = self.cache.lock() {
                cache.insert(key, found.clone());
            }
            found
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

    fn tsc(command: &[&str]) -> ReportSpec {
        ReportSpec {
            command: Some(command.iter().map(|one| (*one).to_owned()).collect()),
            file: None,
            format: "tsc".to_owned(),
            pattern: None,
        }
    }

    #[test]
    fn several_files_are_one_report() {
        let root = tempfile::tempdir().expect("a temporary folder");
        for (name, line) in [
            ("one.txt", "src/d.ts(1,1): error TS1: x\n"),
            ("two.txt", "src/d.ts(9,1): error TS2: y\n"),
        ] {
            std::fs::write(root.path().join(name), line).expect("the report is written");
        }
        let source = ReportSourceLive::new(&root.path().to_string_lossy());
        let spec = ReportSpec {
            command: None,
            file: Some(vec!["one.txt".to_owned(), "two.txt".to_owned()]),
            format: "tsc".to_owned(),
            pattern: None,
        };
        let found = source
            .diagnostics_of(&spec, "src/d.ts")
            .expect("both files are read");
        let codes: Vec<&str> = found.iter().map(|one| one.code.as_str()).collect();
        assert_eq!(codes, ["TS1", "TS2"]);
    }

    #[test]
    fn several_commands_are_one_report_and_each_runs_once() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let source = ReportSourceLive::new(&root.path().to_string_lossy());
        let shared = "src/shared.ts(2,1): error TS2551: shared\\n";
        let spec = tsc(&[
            &format!("echo a >> ran; printf 'src/a.ts(1,1): error TS1: a\\n{shared}'"),
            &format!("echo b >> ran; printf '{shared}src/b.ts(4,1): error TS1: b\\n'"),
        ]);
        // What both commands print is one diagnostic.
        for (file, line) in [("src/a.ts", 0.0), ("src/b.ts", 3.0), ("src/shared.ts", 1.0)] {
            let found = source
                .diagnostics_of(&spec, file)
                .expect("the commands run");
            let lines: Vec<f64> = found.iter().map(|one| one.line).collect();
            assert_eq!(lines, [line], "{file}");
        }
        let ran = std::fs::read_to_string(root.path().join("ran")).expect("the commands ran");
        assert_eq!(ran.lines().count(), 2);
    }

    #[test]
    fn a_report_that_cannot_be_had_is_refused_the_same_each_time() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let at = root.path().to_string_lossy();
        let nowhere = ReportSourceLive::new(&format!("{at}/nowhere"));
        let refused = |source: &ReportSourceLive, spec: &ReportSpec| {
            let first = source.diagnostics_of(spec, "src/a.ts").expect_err("none");
            let second = source.diagnostics_of(spec, "src/b.ts").expect_err("none");
            assert_eq!(first, second);
            first.to_string()
        };
        // The first command that fails is the one named, with what to write instead.
        let said = refused(&nowhere, &tsc(&["echo one", "echo two"]));
        assert!(said.starts_with("the report command `echo one` could not be run: "));
        assert!(said.contains("named by `file:` instead of `command:`"));
        let missing = ReportSpec {
            command: None,
            file: Some(vec!["missing.txt".to_owned()]),
            ..tsc(&[])
        };
        let said = refused(&ReportSourceLive::new(&at), &missing);
        assert!(said.starts_with("the report file missing.txt cannot be read: "));
        assert!(said.contains("is written by an earlier step"));
    }
}
