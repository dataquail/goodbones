//! From what the manifest says to the rules a workspace is held to.

use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::manifest_path::{ManifestPath, Segment};
use goodbones_core::modules::manifest::domain::expand::{Substitution, fragment_of};
use goodbones_core::modules::manifest::domain::glob::{
    CaptureIndex, GlobOptions, anchored, glob_to_regex_source,
};
use goodbones_core::modules::manifest::domain::lower::{PlacedNode, expand_aliases, probe_path_of};
use goodbones_core::modules::manifest::domain::manifest::Globs;
use indexmap::IndexMap;

use crate::modules::manifests::domain::policy::{
    Allowlist, CargoPolicy, Check, CheckKind, FeatureRule, Grant, List, NamePattern, OnlyRule,
    Selector, Slack, Within, Written,
};
use crate::modules::manifests::domain::spec::{CargoSpec, CheckSpec, NodeSpec};

const DEFAULT_MESSAGE: &str = "A crate takes only the dependencies its node grants. Grant it in the manifest deliberately, or leave it out.";

/// A `cargo` the family refuses to load, where it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub path: ManifestPath,
    pub detail: String,
}

/// A node and its `cargo`.
pub struct StatedNode<'n> {
    pub placed: &'n PlacedNode,
    pub spec: NodeSpec,
}

pub struct CompileInput<'i> {
    pub spec: &'i CargoSpec,
    pub nodes: &'i [StatedNode<'i>],
    pub aliases: &'i IndexMap<String, String>,
    pub substitutions: &'i [Substitution],
    pub policy_file: String,
}

fn regex(source: &str, path: &ManifestPath) -> Result<JsRegex, Refusal> {
    JsRegex::new(source).map_err(|error| Refusal {
        path: path.clone(),
        detail: error.to_string(),
    })
}

fn under(path: &ManifestPath, keys: &[Segment]) -> ManifestPath {
    path.iter().chain(keys).cloned().collect()
}

/// The crates at a node's folder or beneath it.
fn folder_regex(node: &PlacedNode) -> Result<JsRegex, Refusal> {
    regex(&anchored(&format!("{}(?:/.*)?", node.source)), &node.path)
}

fn name_pattern(
    written: &str,
    node: &PlacedNode,
    path: &ManifestPath,
) -> Result<NamePattern, Refusal> {
    let compiled = glob_to_regex_source(
        written,
        &node.captures,
        GlobOptions::referring(node.next_group),
    )
    .map_err(|error| Refusal {
        path: path.clone(),
        detail: error.0,
    })?;
    // Compiled once here with each `$n` read as a letter, so a bad class is refused at load.
    let source = anchored(&compiled.source);
    let placeholder = (1..=9).fold(source.clone(), |text, group| {
        text.replace(&format!("${group}"), "x")
    });
    regex(&placeholder, path)?;
    Ok(NamePattern {
        written: written.to_owned(),
        source,
    })
}

impl NodeSpec {
    fn list(&self, list: List) -> &[String] {
        match list {
            List::Workspace => &self.workspace,
            List::External => &self.external,
            List::DevWorkspace => &self.dev_workspace,
            List::DevExternal => &self.dev_external,
        }
        .as_deref()
        .unwrap_or_default()
    }
}

struct Compiler<'i> {
    substitutions: &'i [Substitution],
}

/// What a node adds up to with its ancestors'.
#[derive(Default)]
struct Merged {
    message: Option<String>,
    grants: Vec<Grant>,
    only: IndexMap<String, OnlyRule>,
    optional: IndexMap<String, Vec<String>>,
}

