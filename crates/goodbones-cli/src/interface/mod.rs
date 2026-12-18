//! One renderer per verb (`packages/cli/src/interface/*.command.ts`): the text a human reads, or
//! the `--json` document, and the sentence the command fails with.

pub mod baseline;
pub mod campaigns;
pub mod check;
pub mod conformance;
pub mod coverage;
pub mod explain;
pub mod facts;
pub mod infer;
pub mod init;
pub mod migrate;

/// `JSON.stringify(value, null, 2)`, and the newline `report` writes after it.
pub fn json_document<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string_pretty(value).map_or_else(|_| "null".to_owned(), |text| text + "\n")
}

/// The lines, each followed by a newline, as `report` writes them.
pub fn lines(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}
