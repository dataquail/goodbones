//! The family's compiled rules.

use std::collections::BTreeSet;

use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::manifest_path::ManifestPath;
use goodbones_core::modules::manifest::domain::glob::CaptureIndex;
use goodbones_core::modules::manifest::domain::rules::StatedId;
use goodbones_core::modules::policy::domain::patterns::{
    Pattern, any_matches, first_from_match, matches_source,
};
use indexmap::IndexMap;

/// The rule that reports what no crate uses.
pub const SLACK: &str = "cargo/slack";

/// The groups a crate's folder gave the node that governs it.
pub type Captures = Vec<Option<String>>;

#[derive(Debug, Clone, Default)]
pub struct CargoPolicy {
    /// The workspace's root manifest, repo-relative.
    pub manifest: String,
    /// The policy's own file, repo-relative: where slack is reported.
    pub policy_file: String,
    pub allowlists: Vec<Allowlist>,
    pub features: Vec<FeatureRule>,
    pub cfgs: Vec<CfgRule>,
    pub checks: Vec<Check>,
    pub slack: Option<Slack>,
    /// The ids its `features` and `cfg` entries state.
    pub ids: Vec<StatedId>,
}

impl CargoPolicy {
    /// Whether the manifest uses the family at all. When it does not, no `Cargo.toml` is read.
    pub fn is_empty(&self) -> bool {
        self.allowlists.is_empty()
            && self.features.is_empty()
            && self.cfgs.is_empty()
            && self.checks.is_empty()
            && self.slack.is_none()
    }

    /// Every rule, by the name its violations have.
    pub fn rule_names(&self) -> BTreeSet<&str> {
        let slack = self.slack.iter().map(|_| SLACK);
        slack
            .chain(self.allowlists.iter().map(|one| one.name.as_str()))
            .chain(self.features.iter().map(|one| one.name.as_str()))
            .chain(self.cfgs.iter().map(|one| one.name.as_str()))
            .chain(self.checks.iter().map(|one| one.name.as_str()))
            .collect()
    }

    /// The `target` folder beside the workspace's root manifest, which a build fills.
    pub fn output(&self) -> String {
        match self.manifest.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/target"),
            None => "target".to_owned(),
        }
    }
}

/// Which crates a node is about.
#[derive(Debug, Clone)]
pub struct Selector {
    pub from: JsRegex,
    /// The nodes beneath it that state their own.
    pub from_not: Vec<Pattern>,
    pub captures: CaptureIndex,
    /// A folder the node selects, its wildcards filled in: where its probe's crate sits.
    pub probe: String,
}

impl Selector {
    pub fn select(&self, dir: &str) -> Option<Captures> {
        first_from_match(std::slice::from_ref(&self.from), &self.from_not, dir)
    }

    /// What a capture holds.
    pub fn value<'c>(&self, captures: &'c Captures, name: &str) -> Option<&'c str> {
        captures.get(*self.captures.get(name)?)?.as_deref()
    }

    /// `{module}-domain`, with the captures' values in their places.
    pub fn render(&self, template: &str, captures: &Captures) -> String {
        self.captures
            .keys()
            .fold(template.to_owned(), |text, name| {
                match self.value(captures, name) {
                    Some(value) => text.replace(&format!("{{{name}}}"), value),
                    None => text,
                }
            })
    }
}

/// A crate name, as the manifest writes it and as it is matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamePattern {
    pub written: String,
    /// A regex source, `$n` for a capture.
    pub source: String,
}

impl NamePattern {
    pub fn matches(&self, captures: &Captures, name: &str) -> bool {
        matches_source(&self.source, captures, name)
    }

    pub fn is_glob(&self) -> bool {
        self.written.contains(['*', '?', '[', '{'])
    }

    /// Whether some name may match both. A name built from a capture, and two globs, are taken to.
    pub fn may_meet(&self, other: &Self) -> bool {
        let none = Captures::new();
        match (self.is_glob(), other.is_glob()) {
            (false, false) => self.written == other.written,
            (true, true) => true,
            (true, false) => self.written.contains('{') || self.matches(&none, &other.written),
            (false, true) => other.written.contains('{') || other.matches(&none, &self.written),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum List {
    Workspace,
    External,
    DevWorkspace,
    DevExternal,
}

impl List {
    pub const ALL: [List; 4] = [
        List::Workspace,
        List::External,
        List::DevWorkspace,
        List::DevExternal,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::External => "external",
            Self::DevWorkspace => "devWorkspace",
            Self::DevExternal => "devExternal",
        }
    }

    pub fn is_workspace(self) -> bool {
        matches!(self, Self::Workspace | Self::DevWorkspace)
    }

    pub fn is_dev(self) -> bool {
        matches!(self, Self::DevWorkspace | Self::DevExternal)
    }
}

/// Where an entry was written: a node, or a fragment a node pulled in with `use`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Written {
    /// The node's display name, which two nodes may share.
    pub node: String,
    /// Where the node is in the manifest, which tells them apart.
    pub path: ManifestPath,
    pub fragment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub list: List,
    pub name: NamePattern,
    pub written: Written,
}

/// `only: { <dependency>: { <capture>: [<value>] } }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlyRule {
    pub dependency: NamePattern,
    /// Each capture, and the values the dependency may be taken under.
    pub under: IndexMap<String, Vec<(String, Written)>>,
}

