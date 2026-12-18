//! A `report` term names a pattern another program found (`ports/report-source.ts`). The source
//! runs the command or reads the file once, parses it into diagnostics, and answers per file.
//! A probe answers from the diagnostics it lists.

use thiserror::Error;

use crate::modules::detectors::domain::report::Diagnostic;

/// What a `report` term asks its source for: the command or file, the format and, for `regex`,
/// the pattern. The codes are the term's own filter.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReportSpec {
    pub command: Option<Vec<String>>,
    pub file: Option<Vec<String>>,
    pub format: String,
    pub pattern: Option<String>,
}

impl ReportSpec {
    /// `reportSourcesOf`: the commands or files it names.
    pub fn sources(&self) -> &[String] {
        self.command
            .as_deref()
            .or(self.file.as_deref())
            .unwrap_or(&[])
    }

    /// `JSON.stringify(spec)`, the key a source caches a report under.
    pub fn key(&self) -> String {
        let mut out = serde_json::Map::new();
        if let Some(command) = &self.command {
            out.insert("command".to_owned(), serde_json::json!(command));
        }
        if let Some(file) = &self.file {
            out.insert("file".to_owned(), serde_json::json!(file));
        }
        out.insert("format".to_owned(), serde_json::json!(self.format));
        if let Some(pattern) = &self.pattern {
            out.insert("pattern".to_owned(), serde_json::json!(pattern));
        }
        serde_json::Value::Object(out).to_string()
    }
}

/// A report that could not be had. The first two are the core's `ReportUnavailable`, word for
/// word; the third is what the oracle throws as a plain `Error` when an output does not parse as
/// its format says.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReportUnavailable {
    #[error(
        "the report command `{command}` could not be run: {detail}. The command is forked from the process that asks for the report — `architecture check`, or oxlint with the plugin loaded, which is the linter itself, and Linux can refuse to fork the linter once it holds more memory than the machine could back. A report an earlier step writes, named by `file:` instead of `command:`, is the form for CI and the editor."
    )]
    Command { command: String, detail: String },
    #[error(
        "the report file {file} cannot be read: {detail}. A `report` term's `file` is written by an earlier step; run that first, or name a `command`."
    )]
    File { file: String, detail: String },
    #[error("{0}")]
    Unparsable(String),
}

pub trait ReportSource {
    /// The diagnostics the report holds for one file, in the order it printed them.
    fn diagnostics_of(
        &self,
        spec: &ReportSpec,
        file: &str,
    ) -> Result<Vec<Diagnostic>, ReportUnavailable>;
}

/// `NO_REPORTS`: the source of a host that composed none.
pub struct NoReports;

impl ReportSource for NoReports {
    fn diagnostics_of(
        &self,
        _spec: &ReportSpec,
        _file: &str,
    ) -> Result<Vec<Diagnostic>, ReportUnavailable> {
        Ok(Vec::new())
    }
}
