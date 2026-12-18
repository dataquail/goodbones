//! The family's compiled rules.

use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::modules::manifest::domain::glob::CaptureIndex;
use goodbones_core::modules::policy::domain::patterns::{
    any_matches, first_from_match, matches_any,
};
use indexmap::IndexMap;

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
    pub checks: Vec<Check>,
    pub slack: Option<Slack>,
}

impl CargoPolicy {
    /// Whether the manifest uses the family at all. When it does not, no `Cargo.toml` is read.
    pub fn is_empty(&self) -> bool {
        self.allowlists.is_empty()
            && self.features.is_empty()
            && self.checks.is_empty()
            && self.slack.is_none()
    }
}

/// Which crates a node is about.
#[derive(Debug, Clone)]
pub struct Selector {
    pub from: JsRegex,
    /// The nodes beneath it that state their own.
    pub from_not: Vec<JsRegex>,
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
        matches_any(std::slice::from_ref(&self.source), captures, name)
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
    pub node: String,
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
    /// Each capture, and the values the dependency may be taken under.
    pub under: IndexMap<String, Vec<(String, Written)>>,
}

/// What a node's crates may take: everything else is refused.
#[derive(Debug, Clone)]
pub struct Allowlist {
    pub name: String,
    pub message: String,
    pub selector: Selector,
    pub package: Option<NamePattern>,
    pub grants: Vec<Grant>,
    pub only: IndexMap<String, OnlyRule>,
    pub optional: IndexMap<String, Vec<String>>,
}

/// Features a node's crates may not turn on in a dependency.
#[derive(Debug, Clone)]
pub struct FeatureRule {
    pub name: String,
    pub message: String,
    pub selector: Selector,
    pub dependency: String,
    pub forbid: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum CheckKind {
    Declared,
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

/// The `Cargo.toml` files the `members` check is about: all of them without `within`.
#[derive(Debug, Clone, Default)]
pub struct Within {
    pub globs: Vec<String>,
    pub within: Vec<JsRegex>,
    pub within_not: Vec<JsRegex>,
}

impl Within {
    pub fn holds(&self, manifest: &str) -> bool {
        (self.globs.is_empty() || any_matches(&self.within, manifest))
            && !any_matches(&self.within_not, manifest)
    }

    /// The folders that hold every file `within` can name: each glob up to its first wildcard.
    pub fn folders(&self) -> Vec<String> {
        if self.globs.is_empty() {
            return vec![String::new()];
        }
        let mut out: Vec<String> = Vec::new();
        for glob in &self.globs {
            let literal: Vec<&str> = glob
                .split('/')
                .take_while(|one| !one.contains(['*', '?', '[', '{']) && *one != "Cargo.toml")
                .collect();
            let folder = literal.join("/");
            if !out.contains(&folder) {
                out.push(folder);
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slack {
    pub message: String,
    pub ceiling: f64,
}
