//! A campaign's `syntax` term asks a question the facts cannot answer: does this file hold an
//! expression of this shape? A matcher parses one file and finds every node a rule matches. The
//! rule is the engine's own (ast-grep's, for the one matcher there is) and is carried opaquely;
//! the matcher validates it. The matcher knows nothing about imports.

use std::sync::Arc;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Zero-based line and column. Signed: another tool's diagnostic may carry line or column 0 where
/// it means "the file", which zero-based is -1 — before every declaration, so anchored on none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Position {
    pub line: i64,
    pub column: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

/// One node a rule matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxMatch {
    pub text: String,
    /// Each metavariable of the rule to the text it captured, in the order the engine gives them.
    pub captures: IndexMap<String, String>,
    pub range: Range,
    /// The name of the nearest enclosing named declaration (the match itself when it is one), or
    /// `None` at the top level of the file.
    pub anchor: Option<String>,
}

/// A rule the engine cannot read, with the engine's own sentence.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{detail}")]
pub struct SyntaxRuleInvalid {
    pub detail: String,
}

/// What a query nobody vouches for may cost. An engine that recurses, or copies what it found,
/// has to look at each before it is too late to.
#[derive(Clone, Copy)]
pub struct QueryLimits<'l> {
    /// How many levels of the file's tree may be on the stack at once.
    pub depth: usize,
    /// What the matches may hold together, in bytes.
    pub bytes: usize,
    /// Whether nobody waits for the answer any more.
    pub late: &'l dyn Fn() -> bool,
}

/// Why a query under limits has no answer.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum QueryFailed {
    #[error(transparent)]
    Invalid(#[from] SyntaxRuleInvalid),
    /// The file nests deeper than this rule may look.
    #[error("the file nests {depth} levels deep, past the {limit} this rule may look through")]
    TooDeep { depth: usize, limit: usize },
    #[error("the matches hold more than the {limit} bytes they may")]
    TooLarge { limit: usize },
    #[error("the query ran out of time")]
    Late,
}

/// One parsed file.
pub trait SyntaxTree {
    /// Every node the rule matches, in source order.
    fn find_all(&self, rule: &serde_json::Value) -> Result<Vec<SyntaxMatch>, SyntaxRuleInvalid>;
    /// The same, refused or stopped where it would pass a limit.
    fn find_within(
        &self,
        rule: &serde_json::Value,
        limits: &QueryLimits<'_>,
    ) -> Result<Vec<SyntaxMatch>, QueryFailed>;
    /// The name of the innermost named declaration enclosing a position, or `None` at the top
    /// level: how a diagnostic another tool reported at a line is anchored on a declaration.
    fn anchor_at(&self, position: Position) -> Option<String>;
    /// The same tree, for another thread to ask: a query cannot be interrupted, so a caller that
    /// may have to stop waiting for one runs it where it can be left behind.
    fn shared(&self) -> Arc<dyn SyntaxTree + Send + Sync>;
}

pub trait SyntaxMatcher {
    /// Parses one file's text. `None` when the matcher has no grammar for the file's extension,
    /// which a campaign treats as a file with no matches.
    fn parse(&self, file: &str, text: &str) -> Option<Box<dyn SyntaxTree>>;
}
