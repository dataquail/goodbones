//! What the engine and its thread say to each other. Everything here is owned data: no
//! JavaScript value leaves the thread, and no borrowed tree enters it.

use goodbones_core::ports::ModuleManifest;
use goodbones_core::ports::syntax_matcher::{Position, Range};

use crate::error::JsError;

/// A module the thread has evaluated, by its place in its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleId(pub(crate) usize);

/// A function the thread holds, by its place in its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionId(pub(crate) usize);

/// One thing a function found.
#[derive(Debug, Clone, PartialEq)]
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
        parsed: bool,
    },
    /// The answer to what the thread asked during a call.
    Told(Told),
}

/// What a call asks of the engine, which holds the file's facts and tree.
pub(crate) enum Ask {
    Facts,
    FindAll(String),
    AnchorAt(Position),
}

pub(crate) enum Told {
    /// A JSON document.
    Json(String),
    Anchor(Option<String>),
    Refused(String),
}

pub(crate) enum Done {
    Imported(ModuleId),
    Exported(Exported),
    Manifest(ModuleManifest, Vec<(String, FunctionId)>),
    Answered(Answer),
}

pub(crate) enum Event {
    Ask(Ask),
    Done(Result<Done, JsError>),
}
