//! An expectation that plants: source written over a tree, and the rules it should make report or
//! leave silent. This is its codec; `planting.rs` makes files of it, and `judge_plant.rs` reads what
//! the pass over them found.

use serde::Deserialize;

use crate::kernel::manifest_path::Segment;
use crate::kernel::paths;
use crate::kernel::value::Value;
use crate::modules::expectations::domain::fields::{
    Issues, array, filtered, name, some_text, stray, stray_at,
};
use crate::modules::manifest::domain::schema::{Refinement, Schema, described, optional, required};

/// The word for a tree that holds what is planted and nothing else.
pub const NOTHING: &str = "nothing";

/// One change to the tree. Its path is from the folder the expectation is `over`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Operation {
    Write {
        write: String,
        text: String,
    },
    Append {
        append: String,
        text: String,
    },
    Replace {
        replace: String,
        text: String,
        with: String,
    },
    Remove {
        remove: String,
    },
}

impl Operation {
    /// The word it is written with, and the path it is about.
    pub fn target(&self) -> (&'static str, &str) {
        match self {
            Self::Write { write, .. } => ("write", write),
            Self::Append { append, .. } => ("append", append),
            Self::Replace { replace, .. } => ("replace", replace),
            Self::Remove { remove } => ("remove", remove),
        }
    }
}

/// The tree an expectation plants in.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Over {
    /// A folder of the repository, taken as its root: `.` for the repository itself.
    Folder(String),
    Nothing,
}

/// The tree as written, and the roots `check` would be given there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlantedIn {
    pub over: Over,
    pub roots: Vec<String>,
}

impl PlantedIn {
    /// What the entry states, then what the file does, then the whole repository.
    pub fn of(
        over: Option<&String>,
        roots: Option<&Vec<String>>,
        stated: (Option<&String>, Option<&Vec<String>>),
    ) -> Self {
        let whole = || vec![".".to_owned()];
        Self {
            over: match over.or(stated.0).map(String::as_str) {
                Some(NOTHING) => Over::Nothing,
                Some(folder) => Over::Folder(folder.to_owned()),
                None => Over::Folder(".".to_owned()),
            },
            roots: roots.or(stated.1).cloned().unwrap_or_else(whole),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PlantExpectation {
    pub name: String,
    pub over: Option<String>,
    pub roots: Option<Vec<String>>,
    #[serde(default)]
    pub plant: Vec<Operation>,
    /// Rules that each report something the unplanted tree does not.
    #[serde(default)]
    pub refused: Vec<String>,
    /// Rules that report nothing new.
    #[serde(default)]
    pub allowed: Vec<String>,
}

fn strings<'v>(value: &'v Value, key: &str) -> Vec<&'v str> {
    let list = value.as_object().and_then(|one| one.get(key));
    let list = list.and_then(Value::as_array).into_iter().flatten();
    list.filter_map(Value::as_str).collect()
}

/// `over` and `roots`, on the file or on an entry.
pub(super) fn place_issues(value: &Value) -> Issues {
    let mut issues = Vec::new();
    let over = value.as_object().and_then(|one| one.get("over"));
    if let Some(over) = over.and_then(Value::as_str) {
        stray_at(vec![Segment::from("over")], over, &mut issues);
    }
    for (index, root) in strings(value, "roots").into_iter().enumerate() {
        let at = vec![Segment::from("roots"), Segment::from(index)];
        stray_at(at, root, &mut issues);
    }
    issues
}

fn operation_issues(value: &Value) -> Issues {
    let mut issues = Vec::new();
    for key in ["write", "append", "replace", "remove"] {
        let path = value.as_object().and_then(|one| one.get(key));
        let Some(path) = path.and_then(Value::as_str) else {
            continue;
        };
        let detail = if path == "." {
            Some("the tree itself is no file".to_owned())
        } else if paths::basename(path) == ".gitignore" {
            Some(
                "a `.gitignore` cannot be planted: the walk reads those on the disk alone"
                    .to_owned(),
            )
        } else {
            stray(path)
        };
        issues.extend(detail.map(|detail| (vec![Segment::from(key)], detail)));
    }
    issues
}

fn plant_issues(value: &Value) -> Issues {
    let mut issues = place_issues(value);
    let (refused, allowed) = (strings(value, "refused"), strings(value, "allowed"));
    if refused.is_empty() && allowed.is_empty() {
        issues.push((
            Vec::new(),
            "it names no rule, so it tests nothing. State `refused`, `allowed` or both".to_owned(),
        ));
    }
    for (index, rule) in allowed.iter().enumerate() {
        if refused.contains(rule) {
            issues.push((
                vec![Segment::from("allowed"), Segment::from(index)],
                format!("`{rule}` is under `refused` too"),
            ));
        }
    }
    issues
}

/// `over`, wherever it is written.
pub(super) fn over_schema() -> Schema {
    described(
        "The tree to plant in: a folder, taken as the repository's root, `.` for the repository itself, which is the default, or `nothing` for one that holds only what is planted. The manifest is the repository's, whatever the tree. On the file, for every entry of `plants`, or on one.",
        some_text(),
    )
}

/// `roots`, wherever it is written.
pub(super) fn roots_schema() -> Schema {
    described(
        "The folders `check` would be given, from the root of the tree. Left out, all of it. On the file, for every entry of `plants`, or on one.",
        Schema::Refine(Box::new(array(Schema::String)), Refinement::MinLength(1)),
    )
}

fn operation_schema() -> Schema {
    let path = |about| described(about, Schema::String);
    let text = |about| described(about, Schema::String);
    filtered(
        Schema::Union(vec![
            Schema::Struct(vec![
                required(
                    "write",
                    path("A file to write whole, there already or not."),
                ),
                required("text", text("All it holds.")),
            ]),
            Schema::Struct(vec![
                required("append", path("A file of the tree to add to the end of.")),
                required("text", text("What to add.")),
            ]),
            Schema::Struct(vec![
                required("replace", path("A file of the tree to change a part of.")),
                required(
                    "text",
                    described("The part, which the file holds exactly once.", some_text()),
                ),
                required("with", text("What to put there.")),
            ]),
            Schema::Struct(vec![required(
                "remove",
                path("A file of the tree to take away."),
            )]),
        ]),
        operation_issues,
    )
}

pub(super) fn plants_schema() -> Schema {
    let rules = |about| described(about, array(some_text()));
    array(filtered(
        Schema::Struct(vec![
            name(),
            optional("over", over_schema()),
            optional("roots", roots_schema()),
            optional(
                "plant",
                described(
                    "What to change, in order. Nothing is written to the disk. Left out, the tree as it is.",
                    array(operation_schema()),
                ),
            ),
            optional(
                "refused",
                rules(
                    "The rules that must each report something the tree does not without the plant, by the `ruleName` that `check --json` prints.",
                ),
            ),
            optional(
                "allowed",
                rules(
                    "The rules that must report nothing new. Each must have a say in what is planted, or it fails: a misspelled path would pass so.",
                ),
            ),
        ]),
        plant_issues,
    ))
}
