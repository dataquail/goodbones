//! The family's keys as the manifest writes them: a top-level `cargo`, about the whole
//! workspace, and a `cargo` on a tree node, about the crates beneath it.

use goodbones_core::modules::manifest::domain::manifest::{Globs, id_field};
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
    pub cfg: Option<Vec<CfgSpec>>,
    pub reset: Option<bool>,
}

impl NodeSpec {
    /// Whether the node is an allowlist, which any `cargo` is, `{}` included, but for one that
    /// only forbids `features` or a `cfg`, with a `message` or without: that leaves its ancestor's in
    /// force.
    pub fn states_allowlist(&self) -> bool {
        let forbids_features = self.features.as_ref().is_some_and(|one| !one.is_empty());
        let forbids_cfg = self.cfg.as_ref().is_some_and(|one| !one.is_empty());
        !(forbids_features || forbids_cfg)
            || *self
                != Self {
                    features: self.features.clone(),
                    cfg: self.cfg.clone(),
                    message: self.message.clone(),
                    ..Self::default()
                }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FeatureSpec {
    pub id: Option<String>,
    pub dependency: String,
    pub forbid: Vec<String>,
    pub message: Option<String>,
}

/// What the `[target.….*]` tables of a crate may not be for: the predicates of a `cfg(…)`, and triples.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CfgSpec {
    pub id: Option<String>,
    pub forbid: Option<Vec<String>>,
    /// Whether a table for a triple is refused.
    #[serde(default)]
    pub triples: bool,
    /// Globs over the crates' folders, from the repository's root.
    pub except: Option<Globs>,
    pub message: String,
}

fn strings() -> Schema {
    Schema::Array(Box::new(Schema::String))
}

fn cfg() -> Schema {
    let globs = Schema::Union(vec![Schema::String, strings()]);
    Schema::Struct(vec![
        id_field(),
        optional("forbid", described(ABOUT_CFG_FORBID, strings())),
        optional("triples", described(ABOUT_CFG_TRIPLES, Schema::Boolean)),
        optional("except", described(ABOUT_CFG_EXCEPT, globs)),
        required("message", Schema::String),
    ])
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

const ABOUT_CFG: &str = "What no `[target.….*]` table of these crates may be for, whatever the table \
holds: the predicates of a `cfg(…)`, or a triple. An entry states `forbid`, `triples: true` or both. It makes no allowlist, and is about every crate beneath the folder.";
const ABOUT_CFG_FORBID: &str =
    "The names of predicates, as globs: `target_os`, `target_*`, `unix`.";
const ABOUT_CFG_TRIPLES: &str = "`true`: no table is for a target by its name either, as \
`[target.wasm32-unknown-unknown.dependencies]` is, whichever target that is. `false` is the same as \
leaving it out.";
const ABOUT_CFG_EXCEPT: &str = "The crates the rule is not about, by folder, as globs from the \
repository's root: `crates/worker` is the crate there and any beneath it.";

/// What an editor shows for the top-level `cargo`.
const ABOUT: &str = "What the workspace's Cargo.toml files may say, as a whole.";
/// What it shows for a tree node's.
const ABOUT_NODE: &str = "What the Cargo.toml of each crate at or beneath this folder may say: its dependencies, deny by default, the features it may turn on, and the platforms its tables may ask for.";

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
                id_field(),
                required("dependency", Schema::String),
                required("forbid", strings()),
                optional("message", Schema::String),
            ]))),
        ),
        optional("cfg", described(ABOUT_CFG, Schema::Array(Box::new(cfg())))),
        optional("reset", Schema::Boolean),
    ]);
    described(ABOUT_NODE, schema)
}
