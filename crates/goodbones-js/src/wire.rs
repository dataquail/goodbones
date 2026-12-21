//! What the engine and its thread say to each other. Everything here is owned data: no
//! JavaScript value leaves the thread, and nothing borrowed enters it.

use std::sync::Arc;

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::value::json_quote;
use goodbones_core::ports::ModuleManifest;
use goodbones_core::ports::syntax_matcher::{Range, SyntaxTree};

/// A module the thread has evaluated, by its place in its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleId(pub(crate) usize);

/// A function the thread holds, by its place in its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionId(pub(crate) usize);

/// One thing a function found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    pub subject: String,
    pub range: Option<Range>,
}

/// What a function answered.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Boolean(bool),
    Number(f64),
    Subjects(Vec<Subject>),
    /// Anything else, described: `undefined`, `a string`, a list whose entries name no subject.
    Other(String),
}

/// What a module exports under a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exported {
    Function(FunctionId),
    Absent,
    /// Its `typeof`.
    NotAFunction(String),
}

pub(crate) enum Job {
    /// Evaluate the module at a real path.
    Import { real: String, what: String },
    /// The function a module exports under a name.
    Export { module: ModuleId, name: String },
    /// A module's default export as plain data.
    Manifest { module: ModuleId, what: String },
    Call {
        function: FunctionId,
        what: String,
        file: String,
        text: String,
        /// The thread's own: a module may keep its input past the call, and the thread may be left
        /// behind with it.
        facts: Box<SourceFacts>,
        syntax: Option<Arc<dyn SyntaxTree + Send + Sync>>,
    },
}

impl Job {
    /// What an error names.
    pub(crate) fn what(&self) -> String {
        match self {
            Self::Import { what, .. } | Self::Manifest { what, .. } | Self::Call { what, .. } => {
                what.clone()
            }
            Self::Export { name, .. } => format!("the export {}", json_quote(name)),
        }
    }
}

pub(crate) enum Done {
    Imported(ModuleId),
    Exported(Exported),
    Manifest(ModuleManifest, Vec<(String, FunctionId)>),
    Answered(Answer),
}