impl Compiler<'_> {
    fn written(&self, node: &PlacedNode, path: &[Segment]) -> Written {
        Written {
            node: node.name.clone(),
            fragment: fragment_of(self.substitutions, path),
        }
    }

    fn add(&self, stated: &StatedNode<'_>, merged: &mut Merged) -> Result<(), Refusal> {
        let StatedNode { placed, spec } = stated;
        let at = under(&placed.path, &["cargo".into()]);
        if spec.reset == Some(true) {
            *merged = Merged::default();
        }
        if spec.message.is_some() {
            merged.message.clone_from(&spec.message);
        }
        for list in List::ALL {
            for (index, entry) in spec.list(list).iter().enumerate() {
                let path = under(&at, &[list.key().into(), index.into()]);
                merged.grants.push(Grant {
                    list,
                    name: name_pattern(entry, placed, &path)?,
                    written: self.written(placed, &path),
                });
            }
        }
        for (dependency, captures) in spec.only.iter().flatten() {
            let path = under(&at, &["only".into(), dependency.as_str().into()]);
            if captures.is_empty() {
                return Err(Refusal {
                    path,
                    detail: "`only` names no capture, so it limits nothing".to_owned(),
                });
            }
            let mut rule = OnlyRule {
                under: IndexMap::new(),
            };
            for (capture, values) in captures {
                let path = under(&path, &[capture.as_str().into()]);
                if !placed.captures.contains_key(capture) {
                    return Err(Refusal {
                        path,
                        detail: format!(
                            "`{{{capture}}}` is not a capture this node's path declares"
                        ),
                    });
                }
                let values = values
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        let written = self.written(placed, &under(&path, &[index.into()]));
                        (value.clone(), written)
                    })
                    .collect();
                rule.under.insert(capture.clone(), values);
            }
            merged.only.insert(dependency.clone(), rule);
        }
        for (dependency, features) in spec.optional.iter().flatten() {
            merged.optional.insert(dependency.clone(), features.clone());
        }
        // What narrows a grant is refused where nothing is granted: it reads as a permission.
        let narrowed = spec
            .only
            .iter()
            .flat_map(IndexMap::keys)
            .map(|one| ("only", one));
        let optional = spec.optional.iter().flat_map(IndexMap::keys);
        for (key, dependency) in narrowed.chain(optional.map(|one| ("optional", one))) {
            let granted = merged.grants.iter().any(|grant| {
                grant.name.written == *dependency
                    || grant.name.written.contains(['*', '{', '?', '['])
            });
            if !granted {
                return Err(Refusal {
                    path: under(&at, &[key.into(), dependency.as_str().into()]),
                    detail: format!(
                        "no list grants `{dependency}`, so `{key}` narrows nothing. Name it in a list too"
                    ),
                });
            }
        }
        Ok(())
    }
}

fn is_beneath(node: &PlacedNode, ancestor: &PlacedNode) -> bool {
    node.path.len() > ancestor.path.len() && node.path.starts_with(&ancestor.path)
}

fn selector_of(node: &PlacedNode, from_not: Vec<JsRegex>) -> Result<Selector, Refusal> {
    Ok(Selector {
        from: folder_regex(node)?,
        from_not,
        captures: node.captures.clone(),
        probe: probe_path_of(&node.glob, ""),
    })
}

fn within_of(
    globs: Option<&Globs>,
    not: Option<&Globs>,
    aliases: &IndexMap<String, String>,
) -> Result<Within, Refusal> {
    let expand = |globs: Option<&Globs>| -> Vec<String> {
        globs
            .map(Globs::list)
            .unwrap_or_default()
            .iter()
            .map(|one| expand_aliases(one, aliases))
            .collect()
    };
    let compile = |globs: &[String], key: &str| -> Result<Vec<JsRegex>, Refusal> {
        let path: ManifestPath = vec![
            "cargo".into(),
            "checks".into(),
            "members".into(),
            key.into(),
        ];
        globs
            .iter()
            .map(|glob| {
                let compiled =
                    glob_to_regex_source(glob, &CaptureIndex::new(), GlobOptions::referring(1))
                        .map_err(|error| Refusal {
                            path: path.clone(),
                            detail: error.0,
                        })?;
                regex(&anchored(&compiled.source), &path)
            })
            .collect()
    };
    let globs = expand(globs);
    Ok(Within {
        within: compile(&globs, "within")?,
        within_not: compile(&expand(not), "withinNot")?,
        globs,
    })
}

