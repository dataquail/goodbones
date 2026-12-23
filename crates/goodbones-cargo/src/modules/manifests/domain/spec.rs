//! The family's keys as the manifest writes them: a top-level `cargo`, about the whole
//! workspace, and a `cargo` on a tree node, about the crates beneath it.

use goodbones_core::modules::manifest::domain::manifest::Globs;
use goodbones_core::modules::manifest::domain::schema::{Schema, described, optional, required};
use indexmap::IndexMap;
use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct CargoSpec {
    /// The workspace's root manifest, repo-relative. `Cargo.toml` when left out.
    pub manifest: Option<String>,
    #[serde(default)]
    pub checks: ChecksSpec,
    pub slack: Option<SlackSpec>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChecksSpec {
    pub declared: Option<ScopedCheckSpec>,
    pub members: Option<ScopedCheckSpec>,
    pub no_renames: Option<CheckSpec>,
    pub lints: Option<CheckSpec>,
    pub workspace_forbids_unsafe: Option<CheckSpec>,
    pub forbid_unsafe: Option<CheckSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CheckSpec {
    pub message: String,
}

/// A check about the crates in some folders.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedCheckSpec {
    pub message: String,
    /// Globs over the crates' folders, as Cargo's `members` writes them.
    pub within: Option<Globs>,
    pub within_not: Option<Globs>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SlackSpec {
    pub message: String,
    #[serde(default)]
    pub ceiling: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NodeSpec {
    pub message: Option<String>,
    pub package: Option<String>,
    pub workspace: Option<Vec<String>>,
    pub external: Option<Vec<String>>,
    pub dev_workspace: Option<Vec<String>>,
    pub dev_external: Option<Vec<String>>,
    /// Dependency, then capture, then the values it may be taken under.
    pub only: Option<IndexMap<String, IndexMap<String, Vec<String>>>>,
    /// Dependency, then the features it may come in through.
    pub optional: Option<IndexMap<String, Vec<String>>>,
    pub features: Option<Vec<FeatureSpec>>,
    pub reset: Option<bool>,
}

impl NodeSpec {
    /// Whether the node is an allowlist, which any `cargo` is, `{}` included, but for one that
    /// only forbids `features`, with a `message` or without: that leaves its ancestor's in force.
    pub fn states_allowlist(&self) -> bool {
        self.features.as_ref().is_none_or(Vec::is_empty)
            || *self
                != Self {
                    features: self.features.clone(),
                    message: self.message.clone(),
                    ..Self::default()
                }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FeatureSpec {
    pub dependency: String,
    pub forbid: Vec<String>,
    pub message: Option<String>,
}

fn strings() -> Schema {
    Schema::Array(Box::new(Schema::String))
}

fn check() -> Schema {
    Schema::Struct(vec![required("message", Schema::String)])
}

fn scoped_check() -> Schema {
    let globs = || Schema::Union(vec![Schema::String, strings()]);
    Schema::Struct(vec![
        required("message", Schema::String),
        optional("within", globs()),
        optional("withinNot", globs()),
    ])
}

/// What an editor shows for the top-level `cargo`.
const ABOUT: &str = "What the workspace's Cargo.toml files may say, as a whole. Read by the Rust engine only: the npm packages refuse this key.";
/// What it shows for a tree node's.
const ABOUT_NODE: &str = "What the Cargo.toml of each crate at or beneath this folder may say: its dependencies, deny by default, and the features it may turn on. Read by the Rust engine only: the npm packages refuse this key.";

/// The top-level `cargo`.
pub fn cargo_schema() -> Schema {
    let schema = Schema::Struct(vec![
        optional("manifest", Schema::String),
        optional(
            "checks",
            Schema::Struct(vec![
                optional("declared", scoped_check()),
                optional("members", scoped_check()),
                optional("noRenames", check()),
                optional("lints", check()),
                optional("workspaceForbidsUnsafe", check()),
                optional("forbidUnsafe", check()),
            ]),
        ),
        optional(
            "slack",
            Schema::Struct(vec![
                required("message", Schema::String),
                optional("ceiling", Schema::Finite),
            ]),
        ),
    ]);
    described(ABOUT, schema)
}

/// A tree node's `cargo`.
pub fn cargo_node_schema() -> Schema {
    let record = |of: Schema| Schema::Record(Box::new(of));
    let schema = Schema::Struct(vec![
        optional("message", Schema::String),
        optional("package", Schema::String),
        optional("workspace", strings()),
        optional("external", strings()),
        optional("devWorkspace", strings()),
        optional("devExternal", strings()),
        optional("only", record(record(strings()))),
        optional("optional", record(strings())),
        optional(
            "features",
            Schema::Array(Box::new(Schema::Struct(vec![
                required("dependency", Schema::String),
                required("forbid", strings()),
                optional("message", Schema::String),
            ]))),
        ),
        optional("reset", Schema::Boolean),
    ]);
    described(ABOUT_NODE, schema)
}
