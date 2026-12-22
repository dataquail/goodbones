//! The floor of a campaign's detector: a function the repository writes, named as `module#export`
//! (`ports/campaign-predicate.ts`, `ports/campaign-measure.ts`). It is given what the evaluator
//! has about one file, and answers a verdict, the subjects it found, or a number.

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::ports::syntax_matcher::{Range, SyntaxTree};
use thiserror::Error;

/// What a function is asked about.
pub struct FunctionInput<'i> {
    pub file: &'i str,
    pub text: &'i str,
    pub facts: &'i SourceFacts,
    pub syntax: Option<&'i dyn SyntaxTree>,
}

/// One thing a predicate found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionSubject {
    pub subject: String,
    pub range: Option<Range>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FunctionAnswer {
    Verdict(bool),
    Number(f64),
    Subjects(Vec<FunctionSubject>),
    /// Neither: what it was, in words.
    Other(String),
}

/// A function that threw, or ran past a bound.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct FunctionFailed(pub String);

pub trait CampaignFunctions {
    /// Whether the host loaded the function a `fn` term names.
    fn holds(&self, name: &str) -> bool;
    /// `None` for a name the host did not load.
    fn call(
        &self,
        name: &str,
        input: &FunctionInput<'_>,
    ) -> Option<Result<FunctionAnswer, FunctionFailed>>;
}

/// The functions of a host that loaded none.
pub struct NoFunctions;

impl CampaignFunctions for NoFunctions {
    fn holds(&self, _name: &str) -> bool {
        false
    }

    fn call(
        &self,
        _name: &str,
        _input: &FunctionInput<'_>,
    ) -> Option<Result<FunctionAnswer, FunctionFailed>> {
        None
    }
}