fn checks_of(spec: &CargoSpec, aliases: &IndexMap<String, String>) -> Result<Vec<Check>, Refusal> {
    let stated = &spec.checks;
    let mut out = Vec::new();
    let mut push = |name: &str, message: &str, kind: CheckKind| {
        out.push(Check {
            name: format!("cargo/{name}"),
            message: message.to_owned(),
            kind,
        });
    };
    let simple: [(&str, &Option<CheckSpec>, CheckKind); 5] = [
        ("declared", &stated.declared, CheckKind::Declared),
        ("noRenames", &stated.no_renames, CheckKind::NoRenames),
        ("lints", &stated.lints, CheckKind::Lints),
        (
            "workspaceForbidsUnsafe",
            &stated.workspace_forbids_unsafe,
            CheckKind::WorkspaceForbidsUnsafe,
        ),
        (
            "forbidUnsafe",
            &stated.forbid_unsafe,
            CheckKind::ForbidUnsafe,
        ),
    ];
    for (name, check, kind) in simple {
        if let Some(check) = check {
            push(name, &check.message, kind);
        }
    }
    if let Some(members) = &stated.members {
        let within = within_of(
            members.within.as_ref(),
            members.within_not.as_ref(),
            aliases,
        )?;
        push("members", &members.message, CheckKind::Members(within));
    }
    Ok(out)
}

pub fn compile(input: &CompileInput<'_>) -> Result<CargoPolicy, Refusal> {
    let compiler = Compiler {
        substitutions: input.substitutions,
    };
    let mut policy = CargoPolicy {
        manifest: input
            .spec
            .manifest
            .clone()
            .unwrap_or_else(|| "Cargo.toml".to_owned()),
        policy_file: input.policy_file.clone(),
        checks: checks_of(input.spec, input.aliases)?,
        slack: input.spec.slack.as_ref().map(|slack| Slack {
            message: slack.message.clone(),
            ceiling: slack.ceiling,
        }),
        ..CargoPolicy::default()
    };
    for stated in input.nodes {
        let StatedNode { placed, spec } = stated;
        if !placed.folder {
            return Err(Refusal {
                path: under(&placed.path, &["cargo".into()]),
                detail:
                    "`cargo` is about the crates in a folder, and this key names a file. State it on the crate's folder"
                        .to_owned(),
            });
        }
        // Ancestors come first: the tree is placed in the order it is written.
        let mut merged = Merged::default();
        for ancestor in input
            .nodes
            .iter()
            .filter(|one| is_beneath(placed, one.placed))
        {
            compiler.add(ancestor, &mut merged)?;
        }
        compiler.add(stated, &mut merged)?;
        let message = merged
            .message
            .clone()
            .unwrap_or_else(|| DEFAULT_MESSAGE.to_owned());

        for (index, feature) in spec.features.iter().flatten().enumerate() {
            policy.features.push(FeatureRule {
                name: format!("{}/cargo-features-{index}", placed.name),
                message: feature.message.clone().unwrap_or_else(|| message.clone()),
                selector: selector_of(placed, Vec::new())?,
                dependency: feature.dependency.clone(),
                forbid: feature.forbid.clone(),
            });
        }
        if !spec.states_allowlist() {
            continue;
        }
        let deeper = input
            .nodes
            .iter()
            .filter(|one| is_beneath(one.placed, placed) && one.spec.states_allowlist())
            .map(|one| folder_regex(one.placed))
            .collect::<Result<Vec<_>, _>>()?;
        let package = spec
            .package
            .as_ref()
            .map(|package| {
                let path = under(&placed.path, &["cargo".into(), "package".into()]);
                name_pattern(package, placed, &path)
            })
            .transpose()?;
        policy.allowlists.push(Allowlist {
            name: format!("{}/cargo", placed.name),
            message,
            selector: selector_of(placed, deeper)?,
            package,
            grants: merged.grants,
            only: merged.only,
            optional: merged.optional,
        });
    }
    Ok(policy)
}
