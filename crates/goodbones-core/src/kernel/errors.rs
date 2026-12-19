//! The errors a load or a resolution fails with. Each `Display` is the TypeScript engine's
//! `message`, word for word, because it is what a host prints.

use thiserror::Error;

/// A policy refused at load: a bad shape, an uncompilable pattern, a vacuous rule.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{config_path}: {detail}")]
pub struct ConfigInvalid {
    pub config_path: String,
    pub detail: String,
}

/// A rule whose pattern does not compile.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("rule \"{rule_name}\" has an uncompilable {field} pattern {pattern_json}: {detail}", pattern_json = json_string(pattern))]
pub struct PatternInvalid {
    pub rule_name: String,
    pub field: String,
    pub pattern: String,
    pub detail: String,
}

/// A `resolve.scopes` entry a language pack cannot build a resolver from. Raised by the pack,
/// without the config path, which the loader adds when it reports it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("resolve scope {files_json} ({language}): {detail}", files_json = json_string(files))]
pub struct ScopeInvalid {
    pub files: String,
    pub language: String,
    pub detail: String,
}

/// An import the resolver could not answer.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{from_file} imports \"{specifier}\", which does not resolve: {detail}")]
pub struct ImportUnresolved {
    pub from_file: String,
    pub specifier: String,
    pub detail: String,
}

/// What a load fails with.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LoadError {
    #[error(transparent)]
    Config(#[from] ConfigInvalid),
    #[error(transparent)]
    Pattern(#[from] PatternInvalid),
    /// What the TypeScript engine throws as a plain `Error` rather than a `ConfigInvalid`: an
    /// alias to no anchor, a merge of something that is not a map, a sentence lowering refuses
    /// a manifest with. The host prints the message as it is.
    #[error("{0}")]
    Thrown(String),
}

/// `JSON.stringify` of a string.
pub fn json_string(value: &str) -> String {
    serde_json::Value::String(value.to_owned()).to_string()
}