/// `optional: { <dependency>: [<feature>] }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionalRule {
    pub dependency: NamePattern,
    pub features: Vec<NamePattern>,
}

/// What a node's crates may take: everything else is refused.
#[derive(Debug, Clone)]
pub struct Allowlist {
    pub name: String,
    pub message: String,
    pub selector: Selector,
    pub package: Option<NamePattern>,
    pub grants: Vec<Grant>,
    /// The node's entries and its ancestors'. They add up, as grants do.
    pub only: Vec<OnlyRule>,
    pub optional: Vec<OptionalRule>,
}

impl Allowlist {
    /// Each capture a dependency is held to, and the values every entry naming it allows.
    pub fn only_for(&self, captures: &Captures, package: &str) -> IndexMap<&str, Vec<&str>> {
        let mut out: IndexMap<&str, Vec<&str>> = IndexMap::new();
        let named = self
            .only
            .iter()
            .filter(|one| one.dependency.matches(captures, package));
        for (capture, values) in named.flat_map(|one| &one.under) {
            out.entry(capture)
                .or_default()
                .extend(values.iter().map(|(value, _)| value.as_str()));
        }
        out
    }

    /// The features an optional dependency may come in through, or `None` when it is not held
    /// to any.
    pub fn features_for(&self, captures: &Captures, package: &str) -> Option<Vec<&NamePattern>> {
        let mut named = self
            .optional
            .iter()
            .filter(|one| one.dependency.matches(captures, package))
            .peekable();
        named.peek()?;
        Some(named.flat_map(|one| &one.features).collect())
    }
}

/// Features a node's crates may not turn on in a dependency.
#[derive(Debug, Clone)]
pub struct FeatureRule {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    pub message: String,
    pub selector: Selector,
    pub dependency: NamePattern,
    pub forbid: Vec<NamePattern>,
}

/// What a node's crates may not ask for in the key of a `target` table: predicates, and triples.
#[derive(Debug, Clone)]
pub struct CfgRule {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    pub message: String,
    pub selector: Selector,
    /// The folders of crates it is not about.
    pub except: Vec<Pattern>,
    pub forbid: Vec<NamePattern>,
    /// Whether it refuses a table for a triple, whichever that is.
    pub triples: bool,
}

impl CfgRule {
    /// What the folder of a crate that the rule is about captures.
    pub fn select(&self, dir: &str) -> Option<Captures> {
        let captures = self.selector.select(dir)?;
        // A pattern is also about a file that has the name with an extension, and `dir` is none:
        // `crates/a` is about what is beneath it, and not about a crate in `crates/a.old`.
        let beneath = format!("{dir}/");
        let is_excepted = self
            .except
            .iter()
            .any(|one| one.matches(&captures, dir) && one.matches(&captures, &beneath));
        (!is_excepted).then_some(captures)
    }
}

#[derive(Debug, Clone)]
pub enum CheckKind {
    Declared(Within),
    Members(Within),
    NoRenames,
    Lints,
    WorkspaceForbidsUnsafe,
    ForbidUnsafe,
}

#[derive(Debug, Clone)]
pub struct Check {
    pub name: String,
    pub message: String,
    pub kind: CheckKind,
}

/// The crate folders a check is about, `""` at the root: all of them without `within`.
#[derive(Debug, Clone, Default)]
pub struct Within {
    /// As written, aliases expanded and normalized.
    pub globs: Vec<String>,
    pub within: Vec<JsRegex>,
    pub within_not: Vec<JsRegex>,
}

/// A folder the walk for manifests leaves alone, by its name.
pub fn is_skipped(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules"
}

impl Within {
    pub fn holds(&self, dir: &str) -> bool {
        (self.globs.is_empty() || any_matches(&self.within, dir))
            && !any_matches(&self.within_not, dir)
    }

    /// The folders that hold every one `within` can name: each glob up to its first wildcard.
    pub fn folders(&self) -> Vec<String> {
        if self.globs.is_empty() {
            return vec![String::new()];
        }
        let mut out: Vec<String> = Vec::new();
        for glob in &self.globs {
            let literal: Vec<&str> = glob
                .split('/')
                .take_while(|one| !one.contains(['*', '?', '[', '{']))
                .collect();
            let folder = literal.join("/");
            if !out.contains(&folder) {
                out.push(folder);
            }
        }
        out
    }

    /// Whether the walk from `folders` comes to a folder, were it there. `output` is the
    /// workspace's own build output.
    pub fn walks_to(&self, dir: &str, output: &str) -> bool {
        let built = dir
            .strip_prefix(output)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        !built
            && self.folders().iter().any(|from| {
                let rest = if from.is_empty() {
                    Some(dir)
                } else {
                    dir.strip_prefix(from.as_str())
                        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
                };
                rest.is_some_and(|rest| !rest.split('/').any(is_skipped))
            })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slack {
    pub message: String,
    pub ceiling: f64,
}
